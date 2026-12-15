//! Analisis aliran daya AC dengan metode Newton-Raphson (koordinat polar).
//!
//! Ciri penting untuk PC spek rendah:
//! - Ybus dan Jacobian disimpan sparse, memori tumbuh linear terhadap ukuran jaringan.
//! - Faktorisasi simbolik LU (urutan eliminasi) dihitung sekali dan dipakai ulang
//!   di setiap iterasi, sehingga tiap iterasi hanya melakukan faktorisasi numerik.
//! - Tidak ada thread pool: satu solve memakai satu core, sisa core bebas untuk GUI
//!   atau untuk menjalankan beberapa skenario paralel.

mod ybus;

pub use ybus::{Ybus, branch_admittance};

use elsys_model::{BusType, ModelError, Network};
use faer::c64;
use faer::prelude::*;
use faer::sparse::linalg::solvers::{Lu, SymbolicLu};
use faer::sparse::{SparseColMat, Triplet};
use std::fmt;
use std::time::{Duration, Instant};

/// Opsi solver.
#[derive(Debug, Clone)]
pub struct Options {
    /// Toleransi mismatch daya maksimum (p.u.).
    pub tolerance: f64,
    pub max_iter: usize,
    /// Mulai dari 1 p.u. / 0 derajat (flat start) alih-alih tegangan di data.
    pub flat_start: bool,
    /// Ubah bus PV menjadi PQ jika batas Q generator terlampaui.
    pub enforce_q_limits: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            tolerance: 1e-8,
            max_iter: 20,
            flat_start: false,
            enforce_q_limits: false,
        }
    }
}

#[derive(Debug)]
pub enum LoadFlowError {
    Model(ModelError),
    NotConverged { iterations: usize, mismatch: f64 },
    Singular,
}

impl fmt::Display for LoadFlowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Model(e) => write!(f, "model tidak valid: {e}"),
            Self::NotConverged {
                iterations,
                mismatch,
            } => write!(
                f,
                "tidak konvergen setelah {iterations} iterasi (mismatch {mismatch:.3e} p.u.)"
            ),
            Self::Singular => write!(f, "matriks Jacobian singular (jaringan mungkin terpisah)"),
        }
    }
}

impl std::error::Error for LoadFlowError {}

impl From<ModelError> for LoadFlowError {
    fn from(e: ModelError) -> Self {
        Self::Model(e)
    }
}

/// Hasil per bus.
#[derive(Debug, Clone)]
pub struct BusResult {
    pub id: u32,
    pub vm_pu: f64,
    pub va_deg: f64,
    /// Injeksi bersih (pembangkitan - beban), MW / MVAr.
    pub p_inj_mw: f64,
    pub q_inj_mvar: f64,
}

/// Hasil per generator.
#[derive(Debug, Clone)]
pub struct GenResult {
    pub bus: u32,
    pub p_mw: f64,
    pub q_mvar: f64,
}

/// Hasil per cabang.
#[derive(Debug, Clone)]
pub struct BranchResult {
    pub from_bus: u32,
    pub to_bus: u32,
    pub p_from_mw: f64,
    pub q_from_mvar: f64,
    pub p_to_mw: f64,
    pub q_to_mvar: f64,
    /// Pembebanan terhadap rate A (%), `None` jika tidak ada rating.
    pub loading_pct: Option<f64>,
}

impl BranchResult {
    pub fn loss_mw(&self) -> f64 {
        self.p_from_mw + self.p_to_mw
    }
}

#[derive(Debug, Clone)]
pub struct LoadFlowResult {
    pub iterations: usize,
    pub max_mismatch: f64,
    pub elapsed: Duration,
    pub buses: Vec<BusResult>,
    pub generators: Vec<GenResult>,
    pub branches: Vec<BranchResult>,
    /// Bus yang diubah dari PV ke PQ karena batas Q.
    pub q_limited_buses: Vec<u32>,
}

impl LoadFlowResult {
    pub fn total_loss_mw(&self) -> f64 {
        self.branches.iter().map(BranchResult::loss_mw).sum()
    }
}

