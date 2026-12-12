//! A wire on a port its block does not have is refused, on any block whose ports are knowable
//! (#205).
//!
//! #201 refused it for a ground block only. Everywhere else a wire naming a port the block does
//! not have was either compiled -- `R1.zz` wired beside `R1.p` and `R1.n` went into a net and
//! nothing reported it -- or refused for the wrong reason: `R1.zz` wired *instead of* `R1.n`
//! failed as `floating-port` on `R1.n`, pointing at the port the wire did not reach rather than
//! at the one it named. The editor's port check refuses both, so the compiler and the canvas
//! disagreed about these sheets.
//!
//! The refusal is `unknown-port`, located on the block and the port the wire named, and it
//! comes before `floating-port`: a wire on a port that does not exist is the cause, the empty
//! declared port is the symptom.
//!
//! "Its ports" is the block as configured: the fidelity tier it is at, and for a variadic
//! group the count its parameter gives. A subcircuit instance's are its definition's `ports`
//! (#209). Anything that cannot be decided -- a count still written as an unresolved
//! expression -- is not checked, and the cases below that accept real ports are as much the
//! point as the ones that refuse.

use gsim_core::compile::compile;
use gsim_core::diagnostic::{Diagnostic, Stage};
use gsim_core::document::{
    ConnectOptions, Endpoint, GsimSchDocument, Model, ModelBuilder, NewBlockSpec,
    NewSubcktInstanceSpec, Paradigm, SubcktDef, SubcktPort,
};
use serde_json::{json, Value};

