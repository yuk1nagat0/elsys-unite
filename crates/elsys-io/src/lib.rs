//! Impor file kasus MATPOWER (`.m`, format versi 2).
//!
//! Parser ditulis tanpa dependensi tambahan agar kompilasi cepat di PC spek rendah.
//! Yang dibaca: `mpc.baseMVA`, `mpc.bus`, `mpc.gen`, dan `mpc.branch`.

use elsys_model::{Branch, Bus, BusType, Generator, Network};
use std::fmt;
use std::path::Path;

#[derive(Debug)]
pub enum IoError {
    Read(std::io::Error),
    Missing(&'static str),
    BadNumber {
        section: &'static str,
        row: usize,
        text: String,
    },
    TooFewColumns {
        section: &'static str,
        row: usize,
        need: usize,
        got: usize,
    },
    BadBusType {
        row: usize,
        code: f64,
    },
}

impl fmt::Display for IoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(e) => write!(f, "gagal membaca file: {e}"),
            Self::Missing(s) => write!(f, "bagian '{s}' tidak ditemukan"),
            Self::BadNumber { section, row, text } => {
                write!(f, "{section} baris {row}: '{text}' bukan angka")
            }
            Self::TooFewColumns {
                section,
                row,
                need,
                got,
            } => {
                write!(f, "{section} baris {row}: butuh {need} kolom, ada {got}")
            }
            Self::BadBusType { row, code } => {
                write!(f, "bus baris {row}: tipe bus {code} tidak dikenal")
            }
        }
    }
}

impl std::error::Error for IoError {}

/// Membaca file kasus MATPOWER dari disk.
pub fn read_matpower(path: impl AsRef<Path>) -> Result<Network, IoError> {
    let path = path.as_ref();
    let text = std::fs::read_to_string(path).map_err(IoError::Read)?;
    let mut net = parse_matpower(&text)?;
    if net.name.is_empty() {
        net.name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
    }
    Ok(net)
}

