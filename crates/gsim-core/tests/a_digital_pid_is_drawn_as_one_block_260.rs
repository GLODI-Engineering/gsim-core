//! `control.discrete_pid` compiles to the engine's `kind=discretepid` (#260).
//!
//! A digital PI used to be drawn as a discrete transfer function with coefficients worked out
//! by hand. The engine has a discrete PID: `kp ki kd n`, a required fixed sample period `ts`,
//! `integration_method=forward|backward|trapezoidal` for the integral term, and a required
//! fixed clamp pair. With `GSIM_SIMULATOR` set, the last test runs a step through each of the
//! three methods and compares the output with the recursion the engine documents.

use gsim_core::compile::{compile, CompileOutput};
use gsim_core::document::Model;
use serde_json::{json, Value};

fn block(id: &str, r#type: &str, params: Value) -> Value {
    json!({
        "id": id, "type": r#type, "paradigm": "signal-flow", "domain": "signal",
        "fidelity": "ideal", "position": [0, 0], "rotation": 0, "mirror": "none",
        "params": params, "ic": {}
    })
}

/// A constant error of 2 into a discrete PI.
fn step_into_pid(pid: Value) -> Model {
    serde_json::from_value(json!({
        "id": "m", "name": "Digital PI", "grid": 10, "params": [],
        "blocks": [
            block("E", "source.const", json!({"value": 2})),
            block("PI", "control.discrete_pid", pid),
        ],
        "wires": [{
            "id": "w1", "from": {"block": "E", "port": "out"}, "to": {"block": "PI", "port": "in"},
            "waypoints": [], "pinned": false, "net": null, "kind": "signal"
        }],
        "lines": [], "nets": [], "simulation": {}, "metadata": {}
    }))
    .expect("the sheet is a model")
}

fn pi(method: &str) -> Value {
    json!({
        "kp": 0.5, "ki": 5, "kd": 0, "n": 100, "ts": 0.1,
        "integration_method": method, "clamp_lo": -1e30, "clamp_hi": 1e30
    })
}

fn compiled(model: &Model) -> CompileOutput {
    compile(model, "general-simulator").unwrap_or_else(|e| panic!("refused: {e}"))
}

fn card(netlist: &str) -> &str {
    netlist
        .lines()
        .find(|l| l.starts_with("PI "))
        .unwrap_or_else(|| panic!("no PI card:\n{netlist}"))
}

#[test]
fn the_block_compiles_to_the_engines_discrete_pid_card() {
    let out = compiled(&step_into_pid(pi("trapezoidal")));
    assert_eq!(
        card(&out.netlist),
        "PI kind=discretepid kp=0.5 ki=5 kd=0 n=100 ts=0.1 integration_method=trapezoidal \
         clamp_lo=-1e30 clamp_hi=1e30 in=E"
    );
}

#[test]
fn the_catalogue_offers_the_three_integration_methods() {
    let lib: Value = serde_json::from_str(include_str!("../data/component-library.json"))
        .expect("the catalogue is JSON");
    let entry = lib["components"]
        .as_array()
        .expect("components")
        .iter()
        .find(|c| c["id"] == "control.discrete_pid")
        .expect("control.discrete_pid is in the catalogue");
    assert_eq!(entry["compiles_to"], "control.discrete_pid");
    let method = entry["params"]
        .as_array()
        .expect("params")
        .iter()
        .find(|p| p["name"] == "integration_method")
        .expect("integration_method");
    assert_eq!(method["type"], "enum");
    assert_eq!(method["default"], "forward");
    assert_eq!(
        method["choices"],
        json!(["forward", "backward", "trapezoidal"])
    );
    let names: Vec<&str> = entry["params"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "kp",
            "ki",
            "kd",
            "n",
            "ts",
            "to",
            "integration_method",
            "clamp",
            "clamp_lo",
            "clamp_hi"
        ]
    );
}

#[test]
fn a_sheet_without_a_method_compiles_to_the_engines_default() {
    let mut params = pi("forward");
    params.as_object_mut().unwrap().remove("integration_method");
    let out = compiled(&step_into_pid(params));
    assert!(
        !card(&out.netlist).contains("integration_method"),
        "{}",
        out.netlist
    );
}

/// The integral term after `k + 1` samples of a constant error `e`, sample period `t`, by the
/// recursion each method documents (general-simulator `continuous-blocks/src/discrete_pid.rs`).
fn integral(method: &str, k: usize, e: f64, t: f64) -> f64 {
    let k = k as f64;
    match method {
        "forward" => k * t * e,
        "backward" => (k + 1.0) * t * e,
        "trapezoidal" => (k + 0.5) * t * e,
        other => panic!("{other}"),
    }
}

