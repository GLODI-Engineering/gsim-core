//! A sheet carrying `simulation.measurements` and `simulation.rules` is a valid `.gsim_sch`,
//! and this crate writes those two lists where the editor does (#282).
//!
//! omni-schematics#508 added `measurements` to the format's `SimulationDirective`, and #511
//! added `rules`. The schema and the canonical key order are copied here byte for byte
//! (`tests/fixtures/gsim-sch-schema/`, `data/gsim-sch-canonical-form/`); this test holds a
//! document with both lists to the copied schema, and checks the order `to_json_pretty` writes.

mod gsim_sch_schema;

use gsim_core::document::GsimSchDocument;
use gsim_sch_schema::Validator;
use serde_json::{json, Value};

fn document(simulation: Value) -> Value {
    json!({
        "schema_version": 2,
        "model": {
            "id": "m", "name": "Measured and ruled", "grid": 10, "params": [],
            "blocks": [{
                "id": "ramp", "type": "source.pwl", "paradigm": "signal-flow", "domain": "signal",
                "fidelity": "ideal", "position": [0, 0], "rotation": 0, "mirror": "none",
                "params": {"points": [[0, 0], [1, 1]], "repeat": false}, "ic": {}
            }],
            "wires": [], "lines": [], "nets": [],
            "simulation": simulation, "metadata": {},
        }
    })
}

fn both_lists() -> Value {
    json!({
        "rules": [
            {"type": "above", "name": "high", "target": "ramp", "max": 0.5, "action": "stop",
             "severity": "error"},
            {"name": "sat", "type": "above", "target": "clamped(PI)", "max": 0.5}
        ],
        "measurements": [
            {"type": "avg", "name": "ramp_avg", "out": "ramp", "from": 0.2, "to": 0.8},
            {"name": "thd", "type": "four", "out": "ramp", "fundamental": 50, "harmonics": 9}
        ],
        "output": {},
        "default_analysis": "tran",
        "analyses": [{"id": "tran", "type": "TRAN", "t_start": 0.0, "t_end": 1.0, "t_step": 0.001}]
    })
}

/// The document as this crate saves it: a load, then `to_json_pretty`.
fn saved_text(doc: &Value) -> String {
    GsimSchDocument::from_json(&doc.to_string())
        .expect("the document loads")
        .to_json_pretty()
        .expect("the document saves")
}

#[test]
fn a_document_with_measurements_and_rules_is_valid() {
    let saved: Value = serde_json::from_str(&saved_text(&document(both_lists()))).unwrap();
    assert_eq!(Validator::new().errors(&saved), Vec::<String>::new());
}

#[test]
fn the_schema_holds_the_shape_of_each_entry() {
    let mut v = Validator::new();
    for (simulation, want) in [
        (
            json!({"rules": [{"name": "1st", "type": "above"}]}),
            "/model/simulation/rules/0/name",
        ),
        (
            json!({"rules": [{"name": "r", "type": "over"}]}),
            "/model/simulation/rules/0/type",
        ),
        (
            json!({"rules": [{"name": "r", "type": "above", "kind": "rule"}]}),
            "property name 'kind'",
        ),
        (
            json!({"rules": [{"name": "r", "type": "above", "max": "6 V"}]}),
            "anyOf",
        ),
        (
            json!({"measurements": [{"name": "m", "type": "mean"}]}),
            "/model/simulation/measurements/0/type",
        ),
        (
            json!({"checks": []}),
            "must not have additional property 'checks'",
        ),
    ] {
        let errors = v.errors(&document(simulation.clone()));
        assert!(
            errors.iter().any(|e| e.contains(want)),
            "{simulation}: expected an error containing {want:?}, got {errors:?}"
        );
    }
}

#[test]
fn the_lists_are_written_after_output_measurements_first() {
    let text = saved_text(&document(both_lists()));
    let at = |key: &str| {
        text.find(&format!("\"{key}\":"))
            .unwrap_or_else(|| panic!("no {key} in:\n{text}"))
    };
    assert!(at("default_analysis") < at("analyses"), "{text}");
    assert!(at("analyses") < at("output"), "{text}");
    assert!(at("output") < at("measurements"), "{text}");
    assert!(at("measurements") < at("rules"), "{text}");
    // Inside each entry: the two declared keys, then the rest lexicographically.
    let rule = &text[at("rules")..];
    let (name, ty, action, max) = (
        rule.find("\"name\"").unwrap(),
        rule.find("\"type\"").unwrap(),
        rule.find("\"action\"").unwrap(),
        rule.find("\"max\"").unwrap(),
    );
    assert!(name < ty && ty < action && action < max, "{rule}");
    let meas = &text[at("measurements")..at("rules")];
    let (name, ty, from, out) = (
        meas.find("\"name\"").unwrap(),
        meas.find("\"type\"").unwrap(),
        meas.find("\"from\"").unwrap(),
        meas.find("\"out\"").unwrap(),
    );
    assert!(name < ty && ty < from && from < out, "{meas}");
}