/// Mem-parse isi teks kasus MATPOWER.
pub fn parse_matpower(text: &str) -> Result<Network, IoError> {
    // Buang komentar '%' per baris.
    let clean: String = text
        .lines()
        .map(|l| l.split('%').next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");

    let name = clean
        .lines()
        .find_map(|l| l.trim().strip_prefix("function"))
        .and_then(|rest| rest.split('=').nth(1))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    let base_mva = scalar(&clean, "mpc.baseMVA")?;
    let bus_rows = matrix(&clean, "mpc.bus", "bus")?;
    let gen_rows = matrix(&clean, "mpc.gen", "gen")?;
    let br_rows = matrix(&clean, "mpc.branch", "branch")?;

    let mut buses = Vec::with_capacity(bus_rows.len());
    for (i, r) in bus_rows.iter().enumerate() {
        need("bus", i, r, 13)?;
        let kind = BusType::from_matpower(r[1] as i64).ok_or(IoError::BadBusType {
            row: i + 1,
            code: r[1],
        })?;
        let id = r[0] as u32;
        buses.push(Bus {
            id,
            name: format!("Bus {id}"),
            kind,
            p_load_mw: r[2],
            q_load_mvar: r[3],
            gs_mw: r[4],
            bs_mvar: r[5],
            vm_pu: r[7],
            va_deg: r[8],
            base_kv: r[9],
            vmax_pu: r[11],
            vmin_pu: r[12],
        });
    }

    let mut generators = Vec::with_capacity(gen_rows.len());
    for (i, r) in gen_rows.iter().enumerate() {
        need("gen", i, r, 8)?;
        generators.push(Generator {
            bus: r[0] as u32,
            p_mw: r[1],
            q_mvar: r[2],
            qmax_mvar: r[3],
            qmin_mvar: r[4],
            vset_pu: r[5],
            in_service: r[7] > 0.0,
        });
    }

    let mut branches = Vec::with_capacity(br_rows.len());
    for (i, r) in br_rows.iter().enumerate() {
        need("branch", i, r, 11)?;
        branches.push(Branch {
            from_bus: r[0] as u32,
            to_bus: r[1] as u32,
            r_pu: r[2],
            x_pu: r[3],
            b_pu: r[4],
            rate_a_mva: r[5],
            tap_ratio: r[8],
            shift_deg: r[9],
            in_service: r[10] > 0.0,
        });
    }

    Ok(Network {
        name,
        base_mva,
        buses,
        branches,
        generators,
    })
}

fn need(section: &'static str, row: usize, r: &[f64], n: usize) -> Result<(), IoError> {
    if r.len() < n {
        return Err(IoError::TooFewColumns {
            section,
            row: row + 1,
            need: n,
            got: r.len(),
        });
    }
    Ok(())
}

/// Mencari `key = angka;` dan mengembalikan angkanya.
fn scalar(text: &str, key: &'static str) -> Result<f64, IoError> {
    let start = find_assignment(text, key).ok_or(IoError::Missing(key))?;
    let rest = &text[start..];
    let end = rest.find(';').unwrap_or(rest.len());
    let s = rest[..end].trim();
    s.parse().map_err(|_| IoError::BadNumber {
        section: key,
        row: 0,
        text: s.to_string(),
    })
}

/// Mencari `key = [ ... ];` dan mengembalikan baris-baris angkanya.
fn matrix(text: &str, key: &'static str, section: &'static str) -> Result<Vec<Vec<f64>>, IoError> {
    let start = find_assignment(text, key).ok_or(IoError::Missing(key))?;
    let rest = &text[start..];
    let open = rest.find('[').ok_or(IoError::Missing(key))?;
    let close = rest[open..].find(']').ok_or(IoError::Missing(key))? + open;
    let body = &rest[open + 1..close];

    let mut rows = Vec::new();
    for (i, line) in body.split([';', '\n']).enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut row = Vec::with_capacity(16);
        for tok in line
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|t| !t.is_empty())
        {
            let v = match tok {
                "Inf" | "inf" => f64::INFINITY,
                "-Inf" | "-inf" => f64::NEG_INFINITY,
                _ => tok.parse().map_err(|_| IoError::BadNumber {
                    section,
                    row: i + 1,
                    text: tok.to_string(),
                })?,
            };
            row.push(v);
        }
        rows.push(row);
    }
    Ok(rows)
}

/// Posisi setelah tanda `=` untuk `key` (mis. `mpc.bus` tidak cocok dengan `mpc.bus_name`).
fn find_assignment(text: &str, key: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(pos) = text[from..].find(key) {
        let after = from + pos + key.len();
        let tail = text[after..].trim_start();
        if let Some(stripped) = tail.strip_prefix('=') {
            return Some(text.len() - stripped.len());
        }
        from = after;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINI: &str = "function mpc = mini\nmpc.baseMVA = 100;\n%% bus\nmpc.bus = [\n 1 3 0 0 0 0 1 1.0 0 135 1 1.1 0.9;\n 2 1 50 20 0 0 1 1 0 135 1 1.1 0.9;\n];\nmpc.gen = [\n 1 0 0 300 -300 1.02 100 1 250 10 0 0 0 0 0 0 0 0 0 0 0;\n];\nmpc.branch = [\n 1 2 0.01 0.1 0.02 100 100 100 0 0 1 -360 360;\n];\n";

    #[test]
    fn parse_kasus_mini() {
        let net = parse_matpower(MINI).unwrap();
        assert_eq!(net.name, "mini");
        assert_eq!(net.base_mva, 100.0);
        assert_eq!(net.buses.len(), 2);
        assert_eq!(net.buses[0].kind, BusType::Slack);
        assert_eq!(net.generators[0].vset_pu, 1.02);
        assert_eq!(net.branches[0].x_pu, 0.1);
        net.validate().unwrap();
    }
}
