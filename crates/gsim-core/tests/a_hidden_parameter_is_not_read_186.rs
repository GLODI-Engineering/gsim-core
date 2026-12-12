//! gsim-core#186: a parameter the catalogue hides is a parameter the compiler does not read.
//!
//! `control.pid` declares `visible_when` on `ki`, `ti`, `kd`, `td` and `n`, so an inspector
//! shows a PD no integral field and an ideal-form PI `ti` but not `ki` (the owner's decision on
//! #127: *"a PD has no $T_i$ or $K_i$ field at all"*). Hiding keeps the value in the document,
//! so the promise that makes hiding safe is this crate's: whatever a hidden field holds, the
//! card is the card without it. Otherwise a value the user cannot see — a stale `ti: 0`, an
//! `n` of `-1` typed back when the structure had a derivative — would decide whether the sheet
//! compiles.
//!
//! The conditions are read from the catalogue rather than restated here, so a condition
//! changed in the data without the compiler following it fails this file.
//!
//! `clamp` (#257) hides `clamp_lo`/`clamp_hi` when the clamp comes from the two signal pins,
//! so the sweep covers it too; in that mode the sheet wires both pins.

use gsim_core::compile::compile;
use gsim_core::compile::library::catalog;
use gsim_core::document::{ConnectOptions, Endpoint, Model, ModelBuilder, NewBlockSpec, Paradigm};
use serde_json::{json, Map, Value};

/// The PID's own `params`, as the catalogue hands them to a front end.
fn pid_params() -> Vec<Value> {
    let entry = catalog()
        .components
        .into_iter()
        .find(|c| c.component.id == "control.pid")
        .expect("control.pid is in the catalogue");
    serde_json::to_value(&entry.component).unwrap()["params"]
        .as_array()
        .expect("a PID declares parameters")
        .clone()
}

/// Whether `param` is shown when the block's enums hold `values` -- the rule in
/// `compile::library`'s module doc, evaluated the way a front end evaluates it.
fn visible(param: &Value, values: &Map<String, Value>) -> bool {
    let Some(terms) = param.get("visible_when").and_then(Value::as_object) else {
        return true;
    };
    terms.iter().all(|(key, allowed)| {
        let value = values.get(key).expect("every controlling enum is set");
        allowed.as_array().unwrap().contains(value)
    })
}

/// A step driving one PID named `pid1` carrying exactly `pid`, and its clamp pins too when its
/// clamp follows a signal.
fn sheet(pid: Map<String, Value>) -> Model {
    let signal_clamp = pid.get("clamp") == Some(&json!("signal"));
    let mut b = ModelBuilder::new("m", "PID", 10);
    b.add_block(NewBlockSpec {
        r#type: "signal.step".to_string(),
        paradigm: Paradigm::SignalFlow,
        domain: "signal".to_string(),
        id: Some("src1".to_string()),
        params: [
            ("t_step".to_string(), json!(1e-3)),
            ("before".to_string(), json!(0)),
            ("after".to_string(), json!(1)),
        ]
        .into_iter()
        .collect(),
        ..Default::default()
    })
    .unwrap();
    b.add_block(NewBlockSpec {
        r#type: "control.pid".to_string(),
        paradigm: Paradigm::SignalFlow,
        domain: "signal".to_string(),
        id: Some("pid1".to_string()),
        params: pid,
        ..Default::default()
    })
    .unwrap();
    b.connect(
        Endpoint::new("src1", "out"),
        Endpoint::new("pid1", "in"),
        "signal",
        ConnectOptions::default(),
    )
    .unwrap();
    if signal_clamp {
        for pin in ["clamp_lo", "clamp_hi"] {
            b.connect(
                Endpoint::new("src1", "out"),
                Endpoint::new("pid1", pin),
                "signal",
                ConnectOptions::default(),
            )
            .unwrap();
        }
    }
    b.into_model()
}

fn card(pid: Map<String, Value>) -> String {
    let out = compile(&sheet(pid), "general-simulator").unwrap_or_else(|e| panic!("refused: {e}"));
    out.netlist
        .lines()
        .find(|line| line.split_whitespace().next() == Some("pid1"))
        .unwrap_or_else(|| panic!("no card for pid1:\n{}", out.netlist))
        .to_string()
}