/// Menjalankan load flow Newton-Raphson.
pub fn run(net: &Network, opt: &Options) -> Result<LoadFlowResult, LoadFlowError> {
    let t0 = Instant::now();
    net.validate()?;
    let index = net.bus_index();
    let n = net.buses.len();
    let ybus = Ybus::build(net, &index);
    let base = net.base_mva;

    // Jenis bus efektif: bus PV tanpa generator aktif diperlakukan sebagai PQ,
    // slack pertama jadi referensi, slack berikutnya diperlakukan sebagai PV.
    let mut kind: Vec<BusType> = net.buses.iter().map(|b| b.kind).collect();
    let mut has_gen = vec![false; n];
    for g in net.generators.iter().filter(|g| g.in_service) {
        has_gen[index[&g.bus]] = true;
    }
    let mut ref_found = false;
    for i in 0..n {
        match kind[i] {
            BusType::Slack if !ref_found => ref_found = true,
            BusType::Slack | BusType::Pv if has_gen[i] => kind[i] = BusType::Pv,
            BusType::Slack | BusType::Pv => kind[i] = BusType::Pq,
            _ => {}
        }
    }

    // Tegangan awal.
    let mut vm: Vec<f64> = net
        .buses
        .iter()
        .map(|b| if opt.flat_start { 1.0 } else { b.vm_pu })
        .collect();
    let mut va: Vec<f64> = net
        .buses
        .iter()
        .map(|b| {
            if opt.flat_start {
                0.0
            } else {
                b.va_deg.to_radians()
            }
        })
        .collect();
    for g in net.generators.iter().filter(|g| g.in_service) {
        let i = index[&g.bus];
        if matches!(kind[i], BusType::Pv | BusType::Slack) {
            vm[i] = g.vset_pu;
        }
    }

    // Injeksi terjadwal (p.u.).
    let mut s_spec: Vec<c64> = net
        .buses
        .iter()
        .map(|b| c64::new(-b.p_load_mw, -b.q_load_mvar) / base)
        .collect();
    for g in net.generators.iter().filter(|g| g.in_service) {
        s_spec[index[&g.bus]] += c64::new(g.p_mw, g.q_mvar) / base;
    }

    // Batas Q per bus (jumlah semua generator di bus).
    let mut qmax = vec![0.0; n];
    let mut qmin = vec![0.0; n];
    for g in net.generators.iter().filter(|g| g.in_service) {
        let i = index[&g.bus];
        qmax[i] += g.qmax_mvar / base;
        qmin[i] += g.qmin_mvar / base;
    }
    let q_load: Vec<f64> = net.buses.iter().map(|b| b.q_load_mvar / base).collect();

    let mut total_iter = 0;
    let mut q_limited = Vec::new();
    let max_mismatch;
    loop {
        let (it, mis) = newton(&ybus, &kind, &s_spec, &mut vm, &mut va, opt)?;
        total_iter += it;
        if !opt.enforce_q_limits {
            max_mismatch = mis;
            break;
        }
        // Periksa batas Q di bus PV.
        let v: Vec<c64> = (0..n).map(|i| c64::from_polar(vm[i], va[i])).collect();
        let s = power_injection(&ybus, &v);
        let mut changed = false;
        for i in 0..n {
            if kind[i] != BusType::Pv {
                continue;
            }
            let qg = s[i].im + q_load[i];
            let lim = if qg > qmax[i] + 1e-9 {
                Some(qmax[i])
            } else if qg < qmin[i] - 1e-9 {
                Some(qmin[i])
            } else {
                None
            };
            if let Some(q) = lim {
                kind[i] = BusType::Pq;
                s_spec[i].im = q - q_load[i];
                q_limited.push(net.buses[i].id);
                changed = true;
            }
        }
        if !changed {
            max_mismatch = mis;
            break;
        }
    }

    // Susun hasil.
    let v: Vec<c64> = (0..n).map(|i| c64::from_polar(vm[i], va[i])).collect();
    let s = power_injection(&ybus, &v);
    let buses = net
        .buses
        .iter()
        .enumerate()
        .map(|(i, b)| BusResult {
            id: b.id,
            vm_pu: vm[i],
            va_deg: va[i].to_degrees(),
            p_inj_mw: s[i].re * base,
            q_inj_mvar: s[i].im * base,
        })
        .collect();

    // Bagi P (slack) dan Q (slack/PV) ke generator di bus tersebut,
    // proporsional terhadap rentang Q (seperti MATPOWER), atau rata jika rentang nol.
    let mut gen_count = vec![0usize; n];
    let mut q_range = vec![0.0; n];
    for g in net.generators.iter().filter(|g| g.in_service) {
        let i = index[&g.bus];
        gen_count[i] += 1;
        q_range[i] += (g.qmax_mvar - g.qmin_mvar).abs();
    }
    let ref_bus = kind.iter().position(|k| *k == BusType::Slack);
    let generators = net
        .generators
        .iter()
        .map(|g| {
            if !g.in_service {
                return GenResult {
                    bus: g.bus,
                    p_mw: 0.0,
                    q_mvar: 0.0,
                };
            }
            let i = index[&g.bus];
            let share = if q_range[i] > 0.0 && q_range[i].is_finite() {
                (g.qmax_mvar - g.qmin_mvar).abs() / q_range[i]
            } else {
                1.0 / gen_count[i] as f64
            };
            let q_total = s[i].im * base + net.buses[i].q_load_mvar;
            let p_mw = if Some(i) == ref_bus {
                let p_total = s[i].re * base + net.buses[i].p_load_mw;
                p_total / gen_count[i] as f64
            } else {
                g.p_mw
            };
            GenResult {
                bus: g.bus,
                p_mw,
                q_mvar: q_total * share,
            }
        })
        .collect();

    let branches = net
        .branches
        .iter()
        .map(|br| {
            let f = index[&br.from_bus];
            let t = index[&br.to_bus];
            if !br.in_service {
                return BranchResult {
                    from_bus: br.from_bus,
                    to_bus: br.to_bus,
                    p_from_mw: 0.0,
                    q_from_mvar: 0.0,
                    p_to_mw: 0.0,
                    q_to_mvar: 0.0,
                    loading_pct: None,
                };
            }
            let [yff, yft, ytf, ytt] =
                branch_admittance(br.r_pu, br.x_pu, br.b_pu, br.tap_ratio, br.shift_deg);
            let i_f = yff * v[f] + yft * v[t];
            let i_t = ytf * v[f] + ytt * v[t];
            let s_f = v[f] * i_f.conj() * base;
            let s_t = v[t] * i_t.conj() * base;
            let loading_pct =
                (br.rate_a_mva > 0.0).then(|| 100.0 * s_f.norm().max(s_t.norm()) / br.rate_a_mva);
            BranchResult {
                from_bus: br.from_bus,
                to_bus: br.to_bus,
                p_from_mw: s_f.re,
                q_from_mvar: s_f.im,
                p_to_mw: s_t.re,
                q_to_mvar: s_t.im,
                loading_pct,
            }
        })
        .collect();

    Ok(LoadFlowResult {
        iterations: total_iter,
        max_mismatch,
        elapsed: t0.elapsed(),
        buses,
        generators,
        branches,
        q_limited_buses: q_limited,
    })
}

