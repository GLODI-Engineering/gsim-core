//! A switch gate is an electrical terminal, driven by a signal-controlled voltage source (#244).
//!
//! The owner's rule: a signal enters the circuit only through a component that owns the
//! crossing, and a gate is no exception. `ideal.switch.g` is `physical-electrical`, referenced to
//! `s`. A `source.voltage.signal` with `p` on the gate and `n` on `s` compiles to
//! `ctrl=<source>_u`, the source's own companion, so the engine's gate rule (`ctrl=` names a
//! voltage-domain sig2phys) is met with no extra block and no lag. Anything the ideal switch
//! cannot represent is refused with what to draw. A `converter.sig2phys` on the gate kept
//! compiling for one release, with a note; since 0.21.0 it is refused like the converter
//! anywhere else (#287). With `GSIM_SIMULATOR` set, the last test runs the buck. The run that
//! compared it sample for sample with the converter drive is recorded in #288.

use gsim_core::compile::{compile, CompileError, CompileOutput, GateProblem};
use gsim_core::diagnostic::Diagnostic;
use gsim_core::document::Model;
use serde_json::{json, Value};

const SWITCH: &str = "ideal.switch";

fn block(id: &str, r#type: &str, params: Value) -> Value {
    let (paradigm, domain) = match r#type {
        "source.const" | "power.pwm1" => ("signal-flow", "signal"),
        "converter.sig2phys" | "source.voltage.signal" => ("converter", "physical-electrical"),
        _ => ("physical-network", "physical-electrical"),
    };
    json!({
        "id": id, "type": r#type, "paradigm": paradigm, "domain": domain,
        "fidelity": "ideal", "position": [0, 0], "rotation": 0, "mirror": "none",
        "params": params, "ic": {}
    })
}

fn switch_params() -> Value {
    json!({"r_on": 0.01, "body_g_breakdown": 0.0, "body_v_breakdown": -500.0,
           "body_g_off": 1e-9, "body_v_f": 0.5, "body_g_on": 200.0, "v_gs_th": 0.5})
}

fn diode_params() -> Value {
    json!({"g_breakdown": 0.0, "v_breakdown": -500.0, "g_off": 1e-9, "v_f": 0.5,
           "g_on": 200.0})
}

/// One wire, `from` and `to` as `block.port`.
fn w(kind: &str, from: &str, to: &str) -> Value {
    let (fb, fp) = from.split_once('.').expect("block.port");
    let (tb, tp) = to.split_once('.').expect("block.port");
    json!({
        "id": format!("{from}-{to}"), "from": {"block": fb, "port": fp},
        "to": {"block": tb, "port": tp}, "waypoints": [], "pinned": false, "net": null,
        "kind": kind
    })
}

fn e(from: &str, to: &str) -> Value {
    w("physical-electrical", from, to)
}

fn s(from: &str, to: &str) -> Value {
    w("signal", from, to)
}

/// A buck power stage, high-side switch `DSW` with its source terminal on the switching node,
/// and a 0.5 duty PWM `MOD`. `gate` adds the blocks and wires that drive `DSW.g`.
fn buck(gate_blocks: Vec<Value>, gate_wires: Vec<Value>) -> Model {
    let mut blocks = vec![
        block("gnd", "routing.ground", json!({})),
        block("Vdc", "source.voltage.dc", json!({"V": 24.0})),
        block("DSW", SWITCH, switch_params()),
        block("Dfw", "ideal.diode", diode_params()),
        block("Lf", "passive.inductor", json!({"L": 100e-6})),
        block("Cf", "passive.capacitor", json!({"C": 100e-6})),
        block("Rload", "passive.resistor", json!({"R": 5.0})),
        block("DUTY", "source.const", json!({"value": 0.5})),
        block("MOD", "power.pwm1", json!({"freq": 100e3})),
    ];
    blocks.extend(gate_blocks);
    let mut wires = vec![
        e("Vdc.p", "DSW.d"),
        e("Vdc.n", "gnd.gnd"),
        e("DSW.s", "Dfw.k"),
        e("Dfw.a", "gnd.gnd"),
        e("DSW.s", "Lf.p"),
        e("Lf.n", "Cf.p"),
        e("Cf.n", "gnd.gnd"),
        e("Lf.n", "Rload.p"),
        e("Rload.n", "gnd.gnd"),
        s("DUTY.out", "MOD.in"),
    ];
    wires.extend(gate_wires);
    let mut doc = json!({
        "id": "m", "name": "Buck gate drive", "grid": 10, "params": [],
        "blocks": blocks, "wires": wires, "lines": [], "nets": [], "metadata": {}
    });
    // Name the output net so a run can be read back by it.
    for wire in doc["wires"].as_array_mut().unwrap() {
        if wire["id"] == "Lf.n-Cf.p" {
            wire["net"] = json!("VOUT");
        }
    }
    serde_json::from_value(doc).expect("the sheet is a model")
}

