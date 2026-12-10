//! A block parameter's resolved value is reported, not only emitted — #106.
//!
//! `compile()` has always resolved a block parameter and put the number on the card. It
//! reported only the **model** table, so the resolved value of `rload.R` existed in the deck
//! and nowhere a caller could read it. The editor therefore kept its own §5.2 evaluator and
//! used *that* for the inspector's readout — one question with two implementations, which is
//! precisely what `omni-schematics#199` was caused by: a confident `14` shown beside a field
//! that could not compile.
//!
//! What matters in these tests is not that a map appears. It is that the number in the map and
//! the number on the card are the **same number**, because they came from the same pass. A test
//! that only checked the map's presence would pass against an implementation that resolved
//! twice and disagreed, which is the bug.

use gsim_core::compile::compile;
use gsim_core::document::{GsimSchDocument, Model};
use serde_json::json;

/// A generic two-resistor divider whose second resistance is written as an expression over the
/// sheet's own parameters. Textbook-generic by construction (`AGENTS.md` invariant 8).
fn sheet(params: serde_json::Value, r2: serde_json::Value) -> Model {
    let doc = json!({
      "schema_version": 2,
      "model": {
        "id": "top", "name": "Top", "grid": 10,
        "params": params,
        "blocks": [
          {"id": "V1", "type": "source.voltage.dc", "paradigm": "physical-network",
           "domain": "physical-electrical", "fidelity": "ideal", "position": [0, 0],
           "rotation": 0, "mirror": "none", "params": {"V": 10}, "ic": {}},
          {"id": "R1", "type": "passive.resistor", "paradigm": "physical-network",
           "domain": "physical-electrical", "fidelity": "ideal", "position": [40, 0],
           "rotation": 0, "mirror": "none", "params": {"R": 1000}, "ic": {}},
          {"id": "R2", "type": "passive.resistor", "paradigm": "physical-network",
           "domain": "physical-electrical", "fidelity": "ideal", "position": [80, 0],
           "rotation": 0, "mirror": "none", "params": {"R": r2}, "ic": {}},
          {"id": "GND", "type": "routing.ground", "paradigm": "routing",
           "domain": "physical-electrical", "fidelity": "n_a", "position": [40, 60],
           "rotation": 0, "mirror": "none", "params": {}, "ic": {}}
        ],
        "wires": [
          {"id": "w1", "from": {"block": "V1", "port": "p"}, "to": {"block": "R1", "port": "p"},
           "waypoints": [], "pinned": false, "net": null, "kind": "physical-electrical"},
          {"id": "w2", "from": {"block": "R1", "port": "n"}, "to": {"block": "R2", "port": "p"},
           "waypoints": [], "pinned": false, "net": "MID", "kind": "physical-electrical"},
          {"id": "w3", "from": {"block": "R2", "port": "n"}, "to": {"block": "GND", "port": "gnd"},
           "waypoints": [], "pinned": false, "net": null, "kind": "physical-electrical"},
          {"id": "w4", "from": {"block": "V1", "port": "n"}, "to": {"block": "GND", "port": "gnd"},
           "waypoints": [], "pinned": false, "net": null, "kind": "physical-electrical"}
        ],
        "nets": [], "lines": [],
        "simulation": {"analyses": [{"id": "op", "type": "OP"}]},
        "metadata": {}
      }
    });
    serde_json::from_value::<GsimSchDocument>(doc)
        .expect("the fixture is a valid document")
        .model
}

/// The `R` card value for a block, read out of the emitted netlist text.
fn card_value(netlist: &str, name: &str) -> String {
    netlist
        .lines()
        .find(|line| line.split_whitespace().next() == Some(name))
        .unwrap_or_else(|| panic!("no card named {name} in:\n{netlist}"))
        .split_whitespace()
        .last()
        .expect("a card has a value")
        .to_string()
}

#[test]
fn a_literal_block_param_is_reported() {
    // The base case, so the two below are not the only evidence that the map is populated at
    // all. A literal needs no evaluation, which is exactly why it is the control: an
    // implementation that only reported *expressions* would pass the next test and fail this.
    let out = compile(&sheet(json!([]), json!(2200)), "general-simulator").expect("it compiles");

    let r2 = out
        .block_params
        .get("R2")
        .expect("R2 carries a parameter, so it is in the map");
    assert_eq!(r2.get("R"), Some(&json!(2200)), "got {r2:?}");
}

