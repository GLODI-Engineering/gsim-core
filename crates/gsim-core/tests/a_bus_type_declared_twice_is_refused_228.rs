//! A bus type name declared twice in one sheet is refused (#228).
//!
//! A document could repeat a name in `model.bus_types` and compile without a word: the builder's
//! `duplicate-bus-type` (#163) is raised by `ModelBuilder::declare_bus_type`, and a document
//! written by hand or by another tool never goes through it. With two different member lists
//! the name means two bundles, and which one a creator and a selector got depended on lookup
//! order.

use gsim_core::compile::{compile, CompileError};
use gsim_core::diagnostic::{Diagnostic, Stage};
use gsim_core::document::{GsimSchDocument, Model};
use serde_json::{json, Value};

/// A three-member creator on `meas` feeding a selector, as in the report, with `bus_types` as
/// given.
fn sheet(bus_types: Value) -> Model {
    let block = |id: &str, t: &str, params: Value| {
        json!({ "id": id, "type": t,
                "paradigm": if t.starts_with("routing.") { "routing" } else { "signal-flow" },
                "domain": "signal", "position": [0, 0], "params": params })
    };
    let wire = |id: &str, from: (&str, &str), to: (&str, &str), kind: &str| {
        json!({ "id": id, "kind": kind, "net": null,
                "from": { "block": from.0, "port": from.1 }, "to": { "block": to.0, "port": to.1 } })
    };
    let doc = json!({
        "schema_version": 2,
        "model": {
            "id": "top", "name": "Top", "grid": 10,
            "bus_types": bus_types,
            "blocks": [
                block("v", "source.const", json!({ "value": 1.0 })),
                block("i", "source.const", json!({ "value": 2.0 })),
                block("p", "source.const", json!({ "value": 3.0 })),
                block("mk", "routing.bus_creator", json!({ "bus_type": "meas" })),
                block("pick", "routing.bus_selector", json!({ "bus_type": "meas", "select": ["i"] })),
                block("integ", "control.integrator", json!({}))
            ],
            "wires": [
                wire("w1", ("v", "out"), ("mk", "in0"), "signal"),
                wire("w2", ("i", "out"), ("mk", "in1"), "signal"),
                wire("w3", ("p", "out"), ("mk", "in2"), "signal"),
                wire("w4", ("mk", "out"), ("pick", "in"), "signal-bus"),
                wire("w5", ("pick", "out0"), ("integ", "in"), "signal")
            ]
        }
    });
    GsimSchDocument::from_json(&doc.to_string())
        .unwrap_or_else(|e| panic!("did not load: {e}"))
        .model
}

fn refused(model: &Model) -> Diagnostic {
    let err = compile(model, "general-simulator").expect_err("a name declared twice is refused");
    assert!(
        matches!(err, CompileError::BusTypeDeclaredTwice { .. }),
        "refused for the wrong reason: {err}"
    );
    Diagnostic::from_compile_error(&err)
}

#[test]
fn the_control_with_one_declaration_compiles() {
    compile(
        &sheet(json!([{ "name": "meas", "members": ["v", "i", "p"] }])),
        "general-simulator",
    )
    .expect("one declaration");
}

#[test]
fn the_same_members_twice_are_refused() {
    let d = refused(&sheet(json!([
        { "name": "meas", "members": ["v", "i", "p"] },
        { "name": "meas", "members": ["v", "i", "p"] }
    ])));
    assert_eq!(d.code, "duplicate-bus-type");
    assert_eq!(d.stage, Stage::Compile);
    assert_eq!(d.fields["name"], json!("meas"));
    assert!(d.at.is_none(), "a declaration is not a block: {d:?}");
    assert!(d.hint.is_some());
}

#[test]
fn different_members_are_refused_and_both_lists_are_reported() {
    let d = refused(&sheet(json!([
        { "name": "meas", "members": ["v", "i", "p"] },
        { "name": "meas", "members": ["p", "i", "v"] }
    ])));
    assert_eq!(d.fields["first_members"], json!(["v", "i", "p"]));
    assert_eq!(d.fields["second_members"], json!(["p", "i", "v"]));
}

#[test]
fn a_repeated_name_no_block_uses_is_refused_too() {
    refused(&sheet(json!([
        { "name": "meas", "members": ["v", "i", "p"] },
        { "name": "spare", "members": ["a"] },
        { "name": "spare", "members": ["b"] }
    ])));
}
