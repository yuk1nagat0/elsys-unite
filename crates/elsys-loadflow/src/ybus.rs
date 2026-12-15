//! Matriks admitansi bus (Ybus) dalam bentuk sparse baris.

use elsys_model::Network;
use faer::c64;
use std::collections::HashMap;

/// Ybus sparse: untuk setiap baris, daftar (kolom, nilai) terurut menurut kolom.
/// Hanya elemen tak-nol yang disimpan, jadi memori ~ O(bus + cabang).
#[derive(Debug, Clone)]
pub struct Ybus {
    pub rows: Vec<Vec<(usize, c64)>>,
}

/// Admitansi pi satu cabang: (Yff, Yft, Ytf, Ytt) mengikuti konvensi MATPOWER.
pub fn branch_admittance(r: f64, x: f64, b: f64, tap_ratio: f64, shift_deg: f64) -> [c64; 4] {
    let ys = c64::new(1.0, 0.0) / c64::new(r, x);
    let ratio = if tap_ratio == 0.0 { 1.0 } else { tap_ratio };
    let tap = c64::from_polar(ratio, shift_deg.to_radians());
    let ytt = ys + c64::new(0.0, b / 2.0);
    let yff = ytt / (tap * tap.conj());
    let yft = -ys / tap.conj();
    let ytf = -ys / tap;
    [yff, yft, ytf, ytt]
}

impl Ybus {
    pub fn build(net: &Network, index: &HashMap<u32, usize>) -> Self {
        let n = net.buses.len();
        let mut acc: Vec<HashMap<usize, c64>> = vec![HashMap::new(); n];
        for (i, bus) in net.buses.iter().enumerate() {
            let ysh = c64::new(bus.gs_mw, bus.bs_mvar) / net.base_mva;
            *acc[i].entry(i).or_insert(c64::ZERO) += ysh;
        }
        for br in net.branches.iter().filter(|b| b.in_service) {
            let f = index[&br.from_bus];
            let t = index[&br.to_bus];
            let [yff, yft, ytf, ytt] =
                branch_admittance(br.r_pu, br.x_pu, br.b_pu, br.tap_ratio, br.shift_deg);
            *acc[f].entry(f).or_insert(c64::ZERO) += yff;
            *acc[f].entry(t).or_insert(c64::ZERO) += yft;
            *acc[t].entry(f).or_insert(c64::ZERO) += ytf;
            *acc[t].entry(t).or_insert(c64::ZERO) += ytt;
        }
        let rows = acc
            .into_iter()
            .map(|m| {
                let mut v: Vec<_> = m.into_iter().collect();
                v.sort_unstable_by_key(|e| e.0);
                v
            })
            .collect();
        Self { rows }
    }

    pub fn n(&self) -> usize {
        self.rows.len()
    }

    pub fn nnz(&self) -> usize {
        self.rows.iter().map(Vec::len).sum()
    }

    /// Arus injeksi I = Ybus · V.
    pub fn mul(&self, v: &[c64]) -> Vec<c64> {
        self.rows
            .iter()
            .map(|row| row.iter().fold(c64::ZERO, |s, &(j, y)| s + y * v[j]))
            .collect()
    }
}
