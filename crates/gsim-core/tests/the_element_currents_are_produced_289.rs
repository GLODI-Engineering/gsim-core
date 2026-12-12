//! gsim-core#289: since general-simulator#291 a transient run writes `I(<name>)` for every
//! resistor, capacitor, diode, ideal switch, current source and `G`/`F` source, not only for the
//! branch currents. So those are produced signals: the picker lists them and a measurement of
//! one compiles to a `kind=measure` card instead of being refused as `unknown-measured-signal`.

use gsim_core::compile::capabilities::capabilities;
use gsim_core::compile::{compile, produced_signals};
use gsim_core::document::{ConnectOptions, Endpoint, Model, ModelBuilder, NewBlockSpec, Paradigm};
use serde_json::{json, Value};

/// A buck: a DC source, an ideal switch driven by a PWM, a freewheeling diode, L, C and a load,
/// and a DC current source into the output so that an `I` card is on the sheet too.
fn buck() -> Model {
    let mut b = ModelBuilder::new("buck", "Buck", 10);
    let e = "physical-electrical";
    let blocks: [(&str, &str, Paradigm, &str, Value); 11] = [
        (
            "Vin",
            "source.voltage.dc",
            Paradigm::PhysicalNetwork,
            e,
            json!({"V": 12.0}),
        ),
        (
            "SW",
            "ideal.switch",
            Paradigm::PhysicalNetwork,
            e,
            json!({"r_on": 0.01, "body_g_on": 100.0, "body_g_off": 1e-6, "body_v_f": 0.5, "body_v_breakdown": -100.0, "body_g_breakdown": 0.0, "v_gs_th": 0.5}),
        ),
        (
            "D1",
            "ideal.diode",
            Paradigm::PhysicalNetwork,
            e,
            json!({"g_breakdown": 0.0, "v_breakdown": -100.0, "g_off": 1e-6, "v_f": 0.4, "g_on": 100.0}),
        ),
        (
            "L1",
            "passive.inductor",
            Paradigm::PhysicalNetwork,
            e,
            json!({"L": 1e-4}),
        ),
        (
            "C1",
            "passive.capacitor",
            Paradigm::PhysicalNetwork,
            e,
            json!({"C": 22e-6}),
        ),
        (
            "R1",
            "passive.resistor",
            Paradigm::PhysicalNetwork,
            e,
            json!({"R": 5.0}),
        ),
        (
            "Ib",
            "source.current.dc",
            Paradigm::PhysicalNetwork,
            e,
            json!({"I": 0.01}),
        ),
        (
            "gnd",
            "routing.ground",
            Paradigm::PhysicalNetwork,
            e,
            json!({}),
        ),
        (
            "K",
            "source.const",
            Paradigm::SignalFlow,
            "signal",
            json!({"value": 0.4}),
        ),
        (
            "PWM",
            "power.pwm1",
            Paradigm::SignalFlow,
            "signal",
            json!({"freq": 50000.0}),
        ),
        (
            "GATE",
            "converter.sig2phys",
            Paradigm::Converter,
            e,
            json!({"domain": "voltage"}),
        ),
    ];
    for (id, t, paradigm, domain, params) in blocks {
        b.add_block(NewBlockSpec {
            r#type: t.to_string(),
            paradigm,
            domain: domain.to_string(),
            id: Some(id.to_string()),
            params: params.as_object().unwrap().clone(),
            ..Default::default()
        })
        .unwrap_or_else(|err| panic!("{id}: {err}"));
    }
    for (a, b_, kind) in [
        (("Vin", "p"), ("SW", "d"), e),
        (("Vin", "n"), ("gnd", "gnd"), e),
        (("SW", "s"), ("L1", "p"), e),
        (("D1", "k"), ("L1", "p"), e),
        (("D1", "a"), ("gnd", "gnd"), e),
        (("L1", "n"), ("C1", "p"), e),
        (("C1", "n"), ("gnd", "gnd"), e),
        (("R1", "p"), ("C1", "p"), e),
        (("R1", "n"), ("gnd", "gnd"), e),
        (("Ib", "p"), ("gnd", "gnd"), e),
        (("Ib", "n"), ("C1", "p"), e),
        (("K", "out"), ("PWM", "in"), "signal"),
        (("PWM", "main"), ("GATE", "in"), "signal"),
        (("GATE", "out"), ("SW", "g"), e),
    ] {
        b.connect(
            Endpoint::new(a.0, a.1),
            Endpoint::new(b_.0, b_.1),
            kind,
            ConnectOptions::default(),
        )
        .unwrap_or_else(|err| panic!("{a:?} -> {b_:?}: {err}"));
    }
    b.into_model()
}

