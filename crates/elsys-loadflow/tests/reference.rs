//! Uji regresi: hasil Newton-Raphson dibandingkan dengan PYPOWER 5.1 (port Python dari MATPOWER) pada file .m yang sama
//! (lihat data/reference/README.md untuk cara membuat ulang file acuan).

use elsys_loadflow::{Options, run};
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn check(case: &str, expected_slack_mw: f64) {
    let net = elsys_io::read_matpower(root().join(format!("data/cases/{case}.m"))).unwrap();
    let res = run(&net, &Options::default()).unwrap();

    let text =
        std::fs::read_to_string(root().join(format!("data/reference/{case}.ref.csv"))).unwrap();
    let mut worst_vm: f64 = 0.0;
    let mut worst_va: f64 = 0.0;
    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split(',').collect();
        let id: u32 = cols[0].parse().unwrap();
        let vm: f64 = cols[1].parse().unwrap();
        let va: f64 = cols[2].parse().unwrap();
        let b = res.buses.iter().find(|b| b.id == id).unwrap();
        worst_vm = worst_vm.max((b.vm_pu - vm).abs());
        worst_va = worst_va.max((b.va_deg - va).abs());
    }
    assert!(
        worst_vm < 1e-6,
        "{case}: selisih |V| terbesar {worst_vm:e} p.u."
    );
    assert!(
        worst_va < 1e-4,
        "{case}: selisih sudut terbesar {worst_va:e} derajat"
    );

    let slack: f64 = res
        .generators
        .iter()
        .zip(&net.generators)
        .filter(|(_, g)| {
            net.buses
                .iter()
                .any(|b| b.id == g.bus && b.kind == elsys_model::BusType::Slack)
        })
        .map(|(r, _)| r.p_mw)
        .sum();
    assert!(
        (slack - expected_slack_mw).abs() < 1e-3,
        "{case}: P slack {slack} MW"
    );
    assert!(res.iterations <= 6, "{case}: {} iterasi", res.iterations);
}

#[test]
fn ieee14() {
    check("case14", 232.393_272);
}

#[test]
fn ieee30() {
    check("case30", 25.973_803);
}

#[test]
fn ieee118() {
    check("case118", 513.862_872);
}

#[test]
fn flat_start_juga_konvergen() {
    let net = elsys_io::read_matpower(root().join("data/cases/case118.m")).unwrap();
    let res = run(
        &net,
        &Options {
            flat_start: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(res.max_mismatch < 1e-8);
}

#[test]
fn batas_q_mengubah_pv_ke_pq() {
    let mut net = elsys_io::read_matpower(root().join("data/cases/case14.m")).unwrap();
    // Perkecil batas Q generator di bus 8 (normalnya menghasilkan ~17,6 MVAr).
    let g8 = net.generators.iter_mut().find(|g| g.bus == 8).unwrap();
    g8.qmax_mvar = 10.0;
    let res = run(
        &net,
        &Options {
            enforce_q_limits: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(res.q_limited_buses, vec![8]);
    let v8 = res.buses.iter().find(|b| b.id == 8).unwrap().vm_pu;
    assert!(
        v8 < 1.09,
        "tegangan bus 8 harus turun dari setpoint, dapat {v8}"
    );
    // Generator slack (bus 1) tidak dibatasi Q, sama seperti MATPOWER.
    for (g, r) in net
        .generators
        .iter()
        .zip(&res.generators)
        .filter(|(g, _)| g.bus != 1)
    {
        assert!(
            r.q_mvar <= g.qmax_mvar + 1e-6 && r.q_mvar >= g.qmin_mvar - 1e-6,
            "gen bus {}",
            g.bus
        );
    }
}