/// The drive the rule asks for: `VG` across the gate and the switch's source terminal.
fn driven_by_a_source() -> Model {
    buck(
        vec![block("VG", "source.voltage.signal", json!({}))],
        vec![
            s("MOD.main", "VG.u"),
            e("VG.p", "DSW.g"),
            e("VG.n", "DSW.s"),
        ],
    )
}

/// The drive retired in 0.21.0 (#287): a raw converter wired to the gate, by a wire of `kind`.
fn driven_by_a_converter(kind: &str) -> Model {
    buck(
        vec![block(
            "GATE",
            "converter.sig2phys",
            json!({"domain": "voltage"}),
        )],
        vec![s("MOD.main", "GATE.in"), w(kind, "GATE.out", "DSW.g")],
    )
}

fn compiled(model: &Model) -> CompileOutput {
    compile(model, "general-simulator").unwrap_or_else(|e| panic!("refused: {e}"))
}

fn problem(model: &Model) -> (CompileError, GateProblem) {
    match compile(model, "general-simulator") {
        Err(err @ CompileError::GateDrive { .. }) => {
            let CompileError::GateDrive { problem, .. } = &err else {
                unreachable!()
            };
            let problem = problem.as_ref().clone();
            (err, problem)
        }
        other => panic!("expected a gate-drive refusal, got {other:?}"),
    }
}

#[test]
fn a_source_across_gate_and_source_terminal_binds_the_gate_by_its_companion() {
    let out = compiled(&driven_by_a_source());
    assert!(out.notes.is_empty(), "{:?}", out.notes);
    let netlist = &out.netlist;
    assert!(netlist.contains("gate=block ctrl=VG_u"), "{netlist}");
    assert!(
        netlist.contains("VG_u kind=sig2phys domain=voltage in=MOD"),
        "{netlist}"
    );
    // The source is still a source: its card drives the gate net against the switching node,
    // which is all the gate net holds. No other block was added for the gate.
    let vg = netlist
        .lines()
        .find(|l| l.starts_with("VG "))
        .unwrap_or_else(|| panic!("no VG card:\n{netlist}"));
    let dsw = netlist.lines().find(|l| l.starts_with("DSW ")).unwrap();
    let switching_node = dsw.split_whitespace().nth(2).unwrap();
    assert_eq!(
        vg.split_whitespace().nth(2),
        Some(switching_node),
        "{netlist}"
    );
    assert_eq!(netlist.matches("kind=sig2phys").count(), 1, "{netlist}");
}

#[test]
fn a_low_side_switch_takes_its_drive_from_ground() {
    // The switch's source terminal on the reference: the source's n on ground is the same
    // net, so it is the same drive.
    let model = serde_json::from_value(json!({
        "id": "m", "name": "Low side", "grid": 10, "params": [],
        "blocks": [
            block("gnd", "routing.ground", json!({})),
            block("Vdc", "source.voltage.dc", json!({"V": 12.0})),
            block("R1", "passive.resistor", json!({"R": 10.0})),
            block("DSW", SWITCH, switch_params()),
            block("ON", "source.const", json!({"value": 1.0})),
            block("VG", "source.voltage.signal", json!({})),
        ],
        "wires": [
            e("Vdc.p", "R1.p"), e("R1.n", "DSW.d"), e("DSW.s", "gnd.gnd"),
            e("Vdc.n", "gnd.gnd"), s("ON.out", "VG.u"), e("VG.p", "DSW.g"),
            e("VG.n", "gnd.gnd"),
        ],
        "lines": [], "nets": [], "metadata": {}
    }))
    .unwrap();
    let out = compiled(&model);
    assert!(out.netlist.contains("ctrl=VG_u"), "{}", out.netlist);
}

