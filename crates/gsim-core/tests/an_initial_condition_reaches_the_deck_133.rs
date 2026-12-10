//! A sheet's initial conditions are compiled, not round-tripped — #133.
//!
//! The defect: `simulation.initial_conditions` was carried as opaque JSON, so a node initial
//! condition a user set was saved, shown back to them, and **never reached the deck**. The run
//! started from rest and reported success. `general-mna`'s own comment about the same defect one
//! repository down names the stake: *"the one outcome an initial condition must never have."*
//!
//! Every refusal here has a control — the same document with the one thing fixed, compiling.
//! Without one, a refusal test passes against an implementation that refuses everything.

use gsim_core::compile::{compile, CompileError};
use gsim_core::document::{GsimSchDocument, Model};
use serde_json::{json, Value};

/// A textbook RC divider: a source, a resistor and a capacitor, with `OUT` the named net
/// between them. Nothing here is modelled on any real design.
fn sheet(initial_conditions: Value) -> Model {
    let doc = json!({
      "schema_version": 2,
      "model": {
        "id": "top", "name": "Top", "grid": 10, "params": [],
        "simulation": { "initial_conditions": initial_conditions },
        "blocks": [
          { "id": "V1", "type": "source.voltage.dc", "paradigm": "physical-network",
            "domain": "physical-electrical", "position": [0, 0], "params": { "V": 10.0 } },
          { "id": "R1", "type": "passive.resistor", "paradigm": "physical-network",
            "domain": "physical-electrical", "position": [100, 0], "params": { "R": 1000.0 } },
          { "id": "C1", "type": "passive.capacitor", "paradigm": "physical-network",
            "domain": "physical-electrical", "position": [200, 0], "params": { "C": 1e-6 } },
          { "id": "GND", "type": "routing.ground", "paradigm": "routing",
            "domain": "physical-electrical", "position": [100, 200], "params": {} }
        ],
        "wires": [
          { "id": "w1", "kind": "physical-electrical", "net": "",
            "from": { "block": "V1", "port": "p" }, "to": { "block": "R1", "port": "p" } },
          { "id": "w2", "kind": "physical-electrical", "net": "OUT",
            "from": { "block": "R1", "port": "n" }, "to": { "block": "C1", "port": "p" } },
          { "id": "w3", "kind": "physical-electrical", "net": "",
            "from": { "block": "C1", "port": "n" }, "to": { "block": "GND", "port": "gnd" } },
          { "id": "w4", "kind": "physical-electrical", "net": "",
            "from": { "block": "V1", "port": "n" }, "to": { "block": "GND", "port": "gnd" } }
        ]
      }
    });
    GsimSchDocument::from_json(&doc.to_string())
        .expect("fixture parses")
        .model
}

fn netlist(model: &Model) -> String {
    compile(model, "general-simulator")
        .expect("the sheet compiles")
        .netlist
}

// -- a node initial condition ----------------------------------------------------------------

#[test]
fn a_node_initial_condition_reaches_the_deck() {
    let deck = netlist(&sheet(
        json!([{ "kind": "node", "name": "OUT", "value": 7.0 }]),
    ));
    assert!(
        deck.contains(".IC V(OUT)=7"),
        "the sheet's initial condition is not in the deck:\n{deck}"
    );
}

#[test]
fn a_sheet_that_sets_none_is_unchanged() {
    // The control for every refusal below, and the case every recorded example is in: an absent
    // or empty list must add nothing at all.
    let empty = netlist(&sheet(json!([])));
    assert!(
        !empty.contains(".IC"),
        "an empty list emitted a directive:\n{empty}"
    );

    let mut without = sheet(json!([]));
    without.simulation.remove("initial_conditions");
    let silent = netlist(&without);
    assert!(
        !silent.contains(".IC"),
        "a sheet that says nothing emitted one:\n{silent}"
    );
}

#[test]
fn the_emitted_name_is_the_compiled_one_not_the_authors() {
    // `sanitize` maps every non-alphanumeric character to `_`, so a net the author calls
    // `V-OUT` is emitted as `V_OUT` — and an `.IC` naming the original would miss a node that
    // is right there.
    let mut model = sheet(json!([{ "kind": "node", "name": "V-OUT", "value": 2.5 }]));
    for wire in &mut model.wires {
        if wire.net.as_deref() == Some("OUT") {
            wire.net = Some("V-OUT".to_string());
        }
    }
    let deck = netlist(&model);
    assert!(
        deck.contains(".IC V(V_OUT)=2.5"),
        "the directive does not use the compiled net name:\n{deck}"
    );
}