/// A value for a shown parameter: legal, and not its default, so that reading it shows.
fn shown_value(name: &str) -> Value {
    match name {
        "kp" => json!(2.0),
        "ki" => json!(4.0),
        "ti" => json!(0.5),
        "kd" => json!(0.02),
        "td" => json!(0.01),
        "n" => json!(50.0),
        "clamp_lo" => json!(-10.0),
        "clamp_hi" => json!(10.0),
        other => panic!("no test value for '{other}': a new PID parameter needs one here"),
    }
}

/// A value for a hidden parameter that the card would visibly carry, or the compiler refuse,
/// if it were read: `ti = 0` is #127's refusal and `n <= 0` is the engine's.
fn poison(name: &str) -> Value {
    match name {
        "ti" => json!(0.0),
        "n" => json!(-1.0),
        _ => json!(123456.0),
    }
}

#[test]
fn whatever_a_hidden_pid_parameter_holds_the_card_is_the_card_without_it() {
    let params = pid_params();
    let choices = |name: &str| -> Vec<Value> {
        params
            .iter()
            .find(|p| p["name"] == name)
            .and_then(|p| p["choices"].as_array())
            .unwrap_or_else(|| panic!("'{name}' is an enum"))
            .clone()
    };
    let mut hidden_somewhere = 0;
    for clamp in choices("clamp") {
        for structure in choices("structure") {
            for form in choices("form") {
                let enums: Map<String, Value> = [
                    ("structure".to_string(), structure.clone()),
                    ("form".to_string(), form.clone()),
                    ("clamp".to_string(), clamp.clone()),
                ]
                .into_iter()
                .collect();
                let (mut shown, mut with_hidden) = (enums.clone(), enums.clone());
                for param in &params {
                    let name = param["name"].as_str().unwrap();
                    if enums.contains_key(name) {
                        continue;
                    }
                    if visible(param, &enums) {
                        shown.insert(name.to_string(), shown_value(name));
                        with_hidden.insert(name.to_string(), shown_value(name));
                    } else {
                        hidden_somewhere += 1;
                        with_hidden.insert(name.to_string(), poison(name));
                    }
                }
                // The shown fields alone compile: no combination hides a parameter it needs.
                let bare = card(shown);
                assert_eq!(
                    card(with_hidden),
                    bare,
                    "{structure} / {form} / {clamp}: a hidden parameter reached the card"
                );
            }
        }
    }
    // Per form: a P hides all five gain fields, a PI four, a PD three, a PID two -- 14, twice,
    // so 28 with a fixed clamp. A signal clamp also hides the two clamp values in each of the
    // eight combinations: 28 + 16.
    assert_eq!(
        hidden_somewhere,
        28 + 28 + 16,
        "the catalogue's conditions changed"
    );
}

#[test]
fn a_pd_shows_no_integral_field_and_an_ideal_pi_shows_ti_and_not_ki() {
    let params = pid_params();
    let shown = |structure: &str, form: &str| -> Vec<String> {
        let enums: Map<String, Value> = [
            ("structure".to_string(), json!(structure)),
            ("form".to_string(), json!(form)),
            ("clamp".to_string(), json!("fixed")),
        ]
        .into_iter()
        .collect();
        params
            .iter()
            .filter(|p| visible(p, &enums))
            .map(|p| p["name"].as_str().unwrap().to_string())
            .collect()
    };
    for form in ["parallel", "ideal"] {
        let pd = shown("pd", form);
        assert!(!pd.contains(&"ki".to_string()), "{form}: {pd:?}");
        assert!(!pd.contains(&"ti".to_string()), "{form}: {pd:?}");
    }
    for structure in ["pi", "pid"] {
        let ideal = shown(structure, "ideal");
        assert!(ideal.contains(&"ti".to_string()), "{structure}: {ideal:?}");
        assert!(!ideal.contains(&"ki".to_string()), "{structure}: {ideal:?}");
    }
    assert_eq!(
        shown("p", "parallel"),
        ["structure", "form", "kp", "clamp", "clamp_lo", "clamp_hi"]
    );
}
