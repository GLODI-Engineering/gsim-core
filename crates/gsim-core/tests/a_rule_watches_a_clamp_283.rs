//! A sheet rule may watch a clamp indicator, `clamped(NAME)` (#283).
//!
//! The engine publishes `clamped(<block>)` for a saturation, a `limit` function and both PIDs:
//! 1 on a step where the block's output differs from its unclamped value, else 0. It is not a
//! column of the CSV, so it was missing from the names the compiler checks a bound rule's
//! target against, and a rule on it was refused as watching nothing. With `GSIM_SIMULATOR` set,
//! the last test runs a sheet whose PID clamps and checks the rule fires.

use gsim_core::compile::{compile, CompileError, CompileOutput};
use gsim_core::document::Model;
use serde_json::{json, Value};

fn block(id: &str, r#type: &str, params: Value) -> Value {
    json!({
        "id": id, "type": r#type, "paradigm": "signal-flow", "domain": "signal",
        "fidelity": "ideal", "position": [0, 0], "rotation": 0, "mirror": "none",
        "params": params, "ic": {}
    })
}

fn wire(id: &str, from: &str, to: &str) -> Value {
    json!({
        "id": id, "from": {"block": from, "port": "out"}, "to": {"block": to, "port": "in"},
        "waypoints": [], "pinned": false, "net": null, "kind": "signal"
    })
}

/// A constant error of 2 into a discrete PI clamped at 1, and into a saturation; a gain beside
/// them that cannot clamp.
fn sheet(rules: Value) -> Model {
    serde_json::from_value(json!({
        "id": "m", "name": "Clamp rules", "grid": 10, "params": [],
        "blocks": [
            block("E", "source.const", json!({"value": 2})),
            block("PI", "control.discrete_pid", json!({
                "kp": 1, "ki": 10, "kd": 0, "n": 100, "ts": 0.01,
                "integration_method": "forward", "clamp_lo": -1, "clamp_hi": 1
            })),
            block("SAT", "control.saturation", json!({"lo": -1, "hi": 1})),
            block("G", "control.gain", json!({"k": 3})),
        ],
        "wires": [wire("w1", "E", "PI"), wire("w2", "E", "SAT"), wire("w3", "E", "G")],
        "lines": [], "nets": [], "simulation": {"rules": rules}, "metadata": {}
    }))
    .expect("the sheet is a model")
}

fn rule(target: &str) -> Value {
    json!([{"name": "sat", "type": "above", "target": target, "max": 0.5, "action": "log"}])
}

fn compiled(model: &Model) -> CompileOutput {
    compile(model, "general-simulator").unwrap_or_else(|e| panic!("refused: {e}"))
}

fn refused(rules: Value) -> String {
    match compile(&sheet(rules), "general-simulator") {
        Err(e @ CompileError::BadRule { .. }) => e.to_string(),
        other => panic!("expected a bad-rule refusal, got {other:?}"),
    }
}

#[test]
fn a_rule_may_watch_a_pid_or_a_saturation_clamping() {
    for target in ["clamped(PI)", "clamped(SAT)"] {
        let out = compiled(&sheet(rule(target)));
        assert!(
            out.netlist.contains(&format!(
                "sat kind=rule type=above action=log max=0.5 target={target}"
            )),
            "{}",
            out.netlist
        );
    }
}

#[test]
fn a_block_that_cannot_clamp_publishes_no_indicator() {
    let got = refused(rule("clamped(G)"));
    assert!(got.contains("watches 'clamped(G)'"), "{got}");
    assert!(got.contains("clamped(PI), clamped(SAT)"), "{got}");
    assert!(!got.contains(".."), "{got}");
}

#[test]
fn a_refused_target_reads_with_one_full_stop() {
    let got = refused(rule("PJ"));
    assert!(
        got.contains("would never fire. The closest it produces:"),
        "{got}"
    );
    assert!(!got.contains(".."), "{got}");
    let got = refused(rule("clamped(PJ)"));
    assert!(!got.contains(".."), "{got}");
}

#[test]
fn the_engine_fires_the_rule_when_the_pid_clamps() {
    let Some(simulator) = std::env::var_os("GSIM_SIMULATOR") else {
        eprintln!("GSIM_SIMULATOR not set: the rule was not run through an engine");
        return;
    };
    let out = compiled(&sheet(rule("clamped(PI)")));
    let dir = std::env::temp_dir().join(format!("gsim-core-283-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let deck = dir.join("clamp.cir");
    std::fs::write(&deck, &out.netlist).unwrap();
    let run = std::process::Command::new(simulator)
        .arg(&deck)
        .args(["--mode", "transient", "--tfinal", "0.1", "--dt", "0.001"])
        .output()
        .expect("the engine runs");
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{stderr}");
    assert!(stderr.contains("clamped(PI).sat"), "{stderr}");
    assert!(stderr.contains("enter"), "{stderr}");
}
