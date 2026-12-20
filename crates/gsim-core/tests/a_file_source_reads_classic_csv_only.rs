//! `source.file` reads classic CSV only: comma-separated, a decimal point, column names on
//! line 1, one sample per line. The engine no longer takes `skip=` or `delim=` and refuses a
//! card that carries either, so the catalogue stopped offering them.
//!
//! Documents saved before that still carry `"skip": 0` and `"delim": ""` in the block's
//! params, because the editor wrote every catalogue default. Such a document must still load
//! and compile, and the card must not carry the two keys: a leftover is ignored, not passed on.

use gsim_core::compile::compile;
use gsim_core::document::Model;
use serde_json::{json, Value};

fn sheet(params: Value) -> Model {
    serde_json::from_value(json!({
        "id": "m", "name": "m", "grid": 10, "params": [],
        "blocks": [{
            "id": "scope", "type": "source.file", "paradigm": "signal-flow",
            "domain": "signal", "fidelity": "ideal", "position": [0, 0], "rotation": 0,
            "mirror": "none", "params": params, "ic": {}
        }],
        "wires": [], "lines": [], "nets": [], "simulation": {}, "metadata": {}
    }))
    .expect("the sheet is a model")
}

fn card(netlist: &str) -> String {
    netlist
        .lines()
        .find(|l| l.split_whitespace().next() == Some("scope"))
        .unwrap_or_else(|| panic!("no card for scope:\n{netlist}"))
        .to_string()
}

#[test]
fn an_old_document_with_skip_and_delim_compiles_without_them() {
    let old = sheet(json!({
        "path": "capture.csv", "output_names": ["y"], "time": "", "cols": "",
        "interp": "linear", "after": "hold", "tshift": "auto", "scale": 1.0,
        "offset": 0.0, "skip": 0, "delim": ""
    }));
    let out = compile(&old, "general-simulator").unwrap_or_else(|e| panic!("refused: {e}"));
    let line = card(&out.netlist);
    assert!(line.contains("kind=filewave"), "{line}");
    assert!(line.contains("path=capture.csv"), "{line}");
    for key in ["skip=", "delim="] {
        assert!(
            !line.split_whitespace().any(|t| t.starts_with(key)),
            "{key} leaked onto the card: {line}"
        );
    }
}

#[test]
fn a_leftover_non_default_skip_or_delim_is_not_emitted_either() {
    let old = sheet(json!({
        "path": "capture.csv", "output_names": ["y"], "skip": 3, "delim": "semicolon"
    }));
    let out = compile(&old, "general-simulator").unwrap_or_else(|e| panic!("refused: {e}"));
    let line = card(&out.netlist);
    assert!(!line.contains("skip"), "{line}");
    assert!(!line.contains("delim"), "{line}");
    assert!(!line.contains("semicolon"), "{line}");
}

#[test]
fn the_catalogue_no_longer_offers_skip_or_delim() {
    let lib: Value = serde_json::from_str(include_str!("../data/component-library.json"))
        .expect("the catalogue is JSON");
    let entry = lib["components"]
        .as_array()
        .expect("components")
        .iter()
        .find(|c| c["id"] == "source.file")
        .expect("source.file is in the catalogue");
    let names: Vec<&str> = entry["params"]
        .as_array()
        .expect("params")
        .iter()
        .map(|p| p["name"].as_str().expect("name"))
        .collect();
    let fidelity: Vec<&str> = entry["fidelities"][0]["params"]
        .as_array()
        .expect("fidelity params")
        .iter()
        .map(|p| p["id"].as_str().expect("id"))
        .collect();
    for gone in ["skip", "delim"] {
        assert!(!names.contains(&gone), "params still has {gone}");
        assert!(
            !fidelity.contains(&gone),
            "fidelity params still has {gone}"
        );
    }
    let path = entry["params"]
        .as_array()
        .expect("params")
        .iter()
        .find(|p| p["name"] == "path")
        .expect("path");
    assert!(
        path["description"]
            .as_str()
            .expect("doc")
            .contains("classic CSV"),
        "the path doc names the format"
    );
    // #107: the capture is a file, and the catalogue says so rather than leaving an editor to
    // recognise one component by name. Both places the type is declared, because a front end
    // asks the tier first and the component's own `params` as a fallback -- the rule
    // `a_parameter_is_declared_one_type_everywhere_it_appears` already enforces in general, and
    // this is the one component the rule would not notice if both were wrong together.
    assert_eq!(
        path["type"], "path",
        "the capture's path is typed `path`, not `string`"
    );
    let tier_path = entry["fidelities"][0]["params"]
        .as_array()
        .expect("fidelity params")
        .iter()
        .find(|p| p["id"] == "path")
        .expect("the ideal tier declares path");
    assert_eq!(
        tier_path["type"], "path",
        "the tier agrees with the component"
    );
}
