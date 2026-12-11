//! gsim-core#243: a signal reaches the circuit through a signal-controlled source, and that
//! source compiles to the one form the engine accepts.
//!
//! `general-simulator` lets a signal set a source in exactly one way: a `V`/`I` card whose value
//! is a bare symbol naming a declared `kind=sig2phys` block of the matching domain. Until this
//! change no component compiled to that form. The only converter a sheet could draw,
//! `converter.sig2phys`, is refused when wired onto a real node (#90), and the refusal's hint sent
//! the user to a gesture nothing offered.
//!
//! `source.voltage.signal` and `source.current.signal` are that form, drawn as the classic
//! three-port controlled source: `p`, `n`, and a signal input `u`. Each compiles to
//!
//! ```text
//! Vs n_Rload_p 0 Vs_u
//! Vs_u kind=sig2phys domain=voltage in=SIG
//! ```
//!
//! The end-to-end numbers -- a sine driving a resistor through each source, run by the real
//! engine -- are recorded in `docs/journal/2026-12.md`. This crate's CI has no engine, so what is
//! pinned here is the text the engine was run on.

use gsim_core::compile::capabilities::{capabilities, Emits};
use gsim_core::compile::library::catalog;
use gsim_core::compile::{compile, CardRole, CompileError, CompileOutput};
use gsim_core::document::{ConnectOptions, Endpoint, Model, ModelBuilder, NewBlockSpec, Paradigm};
use serde_json::{json, Value};