#[test]
fn the_engine_steps_each_method_as_its_recursion_says() {
    let Some(simulator) = std::env::var_os("GSIM_SIMULATOR") else {
        eprintln!("GSIM_SIMULATOR not set: the discrete PID was not run through an engine");
        return;
    };
    for method in ["forward", "backward", "trapezoidal"] {
        let out = compiled(&step_into_pid(pi(method)));
        let dir =
            std::env::temp_dir().join(format!("gsim-core-260-{}-{method}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let deck = dir.join("pi.cir");
        std::fs::write(&deck, &out.netlist).unwrap();
        let run = std::process::Command::new(&simulator)
            .arg(&deck)
            .args(["--mode", "transient", "--tfinal", "1", "--dt", "0.01"])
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
        let col = header.iter().position(|h| *h == "PI").expect("a PI column");
        let rows: Vec<(f64, f64)> = lines
            .map(|l| {
                let v: Vec<f64> = l.split(',').map(|x| x.parse().unwrap()).collect();
                (v[0], v[col])
            })
            .collect();
        // At each sample instant k*T the output is Kp*e + Ki*integral; between samples it is
        // held. Read each sample a little after its instant.
        for k in 0..9usize {
            let t = 0.1 * k as f64 + 0.05;
            let (_, u) = rows
                .iter()
                .copied()
                .find(|(time, _)| *time >= t - 1e-9)
                .expect("a row at that time");
            let want = 0.5 * 2.0 + 5.0 * integral(method, k, 2.0, 0.1);
            assert!(
                (u - want).abs() < 1e-9,
                "{method}: sample {k} reads {u}, the recursion says {want}"
            );
        }
    }
}

/// The constant error, a lower bound of -1 and an upper bound of 0.5 into a PID whose clamp
/// follows the two bound signals, sampled with an offset.
fn signal_clamped(pins: &[&str]) -> Model {
    let mut wires = vec![json!({
        "id": "w1", "from": {"block": "E", "port": "out"}, "to": {"block": "PI", "port": "in"},
        "waypoints": [], "pinned": false, "net": null, "kind": "signal"
    })];
    for pin in pins {
        let from = if *pin == "clamp_lo" { "LO" } else { "HI" };
        wires.push(json!({
            "id": format!("w_{pin}"), "from": {"block": from, "port": "out"},
            "to": {"block": "PI", "port": pin},
            "waypoints": [], "pinned": false, "net": null, "kind": "signal"
        }));
    }
    let mut params = pi("backward");
    params["clamp"] = json!("signal");
    params["to"] = json!(0.05);
    serde_json::from_value(json!({
        "id": "m", "name": "Digital PI", "grid": 10, "params": [],
        "blocks": [
            block("E", "source.const", json!({"value": 2})),
            block("LO", "source.const", json!({"value": -1})),
            block("HI", "source.const", json!({"value": 2})),
            block("PI", "control.discrete_pid", params),
        ],
        "wires": wires, "lines": [], "nets": [], "simulation": {}, "metadata": {}
    }))
    .expect("the sheet is a model")
}

#[test]
fn a_signal_clamp_and_an_offset_reach_the_card() {
    let out = compiled(&signal_clamped(&["clamp_lo", "clamp_hi"]));
    assert_eq!(
        card(&out.netlist),
        "PI kind=discretepid kp=0.5 ki=5 kd=0 n=100 ts=0.1 to=0.05 integration_method=backward \
         in=E clamp_lo_in=LO clamp_hi_in=HI"
    );
    let refused = compile(&signal_clamped(&["clamp_hi"]), "general-simulator")
        .expect_err("half a dynamic clamp is refused");
    assert!(refused.to_string().contains("PI.clamp_lo"), "{refused}");
}

#[test]
fn the_engine_clamps_a_discrete_pid_to_its_signal() {
    let Some(simulator) = std::env::var_os("GSIM_SIMULATOR") else {
        eprintln!("GSIM_SIMULATOR not set: the discrete PID's clamp was not run through an engine");
        return;
    };
    let out = compiled(&signal_clamped(&["clamp_lo", "clamp_hi"]));
    let dir = std::env::temp_dir().join(format!("gsim-core-260-clamp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let deck = dir.join("pi.cir");
    std::fs::write(&deck, &out.netlist).unwrap();
    let run = std::process::Command::new(&simulator)
        .arg(&deck)
        .args(["--mode", "transient", "--tfinal", "1", "--dt", "0.01"])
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
    let col = header.iter().position(|h| *h == "PI").expect("a PI column");
    let values: Vec<f64> = lines
        .map(|l| l.split(',').nth(col).unwrap().parse().unwrap())
        .collect();
    // Unclamped, Kp*e + Ki*(k+1)*T*e passes 2 at the second sample; the clamp holds it at or
    // below the upper bound of 2 for the rest of the run.
    let top = values.iter().copied().fold(f64::MIN, f64::max);
    assert!(
        top <= 2.0 + 1e-12,
        "the output reached {top}, past the bound 2"
    );
    assert!(top > 1.0, "the output never rose ({top})");
}
