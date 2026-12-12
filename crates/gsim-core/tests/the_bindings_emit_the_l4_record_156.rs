//! The L4 record this crate produces is the record `docs/contract/fixtures/` recorded (#156).
//!
//! Both bindings build their diagnostic from `gsim_core::diagnostic`, so testing it here tests
//! both: `gsim-py` and `gsim-wasm` each have one test that their own path hands back exactly
//! what this type serialises, and the shape itself is pinned down here, against the same bytes
//! a consumer in another repository tests against.
//!
//! # What is compared
//!
//! The `build` and `compile` fixtures are **this producer's own bytes**: each one is generated
//! from a real refusal (or, for the producer-less `retired-param`, from the variant built
//! directly) and compared whole, `message` and `hint` included (gsim-core#162). A consumer still
//! parses neither (contract rule 1), and rewording one is still not a breaking change; it is a
//! regeneration here:
//!
//! ```text
//! GSIM_REGENERATE_FIXTURES=1 cargo test -p gsim-core --test the_bindings_emit_the_l4_record_156
//! ```
//!
//! A fixture written by hand was how `compile-underivable-define.json` came to describe a
//! refusal this compiler cannot produce (a define bound to a block parameter, which is
//! `bad-code-build`); a generated one cannot drift that way.

use gsim_core::compile::{compile, CompileError, RetiredValue};
use gsim_core::contract::{ComponentContract, ContractRegistry};
use gsim_core::diagnostic::{Diagnostic, Severity, Stage, RECORD};
use gsim_core::document::{
    BuilderError, ConnectOptions, Endpoint, GsimSchDocument, Model, ModelBuilder, NewBlockSpec,
    Paradigm,
};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/contract/fixtures")
        .canonicalize()
        .expect("docs/contract/fixtures is where the contract keeps its recorded bytes")
}

fn fixture(name: &str) -> Value {
    let path = fixtures_dir().join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("reading {path:?}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path:?} is not JSON: {e}"))
}

/// The produced record is the fixture, byte for byte as JSON; with `GSIM_REGENERATE_FIXTURES=1`
/// it becomes the fixture instead.
fn produces_the_fixture(produced: &Diagnostic, name: &str) {
    let produced = serde_json::to_value(produced).unwrap();
    assert_eq!(produced["record"], json!(RECORD));
    assert!(
        produced["message"].as_str().is_some_and(|m| !m.is_empty()),
        "a record without a message leaves a person nothing to read: {produced}"
    );
    if std::env::var_os("GSIM_REGENERATE_FIXTURES").is_some() {
        let path = fixtures_dir().join(name);
        std::fs::write(&path, render(&produced))
            .unwrap_or_else(|e| panic!("writing {path:?}: {e}"));
        return;
    }
    assert_eq!(
        produced,
        fixture(name),
        "{name} is not what this producer emits. If the change is meant, regenerate it with\n  \
         GSIM_REGENERATE_FIXTURES=1 cargo test -p gsim-core --test the_bindings_emit_the_l4_record_156\n\
         and say in the change which consumers re-copy it"
    );
}

