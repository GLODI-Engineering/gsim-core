//! A PID's anti-windup clamp can follow a signal (#257).
//!
//! `control.pid`'s `clamp: signal` reads the clamp from two signal pins, `clamp_lo` and
//! `clamp_hi`, and compiles to the engine's dynamic form `clamp_lo_in=`/`clamp_hi_in=`. That is
//! how a dq current controller is limited to the moving DC bus without losing its anti-windup,
//! which a fixed clamp followed by a `limit` block does lose. `clamp` absent (every sheet saved
//! before it existed) or `fixed` is the fixed pair it always was. With `GSIM_SIMULATOR` set, the
//! last test runs both forms through the engine.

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

fn wire(id: &str, from: (&str, &str), to: (&str, &str)) -> Value {
    json!({
        "id": id, "from": {"block": from.0, "port": from.1}, "to": {"block": to.0, "port": to.1},
        "waypoints": [], "pinned": false, "net": null, "kind": "signal"
    })
}

/// A constant error of 1 into an integrating PID (`ki` = 10). `hi` is the upper bound's
/// source; `pins` says which clamp pins are wired from `lo`/`hi`.
fn integrating_pid(clamp: Option<&str>, hi: Value, pins: &[&str]) -> Model {
    let mut pid = json!({
        "structure": "pi", "form": "parallel", "kp": 0, "ki": 10, "kd": 0, "n": 100,
        "clamp_lo": -1, "clamp_hi": 0.5
    });
    if let Some(clamp) = clamp {
        pid["clamp"] = json!(clamp);
    }
    let mut wires = vec![wire("w1", ("e", "out"), ("ctl", "in"))];
    for pin in pins {
        let from = if *pin == "clamp_lo" { "lo" } else { "hi" };
        wires.push(wire(&format!("w_{pin}"), (from, "out"), ("ctl", pin)));
    }
    serde_json::from_value(json!({
        "id": "m", "name": "m", "grid": 10, "params": [],
        "blocks": [
            block("e", "source.const", json!({"value": 1})),
            block("lo", "source.const", json!({"value": -1})),
            hi,
            block("ctl", "control.pid", pid),
        ],
        "wires": wires, "lines": [], "nets": [], "simulation": {}, "metadata": {}
    }))
    .expect("the sheet is a model")
}

fn constant_hi() -> Value {
    block("hi", "source.const", json!({"value": 0.5}))
}

/// The bus the clamp follows: 0.5 at t = 0, rising 1 per second.
fn rising_hi() -> Value {
    block(
        "hi",
        "source.pwl",
        json!({"points": [[0, 0.5], [1, 1.5]], "repeat": false}),
    )
}

fn compiled(model: &Model) -> CompileOutput {
    compile(model, "general-simulator").unwrap_or_else(|e| panic!("refused: {e}"))
}

fn card(out: &CompileOutput) -> &str {
    out.netlist
        .lines()
        .find(|l| l.starts_with("ctl "))
        .unwrap_or_else(|| panic!("no ctl card:\n{}", out.netlist))
}

const BOTH: &[&str] = &["clamp_lo", "clamp_hi"];

#[test]
fn a_signal_clamp_compiles_to_the_engines_dynamic_form() {
    let out = compiled(&integrating_pid(Some("signal"), constant_hi(), BOTH));
    assert_eq!(
        card(&out),
        "ctl kind=pid kp=0 ki=10 kd=0 n=100 in=e clamp_lo_in=lo clamp_hi_in=hi"
    );
}

#[test]
fn a_sheet_without_the_choice_keeps_its_fixed_clamp() {
    for clamp in [None, Some("fixed")] {
        let out = compiled(&integrating_pid(clamp, constant_hi(), &[]));
        assert_eq!(
            card(&out),
            "ctl kind=pid kp=0 ki=10 kd=0 n=100 clamp_lo=-1 clamp_hi=0.5 in=e",
            "{clamp:?}"
        );
    }
}