#[test]
fn an_expression_is_reported_as_the_number_the_card_carries() {
    // The issue's own example, generalised: `"{3 + 4}"` reached the deck as `7` and was
    // reported nowhere.
    let out = compile(&sheet(json!([]), json!("{3 + 4}")), "general-simulator").expect("compiles");

    // Compared as a number, not as JSON: whether the engine writes `7` or `7.0` is a
    // representation detail, and pinning it would make this test fail for a change that broke
    // nothing. What it must not do is report the unevaluated string, or a different number.
    let reported = out.block_params["R2"]["R"].clone();
    let as_reported = reported
        .as_f64()
        .unwrap_or_else(|| panic!("the resolved value is not a number: {reported:?}"));
    assert!(
        (as_reported - 7.0).abs() < 1e-12,
        "`{{3 + 4}}` was reported as {reported:?}"
    );

    // The claim that matters: the map and the card agree, because one pass produced both.
    let on_card: f64 = card_value(&out.netlist, "R2").parse().expect("a number");
    assert!(
        (on_card - as_reported).abs() < 1e-12,
        "the deck says {on_card} and the report says {as_reported}; one pass produced both, so \
         they cannot disagree"
    );
}

#[test]
fn a_reference_to_a_model_param_is_followed() {
    // §5.1 reference plus §5.2 arithmetic over it. A front end that read `params` and did the
    // division itself would be implementing the grammar a second time, which is the asymmetry
    // #94 set out to end -- so the engine has to report the answer, not the ingredients.
    let out = compile(
        &sheet(
            json!([{"name": "Rload", "value": 1000}]),
            json!("{Rload / 2}"),
        ),
        "general-simulator",
    )
    .expect("compiles");

    assert_eq!(
        out.params.get("Rload"),
        Some(&json!(1000)),
        "the table is unchanged"
    );
    let reported = out.block_params["R2"]["R"].clone();
    let as_reported = reported
        .as_f64()
        .unwrap_or_else(|| panic!("the resolved value is not a number: {reported:?}"));
    assert!(
        (as_reported - 500.0).abs() < 1e-12,
        "`{{Rload / 2}}` was reported as {reported:?}"
    );

    let on_card: f64 = card_value(&out.netlist, "R2").parse().expect("a number");
    assert!((on_card - 500.0).abs() < 1e-12, "the card says {on_card}");
}

#[test]
fn a_block_with_no_parameters_is_absent_rather_than_empty() {
    // `GND` carries none. An entry mapping it to `{}` would make a consumer's "is this block's
    // value known" check answer yes for a block that has nothing to know.
    let out = compile(&sheet(json!([]), json!(2200)), "general-simulator").expect("compiles");
    assert!(
        !out.block_params.contains_key("GND"),
        "a parameterless block should not appear: {:?}",
        out.block_params.keys().collect::<Vec<_>>()
    );
    // And the blocks that do carry one are all there.
    for id in ["V1", "R1", "R2"] {
        assert!(out.block_params.contains_key(id), "{id} is missing");
    }
}

// ---------------------------------------------------------------------------------------------
// The other half of #106: the readout, on a draft
// ---------------------------------------------------------------------------------------------
//
// The tests above establish that `compile()` reports what a block parameter resolved to, and
// that the report and the card are one number. That was not enough to delete the editor's own
// §5.2, and the issue says why: `block_params` is a product of a *successful whole-document
// compile*, while the inspector answers on a sheet that is usually half-drawn. Three
// measurements recorded the cost — an undrawn wire anywhere blanked every readout on the panel,
// a broken parameter on an unrelated block did the same, and a half-typed `{3 +` came back as
// itself, so a reply was not always an answer.
//
// `params::readout` is the narrow door for exactly that question. What these tests check is not
// that it returns something: it is that it answers in the three states where `compile()` cannot,
// and that where both can answer they give the *same* number — because the editor deleting its
// evaluator is only safe if those two things are both true.

use gsim_core::document::ModelParam;
use gsim_core::params::{self, Resolution};
use serde_json::{Map, Value};

fn declarations(json: Value) -> Vec<ModelParam> {
    serde_json::from_value(json).expect("the declarations are well-formed")
}

fn written(json: Value) -> Map<String, Value> {
    match json {
        Value::Object(map) => map,
        other => panic!("written values are a JSON object, got {other:?}"),
    }
}

