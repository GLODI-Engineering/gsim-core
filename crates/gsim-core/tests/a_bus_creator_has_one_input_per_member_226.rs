//! A bus creator has one input per member of the bus type it names (#226).
//!
//! The library used to declare only the creator's bundle output and keep its input group absent
//! on purpose, because `count_from` could only count the block's own parameter: "bus_type" would
//! have meant one pin per character of the type's name. `count_of: "bus_members"`
//! (omni-schematics#454) says what is counted, and the engine counts the same thing: the members
//! of the `model.bus_types` entry the block names, in declared order. So a wire on a pin past the
//! last member is now refused as an undeclared port, like on any other block (#205).

use gsim_core::compile::compile;
use gsim_core::compile::library::{block_ports, block_ports_in};
use gsim_core::diagnostic::Diagnostic;
use gsim_core::document::{GsimSchDocument, Model};
use serde_json::{json, Value};

/// Two constants into a creator of a two-member type, then a selector taking one member to an
/// integrator. `extra` adds a third source wired to `in2`.
fn sheet(bus_type: &str, extra: bool) -> Model {
    let block = |id: &str, t: &str, params: Value| {
        json!({ "id": id, "type": t, "paradigm": if t.starts_with("routing.") { "routing" } else { "signal-flow" },
                "domain": "signal", "position": [0, 0], "params": params })
    };
    let wire = |id: &str, from: (&str, &str), to: (&str, &str), kind: &str| {
        json!({ "id": id, "kind": kind, "net": null,
                "from": { "block": from.0, "port": from.1 }, "to": { "block": to.0, "port": to.1 } })
    };
    let mut blocks = vec![
        block("v", "source.const", json!({ "value": 1.0 })),
        block("i", "source.const", json!({ "value": 2.0 })),
        block("mk", "routing.bus_creator", json!({ "bus_type": bus_type })),
        block(
            "pick",
            "routing.bus_selector",
            json!({ "bus_type": "meas", "select": ["v_out"] }),
        ),
        block("integ", "control.integrator", json!({})),
    ];
    let mut wires = vec![
        wire("w1", ("v", "out"), ("mk", "in0"), "signal"),
        wire("w2", ("i", "out"), ("mk", "in1"), "signal"),
        wire("w3", ("mk", "out"), ("pick", "in"), "signal-bus"),
        wire("w4", ("pick", "out0"), ("integ", "in"), "signal"),
    ];
    if extra {
        blocks.push(block("x", "source.const", json!({ "value": 3.0 })));
        wires.push(wire("w5", ("x", "out"), ("mk", "in2"), "signal"));
    }
    let doc = json!({
        "schema_version": 2,
        "model": {
            "id": "top", "name": "Top", "grid": 10,
            "bus_types": [{ "name": "meas", "members": ["v_out", "i_l"] }],
            "blocks": blocks, "wires": wires
        }
    });
    GsimSchDocument::from_json(&doc.to_string())
        .unwrap_or_else(|e| panic!("did not load: {e}"))
        .model
}

fn creator(model: &Model) -> &gsim_core::document::Block {
    model.blocks.iter().find(|b| b.id == "mk").unwrap()
}

#[test]
fn the_ports_are_one_per_member_in_declared_order() {
    let model = sheet("meas", false);
    assert_eq!(
        block_ports_in(creator(&model), &model).unwrap(),
        ["in0", "in1", "out"]
    );
}

#[test]
fn without_the_model_the_count_is_not_decided() {
    let model = sheet("meas", false);
    assert_eq!(block_ports(creator(&model)), None);
}

#[test]
fn a_creator_wired_to_every_member_compiles() {
    let model = sheet("meas", false);
    compile(&model, "general-simulator").expect("two members, two pins wired");
}

#[test]
fn a_wire_past_the_last_member_is_an_undeclared_port() {
    let model = sheet("meas", true);
    let err = compile(&model, "general-simulator").expect_err("meas has two members, not three");
    let d = Diagnostic::from_compile_error(&err);
    assert_eq!(d.code, "unknown-port", "{}", d.message);
    assert_eq!(d.at.as_ref().unwrap().port.as_deref(), Some("in2"), "{d:?}");
}

#[test]
fn an_undeclared_bus_type_is_refused_as_such_not_as_a_port() {
    let model = sheet("nonesuch", false);
    assert_eq!(block_ports_in(creator(&model), &model), None);
    let err = compile(&model, "general-simulator").expect_err("no such bus type");
    let d = Diagnostic::from_compile_error(&err);
    assert_eq!(d.code, "unknown-bus-type", "{}", d.message);
}
