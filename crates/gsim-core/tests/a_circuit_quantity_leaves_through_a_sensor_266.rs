//! gsim-core#266: a circuit quantity leaves the circuit as a signal through a 3-port sensor.
//!
//! The mirror of #243: a signal enters the circuit only through a signal-controlled source, and
//! it leaves through a sensor drawn as the device a person means.
//!
//! ```text
//! VIs n_Is_p n_Is_n 0                       sensor.current: a 0 V source in the branch,
//! Is_i kind=phys2sig branch=VIs             and its branch current, p to n, is the signal
//!
//! VR_p kind=phys2sig node=n_Is_n             sensor.voltage: both nodes read,
//! VR_n kind=phys2sig node=n_L1_p
//! VR_v kind=sum inputs=VR_p,VR_n signs=1,-1  and the signal is V(p) - V(n)
//! ```
//!
//! Neither needs an engine change. With `GSIM_SIMULATOR` set, the last test runs the sheet and
//! checks both sensors against the circuit's own columns.

use gsim_core::compile::capabilities::{capabilities, Emits};
use gsim_core::compile::library::catalog;
use gsim_core::compile::{compile, produced_signals, CompileOutput};
use gsim_core::document::Model;
use serde_json::{json, Value};

fn block(id: &str, r#type: &str, paradigm: &str, domain: &str, params: Value) -> Value {
    json!({
        "id": id, "type": r#type, "paradigm": paradigm, "domain": domain,
        "fidelity": "ideal", "position": [0, 0], "rotation": 0, "mirror": "none",
        "params": params, "ic": {}
    })
}

fn wire(id: &str, from: (&str, &str), to: (&str, &str), kind: &str) -> Value {
    json!({
        "id": id,
        "from": {"block": from.0, "port": from.1},
        "to": {"block": to.0, "port": to.1},
        "waypoints": [], "pinned": false, "net": null, "kind": kind
    })
}

const PE: &str = "physical-electrical";

/// A 10 V, 1 kHz sine into a series R = 10 ohm, L = 1 mH, with a current sensor `Is` in the
/// branch, a voltage sensor `VR` across the resistor, and a gain reading the current sensor, so
/// a sensor's signal is shown to be an ordinary driver.
fn series_rl(measurements: Value) -> Model {
    serde_json::from_value(json!({
        "id": "m", "name": "Sensed series RL", "grid": 10, "params": [],
        "blocks": [
            block("Vin", "source.voltage.sin", "physical-network", PE,
                  json!({"VO": 0, "VA": 10, "FREQ": 1000, "TD": 0, "THETA": 0, "PHASE": 0})),
            block("Is", "sensor.current", "converter", "mixed", json!({})),
            block("R1", "passive.resistor", "physical-network", PE, json!({"R": 10})),
            block("VR", "sensor.voltage", "converter", "mixed", json!({})),
            block("L1", "passive.inductor", "physical-network", PE, json!({"L": 1e-3})),
            block("K", "control.gain", "signal-flow", "signal", json!({"k": 2})),
            block("gnd", "routing.ground", "routing", PE, json!({})),
        ],
        "wires": [
            wire("w1", ("Vin", "p"), ("Is", "p"), PE),
            wire("w2", ("Is", "n"), ("R1", "p"), PE),
            wire("w3", ("R1", "n"), ("L1", "p"), PE),
            wire("w4", ("L1", "n"), ("gnd", "gnd"), PE),
            wire("w5", ("Vin", "n"), ("gnd", "gnd"), PE),
            wire("w6", ("VR", "p"), ("R1", "p"), PE),
            wire("w7", ("VR", "n"), ("R1", "n"), PE),
            wire("w8", ("Is", "i"), ("K", "in"), "signal"),
        ],
        "lines": [], "nets": [],
        "simulation": {"measurements": measurements}, "metadata": {}
    }))
    .expect("the sheet is a model")
}

fn compiled(model: &Model) -> CompileOutput {
    compile(model, "general-simulator").unwrap_or_else(|e| panic!("refused: {e}"))
}

fn body(netlist: &str) -> Vec<&str> {
    netlist
        .lines()
        .filter(|l| !l.starts_with('*') && !l.trim().is_empty())
        .collect()
}