/// The resolved number for one key, or a panic naming what came back instead.
fn number_for(readout: &params::Readout, key: &str) -> f64 {
    let resolution = readout.values.get(key).expect("the key was handed in");
    resolution
        .value()
        .and_then(Value::as_f64)
        .unwrap_or_else(|| panic!("{key} did not resolve to a number: {resolution:?}"))
}

#[test]
fn a_draft_resolves_with_no_circuit_at_all() {
    // No model, no blocks, no wires, no analyses: nothing that can be incomplete. This is the
    // shape of the question the inspector has, and the reason it is a separate entry point
    // rather than a field on a compile.
    let out = params::readout(
        &declarations(json!([{"name": "Rload", "value": 1000}])),
        &written(json!({"R": "{Rload / 2}"})),
    );

    assert!((number_for(&out, "R") - 500.0).abs() < 1e-12);
}

#[test]
fn a_sheet_that_cannot_compile_still_reads_out() {
    // Row one of the issue's table, as a measurement rather than a claim. One wire removed and
    // the sheet has a floating port -- `compile()` refuses the whole document, which is right
    // for a compile and fatal for a readout, because the parameter it refuses to tell you
    // about is fine.
    let mut model = sheet(
        json!([{"name": "Rload", "value": 1000}]),
        json!("{Rload / 2}"),
    );
    model.wires.retain(|w| w.id != "w3");

    let error = compile(&model, "general-simulator")
        .expect_err("a removed wire leaves a port floating, so the compile refuses the sheet");

    let r2 = model
        .blocks
        .iter()
        .find(|b| b.id == "R2")
        .expect("R2 is on the sheet");
    let out = params::readout(&model.params, &r2.params);

    assert!(
        (number_for(&out, "R") - 500.0).abs() < 1e-12,
        "the readout must answer on a draft the compiler refuses; the compiler said: {error}"
    );
}

#[test]
fn a_broken_sibling_refuses_only_itself() {
    // Row two. One bad parameter used to take the whole panel down with it, because the answer
    // came from a compile and a compile is all-or-nothing. Here `R` is reported and `W` carries
    // its own refusal.
    let out = params::readout(
        &declarations(json!([])),
        &written(json!({"R": "{3 + 4}", "W": "{Rnothing * 2}"})),
    );

    assert!((number_for(&out, "R") - 7.0).abs() < 1e-12);

    let w = out.values.get("W").expect("W was handed in");
    let refusal = w
        .refusal()
        .unwrap_or_else(|| panic!("`{{Rnothing * 2}}` should be refused, got {w:?}"))
        .to_string();
    assert!(
        refusal.contains("Rnothing"),
        "the refusal should name the identifier it could not resolve: {refusal}"
    );
}

#[test]
fn a_half_typed_expression_is_not_an_answer() {
    // Row three, and the sharper half of it. `compile()` carries `"{3 +"` through to the deck
    // verbatim -- §5.1 does not recognise it as an expression at all -- so a caller that
    // displayed whatever came back would print `{3 +` beside the field as though it were a
    // resolved value.
    //
    // What the readout must not do is hand back something a caller can mistake for a number.
    let out = params::readout(&declarations(json!([])), &written(json!({"R": "{3 +"})));

    let r = out.values.get("R").expect("R was handed in");
    assert_eq!(*r, Resolution::AsWritten, "got {r:?}");
    assert!(
        r.value().is_none(),
        "a caller asking for the value must get nothing, not the text: {r:?}"
    );
}

#[test]
fn the_readout_and_the_netlist_are_the_same_number() {
    // Where both can answer, they must agree -- otherwise the editor has traded one second
    // implementation for another. They do by construction: use-site resolution runs the compile
    // path's own substitution. This test is what would notice if that stopped being true.
    let decls =
        json!([{"name": "Rload", "value": 1000}, {"name": "Rhalf", "value": "{Rload / 2}"}]);
    let expression = json!("{Rhalf * 1.1}");

    let out = compile(
        &sheet(decls.clone(), expression.clone()),
        "general-simulator",
    )
    .expect("the complete sheet compiles");
    let compiled = out.block_params["R2"]["R"]
        .as_f64()
        .expect("the compile reports a number");

    let read = params::readout(&declarations(decls), &written(json!({"R": expression})));

    assert!(
        (number_for(&read, "R") - compiled).abs() < 1e-12,
        "the compile says {compiled} and the readout says {}",
        number_for(&read, "R")
    );
    // And the deck carries it too, so neither of them is agreeing with the wrong thing.
    let on_card: f64 = card_value(&out.netlist, "R2").parse().expect("a number");
    assert!(
        (on_card - compiled).abs() < 1e-12,
        "the card says {on_card}"
    );
}