#[test]
fn a_signal_clamp_with_one_pin_unwired_is_refused() {
    for (wired, missing) in [(["clamp_lo"], "clamp_hi"), (["clamp_hi"], "clamp_lo")] {
        let e = compile(
            &integrating_pid(Some("signal"), constant_hi(), &wired),
            "general-simulator",
        )
        .expect_err("half a dynamic clamp is refused");
        match &e {
            CompileError::UnconnectedRef { block, port } => {
                assert_eq!((block.as_str(), port.as_str()), ("ctl", missing), "{e}")
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn the_catalogue_draws_the_two_clamp_pins_and_hides_the_values_they_replace() {
    let lib: Value = serde_json::from_str(include_str!("../data/component-library.json"))
        .expect("the catalogue is JSON");
    let pid = lib["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "control.pid")
        .expect("control.pid");
    let inputs: Vec<&str> = pid["ports"]["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(inputs, ["in", "clamp_hi", "clamp_lo"]);
    for p in pid["ports"]["inputs"].as_array().unwrap() {
        let expected = match p["id"].as_str().unwrap() {
            "clamp_hi" | "clamp_lo" => json!({"clamp": ["signal"]}),
            _ => Value::Null,
        };
        assert_eq!(p["visible_when"], expected, "{}", p["id"]);
    }
    for p in pid["params"].as_array().unwrap() {
        match p["name"].as_str().unwrap() {
            "clamp" => assert_eq!(p["choices"], json!(["fixed", "signal"])),
            "clamp_lo" | "clamp_hi" => assert_eq!(p["visible_when"], json!({"clamp": ["fixed"]})),
            _ => {}
        }
    }
}

/// The clamp pins are drawn only while the clamp follows them (#296), on both PIDs and in every
/// list that declares them.
#[test]
fn the_clamp_pins_are_shown_only_for_a_signal_clamp_296() {
    let lib: Value = serde_json::from_str(include_str!("../data/component-library.json"))
        .expect("the catalogue is JSON");
    for id in ["control.pid", "control.discrete_pid"] {
        let pid = lib["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .expect(id);
        let mut lists = vec![pid["ports"]["inputs"].as_array().unwrap()];
        for tier in pid["fidelities"].as_array().unwrap() {
            lists.push(tier["ports"].as_array().unwrap());
        }
        let mut found = 0;
        for list in lists {
            for p in list {
                if matches!(p["id"].as_str(), Some("clamp_hi" | "clamp_lo")) {
                    assert_eq!(p["visible_when"], json!({"clamp": ["signal"]}), "{id}");
                    found += 1;
                }
            }
        }
        assert!(found >= 4, "{id}: {found} clamp pin declarations");
    }
}

/// With the clamp fixed the pins are hidden, and a wire a sheet still has on them is not read:
/// the card is the fixed pair, the same as with the pins unwired (#296).
#[test]
fn a_fixed_clamp_does_not_read_its_hidden_pins_296() {
    for clamp in [None, Some("fixed")] {
        let out = compiled(&integrating_pid(clamp, constant_hi(), BOTH));
        assert_eq!(
            card(&out),
            "ctl kind=pid kp=0 ki=10 kd=0 n=100 clamp_lo=-1 clamp_hi=0.5 in=e",
            "{clamp:?}"
        );
    }
}

fn run(simulator: &std::ffi::OsStr, tag: &str, out: &CompileOutput) -> Vec<(f64, f64, f64)> {
    let dir = std::env::temp_dir().join(format!("gsim-core-257-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let deck = dir.join("deck.cir");
    std::fs::write(&deck, &out.netlist).unwrap();
    let run = std::process::Command::new(simulator)
        .arg(&deck)
        .args(["--mode", "transient", "--tfinal", "0.5", "--dt", "0.01"])
        .output()
        .expect("the engine runs");
    std::fs::remove_dir_all(&dir).ok();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    let mut lines = stdout.lines();
    let header: Vec<&str> = lines.next().unwrap().split(',').collect();
    let col = |n: &str| header.iter().position(|h| *h == n).expect(n);
    let (hi, ctl) = (col("hi"), col("ctl"));
    lines
        .map(|l| {
            let v: Vec<f64> = l.split(',').map(|x| x.parse().unwrap()).collect();
            (v[0], v[hi], v[ctl])
        })
        .collect()
}

#[test]
fn the_engine_clamps_to_the_signal() {
    let Some(simulator) = std::env::var_os("GSIM_SIMULATOR") else {
        eprintln!("GSIM_SIMULATOR not set: the dynamic clamp was not run through an engine");
        return;
    };
    // A constant bound behaves exactly as the same fixed clamp.
    let fixed = run(
        &simulator,
        "fixed",
        &compiled(&integrating_pid(None, constant_hi(), &[])),
    );
    let signal = run(
        &simulator,
        "signal",
        &compiled(&integrating_pid(Some("signal"), constant_hi(), BOTH)),
    );
    assert_eq!(fixed.len(), signal.len());
    for (f, s) in fixed.iter().zip(&signal) {
        assert_eq!(
            f.2, s.2,
            "t = {}: fixed {} against signal {}",
            f.0, f.2, s.2
        );
    }
    // The engine refuses a step that would pass the clamp, so the output settles within one
    // integration step (ki * e * dt = 0.1) at or below it.
    let settled = fixed.last().unwrap().2;
    assert!(
        settled <= 0.5 + 1e-12 && settled > 0.4 - 1e-9,
        "the integrator settled at {settled}, not at the clamp"
    );

    // A rising bound is followed: the output never passes it, and once the integrator has
    // reached it, stays within one integration step (ki * e * dt = 0.1) below it.
    let rising = run(
        &simulator,
        "rising",
        &compiled(&integrating_pid(Some("signal"), rising_hi(), BOTH)),
    );
    for (t, hi, u) in &rising {
        assert!(
            *u <= hi + 1e-12,
            "t = {t}: output {u} passed the bound {hi}"
        );
        if *t > 0.06 {
            assert!(
                hi - u < 0.1 + 1e-9,
                "t = {t}: output {u} fell behind the bound {hi}"
            );
        }
    }
    assert!(
        rising.last().unwrap().2 > 0.9,
        "the output followed the bus up"
    );
}