#[test]
fn a_node_the_sheet_does_not_have_refuses_and_lists_the_ones_it_does() {
    // The stale document this change is really about: accepted, saved, shown back, and without
    // effect. Refusing names the mistake at the one moment it can still be fixed cheaply.
    let err = compile(
        &sheet(json!([{ "kind": "node", "name": "GONE", "value": 1.0 }])),
        "general-simulator",
    )
    .expect_err("must refuse");
    let said = err.to_string();
    assert!(
        said.contains("GONE"),
        "the refusal does not name the net: {said}"
    );
    assert!(
        said.contains("OUT"),
        "the refusal does not say which nets exist, so the user cannot fix it: {said}"
    );
}

#[test]
fn a_parameter_reference_that_resolves_is_the_value() {
    // §5 substitutes the simulation section like everything else, so a sheet may write its
    // starting voltage as a parameter and change it in one place.
    let mut model = sheet(json!([{ "kind": "node", "name": "OUT", "value": "{V_START}" }]));
    model.params = serde_json::from_value(json!([{ "name": "V_START", "value": 4.5 }]))
        .expect("the parameter table parses");
    assert!(
        netlist(&model).contains(".IC V(OUT)=4.5"),
        "a resolved reference did not become the value"
    );
}

#[test]
fn a_parameter_reference_that_does_not_resolve_refuses_before_this_runs() {
    // Already handled, and better than this module could: §5 names the *parameter*, which is
    // what the author has to fix. Pinned so a later change cannot quietly replace that message
    // with a vaguer one from here.
    let err = compile(
        &sheet(json!([{ "kind": "node", "name": "OUT", "value": "{V_START}" }])),
        "general-simulator",
    )
    .expect_err("must refuse");
    let said = err.to_string();
    assert!(
        said.contains("V_START"),
        "the refusal does not name the parameter: {said}"
    );
}

#[test]
fn a_value_that_is_not_a_number_at_all_refuses_rather_than_emitting_it() {
    // `.IC V(OUT)=soon` is a deck the solver rejects one repository later, naming neither this
    // sheet nor this entry. Refused here, where both are known.
    let err = compile(
        &sheet(json!([{ "kind": "node", "name": "OUT", "value": "soon" }])),
        "general-simulator",
    )
    .expect_err("must refuse");
    assert!(
        err.to_string().contains("not a number"),
        "unexpected refusal: {err}"
    );
}

// -- a block initial condition -----------------------------------------------------------------

#[test]
fn a_block_initial_condition_becomes_that_blocks_own_ic() {
    // One mechanism, not two: it is merged into the block's `ic` map before §5, so every target
    // emits it the way it already emits an `ic` the block itself carries.
    let deck = netlist(&sheet(
        json!([{ "kind": "block", "block": "C1", "var": "IC", "value": 3.0 }]),
    ));
    assert!(
        deck.contains("ic=3"),
        "the block's initial condition is not on its card:\n{deck}"
    );
    assert!(
        !deck.contains(".IC"),
        "a block entry emitted a node directive as well:\n{deck}"
    );
}

#[test]
fn a_block_the_sheet_does_not_have_refuses() {
    let err = compile(
        &sheet(json!([{ "kind": "block", "block": "NOPE", "var": "IC", "value": 1.0 }])),
        "general-simulator",
    )
    .expect_err("must refuse");
    assert!(
        err.to_string().contains("NOPE"),
        "unexpected refusal: {err}"
    );
}

#[test]
fn a_document_that_disagrees_with_itself_refuses_rather_than_picking_one() {
    // The block says one thing and the simulation section says another. Picking a winner would
    // decide which number the run starts from on a coin toss the author never sees.
    let mut model = sheet(json!([{ "kind": "block", "block": "C1", "var": "IC", "value": 3.0 }]));
    for block in &mut model.blocks {
        if block.id == "C1" {
            block.params.insert("IC".to_string(), json!(9.0));
        }
    }
    let err = compile(&model, "general-simulator").expect_err("must refuse");
    let said = err.to_string();
    assert!(
        said.contains('3') && said.contains('9'),
        "the refusal does not say both values: {said}"
    );
}

#[test]
fn the_same_value_twice_is_not_a_disagreement() {
    // Saying the same thing twice is redundant, not contradictory, and refusing it would make a
    // document that is merely untidy unusable.
    let mut model = sheet(json!([{ "kind": "block", "block": "C1", "var": "IC", "value": 3.0 }]));
    for block in &mut model.blocks {
        if block.id == "C1" {
            block.params.insert("IC".to_string(), json!(3.0));
        }
    }
    assert!(netlist(&model).contains("ic=3"));
}

#[test]
fn a_kind_this_compiler_does_not_know_refuses() {
    // A new kind that silently does nothing is this defect wearing a newer coat.
    let err = compile(
        &sheet(json!([{ "kind": "branch", "name": "L1", "value": 1.0 }])),
        "general-simulator",
    )
    .expect_err("must refuse");
    match &err {
        CompileError::BadInitialCondition(inner) => {
            assert!(inner.to_string().contains("branch"), "{inner}");
        }
        other => panic!("wrong error: {other}"),
    }
}
