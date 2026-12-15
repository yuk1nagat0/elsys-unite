//! Model data jaringan sistem tenaga.
//!
//! Semua elemen disimpan sebagai `Vec` datar di dalam [`Network`] (struct-of-arrays
//! sederhana). Bentuk ini hemat memori, cepat dibaca solver, dan nanti mudah
//! dipetakan ke NumPy/pandas lewat binding Python.

use std::collections::HashMap;
use std::fmt;

/// Jenis bus untuk analisis aliran daya.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusType {
    /// Bus beban: P dan Q diketahui.
    Pq,
    /// Bus generator: P dan |V| diketahui.
    Pv,
    /// Bus referensi (slack): |V| dan sudut diketahui.
    Slack,
    /// Bus tidak aktif.
    Isolated,
}

impl BusType {
    /// Kode tipe bus format MATPOWER (1 = PQ, 2 = PV, 3 = slack, 4 = isolated).
    pub fn from_matpower(code: i64) -> Option<Self> {
        match code {
            1 => Some(Self::Pq),
            2 => Some(Self::Pv),
            3 => Some(Self::Slack),
            4 => Some(Self::Isolated),
            _ => None,
        }
    }
}

/// Bus (simpul) jaringan.
#[derive(Debug, Clone)]
pub struct Bus {
    /// Nomor bus eksternal (seperti di file data), tidak harus berurutan.
    pub id: u32,
    pub name: String,
    pub kind: BusType,
    /// Beban aktif (MW).
    pub p_load_mw: f64,
    /// Beban reaktif (MVAr).
    pub q_load_mvar: f64,
    /// Konduktansi shunt, MW yang diserap pada V = 1 p.u.
    pub gs_mw: f64,
    /// Susceptansi shunt, MVAr yang diinjeksikan pada V = 1 p.u.
    pub bs_mvar: f64,
    /// Magnitudo tegangan awal (p.u.).
    pub vm_pu: f64,
    /// Sudut tegangan awal (derajat).
    pub va_deg: f64,
    /// Tegangan dasar (kV).
    pub base_kv: f64,
    pub vmax_pu: f64,
    pub vmin_pu: f64,
}

/// Saluran atau trafo dua belitan (model pi, parameter dalam p.u. basis sistem).
#[derive(Debug, Clone)]
pub struct Branch {
    pub from_bus: u32,
    pub to_bus: u32,
    pub r_pu: f64,
    pub x_pu: f64,
    /// Susceptansi charging total (p.u.).
    pub b_pu: f64,
    /// Rating kontinu (MVA), 0 = tidak dibatasi.
    pub rate_a_mva: f64,
    /// Rasio tap off-nominal di sisi "from". 0 berarti saluran (rasio 1).
    pub tap_ratio: f64,
    /// Pergeseran fasa (derajat).
    pub shift_deg: f64,
    pub in_service: bool,
}

impl Branch {
    /// `true` jika cabang ini trafo (punya tap atau pergeseran fasa).
    pub fn is_transformer(&self) -> bool {
        (self.tap_ratio != 0.0 && self.tap_ratio != 1.0) || self.shift_deg != 0.0
    }
}

/// Generator sinkron atau sumber setara.
#[derive(Debug, Clone)]
pub struct Generator {
    pub bus: u32,
    pub p_mw: f64,
    pub q_mvar: f64,
    pub qmax_mvar: f64,
    pub qmin_mvar: f64,
    /// Setpoint tegangan (p.u.).
    pub vset_pu: f64,
    pub in_service: bool,
}

/// Model jaringan lengkap.
#[derive(Debug, Clone, Default)]
pub struct Network {
    pub name: String,
    /// Daya dasar sistem (MVA).
    pub base_mva: f64,
    pub buses: Vec<Bus>,
    pub branches: Vec<Branch>,
    pub generators: Vec<Generator>,
}

