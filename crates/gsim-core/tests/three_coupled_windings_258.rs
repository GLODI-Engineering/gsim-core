//! Three coupled windings in one block (#258).
//!
//! `passive.inductor.coupled` and `passive.mutual_inductor` own two inductors each, so a
//! resonant converter's centre-tapped secondary could only be drawn as two ideal transformers,
//! which loses the leakage model. `passive.three_winding_inductor` compiles to three `L` cards
//! and the three pairwise `K` cards, which the engine stamps one mutual inductance each.
//! With `GSIM_SIMULATOR` set, the last test drives a centre-tapped transformer with its
//! secondaries open and compares both halves with $k \sqrt{L_2 / L_1}$ times the primary.

use gsim_core::compile::{compile, CompileOutput};
use gsim_core::document::Model;
use serde_json::{json, Value};

const PE: &str = "physical-electrical";

fn block(id: &str, r#type: &str, params: Value) -> Value {
    json!({
        "id": id, "type": r#type, "paradigm": "physical-network", "domain": PE,
        "fidelity": "ideal", "position": [0, 0], "rotation": 0, "mirror": "none",
        "params": params, "ic": {}
    })
}

fn wire(id: &str, from: (&str, &str), to: (&str, &str)) -> Value {
    json!({
        "id": id, "from": {"block": from.0, "port": from.1}, "to": {"block": to.0, "port": to.1},
        "waypoints": [], "pinned": false, "net": null, "kind": PE
    })
}

/// A 10 V, 1 kHz sine across winding 1 (100 uH). Windings 2 and 3 (25 uH each) form a
/// centre-tapped secondary: `n2` and `p3` are the tap, on ground, and each end is loaded by
/// 1 Mohm, which leaves the secondary effectively open.
fn centre_tapped() -> Model {
    serde_json::from_value(json!({
        "id": "m", "name": "Centre-tapped transformer", "grid": 10, "params": [],
        "blocks": [
            block("Vin", "source.voltage.sin", json!({"VO": 0, "VA": 10, "FREQ": 1000,
                                                      "TD": 0, "THETA": 0, "PHASE": 0})),
            block("T1", "passive.three_winding_inductor", json!({
                "L1": 100e-6, "L2": 25e-6, "L3": 25e-6, "k12": 0.99, "k13": 0.99, "k23": 0.98
            })),
            block("Ra", "passive.resistor", json!({"R": 1e6})),
            block("Rb", "passive.resistor", json!({"R": 1e6})),
            block("gnd", "routing.ground", json!({})),
        ],
        "wires": [
            wire("w1", ("Vin", "p"), ("T1", "p1")),
            wire("w2", ("Vin", "n"), ("gnd", "gnd")),
            wire("w3", ("T1", "n1"), ("gnd", "gnd")),
            wire("w4", ("T1", "p2"), ("Ra", "p")),
            wire("w5", ("Ra", "n"), ("gnd", "gnd")),
            wire("w6", ("T1", "n2"), ("gnd", "gnd")),
            wire("w7", ("T1", "p3"), ("gnd", "gnd")),
            wire("w8", ("T1", "n3"), ("Rb", "p")),
            wire("w9", ("Rb", "n"), ("gnd", "gnd")),
        ],
        "lines": [], "nets": [], "simulation": {}, "metadata": {}
    }))
    .expect("the sheet is a model")
}

fn compiled(model: &Model) -> CompileOutput {
    compile(model, "general-simulator").unwrap_or_else(|e| panic!("refused: {e}"))
}

#[test]
fn it_compiles_to_three_inductors_and_three_couplings() {
    let out = compiled(&centre_tapped());
    let cards: Vec<&str> = out
        .netlist
        .lines()
        .filter(|l| l.starts_with('L') || l.starts_with('K'))
        .collect();
    assert_eq!(cards.len(), 6, "{}", out.netlist);
    let inductors: Vec<&str> = cards
        .iter()
        .copied()
        .filter(|c| c.starts_with('L'))
        .collect();
    let couplings: Vec<Vec<&str>> = cards
        .iter()
        .filter(|c| c.starts_with('K'))
        .map(|c| c.split_whitespace().collect())
        .collect();
    let name = |i: usize| inductors[i].split_whitespace().next().unwrap();
    // Winding 2 runs from its end to the tap and winding 3 from the tap to its end.
    assert_eq!(
        inductors,
        [
            "LT1_a n_T1_p1 0 0.0001",
            "LT1_b n_Ra_p 0 2.5e-5",
            "LT1_c 0 n_Rb_p 2.5e-5"
        ]
    );
    let pairs: Vec<(&str, &str, &str)> = couplings.iter().map(|k| (k[1], k[2], k[3])).collect();
    assert_eq!(
        pairs,
        [
            (name(0), name(1), "0.99"),
            (name(0), name(2), "0.99"),
            (name(1), name(2), "0.98"),
        ]
    );
}

#[test]
fn the_engine_couples_all_three_windings() {
    let Some(simulator) = std::env::var_os("GSIM_SIMULATOR") else {
        eprintln!("GSIM_SIMULATOR not set: the three windings were not run through an engine");
        return;
    };
    let out = compiled(&centre_tapped());
    let dir = std::env::temp_dir().join(format!("gsim-core-258-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let deck = dir.join("ct.cir");
    std::fs::write(&deck, &out.netlist).unwrap();
    let run = std::process::Command::new(simulator)
        .arg(&deck)
        .args(["--mode", "transient", "--tfinal", "2e-3", "--dt", "1e-6"])
        .output()
        .expect("the engine runs");
    std::fs::remove_dir_all(&dir).ok();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    let mut lines = stdout.lines();
    let header: Vec<&str> = lines.next().unwrap().split(',').collect();
    let col = |n: &str| {
        header
            .iter()
            .position(|h| *h == n)
            .unwrap_or_else(|| panic!("no column {n} in {header:?}"))
    };
    let (vp, va, vb) = (col("V(n_T1_p1)"), col("V(n_Ra_p)"), col("V(n_Rb_p)"));
    // Open circuit: each half carries k * sqrt(L2 / L1) = 0.99 * 0.5 of the primary voltage,
    // the upper half in phase and the lower half, wound from the tap, in antiphase.
    let ratio = 0.99 * (25e-6f64 / 100e-6).sqrt();
    let mut worst = 0.0f64;
    let mut rows = 0;
    for line in lines {
        let v: Vec<f64> = line.split(',').map(|x| x.parse().unwrap()).collect();
        worst = worst
            .max((v[va] - ratio * v[vp]).abs())
            .max((v[vb] + ratio * v[vp]).abs());
        rows += 1;
    }
    assert!(rows > 1000, "{rows} rows");
    assert!(
        worst < 1e-3 * 10.0,
        "a secondary half is off by {worst} V of 10 V"
    );
}