#[test]
fn a_gate_resistor_is_refused_with_what_to_draw() {
    let model = buck(
        vec![
            block("VG", "source.voltage.signal", json!({})),
            block("Rg", "passive.resistor", json!({"R": 10.0})),
        ],
        vec![
            s("MOD.main", "VG.u"),
            e("VG.p", "Rg.p"),
            e("Rg.n", "DSW.g"),
            e("VG.n", "DSW.s"),
        ],
    );
    let (err, got) = problem(&model);
    assert!(
        matches!(&got, GateProblem::Unrepresentable { block, .. } if block == "Rg"),
        "{got:?}"
    );
    let record = Diagnostic::from_compile_error(&err);
    assert_eq!(record.code, "gate-drive");
    let hint = record.hint.unwrap_or_default();
    assert!(hint.contains("Remove 'Rg' from the gate"), "{hint}");
    assert!(hint.contains("'DSW.g'"), "{hint}");
}

#[test]
fn a_current_source_alone_leaves_the_gate_voltage_undefined() {
    let model = buck(
        vec![block("IG", "source.current.signal", json!({}))],
        vec![
            s("MOD.main", "IG.u"),
            e("IG.p", "DSW.g"),
            e("IG.n", "DSW.s"),
        ],
    );
    let (err, got) = problem(&model);
    assert_eq!(got, GateProblem::CurrentSource { block: "IG".into() });
    assert!(err.to_string().contains("no gate capacitance"), "{err}");
}

#[test]
fn two_drivers_on_one_gate_are_refused() {
    let model = buck(
        vec![
            block("VG", "source.voltage.signal", json!({})),
            block("VG2", "source.voltage.signal", json!({})),
        ],
        vec![
            s("MOD.main", "VG.u"),
            s("MOD.main", "VG2.u"),
            e("VG.p", "DSW.g"),
            e("VG2.p", "DSW.g"),
            e("VG.n", "DSW.s"),
            e("VG2.n", "DSW.s"),
        ],
    );
    let (_, got) = problem(&model);
    assert!(matches!(got, GateProblem::TwoDrivers { .. }), "{got:?}");
}

#[test]
fn a_converter_beside_a_source_on_one_gate_is_refused_as_retired() {
    // Before #287 this was two drivers. The converter is refused wherever it is drawn now, so
    // that is the answer, before the gate is read at all.
    let model = buck(
        vec![
            block("VG", "source.voltage.signal", json!({})),
            block("GATE", "converter.sig2phys", json!({"domain": "voltage"})),
        ],
        vec![
            s("MOD.main", "VG.u"),
            s("MOD.main", "GATE.in"),
            e("VG.p", "DSW.g"),
            e("GATE.out", "DSW.g"),
            e("VG.n", "DSW.s"),
        ],
    );
    let err = compile(&model, "general-simulator").expect_err("a converter must not compile");
    assert!(
        matches!(&err, CompileError::Sig2PhysRetired { block, .. } if block == "GATE"),
        "{err:?}"
    );
}

#[test]
fn a_reversed_source_is_refused() {
    let model = buck(
        vec![block("VG", "source.voltage.signal", json!({}))],
        vec![
            s("MOD.main", "VG.u"),
            e("VG.n", "DSW.g"),
            e("VG.p", "DSW.s"),
        ],
    );
    let (_, got) = problem(&model);
    assert_eq!(
        got,
        GateProblem::Reversed {
            source: "VG".into()
        }
    );
}

#[test]
fn a_high_side_gate_driven_from_ground_is_refused() {
    // The usual mistake on a buck: the switch's source terminal is the switching node, so a
    // gate voltage set against ground is not the gate-to-source voltage the switch compares.
    let model = buck(
        vec![block("VG", "source.voltage.signal", json!({}))],
        vec![
            s("MOD.main", "VG.u"),
            e("VG.p", "DSW.g"),
            e("VG.n", "gnd.gnd"),
        ],
    );
    let (err, got) = problem(&model);
    assert!(
        matches!(&got, GateProblem::WrongReference { source, source_net, .. }
            if source == "VG" && source_net == "0"),
        "{got:?}"
    );
    let hint = Diagnostic::from_compile_error(&err)
        .hint
        .unwrap_or_default();
    assert!(
        hint.contains("Wire the n terminal of 'VG' to 'DSW.s'"),
        "{hint}"
    );
}

