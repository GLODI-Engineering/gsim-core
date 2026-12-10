//! #96: a port's width can be the row count of a matrix parameter, so the two state-space
//! blocks say what they emit.
//!
//! Before this, the port-signature vocabulary had `[N]`, `inherit`, `from(<port>)`,
//! `sum(<port>*)`, `partition(<port>, <param>)`, `shape(<param>)` and `bus`, and nothing that
//! meant "as wide as that matrix has rows". `control.state_space` and
//! `control.discrete_state_space` emit one vector signal whose width is exactly that, so they
//! carried no signature at all rather than a wrong one.
//!
//! These tests pin the new form at each of its four layers: it parses, it is refused when it
//! names something it cannot mean, it resolves to the width `general-mna` would produce, and
//! the catalogue every binding serves carries it.

use gsim_core::compile::library::{catalog_json, find_component, Component};
use gsim_core::compile::port_sig::{self, PortSig};
use serde_json::{json, Map, Value};

fn params(value: Value) -> Map<String, Value> {
    value.as_object().expect("an object").clone()
}

// --- parsing -------------------------------------------------------------------------------

#[test]
fn rows_of_a_parameter_parses() {
    assert_eq!(PortSig::parse("rows(c)"), Some(PortSig::Rows("c".into())));
    // The same tolerance `shape(...)` and `partition(...)` already had for inner spaces.
    assert_eq!(PortSig::parse("rows( c )"), Some(PortSig::Rows("c".into())));
}

#[test]
fn a_malformed_rows_form_is_not_a_signature() {
    for bad in [
        "rows()",
        "rows(c",
        "rows c",
        "rows(c, d)",
        "rows(1c)",
        "ROWS(c)",
    ] {
        assert_eq!(PortSig::parse(bad), None, "'{bad}' parsed");
    }
}

#[test]
fn the_forms_that_existed_before_96_still_parse() {
    assert_eq!(PortSig::parse("[1]"), Some(PortSig::Literal(vec![1])));
    assert_eq!(PortSig::parse("[2, 3]"), Some(PortSig::Literal(vec![2, 3])));
    assert_eq!(PortSig::parse("inherit"), Some(PortSig::Inherit));
    assert_eq!(PortSig::parse("from(in)"), Some(PortSig::From("in".into())));
    assert_eq!(PortSig::parse("sum(in*)"), Some(PortSig::Sum("in*".into())));
    assert_eq!(
        PortSig::parse("partition(in, sizes)"),
        Some(PortSig::Partition {
            port: "in".into(),
            param: "sizes".into()
        })
    );
    assert_eq!(
        PortSig::parse("shape(value)"),
        Some(PortSig::Shape("value".into()))
    );
    assert_eq!(PortSig::parse("bus"), Some(PortSig::Bus));
    assert_eq!(PortSig::parse("[0]"), None, "a zero width is not a width");
    assert_eq!(PortSig::parse("nonsense"), None);
}

// --- validation ----------------------------------------------------------------------------

/// A synthetic signal component: one signal input `in`, one signal output `out`, a matrix
/// parameter `m` and a number parameter `k`, and the given `port_sigs`.
fn synthetic(port_sigs: Value) -> Component {
    serde_json::from_value(json!({
        "id": "test.synthetic",
        "name": "test.synthetic",
        "domain": "signal",
        "ports": {
            "inputs": [{"id": "in", "kind": {"domain": "signal", "dims": "scalar"}}],
            "outputs": [{"id": "out", "kind": {"domain": "signal", "dims": "scalar"}}]
        },
        "params": [
            {"name": "m", "type": "matrix", "default": [[1.0]]},
            {"name": "k", "type": "number", "default": 1.0}
        ],
        "port_sigs": port_sigs
    }))
    .expect("a component")
}

#[test]
fn rows_of_a_declared_matrix_is_well_formed() {
    let problems = port_sig::problems(&synthetic(json!({"in": "[1]", "out": "rows(m)"})));
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn rows_of_an_undeclared_parameter_is_refused() {
    let problems = port_sig::problems(&synthetic(json!({"in": "[1]", "out": "rows(nope)"})));
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].contains("'nope'") && problems[0].contains("does not declare"),
        "{problems:?}"
    );
}

#[test]
fn rows_of_a_parameter_that_is_not_a_matrix_is_refused() {
    let problems = port_sig::problems(&synthetic(json!({"in": "[1]", "out": "rows(k)"})));
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].contains("'k'") && problems[0].contains("not a matrix"),
        "{problems:?}"
    );
}

#[test]
fn rows_on_an_input_port_is_refused() {
    // An input's width is whatever drives it; the deriving forms describe an output.
    let problems = port_sig::problems(&synthetic(json!({"in": "rows(m)", "out": "[1]"})));
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("input port"), "{problems:?}");
}

