//! gsim-core#254: a sheet declares its measurements in `simulation.measurements`, the compiler
//! writes them as `kind=measure` cards after the circuit, and a measurement of a signal the
//! netlist does not produce is refused with the closest names that it does produce.
//!
//! `crate::measurements`' own tests hold the entry grammar; these hold what only a whole
//! compile can: which names a deck produces, and where the cards land.

use gsim_core::compile::{compile, produced_signals, CompileError};
use gsim_core::document::{ConnectOptions, Endpoint, Model, ModelBuilder, NewBlockSpec, Paradigm};
use serde_json::{json, Value};

/// Every way a deck produces a name the engine writes a column for, and one way it does not:
/// a sine source, R, L and C (node voltages, and every element's current, #289); a constant
/// and a PWM with two outputs (signal blocks, an `outputs=` extra); a signal-controlled source
/// (its `kind=sig2phys` companion); and an ideal switch, whose `kind=ideal_switch` card is a
/// device and no column.
fn sheet() -> ModelBuilder {
    let mut b = ModelBuilder::new("meas", "Measured sheet", 10);
    let blocks: [(&str, &str, Paradigm, &str, Value); 11] = [
        (
            "Vac",
            "source.voltage.sin",
            Paradigm::PhysicalNetwork,
            "physical-electrical",
            json!({"VA": 1.0, "FREQ": 50.0}),
        ),
        (
            "R1",
            "passive.resistor",
            Paradigm::PhysicalNetwork,
            "physical-electrical",
            json!({"R": 1000.0}),
        ),
        (
            "L1",
            "passive.inductor",
            Paradigm::PhysicalNetwork,
            "physical-electrical",
            json!({"L": 0.01}),
        ),
        (
            "C1",
            "passive.capacitor",
            Paradigm::PhysicalNetwork,
            "physical-electrical",
            json!({"C": 1e-6}),
        ),
        (
            "gnd",
            "routing.ground",
            Paradigm::PhysicalNetwork,
            "physical-electrical",
            json!({}),
        ),
        (
            "K",
            "source.const",
            Paradigm::SignalFlow,
            "signal",
            json!({"value": 0.5}),
        ),
        (
            "PWM",
            "power.pwm1",
            Paradigm::SignalFlow,
            "signal",
            json!({"freq": 1000.0}),
        ),
        (
            "VG",
            "source.voltage.signal",
            Paradigm::Converter,
            "physical-electrical",
            json!({}),
        ),
        (
            "SW",
            "ideal.switch",
            Paradigm::PhysicalNetwork,
            "physical-electrical",
            json!({"r_on": 0.1, "body_g_on": 5.0, "body_g_off": 1e-9, "body_v_f": 0.6, "body_v_breakdown": -100.0, "body_g_breakdown": 0.0, "v_gs_th": 0.5}),
        ),
        (
            "Vs",
            "source.voltage.signal",
            Paradigm::Converter,
            "physical-electrical",
            json!({}),
        ),
        (
            "R2",
            "passive.resistor",
            Paradigm::PhysicalNetwork,
            "physical-electrical",
            json!({"R": 10.0}),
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
        .unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    let e = "physical-electrical";
    for (a, b_, kind) in [
        (("Vac", "p"), ("R1", "p"), e),
        (("R1", "n"), ("L1", "p"), e),
        (("L1", "n"), ("C1", "p"), e),
        (("C1", "n"), ("gnd", "gnd"), e),
        (("Vac", "n"), ("gnd", "gnd"), e),
        (("K", "out"), ("PWM", "in"), "signal"),
        (("PWM", "main"), ("VG", "u"), "signal"),
        (("VG", "p"), ("SW", "g"), e),
        (("VG", "n"), ("gnd", "gnd"), e),
        (("SW", "d"), ("C1", "p"), e),
        (("SW", "s"), ("gnd", "gnd"), e),
        (("K", "out"), ("Vs", "u"), "signal"),
        (("Vs", "p"), ("R2", "p"), e),
        (("R2", "n"), ("gnd", "gnd"), e),
        (("Vs", "n"), ("gnd", "gnd"), e),
    ] {
        b.connect(
            Endpoint::new(a.0, a.1),
            Endpoint::new(b_.0, b_.1),
            kind,
            ConnectOptions::default(),
        )
        .unwrap_or_else(|err| panic!("{a:?} -> {b_:?}: {err}"));
    }
    b
}

fn with_measurements(measurements: Value) -> Model {
    let mut model = sheet().into_model();
    model
        .simulation
        .insert("measurements".to_string(), measurements);
    model
}

#[test]
fn the_deck_produces_node_voltages_element_currents_and_signal_blocks_only() {
    let out = compile(&sheet().into_model(), "general-simulator").expect("the sheet compiles");
    let produced = &out.provenance.produced;
    for name in [
        "V(n_R1_p)",
        "I(Vac)",
        "I(L1)",
        "I(Vs)",
        // Every element's current since general-simulator#291 (#289).
        "I(R1)",
        "I(C1)",
        "I(R2)",
        "I(DSW)",
        "K",
        "PWM",
        "PWM_comp",
        "VG_u",
        "Vs_u",
    ] {
        assert!(
            produced.contains(name),
            "{name} missing from {produced:?}\n{}",
            out.netlist
        );
    }
    // A device's `kind=` card is no column: its current is its element card's.
    for name in ["SW", "DSW", "V(0)", "I(SW)"] {
        assert!(
            !produced.contains(name),
            "{name} should not be produced: {produced:?}"
        );
    }
}

/// #290: a net is a column only if the deck has a node for it, and every drawn net stays in the
/// map either way, so a front end finds the wire.
///
/// The case #290 was found on, a `converter.sig2phys`'s `out` on a switch gate, no longer
/// compiles (#287): this sheet's gate net is driven by `VG`, whose card stamps it. So the
/// statement is checked over every net rather than on that one.
#[test]
fn a_net_is_produced_exactly_when_the_deck_has_a_node_for_it() {
    let out = compile(&sheet().into_model(), "general-simulator").unwrap();
    let in_the_deck = |net: &str| out.netlist.split_whitespace().any(|token| token == net);
    let gate = out
        .provenance
        .nets
        .iter()
        .find(|n| n.ports.iter().any(|p| p.blocks == ["SW"] && p.port == "g"))
        .expect("the gate net is mapped");
    assert!(in_the_deck(&gate.net), "{}", out.netlist);
    for net in &out.provenance.nets {
        if net.net == "0" {
            continue;
        }
        assert_eq!(
            out.provenance.produced.contains(&format!("V({})", net.net)),
            in_the_deck(&net.net),
            "{}\n{}",
            net.net,
            out.netlist
        );
    }
}

#[test]
fn measurements_are_written_after_the_circuit_in_the_order_declared() {
    let out = compile(
        &with_measurements(json!([
            {"name": "Vc_rms", "type": "rms", "out": "V(n_C1_p)", "from": 0.02, "to": 0.04},
            {"name": "Iac", "type": "four", "out": "I(Vac)", "fundamental": 50, "harmonics": 5},
            {"name": "Duty", "type": "avg", "out": "PWM"},
        ])),
        "general-simulator",
    )
    .expect("the measurements name produced signals");
    let tail: Vec<&str> = out.netlist.lines().rev().take(3).collect();
    assert_eq!(
        tail,
        [
            "Duty kind=measure type=avg out=PWM",
            "Iac kind=measure type=four out=I(Vac) fundamental=50 harmonics=5",
            "Vc_rms kind=measure type=rms out=V(n_C1_p) from=0.02 to=0.04",
        ],
        "{}",
        out.netlist
    );
    assert!(out.netlist.ends_with('\n'));
}

#[test]
fn no_list_and_an_empty_list_leave_the_deck_as_it_was() {
    let plain = compile(&sheet().into_model(), "general-simulator")
        .unwrap()
        .netlist;
    let empty = compile(&with_measurements(json!([])), "general-simulator")
        .unwrap()
        .netlist;
    assert_eq!(plain, empty);
    assert!(!plain.contains("kind=measure"));
}

#[test]
fn a_signal_the_deck_does_not_produce_is_refused_with_the_nearest_ones() {
    let refusal = compile(
        &with_measurements(json!([
            {"name": "Vrms", "type": "rms", "out": "V(n_C1_P)"}
        ])),
        "general-simulator",
    )
    .expect_err("V(n_C1_P) is not V(n_C1_p): the engine matches names exactly");
    let CompileError::UnknownMeasuredSignal {
        measurement,
        field,
        signal,
        closest,
    } = &refusal
    else {
        panic!("refused for the wrong reason: {refusal}");
    };
    assert_eq!(
        (measurement.as_str(), field.as_str(), signal.as_str()),
        ("Vrms", "out", "V(n_C1_P)")
    );
    assert_eq!(
        closest.first().map(String::as_str),
        Some("V(n_C1_p)"),
        "{closest:?}"
    );
    let hint = refusal.hint().expect("a hint");
    assert!(hint.contains("'V(n_C1_p)'"), "{hint}");

    // A device's card is refused too, though a card of that name exists.
    let refusal = compile(
        &with_measurements(json!([{"name": "S", "type": "max", "out": "DSW"}])),
        "general-simulator",
    )
    .expect_err("a switch's kind= card is no column");
    assert!(
        matches!(refusal, CompileError::UnknownMeasuredSignal { .. }),
        "{refusal}"
    );
}

#[test]
fn a_malformed_entry_is_refused_naming_it() {
    let refusal = compile(
        &with_measurements(json!([{"name": "Vrms", "type": "rms"}])),
        "general-simulator",
    )
    .expect_err("an rms with no signal");
    assert_eq!(refusal.to_string(), "measurement 'Vrms' needs 'out'");
}

/// The produced names are exactly the engine's columns, checked against the engine when one is
/// at hand: `GSIM_SIMULATOR=/path/to/general-simulator`. Skipped otherwise (CI has no engine),
/// and says so rather than passing quietly.
#[test]
fn the_produced_names_are_the_engines_columns() {
    let Some(simulator) = std::env::var_os("GSIM_SIMULATOR") else {
        eprintln!("GSIM_SIMULATOR not set: the produced names were not compared with an engine");
        return;
    };
    let out = compile(&sheet().into_model(), "general-simulator").unwrap();
    let dir = std::env::temp_dir().join(format!("gsim-core-254-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let deck = dir.join("meas.cir");
    std::fs::write(&deck, &out.netlist).unwrap();
    let run = std::process::Command::new(simulator)
        .arg(&deck)
        .args(["--mode", "transient", "--tfinal", "1e-4", "--dt", "1e-6"])
        .output()
        .expect("the engine runs");
    std::fs::remove_dir_all(&dir).ok();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    let header = stdout.lines().next().expect("a header line");
    let columns: std::collections::BTreeSet<String> =
        header.split(',').skip(1).map(str::to_string).collect();
    assert_eq!(columns, out.provenance.produced, "\n{}", out.netlist);
    // And what the editor's signal picker reads (#265) is the same set.
    let picker = produced_signals(&sheet().into_model(), "general-simulator").unwrap();
    assert_eq!(
        picker
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>(),
        columns
    );
}

/// #265: the picker's names are the compile's, sorted, and a measurement that reads a name the
/// sheet does not produce, which is what an entry being typed does, does not hide them.
#[test]
fn the_picker_lists_what_the_deck_produces_whatever_the_measurements_say() {
    let produced = compile(&sheet().into_model(), "general-simulator")
        .unwrap()
        .provenance
        .produced;
    let broken = with_measurements(json!([{"name": "M", "type": "max", "out": "V(half_typ"}]));
    let picker = produced_signals(&broken, "general-simulator").unwrap();
    assert_eq!(picker, produced.into_iter().collect::<Vec<_>>());
}

/// #265: an entry, and the entry its line reads back as, compile to the same deck.
#[test]
fn an_entry_and_its_line_compile_to_the_same_deck() {
    let entries = json!([
        {"name": "Vrms", "type": "rms", "out": "V(n_C1_p)", "from": 2e-5, "to": 1e-4},
        {"name": "Fs", "type": "freq", "out": "PWM", "on": 0.6, "off": 0.4},
        {"name": "Four", "type": "four", "out": "I(Vac)", "fundamental": 5e4, "harmonics": 5},
    ]);
    let lines: Vec<String> = entries
        .as_array()
        .unwrap()
        .iter()
        .map(|e| gsim_core::measurements::to_text(e).unwrap())
        .collect();
    let produced = produced_signals(&sheet().into_model(), "general-simulator")
        .unwrap()
        .into_iter()
        .collect();
    let read_back: Vec<Value> = lines
        .iter()
        .map(|l| Value::Object(gsim_core::measurements::from_text(l, Some(&produced)).unwrap()))
        .collect();
    let deck = |m: Value| {
        compile(&with_measurements(m), "general-simulator")
            .unwrap()
            .netlist
    };
    assert_eq!(deck(entries), deck(Value::Array(read_back)), "{lines:?}");
}
