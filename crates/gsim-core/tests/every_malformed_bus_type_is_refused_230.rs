//! Every malformed bus type declaration is refused, used or not (#230).
//!
//! A declaration with no members, a blank member or one member twice used to be reported only
//! when a block referred to it, because `invalid-bus-type` named that block. A sheet carrying
//! an unused malformed type compiled silently. Owner's decision (2026-12-11): every declaration
//! is checked, right after flattening and beside the duplicate-name check of #228, and the
//! record names the type, plus the bus blocks that use it.

use gsim_core::compile::{compile, CompileError};
use gsim_core::diagnostic::Diagnostic;
use gsim_core::document::{GsimSchDocument, Model};
use serde_json::{json, Value};

/// A two-member creator on `meas` feeding a selector, plus whatever else `extra` declares.
fn sheet(meas: Value, extra: Value) -> Model {
    let block = |id: &str, t: &str, params: Value| {
        json!({ "id": id, "type": t,
                "paradigm": if t.starts_with("routing.") { "routing" } else { "signal-flow" },
                "domain": "signal", "position": [0, 0], "params": params })
    };
    let wire = |id: &str, from: (&str, &str), to: (&str, &str), kind: &str| {
        json!({ "id": id, "kind": kind, "net": null,
                "from": { "block": from.0, "port": from.1 }, "to": { "block": to.0, "port": to.1 } })
    };
    let mut bus_types = vec![json!({ "name": "meas", "members": meas })];
    bus_types.extend(extra.as_array().cloned().unwrap_or_default());
    let doc = json!({
        "schema_version": 2,
        "model": {
            "id": "top", "name": "Top", "grid": 10,
            "bus_types": bus_types,
            "blocks": [
                block("v", "source.const", json!({ "value": 1.0 })),
                block("i", "source.const", json!({ "value": 2.0 })),
                block("mk", "routing.bus_creator", json!({ "bus_type": "meas" })),
                block("pick", "routing.bus_selector", json!({ "bus_type": "meas", "select": ["v"] })),
                block("integ", "control.integrator", json!({}))
            ],
            "wires": [
                wire("w1", ("v", "out"), ("mk", "in0"), "signal"),
                wire("w2", ("i", "out"), ("mk", "in1"), "signal"),
                wire("w3", ("mk", "out"), ("pick", "in"), "signal-bus"),
                wire("w4", ("pick", "out0"), ("integ", "in"), "signal")
            ]
        }
    });
    GsimSchDocument::from_json(&doc.to_string())
        .unwrap_or_else(|e| panic!("did not load: {e}"))
        .model
}

fn refused(model: &Model) -> Diagnostic {
    let err = compile(model, "general-simulator").expect_err("a malformed type is refused");
    assert!(
        matches!(err, CompileError::InvalidBusType { .. }),
        "refused for the wrong reason: {err}"
    );
    Diagnostic::from_compile_error(&err)
}

#[test]
fn a_valid_unused_type_compiles() {
    let model = sheet(
        json!(["v", "i"]),
        json!([{ "name": "spare", "members": ["a", "b"] }]),
    );
    compile(&model, "general-simulator").expect("both declarations are well formed");
}

#[test]
fn an_unused_malformed_type_is_refused_and_named() {
    let d = refused(&sheet(
        json!(["v", "i"]),
        json!([{ "name": "dup", "members": ["a", "a"] }]),
    ));
    assert_eq!(d.code, "invalid-bus-type");
    assert_eq!(d.fields["bus_type"], json!("dup"));
    assert!(
        d.at.is_none(),
        "nothing uses it, so there is nothing to outline: {d:?}"
    );
    assert!(d.message.contains("no block uses it"), "{}", d.message);
}

#[test]
fn a_used_malformed_type_names_every_block_that_uses_it() {
    let d = refused(&sheet(json!(["v", "v"]), json!([])));
    assert_eq!(d.fields["bus_type"], json!("meas"));
    assert_eq!(d.at.as_ref().unwrap().blocks, ["mk", "pick"]);
}

#[test]
fn an_empty_or_blank_member_list_is_refused_unused() {
    refused(&sheet(
        json!(["v", "i"]),
        json!([{ "name": "none", "members": [] }]),
    ));
    refused(&sheet(
        json!(["v", "i"]),
        json!([{ "name": "blank", "members": ["a", " "] }]),
    ));
}