fn add(b: &mut ModelBuilder, id: &str, r#type: &str, paradigm: Paradigm, params: Value) {
    add_at(b, id, r#type, paradigm, None, params);
}

fn add_at(
    b: &mut ModelBuilder,
    id: &str,
    r#type: &str,
    paradigm: Paradigm,
    fidelity: Option<&str>,
    params: Value,
) {
    let domain = match paradigm {
        Paradigm::SignalFlow => "signal",
        Paradigm::SpiceSubckt => "mixed",
        _ => "physical-electrical",
    };
    let mut spec = NewBlockSpec {
        r#type: r#type.to_string(),
        paradigm,
        domain: domain.to_string(),
        id: Some(id.to_string()),
        params: params.as_object().cloned().unwrap_or_default(),
        ..Default::default()
    };
    if let Some(fidelity) = fidelity {
        spec.fidelity = Some(fidelity.to_string());
    }
    b.add_block(spec)
        .unwrap_or_else(|e| panic!("adding {id}: {e}"));
}

fn elec(b: &mut ModelBuilder, from: (&str, &str), to: (&str, &str)) {
    b.connect(
        Endpoint::new(from.0, from.1),
        Endpoint::new(to.0, to.1),
        "physical-electrical",
        ConnectOptions::default(),
    )
    .unwrap_or_else(|e| panic!("connecting {from:?} -> {to:?}: {e}"));
}

fn sig(b: &mut ModelBuilder, from: (&str, &str), to: (&str, &str)) {
    b.connect(
        Endpoint::new(from.0, from.1),
        Endpoint::new(to.0, to.1),
        "signal",
        ConnectOptions::default(),
    )
    .unwrap_or_else(|e| panic!("connecting {from:?} -> {to:?}: {e}"));
}

/// A wire end: block id and port id.
type End<'a> = (&'a str, &'a str);

/// A 1 V source across a 100 ohm resistor at `fidelity`, the resistor's two ends wired to
/// `top` and `bottom`, plus any `extra` wires.
fn divider(fidelity: Option<&str>, top: &str, bottom: &str, extra: &[(End, End)]) -> Model {
    let mut b = ModelBuilder::new("m", "unknown port", 10);
    add(
        &mut b,
        "Vdc",
        "source.voltage.dc",
        Paradigm::PhysicalNetwork,
        json!({"V": 1}),
    );
    add_at(
        &mut b,
        "R1",
        "passive.resistor",
        Paradigm::PhysicalNetwork,
        fidelity,
        json!({"R": 100}),
    );
    add(
        &mut b,
        "gnd",
        "routing.ground",
        Paradigm::PhysicalNetwork,
        json!({}),
    );
    elec(&mut b, ("Vdc", "p"), ("R1", top));
    elec(&mut b, ("R1", bottom), ("gnd", "gnd"));
    elec(&mut b, ("Vdc", "n"), ("gnd", "gnd"));
    for (from, to) in extra {
        elec(&mut b, *from, *to);
    }
    b.into_model()
}

fn refusal(model: &Model) -> Diagnostic {
    match compile(model, "general-simulator") {
        Ok(out) => panic!("compiled, expected a refusal:\n{}", out.netlist),
        Err(e) => Diagnostic::from_compile_error(&e),
    }
}

fn compiles(model: &Model) -> String {
    compile(model, "general-simulator")
        .unwrap_or_else(|e| panic!("refused a sheet that wires only real ports: {e}"))
        .netlist
}

/// `d` is `unknown-port` at `block`.`port`, for a block of `r#type` declaring `declared`.
fn assert_unknown_port(d: &Diagnostic, block: &str, r#type: &str, port: &str, declared: &[&str]) {
    assert_eq!(d.stage, Stage::Compile);
    assert_eq!(d.code, "unknown-port", "{d:?}");
    let at = d.at.as_ref().expect("an unknown port is located");
    assert_eq!(at.blocks, [block]);
    assert_eq!(at.port.as_deref(), Some(port));
    assert_eq!(d.fields.get("type"), Some(&json!(r#type)));
    assert_eq!(d.fields.get("declared"), Some(&json!(declared)), "{d:?}");
    for word in [block, port] {
        assert!(d.message.contains(word), "{word} in: {}", d.message);
    }
    for p in declared {
        assert!(d.message.contains(p), "{p} in: {}", d.message);
    }
}

// -- fixed ports ---------------------------------------------------------------------------------

#[test]
fn a_made_up_port_beside_both_declared_ones_is_refused() {
    // Before #205 this compiled: `zz` simply joined the source's net.
    let d = refusal(&divider(None, "p", "n", &[(("Vdc", "p"), ("R1", "zz"))]));
    assert_unknown_port(&d, "R1", "passive.resistor", "zz", &["p", "n"]);
}

#[test]
fn a_made_up_port_in_place_of_a_declared_one_is_unknown_port_not_floating_port() {
    // Before #205: `floating-port` on `R1.n`, the port the wire did not reach.
    let d = refusal(&divider(None, "p", "zz", &[]));
    assert_unknown_port(&d, "R1", "passive.resistor", "zz", &["p", "n"]);
}

#[test]
fn the_declared_ports_still_compile() {
    let netlist = compiles(&divider(None, "p", "n", &[]));
    assert!(netlist.contains("R1 n_R1_p 0 100"), "{netlist}");
}

// -- fidelity tiers ------------------------------------------------------------------------------

#[test]
fn every_tier_of_a_tiered_component_accepts_its_own_ports() {
    for tier in ["ideal", "behavioral", "spice"] {
        compiles(&divider(Some(tier), "p", "n", &[]));
    }
}

#[test]
fn a_made_up_port_is_refused_at_a_non_default_tier() {
    let d = refusal(&divider(Some("spice"), "p", "zz", &[]));
    assert_unknown_port(&d, "R1", "passive.resistor", "zz", &["p", "n"]);
}

// -- variadic groups -----------------------------------------------------------------------------

/// `dut` of `r#type` with one constant driving each port in `ins`.
fn signal_case(r#type: &str, params: Value, ins: &[&str]) -> Model {
    let mut b = ModelBuilder::new("m", "variadic", 10);
    add(&mut b, "DUT", r#type, Paradigm::SignalFlow, params);
    for (i, port) in ins.iter().enumerate() {
        let k = format!("K{i}");
        add(
            &mut b,
            &k,
            "source.const",
            Paradigm::SignalFlow,
            json!({"value": 1.0}),
        );
        sig(&mut b, (&k, "out"), ("DUT", port));
    }
    b.into_model()
}

#[test]
fn a_sum_has_one_input_per_sign() {
    compiles(&signal_case(
        "control.sum",
        json!({"signs": "+-+"}),
        &["in0", "in1", "in2"],
    ));
    let d = refusal(&signal_case(
        "control.sum",
        json!({"signs": "+-+"}),
        &["in0", "in1", "in2", "in3"],
    ));
    assert_unknown_port(
        &d,
        "DUT",
        "control.sum",
        "in3",
        &["in0", "in1", "in2", "out"],
    );
}

#[test]
fn a_product_has_as_many_inputs_as_its_count_says() {
    compiles(&signal_case(
        "control.product",
        json!({"n_inputs": 3}),
        &["in0", "in1", "in2"],
    ));
}

#[test]
fn a_code_block_has_one_input_per_name() {
    let params = json!({"path": "./blk.py", "input_names": ["a", "b"], "output_names": ["y"]});
    compiles(&signal_case(
        "extensibility.pyblock",
        params.clone(),
        &["in0", "in1"],
    ));
    let d = refusal(&signal_case(
        "extensibility.pyblock",
        params,
        &["in0", "in1", "in2"],
    ));
    assert_unknown_port(
        &d,
        "DUT",
        "extensibility.pyblock",
        "in2",
        &["in0", "in1", "out0"],
    );
}

#[test]
fn a_gates_inputs_follow_its_operand_count_though_the_library_lists_two() {
    // The library declares `logic.gate` with a fixed `in0`/`in1`, but the compiler reads
    // `in0..in{n_operands-1}`. A three-input gate is a real sheet, so `in2` is a real port.
    compiles(&signal_case(
        "logic.gate",
        json!({"op": "and", "n_operands": 3}),
        &["in0", "in1", "in2"],
    ));
}

// -- ports a document declares -------------------------------------------------------------------

/// `RPART`: a resistor between ports `p` and `n`, its own `R` wired to `r_lo` inside the body.
fn rpart(r_lo: &str) -> SubcktDef {
    let mut def = SubcktDef::new("rpart", "RPART").unwrap().with_ports([
        SubcktPort::new("p", "physical-electrical").unwrap(),
        SubcktPort::new("n", "physical-electrical").unwrap(),
    ]);
    let mut body = ModelBuilder::new("__rpart", "rpart", 10);
    add(
        &mut body,
        "rpart",
        "spice-subckt.boundary",
        Paradigm::SpiceSubckt,
        json!({}),
    );
    add(
        &mut body,
        "R",
        "passive.resistor",
        Paradigm::PhysicalNetwork,
        json!({"R": 100.0}),
    );
    elec(&mut body, ("rpart", "p"), ("R", "p"));
    elec(&mut body, ("R", r_lo), ("rpart", "n"));
    let m = body.into_model();
    def.blocks = m.blocks;
    def.wires = m.wires;
    def
}

/// `Vin -- X1 -- gnd`, `X1` an `RPART` wired through `x_lo`.
fn with_instance(def: SubcktDef, x_lo: &str) -> Model {
    let mut b = ModelBuilder::new("m", "M", 10);
    b.add_subckt_def(def).unwrap();
    add(
        &mut b,
        "gnd",
        "routing.ground",
        Paradigm::PhysicalNetwork,
        json!({}),
    );
    add(
        &mut b,
        "Vin",
        "source.voltage.dc",
        Paradigm::PhysicalNetwork,
        json!({"V": 5.0}),
    );
    b.instantiate_subckt(NewSubcktInstanceSpec::new("rpart", (0, 0)).with_id("X1"))
        .unwrap();
    elec(&mut b, ("Vin", "p"), ("X1", "p"));
    elec(&mut b, ("X1", x_lo), ("gnd", "gnd"));
    elec(&mut b, ("Vin", "n"), ("gnd", "gnd"));
    b.into_model()
}

#[test]
fn a_subcircuit_instance_accepts_the_ports_its_definition_declares() {
    let netlist = compiles(&with_instance(rpart("n"), "n"));
    assert!(netlist.contains(".subckt RPART p n"), "{netlist}");
}

#[test]
fn the_check_reaches_inside_a_subcircuit_body() {
    let d = refusal(&with_instance(rpart("zz"), "n"));
    assert_unknown_port(&d, "R", "passive.resistor", "zz", &["p", "n"]);
}

/// `d` is `unknown-port` at instance `X1`.`port`, for an instance of `RPART`.
fn assert_unknown_instance_port(d: &Diagnostic, port: &str) {
    assert_eq!(d.code, "unknown-port", "{d:?}");
    let at = d.at.as_ref().expect("an unknown port is located");
    assert_eq!(at.blocks, ["X1"]);
    assert_eq!(at.port.as_deref(), Some(port));
    assert_eq!(d.fields.get("definition"), Some(&json!("rpart")), "{d:?}");
    assert_eq!(d.fields.get("declared"), Some(&json!(["p", "n"])), "{d:?}");
    assert!(
        d.message.contains(port) && d.message.contains("rpart"),
        "the message names the port and the definition: {}",
        d.message
    );
}

#[test]
fn a_made_up_port_in_place_of_an_instances_declared_one_is_refused() {
    // #209. Before: `unconnected-subckt-port` on `n`, the port the wire did not reach.
    let d = refusal(&with_instance(rpart("n"), "zz"));
    assert_unknown_instance_port(&d, "zz");
}

#[test]
fn a_made_up_port_beside_an_instances_declared_ones_is_refused() {
    // #209. Before: compiled, the stray end joining the source's net with no note.
    let mut model = with_instance(rpart("n"), "n");
    let mut stray = model.wires[0].clone();
    stray.id = "stray".to_string();
    stray.to = Endpoint::new("X1", "zz");
    model.wires.push(stray);
    let d = refusal(&model);
    assert_unknown_instance_port(&d, "zz");
}

fn block_json(id: &str, r#type: &str, paradigm: &str, domain: &str, params: Value) -> Value {
    json!({
        "id": id, "type": r#type, "paradigm": paradigm, "domain": domain, "fidelity": "ideal",
        "position": [0, 0], "rotation": 0, "mirror": "none", "params": params, "ic": {},
        "subsystem": null
    })
}

fn wire_json(id: &str, from: (&str, &str), to: (&str, &str)) -> Value {
    json!({
        "id": id,
        "from": { "block": from.0, "port": from.1 },
        "to": { "block": to.0, "port": to.1 },
        "kind": "physical-electrical", "waypoints": [], "pinned": false, "net": null
    })
}

/// `V1 -- sub1[ R1 -- gnd2 ] -- gnd1`, the resistor inside a virtual subsystem whose one port
/// reaches its `p`, and its other end wired to `r_lo`.
fn grouped(r_lo: &str) -> Model {
    const PE: &str = "physical-electrical";
    let mut inport = block_json(
        "sub1-in1",
        "hierarchy.inport",
        "signal-flow",
        "signal",
        json!({"id": "in1", "kind": PE}),
    );
    inport["label"] = json!("in1");
    let subsystem = json!({
        "id": "sub1-inner", "name": "Subsystem", "grid": 10, "params": [],
        "blocks": [
            block_json("R1", "passive.resistor", "physical-network", PE, json!({"R": 100.0})),
            block_json("gnd2", "routing.ground", "physical-network", PE, json!({})),
            inport,
        ],
        "wires": [
            wire_json("wi1", ("sub1-in1", "out"), ("R1", "p")),
            wire_json("wi2", ("R1", r_lo), ("gnd2", "gnd")),
        ],
        "lines": [], "nets": [], "simulation": {}, "metadata": {},
        "ports": [{"id": "in1", "direction": "in", "kind": PE, "boundary_block": "sub1-in1"}],
        "parent_param_aliases": []
    });
    let mut sub = block_json(
        "sub1",
        "hierarchy.subsystem.virtual",
        "hierarchy",
        "signal",
        json!({}),
    );
    sub["fidelity"] = json!("n_a");
    sub["subsystem"] = subsystem;
    let doc = json!({
        "id": "top", "name": "Top", "grid": 10, "params": [],
        "blocks": [
            block_json("V1", "source.voltage.dc", "physical-network", PE, json!({"V": 1.0})),
            block_json("gnd1", "routing.ground", "physical-network", PE, json!({})),
            sub,
        ],
        "wires": [
            wire_json("w1", ("V1", "p"), ("sub1", "in1")),
            wire_json("w2", ("V1", "n"), ("gnd1", "gnd")),
        ],
        "lines": [], "nets": [], "simulation": {}, "metadata": {}, "subckt_defs": []
    });
    let text = json!({ "schema_version": 2, "model": doc }).to_string();
    GsimSchDocument::from_json(&text)
        .unwrap_or_else(|e| panic!("the grouped sheet loads: {e}"))
        .model
}

#[test]
fn a_virtual_subsystem_accepts_its_declared_ports_and_its_contents_theirs() {
    compiles(&grouped("n"));
}

#[test]
fn the_check_reaches_inside_a_virtual_subsystem() {
    let d = refusal(&grouped("zz"));
    assert_unknown_port(&d, "R1", "passive.resistor", "zz", &["p", "n"]);
}