fn block(id: &str, r#type: &str, paradigm: &str, params: Value) -> Value {
    json!({
        "id": id, "type": r#type, "paradigm": paradigm, "domain": "mixed",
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

fn sheet(blocks: Vec<Value>, wires: Vec<Value>) -> Model {
    serde_json::from_value(json!({
        "id": "m", "name": "m", "grid": 10, "params": [],
        "blocks": blocks, "wires": wires, "lines": [], "nets": [],
        "simulation": {}, "metadata": {}
    }))
    .expect("the sheet is a model")
}

/// A sine of amplitude `va` at 50 Hz driving a 10 ohm load through a source of `type`, whose
/// block id is `id`. The sheet the end-to-end run in the journal compiled.
fn sine_into_a_resistor(r#type: &str, id: &str, va: f64) -> Model {
    sheet(
        vec![
            block(
                "SIG",
                "source.sinwave",
                "signal-flow",
                json!({"va": va, "freq": 50}),
            ),
            block(id, r#type, "converter", json!({})),
            block(
                "Rload",
                "passive.resistor",
                "physical-network",
                json!({"R": 10}),
            ),
            block("gnd", "routing.ground", "physical-network", json!({})),
        ],
        vec![
            wire("w1", ("SIG", "out"), (id, "u"), "signal"),
            wire("w2", (id, "p"), ("Rload", "p"), "physical-electrical"),
            wire("w3", ("Rload", "n"), ("gnd", "gnd"), "physical-electrical"),
            wire("w4", (id, "n"), ("gnd", "gnd"), "physical-electrical"),
        ],
    )
}

fn compiled(model: &Model) -> CompileOutput {
    compile(model, "general-simulator").unwrap_or_else(|e| panic!("refused: {e}"))
}

/// The netlist without its two generated header comments, which carry the crate version.
fn body(netlist: &str) -> Vec<&str> {
    netlist
        .lines()
        .filter(|l| !l.starts_with('*') && !l.trim().is_empty())
        .collect()
}

// -- the catalogue ------------------------------------------------------------------------------

#[test]
fn both_sources_are_in_the_catalogue_as_three_port_converters() {
    let catalog = catalog();
    for id in ["source.voltage.signal", "source.current.signal"] {
        let entry = catalog
            .components
            .iter()
            .find(|e| e.component.id == id)
            .unwrap_or_else(|| panic!("{id} is not in the catalogue"));
        assert!(entry.compilable, "{id} is not compilable");
        assert_eq!(entry.component.compiles_to.as_deref(), Some(id));
        // A converter, because it is the paradigm boundary: its `u` takes a signal-flow wire
        // directly, which a physical-network block's signal port does not (see below).
        assert_eq!(entry.component.paradigm.as_deref(), Some("converter"));

        let tiers = entry.component.presentation["fidelities"]
            .as_array()
            .expect("fidelities");
        assert_eq!(tiers.len(), 1, "{id}: one tier, ideal");
        let tier = &tiers[0];
        let ports: Vec<(String, String)> = tier["ports"]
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
                ("u".to_string(), "signal".to_string()),
                ("p".to_string(), "physical-electrical".to_string()),
                ("n".to_string(), "physical-electrical".to_string()),
            ],
            "{id}"
        );
        // The editor's block-metadata schema has no `doc` on a port, so the tier's `doc` is
        // where each port is documented. Hold it to naming all three.
        let doc = tier["doc"].as_str().expect("doc");
        for port in ["p (+)", "n (-)", " u "] {
            assert!(
                doc.contains(port),
                "{id}: doc does not describe {port:?}: {doc}"
            );
        }
    }
}

#[test]
fn the_manifest_declares_the_element_and_its_sig2phys_and_no_parameter() {
    let caps = capabilities();
    for (id, letter) in [
        ("source.voltage.signal", 'V'),
        ("source.current.signal", 'I'),
    ] {
        let t = caps
            .types
            .iter()
            .find(|t| t.r#type == id)
            .unwrap_or_else(|| panic!("{id} not in the manifest"));
        match &t.emits {
            Emits::ElementAndBlock { letter: l, kind } => {
                assert_eq!(*l, letter, "{id}");
                assert_eq!(kind, "sig2phys", "{id}");
            }
            other => panic!("{id}: emits {other:?}"),
        }
        assert_eq!(t.node_ports, ["p", "n"], "{id}");
        assert!(
            t.params.is_empty(),
            "{id}: the value is wired, not typed: {:?}",
            t.params
        );
    }
}

// -- what it compiles to ------------------------------------------------------------------------

#[test]
fn a_signal_controlled_voltage_source_compiles_to_a_block_driven_v_card() {
    let out = compiled(&sine_into_a_resistor("source.voltage.signal", "Vs", 5.0));
    assert_eq!(
        body(&out.netlist),
        [
            "Vs n_Rload_p 0 Vs_u",
            "Rload n_Rload_p 0 10",
            "SIG kind=sinwave va=5 freq=50",
            "Vs_u kind=sig2phys domain=voltage in=SIG",
        ],
        "{}",
        out.netlist
    );
}

#[test]
fn a_signal_controlled_current_source_compiles_to_a_block_driven_i_card() {
    let out = compiled(&sine_into_a_resistor("source.current.signal", "Is", 2.0));
    assert_eq!(
        body(&out.netlist),
        [
            // The net is named after the lowest-sorting port on it, `Is.p` here.
            "Is n_Is_p 0 Is_u",
            "Rload n_Is_p 0 10",
            "SIG kind=sinwave va=2 freq=50",
            "Is_u kind=sig2phys domain=current in=SIG",
        ],
        "{}",
        out.netlist
    );
}

#[test]
fn an_id_without_the_device_letter_gets_it_and_the_companion_follows() {
    // `element_name` prefixes the letter; the companion is named from the element name, so the
    // value on the card and the companion's own name are the same token.
    let out = compiled(&sine_into_a_resistor("source.voltage.signal", "drive", 1.0));
    let lines = body(&out.netlist);
    assert!(lines.contains(&"Vdrive n_Rload_p 0 Vdrive_u"), "{lines:?}");
    assert!(
        lines.contains(&"Vdrive_u kind=sig2phys domain=voltage in=SIG"),
        "{lines:?}"
    );
}

#[test]
fn both_emitted_names_map_back_to_the_block() {
    let out = compiled(&sine_into_a_resistor("source.voltage.signal", "Vs", 5.0));
    let entry = |name: &str| {
        out.provenance
            .elements
            .iter()
            .find(|e| e.element == name)
            .unwrap_or_else(|| panic!("'{name}' is not in {:?}", out.provenance.elements))
    };
    let element = entry("Vs");
    assert_eq!(element.blocks, ["Vs"]);
    assert_eq!(element.role, CardRole::Element);

    let companion = entry("Vs_u");
    assert_eq!(companion.blocks, ["Vs"]);
    assert_eq!(
        companion.role,
        CardRole::Part {
            suffix: "u".to_string()
        }
    );
    assert_eq!(
        serde_json::to_value(companion).unwrap(),
        json!({"element": "Vs_u", "blocks": ["Vs"], "role": "part", "suffix": "u"})
    );

    // Every name the netlist declares is in the map: the first token of each card.
    for line in body(&out.netlist) {
        let name = line.split_whitespace().next().unwrap();
        assert!(
            out.provenance.blocks_of(name).is_some(),
            "'{name}' is emitted and not mapped"
        );
    }
}

#[test]
fn a_block_already_called_like_the_companion_is_refused() {
    // The companion's name is derived, so a user can collide with it. Refused by name like
    // every other collision rather than left to the engine to resolve one way or the other.
    let mut model = sine_into_a_resistor("source.voltage.signal", "Vs", 5.0);
    let mut extra: Model = sheet(
        vec![block(
            "Vs_u",
            "control.gain",
            "signal-flow",
            json!({"k": 1}),
        )],
        vec![wire("w9", ("SIG", "out"), ("Vs_u", "in"), "signal")],
    );
    model.blocks.append(&mut extra.blocks);
    model.wires.append(&mut extra.wires);
    match compile(&model, "general-simulator") {
        Err(CompileError::DuplicateName(collision)) => {
            assert_eq!(collision.name, "Vs_u");
        }
        other => panic!("expected DuplicateName, got {other:?}"),
    }
}

#[test]
fn an_unwired_signal_input_is_refused() {
    let mut model = sine_into_a_resistor("source.voltage.signal", "Vs", 5.0);
    model.wires.retain(|w| w.id != "w1");
    match compile(&model, "general-simulator") {
        Err(CompileError::UnconnectedRef { block, port }) => {
            assert_eq!((block.as_str(), port.as_str()), ("Vs", "u"));
        }
        other => panic!("expected UnconnectedRef, got {other:?}"),
    }
}

// -- drawing it ---------------------------------------------------------------------------------

#[test]
fn a_signal_flow_block_wires_straight_into_the_input() {
    // The reason the paradigm is `converter`. A physical-network block's signal port (an ideal
    // switch's `g`) refuses a wire from a signal-flow block as cross-paradigm, which is why a
    // gate needs a `converter.sig2phys` in front of it. The source *is* the conversion, so the
    // signal goes in directly, and so does the electrical side.
    let mut b = ModelBuilder::new("m", "Controlled source", 10);
    let mut add = |id: &str, t: &str, paradigm: Paradigm, params: Value| {
        b.add_block(NewBlockSpec {
            r#type: t.to_string(),
            paradigm,
            domain: "mixed".to_string(),
            id: Some(id.to_string()),
            params: params.as_object().cloned().unwrap_or_default(),
            ..Default::default()
        })
        .unwrap_or_else(|e| panic!("adding {id}: {e}"));
    };
    add(
        "SIG",
        "source.sinwave",
        Paradigm::SignalFlow,
        json!({"va": 1, "freq": 50}),
    );
    add(
        "Vs",
        "source.voltage.signal",
        Paradigm::Converter,
        json!({}),
    );
    add(
        "Rload",
        "passive.resistor",
        Paradigm::PhysicalNetwork,
        json!({"R": 10}),
    );
    add(
        "gnd",
        "routing.ground",
        Paradigm::PhysicalNetwork,
        json!({}),
    );
    for (from, to, kind) in [
        (("SIG", "out"), ("Vs", "u"), "signal"),
        (("Vs", "p"), ("Rload", "p"), "physical-electrical"),
        (("Rload", "n"), ("gnd", "gnd"), "physical-electrical"),
        (("Vs", "n"), ("gnd", "gnd"), "physical-electrical"),
    ] {
        b.connect(
            Endpoint::new(from.0, from.1),
            Endpoint::new(to.0, to.1),
            kind,
            ConnectOptions::default(),
        )
        .unwrap_or_else(|e| panic!("{from:?} -> {to:?}: {e}"));
    }
    let out = compiled(&b.into_model());
    assert!(
        out.netlist
            .contains("Vs_u kind=sig2phys domain=voltage in=SIG"),
        "{}",
        out.netlist
    );
}

// -- the converter it replaces ------------------------------------------------------------------

#[test]
fn a_converter_wired_into_a_node_is_pointed_at_the_sources() {
    // #90's refusal is unchanged; what changed is that the hint now names something a user can
    // draw. Before, it said to reference the converter "as a source value", which no
    // component offered.
    let model = sheet(
        vec![
            block(
                "SIG",
                "source.sinwave",
                "signal-flow",
                json!({"va": 1, "freq": 50}),
            ),
            block(
                "DRV",
                "converter.sig2phys",
                "converter",
                json!({"domain": "voltage"}),
            ),
            block(
                "Rload",
                "passive.resistor",
                "physical-network",
                json!({"R": 10}),
            ),
            block("gnd", "routing.ground", "physical-network", json!({})),
        ],
        vec![
            wire("w1", ("SIG", "out"), ("DRV", "in"), "signal"),
            wire("w2", ("DRV", "out"), ("Rload", "p"), "physical-electrical"),
            wire("w3", ("Rload", "n"), ("gnd", "gnd"), "physical-electrical"),
        ],
    );
    let err = compile(&model, "general-simulator").expect_err("a net nothing drives");
    assert!(
        matches!(err, CompileError::Sig2PhysDrivesANode { .. }),
        "{err:?}"
    );
    let hint = err.hint().expect("a hint");
    assert!(hint.contains("source.voltage.signal"), "{hint}");
    assert!(hint.contains("source.current.signal"), "{hint}");
    assert!(hint.contains("'DRV'"), "{hint}");
}
