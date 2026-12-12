//! A wire on a ground block's undeclared port is refused, not tied to node 0 (#201).
//!
//! `routing.ground` declares one port, `gnd`. The compiler used to take *every* endpoint on a
//! ground block as a reference endpoint, so a wire ending on `gnd.p`, or on a made-up `gnd.zz`,
//! compiled to node 0 without a word, while the editor's port check refused the same wire and
//! drew it red. The compiler and the canvas disagreed about whether the sheet was valid; the
//! compiler was the one that was wrong, because a port the library does not declare is not a
//! terminal of the block.
//!
//! The refusal is `unknown-port`, located on the block and the port the wire named, so a
//! front end can outline the exact endpoint.

use gsim_core::compile::compile;
use gsim_core::diagnostic::{Diagnostic, Stage};
use gsim_core::document::{ConnectOptions, Endpoint, Model, ModelBuilder, NewBlockSpec, Paradigm};
use serde_json::{json, Map, Value};

fn add(b: &mut ModelBuilder, id: &str, r#type: &str, params: Map<String, Value>) {
    b.add_block(NewBlockSpec {
        r#type: r#type.to_string(),
        paradigm: Paradigm::PhysicalNetwork,
        domain: "physical-electrical".to_string(),
        id: Some(id.to_string()),
        params,
        ..Default::default()
    })
    .unwrap_or_else(|e| panic!("adding {id}: {e}"));
}

fn one(name: &str, value: Value) -> Map<String, Value> {
    std::iter::once((name.to_string(), value)).collect()
}

/// A 1 V source across a 100 ohm resistor, both returning to ground through `ground_port`.
fn divider_grounded_through(ground_port: &str) -> Model {
    let mut b = ModelBuilder::new("m", "ground port", 10);
    add(&mut b, "Vdc", "source.voltage.dc", one("V", json!(1)));
    add(&mut b, "R1", "passive.resistor", one("R", json!(100)));
    add(&mut b, "gnd", "routing.ground", Map::new());
    for (from, to) in [
        (("Vdc", "p"), ("R1", "p")),
        (("R1", "n"), ("gnd", ground_port)),
        (("Vdc", "n"), ("gnd", ground_port)),
    ] {
        b.connect(
            Endpoint::new(from.0, from.1),
            Endpoint::new(to.0, to.1),
            "physical-electrical",
            ConnectOptions::default(),
        )
        .unwrap_or_else(|e| panic!("connecting {from:?} -> {to:?}: {e}"));
    }
    b.into_model()
}

fn refused(port: &str) -> Diagnostic {
    match compile(&divider_grounded_through(port), "general-simulator") {
        Ok(out) => panic!(
            "a wire on ground's undeclared port '{port}' compiled instead of being refused:\n{}",
            out.netlist
        ),
        Err(e) => Diagnostic::from_compile_error(&e),
    }
}

fn assert_refused_at(port: &str) {
    let d = refused(port);
    assert_eq!(d.stage, Stage::Compile);
    assert_eq!(d.code, "unknown-port", "{d:?}");
    let at = d.at.as_ref().expect("an unknown port is located");
    assert_eq!(at.blocks, ["gnd"]);
    assert_eq!(at.port.as_deref(), Some(port));
    assert_eq!(d.fields.get("type"), Some(&json!("routing.ground")));
    assert_eq!(d.fields.get("declared"), Some(&json!(["gnd"])));
    assert!(
        d.message.contains(port) && d.message.contains("gnd"),
        "the message names the port and the block: {}",
        d.message
    );
}

#[test]
fn p_on_a_ground_block_is_refused_where_it_was_drawn() {
    // `p` is the spelling a hand-written sheet reaches for, because almost every other
    // two-terminal block has one; it is the case omni-schematics' fixtures were written in.
    assert_refused_at("p");
}

#[test]
fn a_made_up_port_on_a_ground_block_is_refused_where_it_was_drawn() {
    assert_refused_at("zz");
}

#[test]
fn the_declared_gnd_port_still_ties_the_net_to_node_0() {
    let out = compile(&divider_grounded_through("gnd"), "general-simulator")
        .unwrap_or_else(|e| panic!("the declared port must compile: {e}"));
    assert!(
        out.netlist.contains("R1 n_R1_p 0 100") && out.netlist.contains("Vdc n_R1_p 0 1"),
        "both returns land on node 0:\n{}",
        out.netlist
    );
}