/// Kesalahan validasi model.
#[derive(Debug, Clone, PartialEq)]
pub enum ModelError {
    NoBuses,
    InvalidBaseMva(f64),
    DuplicateBus(u32),
    UnknownBus {
        element: &'static str,
        index: usize,
        bus: u32,
    },
    NoSlack,
    ZeroImpedance {
        branch: usize,
    },
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoBuses => write!(f, "jaringan tidak memiliki bus"),
            Self::InvalidBaseMva(v) => write!(f, "base MVA tidak valid: {v}"),
            Self::DuplicateBus(id) => write!(f, "nomor bus {id} dipakai lebih dari sekali"),
            Self::UnknownBus {
                element,
                index,
                bus,
            } => {
                write!(f, "{element} #{index} merujuk ke bus {bus} yang tidak ada")
            }
            Self::NoSlack => write!(f, "tidak ada bus slack (tipe 3)"),
            Self::ZeroImpedance { branch } => {
                write!(f, "cabang #{branch} memiliki impedansi nol (r = x = 0)")
            }
        }
    }
}

impl std::error::Error for ModelError {}

impl Network {
    /// Peta nomor bus eksternal ke indeks internal (0..n).
    pub fn bus_index(&self) -> HashMap<u32, usize> {
        self.buses
            .iter()
            .enumerate()
            .map(|(i, b)| (b.id, i))
            .collect()
    }

    /// Memeriksa konsistensi model sebelum dihitung.
    pub fn validate(&self) -> Result<(), ModelError> {
        if self.buses.is_empty() {
            return Err(ModelError::NoBuses);
        }
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // sengaja: NaN juga ditolak
        if !(self.base_mva > 0.0) {
            return Err(ModelError::InvalidBaseMva(self.base_mva));
        }
        let mut seen = HashMap::with_capacity(self.buses.len());
        for b in &self.buses {
            if seen.insert(b.id, ()).is_some() {
                return Err(ModelError::DuplicateBus(b.id));
            }
        }
        for (i, br) in self.branches.iter().enumerate() {
            for bus in [br.from_bus, br.to_bus] {
                if !seen.contains_key(&bus) {
                    return Err(ModelError::UnknownBus {
                        element: "cabang",
                        index: i,
                        bus,
                    });
                }
            }
            if br.in_service && br.r_pu == 0.0 && br.x_pu == 0.0 {
                return Err(ModelError::ZeroImpedance { branch: i });
            }
        }
        for (i, g) in self.generators.iter().enumerate() {
            if !seen.contains_key(&g.bus) {
                return Err(ModelError::UnknownBus {
                    element: "generator",
                    index: i,
                    bus: g.bus,
                });
            }
        }
        if !self.buses.iter().any(|b| b.kind == BusType::Slack) {
            return Err(ModelError::NoSlack);
        }
        Ok(())
    }

    /// Total beban aktif (MW).
    pub fn total_load_mw(&self) -> f64 {
        self.buses
            .iter()
            .filter(|b| b.kind != BusType::Isolated)
            .map(|b| b.p_load_mw)
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bus(id: u32, kind: BusType) -> Bus {
        Bus {
            id,
            name: format!("Bus {id}"),
            kind,
            p_load_mw: 0.0,
            q_load_mvar: 0.0,
            gs_mw: 0.0,
            bs_mvar: 0.0,
            vm_pu: 1.0,
            va_deg: 0.0,
            base_kv: 150.0,
            vmax_pu: 1.1,
            vmin_pu: 0.9,
        }
    }

    #[test]
    fn validasi_mendeteksi_tanpa_slack() {
        let net = Network {
            base_mva: 100.0,
            buses: vec![bus(1, BusType::Pq)],
            ..Default::default()
        };
        assert_eq!(net.validate(), Err(ModelError::NoSlack));
    }

    #[test]
    fn validasi_mendeteksi_bus_ganda() {
        let net = Network {
            base_mva: 100.0,
            buses: vec![bus(1, BusType::Slack), bus(1, BusType::Pq)],
            ..Default::default()
        };
        assert_eq!(net.validate(), Err(ModelError::DuplicateBus(1)));
    }
}
