//! A sheet declares run-time rules: `simulation.rules`, compiled to `kind=rule` cards (#261).
//!
//! A rating on a device already compiles; a rule is a limit that is not a device rating (a
//! signal bound, a hold time, an action). With `GSIM_SIMULATOR` set, the last test runs a sheet
//! whose rule stops the run, and checks the engine stopped on it.

use gsim_core::compile::capabilities::capabilities;
use gsim_core::compile::{compile, CompileError, CompileOutput};
use gsim_core::diagnostic::Diagnostic;
use gsim_core::document::Model;
use serde_json::{json, Value};

/// A ramp y = t, and the given rules.
fn ramp(rules: Value) -> Model {
    serde_json::from_value(json!({
        "id": "m", "name": "m", "grid": 10, "params": [],
        "blocks": [{
            "id": "ramp", "type": "source.pwl", "paradigm": "signal-flow", "domain": "signal",
            "fidelity": "ideal", "position": [0, 0], "rotation": 0, "mirror": "none",
            "params": {"points": [[0, 0], [1, 1]], "repeat": false}, "ic": {}
        }],
        "wires": [], "lines": [], "nets": [],
        "simulation": {"rules": rules}, "metadata": {}
    }))
    .expect("the sheet is a model")
}

fn compiled(model: &Model) -> CompileOutput {
    compile(model, "general-simulator").unwrap_or_else(|e| panic!("refused: {e}"))
}

fn refused(rules: Value) -> String {
    match compile(&ramp(rules), "general-simulator") {
        Err(e @ CompileError::BadRule { .. }) => e.to_string(),
        other => panic!("expected a bad-rule refusal, got {other:?}"),
    }
}

fn stop_at_half() -> Value {
    json!([{
        "name": "high", "type": "above", "target": "ramp", "max": 0.5,
        "severity": "error", "action": "stop"
    }])
}

#[test]
fn a_rule_compiles_to_one_card_after_the_circuit() {
    let out = compiled(&ramp(stop_at_half()));
    let lines: Vec<&str> = out.netlist.lines().collect();
    let card = lines
        .iter()
        .position(|l| l.starts_with("high "))
        .expect("a rule card");
    assert_eq!(
        lines[card],
        "high kind=rule type=above action=stop max=0.5 severity=error target=ramp"
    );
    let ramp_card = lines.iter().position(|l| l.starts_with("ramp ")).unwrap();
    assert!(ramp_card < card, "{}", out.netlist);
}

#[test]
fn lists_numbers_and_flags_become_one_token_each() {
    let out = compiled(&ramp(json!([
        {"name": "band", "type": "outside", "target": "ramp", "min": -1, "max": 2e-3,
         "hold": 1e-6, "max_events": 3},
        {"name": "order", "type": "commutation_order", "sequence": ["S1", "S2"]}
    ])));
    assert!(
        out.netlist.contains(
            "band kind=rule type=outside hold=1e-6 max=0.002 max_events=3 min=-1 target=ramp"
        ),
        "{}",
        out.netlist
    );
    assert!(
        out.netlist
            .contains("order kind=rule type=commutation_order sequence=S1,S2"),
        "{}",
        out.netlist
    );
}

#[test]
fn a_sheet_without_rules_compiles_as_before() {
    let mut model = ramp(json!([]));
    let with_empty = compiled(&model).netlist;
    model.simulation.remove("rules");
    assert_eq!(compiled(&model).netlist, with_empty);
    assert!(!with_empty.contains("kind=rule"));
}

#[test]
fn what_cannot_be_one_card_is_refused() {
    let cases = [
        (json!({"rules": 1}), "simulation.rules is not a list"),
        (json!(["x"]), "simulation.rules[0] is not an object"),
        (
            json!([{"type": "above"}]),
            "simulation.rules[0] needs a 'name'",
        ),
        (json!([{"name": "r"}]), "rule 'r' has no 'type'"),
        (
            json!([{"name": "r", "type": "over"}]),
            "rule 'r' has type 'over', which the engine does not have",
        ),
        (
            json!([{"name": "r", "type": "above", "kind": "x"}]),
            "rule 'r' sets 'kind'",
        ),
        (
            json!([{"name": "r", "type": "above", "Max": 1}]),
            "rule 'r' sets 'Max', which is not a field name",
        ),
        (
            json!([{"name": "r", "type": "above", "target": "a b"}]),
            "rule 'r' sets 'target' to \"a b\"",
        ),
        (
            json!([{"name": "r", "type": "above", "max": 1}]),
            "rule 'r' bounds a signal (type 'above') and needs a 'target'",
        ),
        (
            json!([{"name": "r", "type": "above", "target": "ramp", "max": 1},
                   {"name": "R", "type": "below", "target": "ramp", "min": 0}]),
            "rule 'R' has the name of an earlier rule",
        ),
    ];
    for (rules, want) in cases {
        let rules = if rules.get("rules").is_some() {
            rules["rules"].clone()
        } else {
            rules
        };
        let got = refused(rules);
        assert!(got.starts_with(want), "wanted {want:?}, got {got:?}");
    }
}

#[test]
fn a_bound_on_a_signal_the_netlist_does_not_produce_is_refused_with_the_closest() {
    let got = refused(json!([{"name": "r", "type": "above", "target": "rmap", "max": 1}]));
    assert!(got.contains("watches 'rmap'"), "{got}");
    assert!(got.contains("ramp"), "{got}");
}

#[test]
fn the_record_says_which_rule_to_correct() {
    let e = compile(&ramp(json!([{"name": "r"}])), "general-simulator").unwrap_err();
    let record = serde_json::to_value(Diagnostic::from_compile_error(&e)).unwrap();
    assert_eq!(record["code"], "bad-rule");
    assert_eq!(
        record["hint"],
        "Correct rule 'r' in simulation.rules, or remove it."
    );
}

#[test]
fn the_manifest_lists_the_rule_types() {
    let caps = serde_json::to_value(capabilities()).unwrap();
    let types = caps["rule_types"].as_array().expect("rule_types");
    assert_eq!(types.len(), 14);
    assert!(types.contains(&json!("above")));
    assert!(types.contains(&json!("zvs")));
}

#[test]
fn the_engine_stops_on_the_sheets_rule() {
    let Some(simulator) = std::env::var_os("GSIM_SIMULATOR") else {
        eprintln!("GSIM_SIMULATOR not set: the rule was not run through an engine");
        return;
    };
    let out = compiled(&ramp(stop_at_half()));
    let dir = std::env::temp_dir().join(format!("gsim-core-261-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let deck = dir.join("ramp.cir");
    std::fs::write(&deck, &out.netlist).unwrap();
    let run = std::process::Command::new(simulator)
        .arg(&deck)
        .args(["--mode", "transient", "--tfinal", "1", "--dt", "0.01"])
        .output()
        .expect("the engine runs");
    std::fs::remove_dir_all(&dir).ok();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(stderr.contains("stopped by rule"), "{stderr}");
    let stdout = String::from_utf8_lossy(&run.stdout);
    let last: f64 = stdout
        .lines()
        .last()
        .and_then(|l| l.split(',').next())
        .and_then(|t| t.parse().ok())
        .expect("a last row");
    assert!(
        (last - 0.5).abs() < 0.02,
        "the run stopped at t = {last}, not at 0.5"
    );
}