#[test]
fn a_form_the_vocabulary_does_not_have_is_still_refused() {
    let problems = port_sig::problems(&synthetic(json!({"in": "[1]", "out": "cols(m)"})));
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("not a form"), "{problems:?}");
}

// --- resolution: the two state-space blocks ------------------------------------------------

const STATE_SPACE: [&str; 2] = ["control.state_space", "control.discrete_state_space"];

fn sigs_of(id: &str) -> Map<String, Value> {
    find_component(id)
        .unwrap_or_else(|| panic!("{id} is in the library"))
        .presentation
        .get("port_sigs")
        .and_then(Value::as_object)
        .unwrap_or_else(|| panic!("{id} declares no port_sigs"))
        .clone()
}

#[test]
fn the_state_space_blocks_declare_their_output_as_the_rows_of_c() {
    for id in STATE_SPACE {
        let sigs = sigs_of(id);
        assert_eq!(sigs.get("out0"), Some(&json!("rows(c)")), "{id}");
        // Each input is one entry of u: the compiler emits `cols(b)` of them, and
        // `general-mna` requires their flattened length to equal `cols(b)`, so every one is a
        // scalar.
        assert_eq!(sigs.get("in*"), Some(&json!("[1]")), "{id}");
        assert!(
            port_sig::problems(find_component(id).unwrap()).is_empty(),
            "{id}"
        );
    }
}

#[test]
fn a_three_row_c_resolves_the_state_space_output_to_width_three() {
    let three_rows = params(json!({
        "a": [[0.0, 1.0], [-1.0, -0.5]],
        "b": [[0.0], [1.0]],
        "c": [[1.0, 0.0], [0.0, 1.0], [1.0, 1.0]],
        "d": [[0.0], [0.0], [0.0]],
        "ts": 0.1
    }));
    for id in STATE_SPACE {
        let sigs = sigs_of(id);
        let out = PortSig::parse(sigs["out0"].as_str().unwrap()).unwrap();
        assert_eq!(out.width_from_params(&three_rows), Some(vec![3]), "{id}");
        let input = PortSig::parse(sigs["in*"].as_str().unwrap()).unwrap();
        assert_eq!(input.width_from_params(&three_rows), Some(vec![1]), "{id}");
    }
}

#[test]
fn a_flat_c_is_one_row_as_general_mna_reads_it() {
    // `general-mna`'s `parse_matrix_or_vector_shorthand(.., as_column = false)`: `c=[1,0]`
    // means one output, a 1 x n row -- not an n-wide output.
    let sig = PortSig::Rows("c".into());
    assert_eq!(
        sig.width_from_params(&params(json!({"c": [1.0, 0.0, 0.0]}))),
        Some(vec![1])
    );
}

#[test]
fn rows_of_a_value_that_has_no_rows_resolves_to_nothing() {
    // An absent or non-matrix value has no honest width; drawing none beats drawing a guess.
    let sig = PortSig::Rows("c".into());
    assert_eq!(sig.width_from_params(&params(json!({}))), None);
    assert_eq!(sig.width_from_params(&params(json!({"c": []}))), None);
    assert_eq!(sig.width_from_params(&params(json!({"c": 2.0}))), None);
    assert_eq!(sig.width_from_params(&params(json!({"c": "[[1]]"}))), None);
}

#[test]
fn the_default_state_space_block_is_one_wide() {
    for id in STATE_SPACE {
        let component = find_component(id).unwrap();
        let defaults: Map<String, Value> = component
            .presentation
            .get("params")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p["name"].as_str().unwrap().to_string(),
                    p["default"].clone(),
                )
            })
            .collect();
        assert_eq!(
            PortSig::Rows("c".into()).width_from_params(&defaults),
            Some(vec![1]),
            "{id}"
        );
    }
}

// --- the catalogue every binding serves ----------------------------------------------------

#[test]
fn the_catalogue_carries_the_rows_form() {
    // `gsim-wasm::catalog` and `gsim-py::catalog` both return this string unchanged.
    let catalog: Value = serde_json::from_str(&catalog_json()).unwrap();
    for id in STATE_SPACE {
        let entry = catalog["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap_or_else(|| panic!("{id} in the catalogue"));
        assert_eq!(entry["port_sigs"]["out0"], json!("rows(c)"), "{id}");
    }
}

// --- part B: a constant holds one number ---------------------------------------------------

#[test]
fn the_constant_says_it_holds_one_number() {
    let component = find_component("source.const").unwrap();
    assert_eq!(component.presentation["port_sigs"]["out"], json!("[1]"));
    let value = component.presentation["params"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "value")
        .unwrap();
    assert_eq!(value["type"], json!("number"));
    let description = value["description"].as_str().unwrap();
    assert!(
        description.contains("one number") && description.contains("#96"),
        "{description}"
    );
    let tier_doc = component.presentation["fidelities"][0]["params"][0]["doc"]
        .as_str()
        .unwrap();
    assert_eq!(tier_doc, description);
}