/// A fixture's layout: one top-level key per line, each value on that line, which is how the
/// hand-written ones were laid out and keeps a diff to the field that moved.
fn render(record: &Value) -> String {
    fn inline(v: &Value) -> String {
        match v {
            Value::Object(m) => format!(
                "{{ {} }}",
                m.iter()
                    .map(|(k, v)| format!("{}: {}", json!(k), inline(v)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Value::Array(a) => format!("[{}]", a.iter().map(inline).collect::<Vec<_>>().join(", ")),
            other => other.to_string(),
        }
    }
    let Value::Object(top) = record else {
        panic!("a record is an object: {record}")
    };
    // The contract's own order (`l4-diagnostics.md`, "The record"); a `Value` keeps none.
    const ORDER: [&str; 9] = [
        "record", "stage", "code", "severity", "where", "when", "fields", "message", "hint",
    ];
    assert!(
        top.keys().all(|k| ORDER.contains(&k.as_str())),
        "a top-level key the contract does not list: {record}"
    );
    let lines: Vec<String> = ORDER
        .iter()
        .filter_map(|k| {
            top.get(*k)
                .map(|v| format!("  {}: {}", json!(k), inline(v)))
        })
        .collect();
    format!("{{\n{}\n}}\n", lines.join(",\n"))
}

// ---------------------------------------------------------------------------------------------
// The type carries the whole contract, not a near miss
// ---------------------------------------------------------------------------------------------

#[test]
fn every_recorded_fixture_round_trips_through_the_diagnostic_type() {
    let mut seen = 0;
    for entry in std::fs::read_dir(fixtures_dir()).expect("the fixtures directory opens") {
        let path = entry.expect("a readable directory entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let recorded: Value = serde_json::from_str(
            &std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("reading {path:?}: {e}")),
        )
        .unwrap_or_else(|e| panic!("{path:?} is not JSON: {e}"));
        let parsed: Diagnostic = serde_json::from_value(recorded.clone())
            .unwrap_or_else(|e| panic!("{path:?} does not parse as a Diagnostic: {e}"));
        assert_eq!(
            serde_json::to_value(&parsed).unwrap(),
            recorded,
            "{path:?} does not survive a round trip through the type — a field is being \
             dropped or renamed, which means a reader built on this type cannot read the \
             contract's own examples"
        );
        seen += 1;
    }
    assert!(seen >= 7, "only {seen} fixtures were read");
}

/// Rule 4: a code from a newer producer must render, not crash.
#[test]
fn a_code_this_version_has_never_heard_of_still_reads() {
    let recorded = fixture("unknown-code-from-a-newer-producer.json");
    let parsed: Diagnostic =
        serde_json::from_value(recorded).expect("an unknown code is still a diagnostic");
    assert_eq!(parsed.code, "a-code-this-consumer-has-never-heard-of");
    assert!(!parsed.message.is_empty());
    // The fields it does not understand survive, so a consumer can show them rather than
    // discard what it cannot name.
    assert_eq!(parsed.fields["nested"], json!({"is": "fine"}));
    assert_eq!(parsed.severity, Severity::Warning);
    assert_eq!(parsed.stage, Stage::Solve);
}

// ---------------------------------------------------------------------------------------------
// A real refusal produces the recorded record
// ---------------------------------------------------------------------------------------------

/// `build-port-kind-mismatch.json`, produced by wiring the sheet it describes.
#[test]
fn a_refused_connection_produces_the_recorded_build_record() {
    // `sum1`'s ports are declared by a contract, which is what upgrades the check from the
    // block-wide `domain` approximation to the per-port rule the fixture describes.
    let sum: ComponentContract = serde_json::from_value(json!({
        "name": "control.sum",
        "label": "Sum",
        "parameters": [],
        "ports": [
            {"id": "in1", "side": "left", "kind": "signal", "direction": "in"},
            {"id": "in2", "side": "left", "kind": "signal", "direction": "in"},
            {"id": "out", "side": "right", "kind": "signal", "direction": "out"}
        ],
        "geometry": {"bbox": [40, 30], "primitives": []}
    }))
    .expect("the contract parses");
    let mut registry = ContractRegistry::new();
    registry.register("control.sum", sum);
    let mut builder = ModelBuilder::new("m", "A port kind mismatch", 10).with_contracts(registry);

    for (id, r#type) in [("src1", "signal.step"), ("sum1", "control.sum")] {
        builder
            .add_block(NewBlockSpec {
                r#type: r#type.to_string(),
                paradigm: Paradigm::SignalFlow,
                domain: "signal".to_string(),
                id: Some(id.to_string()),
                ..Default::default()
            })
            .expect("the block is added");
    }

    let refusal = builder
        .connect(
            Endpoint::new("src1", "out"),
            Endpoint::new("sum1", "in2"),
            "physical-electrical",
            ConnectOptions::default(),
        )
        .expect_err("a physical-electrical wire cannot land on a signal port");
    assert!(
        matches!(refusal, BuilderError::PortIncompatible(_)),
        "refused for the wrong reason: {refusal}"
    );

    produces_the_fixture(
        &Diagnostic::from_builder_error(&refusal),
        "build-port-kind-mismatch.json",
    );
}

/// `compile-pid-integral-time-zero.json`, produced by compiling the sheet it describes
/// (gsim-core#127).
#[test]
fn an_ideal_pid_with_no_integral_time_produces_the_recorded_compile_record() {
    let model = pid_sheet_with_an_ideal_integral_time_of_zero();
    let refusal = compile(&model, "general-simulator")
        .expect_err("an infinite integral gain is refused rather than given a reading");
    assert!(
        matches!(refusal, CompileError::PidIntegralTimeZero { .. }),
        "refused for the wrong reason: {refusal}"
    );

    produces_the_fixture(
        &Diagnostic::from_compile_error(&refusal),
        "compile-pid-integral-time-zero.json",
    );
}

/// `compile-retired-param.json` still has the shape this crate maps the error to.
///
/// Built from the error directly rather than by compiling a sheet: since gsim-core#127 both of
/// a PID's forms compile, `spec::RETIRED_PARAMS` is empty, and no sheet can provoke this
/// refusal. The fixture and the code are kept deliberately as the place the next retired
/// parameter goes (gsim-core#185), so the fixture illustrates a shape; this pins that the
/// mapping and those bytes still agree.
#[test]
fn the_retired_parameter_record_still_maps_to_its_recorded_shape() {
    let refusal = CompileError::RetiredParam(Box::new(RetiredValue {
        block: "pid1".to_string(),
        type_name: "control.pid".to_string(),
        param: "form".to_string(),
        value: "ideal".to_string(),
        supported: vec!["parallel".to_string()],
    }));
    produces_the_fixture(
        &Diagnostic::from_compile_error(&refusal),
        "compile-retired-param.json",
    );
}

/// `compile-underivable-define.json`, produced by compiling the sheet it describes: a C block
/// whose build plan derives `L_F` from a sheet parameter `L_f` the sheet does not declare. The
/// record names the block (gsim-core#161) and lists what the sheet does declare.
#[test]
fn an_underivable_define_produces_the_recorded_compile_record() {
    let model = sheet_whose_define_names_an_undeclared_parameter();
    let refusal = compile(&model, "general-simulator")
        .expect_err("a define with no parameter behind it is refused rather than omitted");
    assert!(
        matches!(refusal, CompileError::UnderivableDefine { .. }),
        "refused for the wrong reason: {refusal}"
    );
    produces_the_fixture(
        &Diagnostic::from_compile_error(&refusal),
        "compile-underivable-define.json",
    );
}

/// Generic by construction (`AGENTS.md` invariant 8): an LC filter's two values on the sheet,
/// and a controller whose plan asks for the inductance under a misspelt name.
fn sheet_whose_define_names_an_undeclared_parameter() -> Model {
    let doc = json!({
      "schema_version": 2,
      "model": {
        "id": "top", "name": "A define with no parameter behind it", "grid": 10,
        "params": [{ "name": "L_out", "value": 1e-4 }, { "name": "C_out", "value": 1e-5 }],
        "code_build": {
          "defines": [{ "name": "L_F", "from": "L_f" }],
          "steps": [{ "id": "ctrl", "kind": "shared-library", "lang": "c",
                      "sources": ["code/ctrl.c"] }]
        },
        "blocks": [
          { "id": "ref", "type": "source.const", "paradigm": "signal-flow",
            "domain": "signal", "position": [0, 0], "params": { "value": 1.0 } },
          { "id": "ctrl1", "type": "extensibility.cscript", "paradigm": "signal-flow",
            "domain": "signal", "position": [100, 0],
            "params": { "lib": "build/ctrl", "input_names": ["e"], "output_names": ["d"] },
            "source": "code/ctrl.c", "build": "ctrl" }
        ],
        "wires": [
          { "id": "w1", "kind": "signal", "net": "",
            "from": { "block": "ref", "port": "out" }, "to": { "block": "ctrl1", "port": "in0" } }
        ]
      }
    });
    GsimSchDocument::from_json(&doc.to_string())
        .expect("the sheet parses")
        .model
}

// ---------------------------------------------------------------------------------------------
// Every variant has a code, and the two bindings cannot disagree about it
// ---------------------------------------------------------------------------------------------

/// The vocabulary is generated from the code by `codes_json_is_generated_206.rs`, which is
/// what proves *every* variant maps to a declared code. This is the part a Rust test can hold:
/// a code is never empty, never `unknown`, and is spelled the way the contract spells a code.
#[test]
fn a_code_is_always_a_real_code() {
    let samples: Vec<Diagnostic> = vec![
        Diagnostic::from_builder_error(&BuilderError::DuplicateId("r1".to_string())),
        Diagnostic::from_builder_error(&BuilderError::UnknownBlock("ghost".to_string())),
        Diagnostic::from_compile_error(&CompileError::UnknownTarget("ngspice".to_string())),
        Diagnostic::from_compile_error(&CompileError::FloatingPort {
            block: "r1".to_string(),
            port: "p".to_string(),
        }),
    ];
    for d in samples {
        assert_ne!(d.code, "unknown", "a fallback code is not a code");
        assert!(
            !d.code.is_empty()
                && d.code
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
            "a code is kebab-case and stable: {:?}",
            d.code
        );
        assert_eq!(d.severity, Severity::Error);
        assert_eq!(d.record, RECORD);
    }
}

fn pid_sheet_with_an_ideal_integral_time_of_zero() -> Model {
    let mut params = Map::new();
    for (name, value) in [
        ("kp", json!(1)),
        ("ti", json!(0)),
        ("td", json!(0)),
        ("n", json!(100)),
        ("clamp_lo", json!(-10)),
        ("clamp_hi", json!(10)),
        ("form", json!("ideal")),
    ] {
        params.insert(name.to_string(), value);
    }
    let mut builder = ModelBuilder::new("m", "Ti = 0 is refused", 10);
    builder
        .add_block(NewBlockSpec {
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
        .expect("the source is added");
    builder
        .add_block(NewBlockSpec {
            r#type: "control.pid".to_string(),
            paradigm: Paradigm::SignalFlow,
            domain: "signal".to_string(),
            id: Some("pid1".to_string()),
            params,
            ..Default::default()
        })
        .expect("the pid is added");
    builder
        .connect(
            Endpoint::new("src1", "out"),
            Endpoint::new("pid1", "in"),
            "signal",
            ConnectOptions::default(),
        )
        .expect("the sheet wires up");
    builder.into_model()
}

/// A bus member no declared type has: the case an editor has to be able to outline, so the
/// record names the block the name was typed on.
///
/// The three bus blocks resolve in the compile layer and reach no netlist, so this refusal is
/// the only thing a consumer ever sees about them going wrong — which is why it is recorded as
/// bytes rather than described.
#[test]
fn an_undeclared_bus_member_produces_the_recorded_compile_record() {
    let model = bus_sheet_selecting_a_member_that_does_not_exist();
    let refusal = compile(&model, "general-simulator")
        .expect_err("a selector naming a member the declared type does not have is refused");
    assert!(
        matches!(refusal, CompileError::UnknownBusMember(_)),
        "refused for the wrong reason: {refusal}"
    );

    produces_the_fixture(
        &Diagnostic::from_compile_error(&refusal),
        "compile-unknown-bus-member.json",
    );
}

fn bus_sheet_selecting_a_member_that_does_not_exist() -> Model {
    let mut b = ModelBuilder::new("m", "A bus with a mistyped member", 10);
    b.declare_bus_type("meas", ["v_out", "i_l"]).unwrap();
    for (id, type_name, params) in [
        ("v_sense", "source.const", json!({"value": 1.0})),
        ("i_sense", "source.const", json!({"value": 1.0})),
        ("bundle", "routing.bus_creator", json!({"bus_type": "meas"})),
        (
            "taps",
            "routing.bus_selector",
            json!({"bus_type": "meas", "select": ["v_out", "i_1"]}),
        ),
    ] {
        b.add_block(NewBlockSpec {
            r#type: type_name.to_string(),
            paradigm: if type_name.starts_with("routing.") {
                Paradigm::Routing
            } else {
                Paradigm::SignalFlow
            },
            domain: "signal".to_string(),
            id: Some(id.to_string()),
            params: params.as_object().cloned().unwrap_or_default(),
            ..Default::default()
        })
        .unwrap();
    }
    for (from, to, kind) in [
        (("v_sense", "out"), ("bundle", "in0"), "signal"),
        (("i_sense", "out"), ("bundle", "in1"), "signal"),
        (("bundle", "out"), ("taps", "in"), "signal-bus"),
    ] {
        b.connect(
            Endpoint::new(from.0, from.1),
            Endpoint::new(to.0, to.1),
            kind,
            ConnectOptions::default(),
        )
        .unwrap();
    }
    b.into_model()
}

/// A measurement of a signal the deck does not produce (#254): the record names the
/// measurement, the field and the signal, and lists the nearest produced names so a front end
/// can offer them. A measurement is no block, so the record has no `where`.
#[test]
fn a_measurement_of_a_missing_signal_produces_the_recorded_compile_record() {
    let model = rc_measured_at_the_ground();
    let refusal = compile(&model, "general-simulator").expect_err("V(n_C1_n) is the ground");
    assert!(
        matches!(refusal, CompileError::UnknownMeasuredSignal { .. }),
        "refused for the wrong reason: {refusal}"
    );
    produces_the_fixture(
        &Diagnostic::from_compile_error(&refusal),
        "compile-unknown-measured-signal.json",
    );
}

/// #265: the same measurement typed as a line in the editor's text view. The same code and
/// fields, plus the column of the signal and the field it is in.
#[test]
fn a_measurement_line_of_a_missing_signal_produces_the_recorded_record() {
    let produced =
        gsim_core::compile::produced_signals(&rc_measured_at_the_ground(), "general-simulator")
            .expect("the circuit compiles")
            .into_iter()
            .collect();
    let refusal =
        gsim_core::measurements::from_text("Vout_rms type=rms out=V(n_C1_n)", Some(&produced))
            .expect_err("V(n_C1_n) is the ground");
    produces_the_fixture(
        &Diagnostic::from_measurement_text(&refusal),
        "compile-measurement-line-unknown-signal.json",
    );
}

/// An RC whose one measurement reads the ground net, which no column holds.
fn rc_measured_at_the_ground() -> Model {
    let mut b = ModelBuilder::new("m", "An RC measured at the wrong node", 10);
    for (id, type_name, params) in [
        ("Vin", "source.voltage.dc", json!({"V": 5.0})),
        ("R1", "passive.resistor", json!({"R": 1000.0})),
        ("C1", "passive.capacitor", json!({"C": 1e-6})),
        ("gnd", "routing.ground", json!({})),
    ] {
        b.add_block(NewBlockSpec {
            r#type: type_name.to_string(),
            paradigm: Paradigm::PhysicalNetwork,
            domain: "physical-electrical".to_string(),
            id: Some(id.to_string()),
            params: params.as_object().unwrap().clone(),
            ..Default::default()
        })
        .expect("the block is added");
    }
    for (a, z) in [
        (("Vin", "p"), ("R1", "p")),
        (("R1", "n"), ("C1", "p")),
        (("C1", "n"), ("gnd", "gnd")),
        (("Vin", "n"), ("gnd", "gnd")),
    ] {
        b.connect(
            Endpoint::new(a.0, a.1),
            Endpoint::new(z.0, z.1),
            "physical-electrical",
            ConnectOptions::default(),
        )
        .expect("the sheet wires up");
    }
    let mut model = b.into_model();
    model.simulation.insert(
        "measurements".to_string(),
        json!([{"name": "Vout_rms", "type": "rms", "out": "V(n_C1_n)"}]),
    );
    model
}
