//! `elsys` - antarmuka baris perintah untuk ELSYS Unite (fase 1).
//!
//! Contoh:
//!   elsys loadflow data/cases/case14.m
//!   elsys loadflow data/cases/case118.m --flat --q-limits --tol 1e-10

use elsys_loadflow::Options;
use std::process::ExitCode;

const USAGE: &str = "\
Penggunaan:
  elsys loadflow <file.m> [opsi]

Opsi:
  --tol <angka>       toleransi mismatch daya, p.u. (bawaan 1e-8)
  --max-iter <angka>  iterasi maksimum (bawaan 20)
  --flat              mulai dari 1 p.u. / 0 derajat
  --q-limits          terapkan batas Q generator (PV -> PQ)
  --branches          tampilkan juga aliran daya per cabang
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("loadflow" | "lf") => match loadflow(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("galat: {e}");
                ExitCode::FAILURE
            }
        },
        _ => {
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn loadflow(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut path = None;
    let mut opt = Options::default();
    let mut show_branches = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--tol" => opt.tolerance = it.next().ok_or("--tol butuh nilai")?.parse()?,
            "--max-iter" => opt.max_iter = it.next().ok_or("--max-iter butuh nilai")?.parse()?,
            "--flat" => opt.flat_start = true,
            "--q-limits" => opt.enforce_q_limits = true,
            "--branches" => show_branches = true,
            s if s.starts_with("--") => {
                return Err(format!("opsi tidak dikenal: {s}\n\n{USAGE}").into());
            }
            s => path = Some(s.to_string()),
        }
    }
    let path = path.ok_or(USAGE)?;

    let net = elsys_io::read_matpower(&path)?;
    let res = elsys_loadflow::run(&net, &opt)?;

    println!(
        "Kasus      : {} ({} bus, {} cabang, {} generator)",
        net.name,
        net.buses.len(),
        net.branches.len(),
        net.generators.len()
    );
    println!(
        "Konvergen  : {} iterasi, mismatch {:.2e} p.u., {:.3} ms",
        res.iterations,
        res.max_mismatch,
        res.elapsed.as_secs_f64() * 1e3
    );
    println!(
        "Beban total: {:.2} MW   Rugi-rugi: {:.3} MW",
        net.total_load_mw(),
        res.total_loss_mw()
    );
    if !res.q_limited_buses.is_empty() {
        println!(
            "Batas Q    : bus {:?} diubah dari PV ke PQ",
            res.q_limited_buses
        );
    }

    println!(
        "\n{:>6} {:>9} {:>10} {:>10} {:>10}",
        "Bus", "|V| p.u.", "Sudut deg", "P inj MW", "Q inj MVAr"
    );
    for b in &res.buses {
        println!(
            "{:>6} {:>9.4} {:>10.3} {:>10.2} {:>10.2}",
            b.id, b.vm_pu, b.va_deg, b.p_inj_mw, b.q_inj_mvar
        );
    }

    println!("\n{:>6} {:>10} {:>10}", "Gen@", "P MW", "Q MVAr");
    for g in &res.generators {
        println!("{:>6} {:>10.2} {:>10.2}", g.bus, g.p_mw, g.q_mvar);
    }

    if show_branches {
        println!(
            "\n{:>5} {:>5} {:>10} {:>10} {:>10} {:>10} {:>8}",
            "Dari", "Ke", "P dari", "Q dari", "P ke", "Rugi MW", "Beban %"
        );
        for br in &res.branches {
            let load = br
                .loading_pct
                .map(|l| format!("{l:.1}"))
                .unwrap_or_else(|| "-".into());
            println!(
                "{:>5} {:>5} {:>10.2} {:>10.2} {:>10.2} {:>10.3} {:>8}",
                br.from_bus,
                br.to_bus,
                br.p_from_mw,
                br.q_from_mvar,
                br.p_to_mw,
                br.loss_mw(),
                load
            );
        }
    }
    Ok(())
}