/// S = V ∘ conj(Ybus · V).
fn power_injection(ybus: &Ybus, v: &[c64]) -> Vec<c64> {
    ybus.mul(v)
        .iter()
        .zip(v)
        .map(|(i, v)| v * i.conj())
        .collect()
}

/// Iterasi Newton-Raphson. Mengembalikan (jumlah iterasi, mismatch akhir).
fn newton(
    ybus: &Ybus,
    kind: &[BusType],
    s_spec: &[c64],
    vm: &mut [f64],
    va: &mut [f64],
    opt: &Options,
) -> Result<(usize, f64), LoadFlowError> {
    let n = ybus.n();
    // Posisi tiap bus di vektor unknown: sudut untuk PV+PQ, magnitudo untuk PQ.
    let mut ang_pos = vec![usize::MAX; n];
    let mut mag_pos = vec![usize::MAX; n];
    let mut k = 0;
    for i in 0..n {
        if matches!(kind[i], BusType::Pv | BusType::Pq) {
            ang_pos[i] = k;
            k += 1;
        }
    }
    for i in 0..n {
        if kind[i] == BusType::Pq {
            mag_pos[i] = k;
            k += 1;
        }
    }
    let dim = k;
    if dim == 0 {
        return Ok((0, 0.0));
    }

    let mut symbolic: Option<SymbolicLu<usize>> = None;
    let mut triplets: Vec<Triplet<usize, usize, f64>> = Vec::with_capacity(4 * ybus.nnz());
    let mut rhs = Col::<f64>::zeros(dim);

    for iter in 0..=opt.max_iter {
        let v: Vec<c64> = (0..n).map(|i| c64::from_polar(vm[i], va[i])).collect();
        let cur = ybus.mul(&v);

        // Vektor mismatch F = S_hitung - S_jadwal.
        let mut max_mis: f64 = 0.0;
        for i in 0..n {
            let d = v[i] * cur[i].conj() - s_spec[i];
            if ang_pos[i] != usize::MAX {
                rhs[ang_pos[i]] = -d.re;
                max_mis = max_mis.max(d.re.abs());
            }
            if mag_pos[i] != usize::MAX {
                rhs[mag_pos[i]] = -d.im;
                max_mis = max_mis.max(d.im.abs());
            }
        }
        if max_mis < opt.tolerance {
            return Ok((iter, max_mis));
        }
        if iter == opt.max_iter {
            return Err(LoadFlowError::NotConverged {
                iterations: iter,
                mismatch: max_mis,
            });
        }

        // Jacobian sparse (turunan MATPOWER dSbus/dVa dan dSbus/dVm).
        // Semua posisi pola Ybus selalu dimasukkan (meski nilainya nol) agar pola
        // sparsitas tetap sama dan faktorisasi simbolik bisa dipakai ulang.
        triplets.clear();
        for i in 0..n {
            let (pi, qi) = (ang_pos[i], mag_pos[i]);
            if pi == usize::MAX {
                continue;
            }
            let vi = v[i];
            for &(j, y) in &ybus.rows[i] {
                let vj = v[j];
                let unit_j = vj / vm[j];
                let mut ds_dva = c64::new(0.0, 1.0) * vi * (-(y * vj)).conj();
                let mut ds_dvm = vi * (y * unit_j).conj();
                if i == j {
                    ds_dva += c64::new(0.0, 1.0) * vi * cur[i].conj();
                    ds_dvm += cur[i].conj() * unit_j;
                }
                let (aj, mj) = (ang_pos[j], mag_pos[j]);
                if aj != usize::MAX {
                    triplets.push(Triplet::new(pi, aj, ds_dva.re));
                    if qi != usize::MAX {
                        triplets.push(Triplet::new(qi, aj, ds_dva.im));
                    }
                }
                if mj != usize::MAX {
                    triplets.push(Triplet::new(pi, mj, ds_dvm.re));
                    if qi != usize::MAX {
                        triplets.push(Triplet::new(qi, mj, ds_dvm.im));
                    }
                }
            }
        }
        let jac = SparseColMat::<usize, f64>::try_new_from_triplets(dim, dim, &triplets)
            .map_err(|_| LoadFlowError::Singular)?;
        let sym = match &symbolic {
            Some(s) => s.clone(),
            None => {
                let s = SymbolicLu::try_new(jac.symbolic()).map_err(|_| LoadFlowError::Singular)?;
                symbolic = Some(s.clone());
                s
            }
        };
        let lu =
            Lu::try_new_with_symbolic(sym, jac.as_ref()).map_err(|_| LoadFlowError::Singular)?;
        lu.solve_in_place(rhs.as_mat_mut());

        if rhs.iter().any(|x| !x.is_finite()) {
            return Err(LoadFlowError::Singular);
        }
        for i in 0..n {
            if ang_pos[i] != usize::MAX {
                va[i] += rhs[ang_pos[i]];
            }
            if mag_pos[i] != usize::MAX {
                vm[i] += rhs[mag_pos[i]];
            }
        }
    }
    unreachable!()
}
