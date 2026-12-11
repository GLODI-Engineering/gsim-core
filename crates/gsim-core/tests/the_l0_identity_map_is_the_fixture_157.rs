//! The L0 identity map this compiler emits is the one `docs/contract/fixtures/l0/` records
//! (#157).
//!
//! `docs/contract/output-contract.md` specifies L0 by its shape. A shape written only as prose is
//! the kind of statement that drifts, so the contract's L0 example is a fixture generated from a
//! real compile of a divider -- a source, a resistor drawn as `load` (which the compiler names
//! `Rload`, the case the contract's L0 section is about) and `Rbot` -- and compared whole. A consumer in another repository
//! tests its reader against the same bytes. A change to the map is a regeneration here:
//!
//! ```text
//! GSIM_REGENERATE_FIXTURES=1 cargo test -p gsim-core --test the_l0_identity_map_is_the_fixture_157
//! ```

use gsim_core::compile::compile;
use gsim_core::document::Model;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn block(id: &str, r#type: &str, paradigm: &str, params: Value) -> Value {
    json!({
        "id": id, "type": r#type, "paradigm": paradigm, "domain": "physical-electrical",
        "fidelity": "ideal", "position": [0, 0], "rotation": 0, "mirror": "none",
        "params": params, "ic": {}
    })
}

fn wire(id: &str, from: (&str, &str), to: (&str, &str)) -> Value {
    json!({
        "id": id, "from": {"block": from.0, "port": from.1}, "to": {"block": to.0, "port": to.1},
        "kind": "physical-electrical", "waypoints": [], "pinned": false, "net": null
    })
}

fn fixture_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/contract/fixtures/l0/divider.provenance.json")
}

#[test]
fn a_dividers_identity_map_is_the_recorded_one() {
    let model: Model = serde_json::from_value(json!({
        "id": "divider", "name": "divider", "grid": 10, "params": [],
        "blocks": [
            block("V1", "source.voltage.dc", "physical-network", json!({"V": 10.0})),
            block("load", "passive.resistor", "physical-network", json!({"R": 1000.0})),
            block("Rbot", "passive.resistor", "physical-network", json!({"R": 1000.0})),
            block("gnd", "routing.ground", "routing", json!({}))
        ],
        "wires": [
            wire("w1", ("V1", "p"), ("load", "p")),
            wire("w2", ("load", "n"), ("Rbot", "p")),
            wire("w3", ("Rbot", "n"), ("gnd", "gnd")),
            wire("w4", ("V1", "n"), ("gnd", "gnd"))
        ],
        "lines": [], "nets": [], "simulation": {}, "metadata": {}
    }))
    .expect("the divider is a model");
    let out = compile(&model, "general-simulator").unwrap_or_else(|e| panic!("refused: {e}"));
    let produced = serde_json::to_value(&out.provenance).unwrap();
    let path = fixture_path();
    if std::env::var_os("GSIM_REGENERATE_FIXTURES").is_some() {
        let text = serde_json::to_string_pretty(&produced).unwrap() + "\n";
        std::fs::write(&path, text).unwrap_or_else(|e| panic!("writing {path:?}: {e}"));
        return;
    }
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("reading {path:?}: {e}"));
    let recorded: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        produced, recorded,
        "the identity map is not the recorded one. If the change is meant, regenerate it with\n  \
         GSIM_REGENERATE_FIXTURES=1 cargo test -p gsim-core --test the_l0_identity_map_is_the_fixture_157\n\
         and say in the change which consumers re-copy it"
    );
}

/// The contract's L0 rules 1 and 2, held on the recorded map so a consumer may rely on them.
#[test]
fn the_recorded_map_keeps_the_contracts_l0_rules() {
    let text = std::fs::read_to_string(fixture_path()).unwrap();
    let map: Value = serde_json::from_str(&text).unwrap();
    let elements = map["elements"].as_array().unwrap();
    let mut names: Vec<String> = elements
        .iter()
        .map(|e| e["element"].as_str().unwrap().to_ascii_uppercase())
        .collect();
    let count = names.len();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), count, "rule 1: a name appears at most once");
    assert!(count > 0, "the recorded map is empty");
    assert!(
        elements
            .iter()
            .all(|e| !e["blocks"].as_array().unwrap().is_empty()),
        "rule 2: blocks is never empty"
    );
}
