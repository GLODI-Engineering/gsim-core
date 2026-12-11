//! The L0 identity map this compiler emits is the one `docs/contract/fixtures/l0/` records
//! (#157, #236).
//!
//! `docs/contract/output-contract.md` specifies L0 by its shape. A shape written only as prose is
//! the kind of statement that drifts, so the contract's L0 examples are fixtures generated from
//! real compiles and compared whole:
//!
//! * `divider.provenance.json` -- a source, a resistor drawn as `load` (which the compiler names
//!   `Rload`, the case the contract's L0 section is about) and `Rbot`;
//! * `two-output-file-source.provenance.json` -- a `source.file` named `scope` with two columns,
//!   whose card declares `outputs=scope,scope_vb`: the first output takes the card's name, the
//!   second is an `output` entry, and both carry their `port` (#236).
//!
//! A consumer in another repository tests its reader against the same bytes. A change to the map
//! is a regeneration here:
//!
//! ```text
//! GSIM_REGENERATE_FIXTURES=1 cargo test -p gsim-core --test the_l0_identity_map_is_the_fixture_157
//! ```

use gsim_core::compile::compile;
use gsim_core::document::Model;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const FIXTURES: [&str; 2] = [
    "divider.provenance.json",
    "two-output-file-source.provenance.json",
];

fn block(id: &str, r#type: &str, paradigm: &str, domain: &str, params: Value) -> Value {
    json!({
        "id": id, "type": r#type, "paradigm": paradigm, "domain": domain,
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

fn sheet(id: &str, blocks: Vec<Value>, wires: Vec<Value>) -> Model {
    serde_json::from_value(json!({
        "id": id, "name": id, "grid": 10, "params": [],
        "blocks": blocks, "wires": wires,
        "lines": [], "nets": [], "simulation": {}, "metadata": {}
    }))
    .unwrap_or_else(|e| panic!("{id} is not a model: {e}"))
}

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/contract/fixtures/l0")
        .join(name)
}

/// The map `model` compiles to is the fixture `name`; with `GSIM_REGENERATE_FIXTURES=1` it becomes
/// the fixture instead.
fn compiles_to_the_fixture(model: &Model, name: &str) {
    let out = compile(model, "general-simulator").unwrap_or_else(|e| panic!("refused: {e}"));
    let produced = serde_json::to_value(&out.provenance).unwrap();
    let path = fixture_path(name);
    if std::env::var_os("GSIM_REGENERATE_FIXTURES").is_some() {
        let text = serde_json::to_string_pretty(&produced).unwrap() + "\n";
        std::fs::write(&path, text).unwrap_or_else(|e| panic!("writing {path:?}: {e}"));
        return;
    }
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("reading {path:?}: {e}"));
    let recorded: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        produced, recorded,
        "{name}: the identity map is not the recorded one. If the change is meant, regenerate it \
         with\n  GSIM_REGENERATE_FIXTURES=1 cargo test -p gsim-core --test \
         the_l0_identity_map_is_the_fixture_157\nand say in the change which consumers re-copy it"
    );
}

#[test]
fn a_dividers_identity_map_is_the_recorded_one() {
    let electrical = "physical-electrical";
    let model = sheet(
        "divider",
        vec![
            block(
                "V1",
                "source.voltage.dc",
                "physical-network",
                electrical,
                json!({"V": 10.0}),
            ),
            block(
                "load",
                "passive.resistor",
                "physical-network",
                electrical,
                json!({"R": 1000.0}),
            ),
            block(
                "Rbot",
                "passive.resistor",
                "physical-network",
                electrical,
                json!({"R": 1000.0}),
            ),
            block("gnd", "routing.ground", "routing", electrical, json!({})),
        ],
        vec![
            wire("w1", ("V1", "p"), ("load", "p")),
            wire("w2", ("load", "n"), ("Rbot", "p")),
            wire("w3", ("Rbot", "n"), ("gnd", "gnd")),
            wire("w4", ("V1", "n"), ("gnd", "gnd")),
        ],
    );
    compiles_to_the_fixture(&model, "divider.provenance.json");
}

#[test]
fn a_two_output_file_sources_identity_map_is_the_recorded_one() {
    let model = sheet(
        "capture",
        vec![block(
            "scope",
            "source.file",
            "signal-flow",
            "control",
            json!({"path": "capture.csv", "output_names": ["va", "vb"]}),
        )],
        vec![],
    );
    compiles_to_the_fixture(&model, "two-output-file-source.provenance.json");
}

/// The contract's L0 rules 1 and 2, held on every recorded map so a consumer may rely on them.
#[test]
fn every_recorded_map_keeps_the_contracts_l0_rules() {
    for name in FIXTURES {
        let text = std::fs::read_to_string(fixture_path(name)).unwrap();
        let map: Value = serde_json::from_str(&text).unwrap();
        let elements = map["elements"].as_array().unwrap();
        let mut names: Vec<String> = elements
            .iter()
            .map(|e| e["element"].as_str().unwrap().to_ascii_uppercase())
            .collect();
        let count = names.len();
        names.sort();
        names.dedup();
        assert_eq!(
            names.len(),
            count,
            "{name}: rule 1, a name appears at most once"
        );
        assert!(count > 0, "{name}: the recorded map is empty");
        assert!(
            elements
                .iter()
                .all(|e| !e["blocks"].as_array().unwrap().is_empty()),
            "{name}: rule 2, blocks is never empty"
        );
    }
}