#[test]
fn the_readout_and_the_strict_table_agree() {
    // The declaration half of the same claim, against `resolve_table`, which is what a compile
    // uses. Out-of-order on purpose: `Rhalf` is declared before the parameter it depends on, so
    // a resolver that made one pass in declaration order would disagree here.
    let decls = declarations(json!([
        {"name": "Rhalf", "value": "{Rload / 2}"},
        {"name": "Rload", "value": 1000},
        {"name": "Alias", "value": "Rload"},
        {"name": "Scaled", "value": "{sqrt(Rload) * 2}"}
    ]));

    let mut model = sheet(json!([]), json!(2200));
    model.params = decls.clone();
    let strict = params::resolve_table(&model).expect("the table resolves");

    let read = params::readout(&decls, &Map::new());

    assert_eq!(
        read.resolved_params(),
        strict.to_map(),
        "the tolerant reading and the strict one must produce the same table"
    );
}

#[test]
fn a_cycle_is_refused_naming_the_loop() {
    let out = params::readout(
        &declarations(json!([
            {"name": "A", "value": "{B + 1}"},
            {"name": "B", "value": "{A + 1}"}
        ])),
        &Map::new(),
    );

    for name in ["A", "B"] {
        let refusal = out.params[name]
            .refusal()
            .unwrap_or_else(|| panic!("{name} should be refused: {:?}", out.params[name]))
            .to_string();
        assert!(
            refusal.contains('A') && refusal.contains('B'),
            "the refusal should print the loop, not name one member of it: {refusal}"
        );
    }
    assert!(
        out.resolved_params().is_empty(),
        "nothing in a cycle resolves: {:?}",
        out.resolved_params()
    );
}

#[test]
fn a_declaration_that_depends_on_a_broken_one_is_told_which() {
    // The failure mode this arm exists for: `Rhalf` *is* a declared parameter, so reporting
    // `unknown identifier 'Rload'` would send a user looking for a declaration that is right
    // there in front of them. The cause is one line up.
    let out = params::readout(
        &declarations(json!([
            {"name": "Rload", "value": "{3 + }"},
            {"name": "Rhalf", "value": "{Rload / 2}"}
        ])),
        &Map::new(),
    );

    assert!(
        out.params["Rload"].refusal().is_some(),
        "a half-written expression in a declaration is refused: {:?}",
        out.params["Rload"]
    );
    let downstream = out.params["Rhalf"]
        .refusal()
        .expect("Rhalf cannot resolve either")
        .to_string();
    assert!(
        downstream.contains("Rload"),
        "the downstream refusal should name its cause: {downstream}"
    );
    // And specifically not with the grammar's unknown-name message, which is the wrong answer
    // here: `Rload` *is* a parameter of this sheet. It is a broken one.
    assert!(
        !downstream.contains("is not a parameter of this sheet"),
        "a declared-but-unresolved dependency must not be reported as undeclared: {downstream}"
    );
}

#[test]
fn a_netlist_level_name_is_left_as_written() {
    // Most of what the inspector shows is in this state: `ts=variable`, a `kind=` variant, a
    // file path. Refusing them would put a red mark on every correct field on the panel.
    let out = params::readout(
        &declarations(json!([])),
        &written(json!({"ts": "variable", "lib": "./ctrl.so", "n": 10})),
    );

    assert_eq!(out.values["ts"], Resolution::AsWritten);
    assert_eq!(out.values["lib"], Resolution::AsWritten);
    // A number was already a value, and saying "as written" about it would be true and
    // useless: a caller wants to be handed the 10.
    assert_eq!(out.values["n"], Resolution::To(json!(10)));
}

#[test]
fn a_structured_constant_is_handed_over_whole() {
    // §5.2 has no array, so arithmetic on one is refused -- but a reference to one resolves,
    // and a readout that dropped it would show nothing beside a matrix parameter that is
    // perfectly well defined.
    let out = params::readout(
        &declarations(json!([{"name": "T", "value": [[0, 1], [1, 0]]}])),
        &written(json!({"table": "T"})),
    );

    assert_eq!(
        out.values["table"].value(),
        Some(&json!([[0, 1], [1, 0]])),
        "got {:?}",
        out.values["table"]
    );
}
