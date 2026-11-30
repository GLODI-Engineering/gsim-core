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
          {"id": "w3", "from": {"block": "R2", "port": "n"}, "to": {"block": "GND", "port": "p"},
           "waypoints": [], "pinned": false, "net": null, "kind": "physical-electrical"},
          {"id": "w4", "from": {"block": "V1", "port": "n"}, "to": {"block": "GND", "port": "p"},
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