#[test]
fn a_sheet_with_r_c_a_diode_and_a_switch_lists_their_currents() {
    let model = buck();
    let out = compile(&model, "general-simulator").expect("the buck compiles");
    let picker = produced_signals(&model, "general-simulator").unwrap();
    for name in [
        "I(R1)", "I(C1)", "I(D1)", "I(DSW)", "I(Ib)", "I(Vin)", "I(L1)",
    ] {
        assert!(
            picker.iter().any(|p| p == name),
            "{name} missing from {picker:?}\n{}",
            out.netlist
        );
    }
    // A device's `kind=` card is still no column: the current is its element card's.
    for name in ["DSW", "SW", "I(SW)"] {
        assert!(
            !picker.iter().any(|p| p == name),
            "{name} should not be produced: {picker:?}"
        );
    }
}

#[test]
fn a_measurement_of_a_capacitor_current_compiles_to_a_measure_card() {
    let mut model = buck();
    model.simulation.insert(
        "measurements".to_string(),
        json!([
            {"name": "IC_RMS", "type": "rms", "out": "I(C1)", "from": 1.6e-3, "to": 2e-3},
            {"name": "ISW_RMS", "type": "rms", "out": "I(DSW)"},
        ]),
    );
    let out = compile(&model, "general-simulator").expect("I(C1) and I(DSW) are produced");
    let tail: Vec<&str> = out.netlist.lines().rev().take(2).collect();
    assert_eq!(
        tail,
        [
            "ISW_RMS kind=measure type=rms out=I(DSW)",
            "IC_RMS kind=measure type=rms out=I(C1) from=0.0016 to=0.002",
        ],
        "{}",
        out.netlist
    );
}

#[test]
fn the_capabilities_say_which_currents_and_from_which_engine() {
    let caps = serde_json::to_value(capabilities()).unwrap();
    let currents = &caps["element_currents"];
    assert_eq!(
        currents["letters"],
        json!(["V", "L", "E", "H", "R", "C", "D", "I", "G", "F"])
    );
    assert_eq!(currents["computed"], json!(["R", "C", "D", "I", "G", "F"]));
    assert_eq!(currents["since_engine"], "0.19.0");
}

/// The produced currents are exactly the engine's current columns, checked against the engine when one is
/// at hand: `GSIM_SIMULATOR=/path/to/general-simulator` (a build carrying general-simulator#291).
/// Skipped otherwise, and says so rather than passing quietly.
#[test]
fn the_produced_names_are_the_engines_columns() {
    let Some(simulator) = std::env::var_os("GSIM_SIMULATOR") else {
        eprintln!("GSIM_SIMULATOR not set: the produced names were not compared with an engine");
        return;
    };
    let out = compile(&buck(), "general-simulator").unwrap();
    let dir = std::env::temp_dir().join(format!("gsim-core-289-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let deck = dir.join("buck.cir");
    std::fs::write(&deck, &out.netlist).unwrap();
    let run = std::process::Command::new(simulator)
        .arg(&deck)
        .args(["--mode", "transient", "--tfinal", "1e-4", "--dt", "1e-7"])
        .output()
        .expect("the engine runs");
    std::fs::remove_dir_all(&dir).ok();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    // Only the currents are compared: the node voltages carry #290 (a gate net no card stamps
    // is listed but has no column), which is not this issue's.
    let currents = |names: &mut dyn Iterator<Item = &str>| -> std::collections::BTreeSet<String> {
        names
            .filter(|n| n.starts_with("I("))
            .map(str::to_string)
            .collect()
    };
    let columns = currents(
        &mut stdout
            .lines()
            .next()
            .expect("a header line")
            .split(',')
            .skip(1),
    );
    let produced = currents(&mut out.provenance.produced.iter().map(String::as_str));
    assert_eq!(columns, produced, "\n{}", out.netlist);
}