#[test]
fn both_sensors_are_in_the_catalogue_as_three_port_converters() {
    let catalog = catalog();
    for (id, output) in [("sensor.current", "i"), ("sensor.voltage", "v")] {
        let entry = catalog
            .components
            .iter()
            .find(|e| e.component.id == id)
            .unwrap_or_else(|| panic!("{id} is not in the catalogue"));
        assert!(entry.compilable, "{id} is not compilable");
        assert_eq!(entry.component.paradigm.as_deref(), Some("converter"));
        assert_eq!(entry.component.domain.as_deref(), Some("mixed"));
        let ports: Vec<(String, String)> = entry.component.presentation["fidelities"][0]["ports"]
            .as_array()
            .expect("ports")
            .iter()
            .map(|p| {
                (
                    p["id"].as_str().unwrap().to_string(),
                    p["kind"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        assert_eq!(
            ports,
            [
                ("p".to_string(), PE.to_string()),
                ("n".to_string(), PE.to_string()),
                (output.to_string(), "signal".to_string()),
            ],
            "{id}"
        );
    }
}

#[test]
fn the_capabilities_say_which_cards_each_writes() {
    let caps = capabilities();
    let emits = |t: &str| {
        caps.types
            .iter()
            .find(|c| c.r#type == t)
            .unwrap_or_else(|| panic!("{t}"))
            .emits
            .clone()
    };
    assert!(
        matches!(emits("sensor.current"), Emits::ElementAndBlock { letter: 'V', ref kind } if kind == "phys2sig")
    );
    assert!(matches!(emits("sensor.voltage"), Emits::Block { ref kind } if kind == "sum"));
}

#[test]
fn the_sensors_compile_to_a_branch_read_and_a_difference_of_node_reads() {
    let out = compiled(&series_rl(json!([])));
    let lines = body(&out.netlist);
    for card in [
        "VIs n_Is_p n_Is_n 0",
        "Is_i kind=phys2sig branch=VIs",
        "VR_p kind=phys2sig node=n_Is_n",
        "VR_n kind=phys2sig node=n_L1_p",
        "VR_v kind=sum inputs=VR_p,VR_n signs=1,-1",
        // The gain reads the current sensor's signal like any other driver's.
        "K kind=gain k=2 in=Is_i",
    ] {
        assert!(lines.contains(&card), "no '{card}' in:\n{}", out.netlist);
    }
}

#[test]
fn a_sensors_signal_is_a_name_a_measurement_can_read() {
    let produced = produced_signals(&series_rl(json!([])), "general-simulator").unwrap();
    for name in ["Is_i", "VR_v", "VR_p", "VR_n", "I(VIs)"] {
        assert!(produced.iter().any(|p| p == name), "{name}: {produced:?}");
    }
    let measured = series_rl(json!([
        {"name": "Irms", "type": "rms", "out": "Is_i", "from": 0.005, "to": 0.01},
        {"name": "VRrms", "type": "rms", "out": "VR_v", "from": 0.005, "to": 0.01},
    ]));
    let out = compiled(&measured);
    assert!(
        out.netlist
            .contains("Irms kind=measure type=rms out=Is_i from=0.005 to=0.01"),
        "{}",
        out.netlist
    );
}

#[test]
fn the_provenance_maps_every_sensor_card_to_its_block() {
    let out = compiled(&series_rl(json!([])));
    for (element, block) in [
        ("VIs", "Is"),
        ("Is_i", "Is"),
        ("VR_p", "VR"),
        ("VR_n", "VR"),
        ("VR_v", "VR"),
    ] {
        let origin = out
            .provenance
            .elements
            .iter()
            .find(|e| e.element == element)
            .unwrap_or_else(|| panic!("{element} is not in the provenance map"));
        assert_eq!(origin.blocks, [block], "{element}");
    }
}

#[test]
fn an_unwired_voltage_sensor_terminal_is_refused() {
    let mut model = series_rl(json!([]));
    model.wires.retain(|w| w.id != "w7");
    let refusal = compile(&model, "general-simulator").expect_err("VR.n is unwired");
    assert!(refusal.to_string().contains("VR"), "{refusal}");
}

/// gsim-core#299: a voltage sensor pin on a net no card stamps is refused, as `phys2sig`'s `in`
/// already was (#144).
///
/// Both pins compile to `kind=phys2sig node=<net>`, so a pin on an island of unstamped terminals
/// reads a node the engine does not have: §9 names the net heuristically, the card comes out
/// `node=0`, and the sensor reports the reference rail however it was drawn. Until #299 the
/// refusal looked only at a `kind=` spec's `NetOrParam` fields, and a sensor has none -- its
/// cards come from `spec.sensor` -- so it skipped both pins and this sheet compiled.
///
/// The sheet: `VR.p` is taken off the resistor and wired to a second voltage sensor's `p`, which
/// is an island of two unstamped terminals and nothing else. Every other terminal is left where
/// the working sheet has it, so the refusal is the only thing that changed.
#[test]
fn a_voltage_sensor_pin_on_a_net_nothing_stamps_is_refused() {
    let mut model = series_rl(json!([]));
    model.wires.retain(|w| w.id != "w6");
    let island: Value = json!([block(
        "VX",
        "sensor.voltage",
        "converter",
        "mixed",
        json!({})
    ),]);
    model
        .blocks
        .push(serde_json::from_value(island[0].clone()).unwrap());
    for w in [
        wire("w9", ("VR", "p"), ("VX", "p"), PE),
        wire("w10", ("VX", "n"), ("R1", "n"), PE),
    ] {
        model.wires.push(serde_json::from_value(w).unwrap());
    }
    let refusal = compile(&model, "general-simulator")
        .expect_err("a voltage sensor pin on a net nothing stamps must not compile");
    let message = refusal.to_string();
    assert!(
        message.contains("VR") || message.contains("VX"),
        "the refusal must name the sensor whose pin it is: {message}"
    );
    assert!(
        message.contains("no device stamps into that net"),
        "the refusal must be #144's, not some other failure: {message}"
    );
    assert!(message.contains("reference rail"), "{message}");
}

/// The shape #299's refusal must not catch: a voltage sensor measuring a node against the
/// reference rail, which is what most sheets draw.
///
/// The rail is a node the solver really has -- every terminal tied to ground sits on it -- so
/// `node=0` on that pin is a true reading rather than §9's heuristic. The declared-reference
/// exception itself lives in the caller and is tested once for every shape that reaches it
/// (`a_probe_deliberately_wired_to_ground_still_compiles`); what this test adds is that a
/// sensor pin now reaches that caller at all, and comes out the far side compiling.
#[test]
fn a_voltage_sensor_measuring_against_the_rail_still_compiles() {
    let mut model = series_rl(json!([]));
    for w in model.wires.iter_mut() {
        if w.id == "w7" {
            w.to.block = "gnd".to_string();
            w.to.port = "gnd".to_string();
        }
    }
    let out = compile(&model, "general-simulator").unwrap_or_else(|e| panic!("{e}"));
    assert!(
        out.netlist.contains("VR_n kind=phys2sig node=0"),
        "the pin on the rail reads node 0: {}",
        out.netlist
    );
}

/// With an engine at hand (`GSIM_SIMULATOR=/path/to/general-simulator`), the sensors read what
/// the circuit's own columns say: the current sensor equals the branch current `I(VIs)`, and the
/// voltage sensor equals `V(n_Is_n) - V(n_L1_p)`, both one step late, as every `phys2sig` is.
#[test]
fn the_engine_reads_the_sensors_as_the_circuit_says() {
    let Some(simulator) = std::env::var_os("GSIM_SIMULATOR") else {
        eprintln!("GSIM_SIMULATOR not set: the sensors were not run through an engine");
        return;
    };
    let out = compiled(&series_rl(json!([])));
    let dir = std::env::temp_dir().join(format!("gsim-core-266-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let deck = dir.join("sensed.cir");
    std::fs::write(&deck, &out.netlist).unwrap();
    let run = std::process::Command::new(simulator)
        .arg(&deck)
        .args(["--mode", "transient", "--tfinal", "5e-3", "--dt", "1e-6"])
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
    let col = |name: &str| {
        header
            .iter()
            .position(|h| *h == name)
            .unwrap_or_else(|| panic!("no column {name} in {header:?}"))
    };
    // Every column is a name a measurement may read, and every such name is a column.
    let columns: std::collections::BTreeSet<String> =
        header.iter().skip(1).map(|h| h.to_string()).collect();
    assert_eq!(columns, out.provenance.produced);
    let (i_branch, i_sensed) = (col("I(VIs)"), col("Is_i"));
    let (vp, vn, v_sensed) = (col("V(n_Is_n)"), col("V(n_L1_p)"), col("VR_v"));
    let rows: Vec<Vec<f64>> = lines
        .map(|l| l.split(',').map(|x| x.parse().unwrap()).collect())
        .collect();
    assert!(rows.len() > 1000, "{} rows", rows.len());
    let mut worst = (0.0f64, 0.0f64);
    for pair in rows.windows(2) {
        let (before, now) = (&pair[0], &pair[1]);
        worst.0 = worst.0.max((now[i_sensed] - before[i_branch]).abs());
        worst.1 = worst
            .1
            .max((now[v_sensed] - (before[vp] - before[vn])).abs());
    }
    assert!(worst.0 < 1e-9, "current sensor off by {} A", worst.0);
    assert!(worst.1 < 1e-9, "voltage sensor off by {} V", worst.1);
}