#[test]
fn a_gate_tied_to_the_reference_is_refused() {
    let model = buck(vec![], vec![e("DSW.g", "gnd.gnd")]);
    let (_, got) = problem(&model);
    assert_eq!(got, GateProblem::TiedToReference);
}

#[test]
fn a_gate_with_nothing_driving_its_net_is_refused() {
    // The gate wired to a probe only: a net, and no driver on it.
    let model = buck(
        vec![block("PROBE", "converter.phys2sig", json!({}))],
        vec![e("PROBE.in", "DSW.g")],
    );
    let (_, got) = problem(&model);
    assert_eq!(got, GateProblem::NoDriver);
}

#[test]
fn a_signal_wired_straight_to_the_gate_is_refused() {
    let model = buck(vec![], vec![s("MOD.main", "DSW.g")]);
    let (err, got) = problem(&model);
    assert_eq!(
        got,
        GateProblem::SignalWired {
            peer: "MOD.main".into()
        }
    );
    let hint = Diagnostic::from_compile_error(&err)
        .hint
        .unwrap_or_default();
    assert!(hint.contains("wire 'MOD.main' to its 'u' input"), "{hint}");
}

#[test]
fn the_retired_converter_on_a_gate_is_refused_by_either_wire() {
    // #287: the drive that compiled for one release with a note. The refusal names the gate
    // pattern and both signal-controlled sources, so an old sheet is told what to draw.
    for kind in ["physical-electrical", "signal"] {
        let err = compile(&driven_by_a_converter(kind), "general-simulator")
            .expect_err("the retired converter must not compile");
        assert_eq!(
            err,
            CompileError::Sig2PhysRetired {
                block: "GATE".into(),
                type_name: "converter.sig2phys".into(),
            },
            "{kind}"
        );
        let message = err.to_string();
        assert!(
            message.contains("source.voltage.signal with its p on the gate and its n on the switch's source terminal"),
            "{message}"
        );
        assert!(message.contains("source.current.signal"), "{message}");
        let diagnostic = Diagnostic::from_compile_error(&err);
        assert_eq!(diagnostic.code, "sig2phys-retired");
        let hint = diagnostic.hint.unwrap_or_default();
        assert!(
            hint.contains("put the source.voltage.signal's p on the gate and its n on the switch's source terminal"),
            "{hint}"
        );
    }
}

/// With `GSIM_SIMULATOR` set: the buck driven through its gate source regulates to the duty
/// times the input. That this drive adds no lag was shown against the converter drive, sample
/// for sample, while both compiled (#288).
#[test]
fn the_engine_runs_the_gate_source_drive() {
    let Ok(simulator) = std::env::var("GSIM_SIMULATOR") else {
        eprintln!("GSIM_SIMULATOR not set -- the engine half of #244 is not run");
        return;
    };
    let dir = std::env::temp_dir().join(format!("gsim-core-244-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let run = |name: &str, model: &Model| -> (Vec<String>, Vec<Vec<f64>>) {
        let path = dir.join(format!("{name}.cir"));
        std::fs::write(&path, compiled(model).netlist).unwrap();
        let out = std::process::Command::new(&simulator)
            .arg(&path)
            .args(["--mode", "transient", "--tfinal", "5e-3", "--dt", "5e-8"])
            .output()
            .expect("the simulator runs");
        assert!(
            out.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8(out.stdout).unwrap();
        let mut lines = text.lines();
        let header: Vec<String> = lines
            .next()
            .unwrap()
            .split(',')
            .map(str::to_string)
            .collect();
        let rows = lines
            .map(|l| l.split(',').map(|v| v.parse().unwrap()).collect())
            .collect();
        (header, rows)
    };
    let (new_header, new_rows) = run("source", &driven_by_a_source());
    let vn = new_header
        .iter()
        .position(|h| h == "V(VOUT)")
        .unwrap_or_else(|| panic!("no V(VOUT) in {new_header:?}"));
    // The last millisecond, after the LC settles: duty 0.5 of 24 V, less the switch and diode
    // drops.
    let tail = &new_rows[new_rows.len() * 4 / 5..];
    let mean = tail.iter().map(|r| r[vn]).sum::<f64>() / tail.len() as f64;
    assert!((10.5..12.5).contains(&mean), "V(VOUT) settled at {mean}");
    std::fs::remove_dir_all(&dir).ok();
}
