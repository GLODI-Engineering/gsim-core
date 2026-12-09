//! The L4 record this crate produces is the record `docs/contract/fixtures/` recorded (#156).
//!
//! Both bindings build their diagnostic from `gsim_core::diagnostic`, so testing it here tests
//! both: `gsim-py` and `gsim-wasm` each have one test that their own path hands back exactly
//! what this type serialises, and the shape itself is pinned down here, against the same bytes
//! a consumer in another repository tests against.
//!
//! # What is compared, and what deliberately is not
//!
//! `stage`, `code`, `severity`, `where` and `fields` are compared exactly: they are the API
//! (contract rule 1). `message` and `hint` are prose for a person and are parsed by nobody, so a
//! fixture's wording is an example rather than a thing to reproduce — the fixtures were written
//! as a contract for consumers, not transcribed from this compiler's output. What is checked
//! about `message` is that it is there and non-empty, and (in the unit tests of
//! `gsim_core::diagnostic`) that it is the error's own `Display`.
//!
//! Where this producer cannot fill a field the fixture carries, the test names that field and
//! says why rather than relaxing the comparison, so the exemption has to be deleted on the day
//! the data arrives.

use gsim_core::compile::{compile, CompileError, RetiredValue};
use gsim_core::contract::{ComponentContract, ContractRegistry};
use gsim_core::diagnostic::{Diagnostic, Severity, Stage, RECORD};
use gsim_core::document::{
    BuilderError, ConnectOptions, Endpoint, Model, ModelBuilder, NewBlockSpec, Paradigm,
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

/// Compares the machine-readable half of a produced record against a recorded one.
///
/// `not_carried_here` names fields the fixture has and this producer does not, and `also_carries`
/// names fields this producer adds, both as dotted paths (`where.blocks`, `fields.reason`). The
/// contract defines no `fields` shape per code — a consumer displays what it recognises — so
/// carrying more is legal; naming each one here is what keeps it deliberate. Every entry in
/// either list must really be so: an exemption that has become untrue fails, so nobody has to
/// remember to remove it.
fn agrees_with(
    produced: &Value,
    recorded: &Value,
    not_carried_here: &[&str],
    also_carries: &[&str],
) {
    assert_eq!(produced["record"], json!(RECORD));
    for key in ["stage", "code", "severity"] {
        assert_eq!(
            produced[key], recorded[key],
            "{key} differs — this is the API half of the record"
        );
    }
    assert!(
        produced["message"].as_str().is_some_and(|m| !m.is_empty()),
        "a record without a message leaves a person nothing to read: {produced}"
    );

    let named_in = |list: &[&str], section: &str| -> Vec<String> {
        list.iter()
            .filter_map(|path| path.strip_prefix(section).and_then(|r| r.strip_prefix('.')))
            .map(str::to_string)
            .collect()
    };

    for section in ["where", "fields"] {
        let mut expected = recorded
            .get(section)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut got = produced
            .get(section)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        for field in named_in(not_carried_here, section) {
            assert!(
                expected.remove(&field).is_some(),
                "'{section}.{field}' is exempted but the fixture does not carry it"
            );
            assert!(
                !got.contains_key(&field),
                "'{section}.{field}' is exempted but this producer now fills it — \
                 delete the exemption and compare it"
            );
        }
        for field in named_in(also_carries, section) {
            assert!(
                got.remove(&field).is_some(),
                "'{section}.{field}' is declared as extra but this producer does not send it"
            );
            assert!(
                !expected.contains_key(&field),
                "'{section}.{field}' is declared as extra but the fixture records it — \
                 compare it instead"
            );
        }

        assert_eq!(
            Value::Object(got),
            Value::Object(expected),
            "'{section}' differs from the recorded record"
        );
    }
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
                domain: "control".to_string(),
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

    let produced = serde_json::to_value(Diagnostic::from_builder_error(&refusal)).unwrap();
    // Reproduced whole: nothing exempted, nothing extra.
    agrees_with(
        &produced,
        &fixture("build-port-kind-mismatch.json"),
        &[],
        &[],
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

    let produced = serde_json::to_value(Diagnostic::from_compile_error(&refusal)).unwrap();
    agrees_with(
        &produced,
        &fixture("compile-pid-integral-time-zero.json"),
        &[],
        &[],
    );
}

/// `compile-retired-param.json` still has the shape this crate maps the error to.
///
/// Built from the error directly rather than by compiling a sheet: since gsim-core#127 both of
/// a PID's forms compile, `spec::RETIRED_PARAMS` is empty, and no sheet can provoke this
/// refusal. The fixture and the code are kept because two consumers test against them and
/// removing a code is a `schema_version` bump -- gsim-core#185 decides. Until then this pins
/// that the mapping and the recorded bytes still agree.
#[test]
fn the_retired_parameter_record_still_maps_to_its_recorded_shape() {
    let refusal = CompileError::RetiredParam(Box::new(RetiredValue {
        block: "pid1".to_string(),
        type_name: "control.pid".to_string(),
        param: "form".to_string(),
        value: "ideal".to_string(),
        supported: vec!["parallel".to_string()],
    }));
    let produced = serde_json::to_value(Diagnostic::from_compile_error(&refusal)).unwrap();
    agrees_with(&produced, &fixture("compile-retired-param.json"), &[], &[]);
}

/// `compile-underivable-define.json`, which this producer cannot reproduce whole — and the two
/// reasons are the point of the test.
#[test]
fn an_underivable_define_produces_what_the_variant_knows() {
    let refusal = CompileError::UnderivableDefine {
        define: "L_F".to_string(),
        param: "L_f".to_string(),
        reason: "this sheet declares no parameters at all".to_string(),
    };
    let produced = serde_json::to_value(Diagnostic::from_compile_error(&refusal)).unwrap();
    agrees_with(
        &produced,
        &fixture("compile-underivable-define.json"),
        // `CompileError::UnderivableDefine` carries the define and the parameter it could not
        // find a value for, and no block: a define is resolved against the *sheet's* parameter
        // table, so there is no block to name. Rule 3 says that is spelled by omitting the
        // field — see gsim-core#161, which is about giving the variant the block.
        &["where.blocks"],
        // And it says more than the fixture does, which the contract allows: `fields` has no
        // shape per code, so a consumer displays what it recognises and ignores the rest.
        &["fields.reason"],
    );
    assert_eq!(
        produced["fields"]["reason"],
        json!("this sheet declares no parameters at all")
    );
}

// ---------------------------------------------------------------------------------------------
// Every variant has a code, and the two bindings cannot disagree about it
// ---------------------------------------------------------------------------------------------

/// The vocabulary is extracted from the code by `scripts/check-diagnostic-codes.sh`, which is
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
            domain: "control".to_string(),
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
            domain: "control".to_string(),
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

    let produced = serde_json::to_value(Diagnostic::from_compile_error(&refusal)).unwrap();
    agrees_with(
        &produced,
        &fixture("compile-unknown-bus-member.json"),
        &[],
        &[],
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
