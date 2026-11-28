//! The parameters an inspector offers are the parameters a card reads (#283).
//!
//! Six were offered and read by nothing. Each was a value a user typed into a field, saved in
//! their sheet, and that never affected the simulation — with nothing to say so. The run
//! succeeded and the answer was the answer for a different circuit.
//!
//! | component | parameter | what the card read instead |
//! |---|---|---|
//! | `passive.capacitor` | `IC` | `C` |
//! | `passive.inductor` | `IC` | `L` |
//! | `control.integrator` | `x0`, `lo`, `hi` | *nothing at all* |
//! | `control.pid` | `form` | `kp ki kd n clamp_lo clamp_hi` |
//!
//! # The four that are carried
//!
//! `IC` is an element field in SPICE and in `general-mna`, whose `accepted_fields` lists `ic`
//! for `C` and `L` — and refuses any other key rather than dropping it, so the field had to be
//! spelled the way the solver spells it. An initial condition is how a converter sheet starts in
//! a steady state instead of spending its first milliseconds charging, and a dropped one was
//! already on the owner's own list of defects from a real simulation.
//!
//! The integrator's `x0`/`lo`/`hi` reach `kind=pid`'s own `ic`/`clamp_lo`/`clamp_hi`. The clamps
//! were previously emitted as a fixed ±1e30 "effectively unbounded" sentinel whatever the user
//! typed: an integrator *with clamps* is how an anti-windup loop is built, so silently removing
//! them changes a control loop's behaviour rather than its accuracy.
//!
//! # The one that is refused
//!
//! `form` offered `parallel` or `ideal` — two different transfer functions — and
//! `general-mna`'s `kind=pid` builds the parallel sum and only that. So it is struck from the
//! catalogue, which stops it being *offered*; and a document that still carries `form: "ideal"`
//! is **refused by name**, because its author chose a transfer function and would otherwise go
//! on getting the other one with nothing on screen to say so.
//!
//! # Why `ic` is omitted at zero
//!
//! `ic=0` is not the same netlist as no `ic`. `general-mna`'s `initial_state` returns early when
//! there are **no** initial conditions at all, so writing `ic=0` on every capacitor would hand
//! every existing sheet a declared starting vector it never had — and a capacitor directly
//! across an ideal voltage source would start being refused as `InconsistentWithCircuit`, a
//! topology that works today. The catalogue's default of `0` means the user said nothing, and
//! saying nothing is what it now compiles to.

use gsim_core::compile::capabilities::{capabilities, Emits};
use gsim_core::compile::library::catalog;
use gsim_core::compile::{compile, CompileError};
use gsim_core::document::{ConnectOptions, Endpoint, Model, ModelBuilder, NewBlockSpec, Paradigm};
use serde_json::{json, Map, Value};

fn params(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect()
}

fn add(b: &mut ModelBuilder, id: &str, r#type: &str, paradigm: Paradigm, p: Map<String, Value>) {
    let domain = match paradigm {
        Paradigm::PhysicalNetwork => "electrical",
        _ => "control",
    };
    b.add_block(NewBlockSpec {
        r#type: r#type.to_string(),
        paradigm,
        domain: domain.to_string(),
        id: Some(id.to_string()),
        params: p,
        ..Default::default()
    })
    .unwrap_or_else(|e| panic!("adding {id}: {e}"));
}

/// A source, a storage element with whatever parameters the test gives it, and a ground.
fn storage_sheet(id: &str, r#type: &str, p: Map<String, Value>) -> Model {
    let mut b = ModelBuilder::new("m", "An initial condition reaches the card", 10);
    add(
        &mut b,
        "Vin",
        "source.voltage.dc",
        Paradigm::PhysicalNetwork,
        params(&[("V", json!(5))]),
    );
    add(&mut b, id, r#type, Paradigm::PhysicalNetwork, p);
    add(
        &mut b,
        "gnd",
        "routing.ground",
        Paradigm::PhysicalNetwork,
        Map::new(),
    );
    for (a, z) in [
        (("Vin", "p"), (id, "p")),
        ((id, "n"), ("gnd", "gnd")),
        (("Vin", "n"), ("gnd", "gnd")),
    ] {
        b.connect(
            Endpoint::new(a.0, a.1),
            Endpoint::new(z.0, z.1),
            "physical-electrical",
            ConnectOptions::default(),
        )
        .unwrap_or_else(|e| panic!("wiring {}.{}: {e}", a.0, a.1));
    }
    b.into_model()
}

fn card(netlist: &str, name: &str) -> String {
    netlist
        .lines()
        .find(|line| line.split_whitespace().next() == Some(name))
        .unwrap_or_else(|| panic!("no card named {name} in:\n{netlist}"))
        .to_string()
}

fn netlist_of(model: &Model) -> String {
    compile(model, "general-simulator")
        .expect("the sheet compiles")
        .netlist
}

// ---------------------------------------------------------------------------------------------
// A capacitor's and an inductor's initial condition
// ---------------------------------------------------------------------------------------------

#[test]
fn a_capacitors_declared_initial_voltage_reaches_its_card() {
    let model = storage_sheet(
        "C1",
        "passive.capacitor",
        params(&[("C", json!(1e-6)), ("IC", json!(400))]),
    );
    assert_eq!(
        card(&netlist_of(&model), "C1").split_whitespace().last(),
        Some("ic=400")
    );
}

#[test]
fn an_inductors_declared_initial_current_reaches_its_card() {
    let model = storage_sheet(
        "L1",
        "passive.inductor",
        params(&[("L", json!(1e-3)), ("IC", json!(2.5))]),
    );
    assert_eq!(
        card(&netlist_of(&model), "L1").split_whitespace().last(),
        Some("ic=2.5")
    );
}

#[test]
fn the_initial_condition_follows_the_value_and_precedes_the_ratings() {
    // SPICE's own order, and `general-mna` tokenises a card positionally up to the first
    // `key=value`: `C1 p n 1u ic=400 v_max=450`.
    let mut b = ModelBuilder::new("m", "order", 10);
    add(
        &mut b,
        "Vin",
        "source.voltage.dc",
        Paradigm::PhysicalNetwork,
        params(&[("V", json!(5))]),
    );
    b.add_block(NewBlockSpec {
        r#type: "passive.capacitor".to_string(),
        paradigm: Paradigm::PhysicalNetwork,
        domain: "electrical".to_string(),
        id: Some("C1".to_string()),
        params: params(&[("C", json!(1e-6)), ("IC", json!(400))]),
        ratings: params(&[("v_max", json!(450))]),
        ..Default::default()
    })
    .unwrap();
    add(
        &mut b,
        "gnd",
        "routing.ground",
        Paradigm::PhysicalNetwork,
        Map::new(),
    );
    for (a, z) in [
        (("Vin", "p"), ("C1", "p")),
        (("C1", "n"), ("gnd", "gnd")),
        (("Vin", "n"), ("gnd", "gnd")),
    ] {
        b.connect(
            Endpoint::new(a.0, a.1),
            Endpoint::new(z.0, z.1),
            "physical-electrical",
            ConnectOptions::default(),
        )
        .unwrap();
    }
    let model = b.into_model();
    let line = card(&netlist_of(&model), "C1");
    let tokens: Vec<&str> = line.split_whitespace().collect();
    assert_eq!(tokens[0], "C1");
    assert_eq!(tokens[3], "1e-6", "the value is positional: {line}");
    assert_eq!(tokens[4], "ic=400", "{line}");
    assert_eq!(tokens[5], "v_max=450", "{line}");
}

#[test]
fn a_capacitor_left_at_rest_carries_no_initial_condition_at_all() {
    // The conservative half, and the one that keeps every existing sheet compiling to the
    // netlist it compiled to before: `ic=0` would hand the solver a declared starting vector
    // where it previously had none, and a capacitor across an ideal source would then be
    // refused as inconsistent -- a topology that works today.
    for ic in [json!(0), json!(0.0), json!("")] {
        let model = storage_sheet(
            "C1",
            "passive.capacitor",
            params(&[("C", json!(1e-6)), ("IC", ic.clone())]),
        );
        let line = card(&netlist_of(&model), "C1");
        assert!(
            !line.contains("ic="),
            "IC={ic} means the user said nothing, and said nothing should reach the card: {line}"
        );
    }
}

#[test]
fn a_capacitor_with_no_ic_parameter_at_all_is_unchanged() {
    let model = storage_sheet("C1", "passive.capacitor", params(&[("C", json!(1e-6))]));
    let line = card(&netlist_of(&model), "C1");
    assert!(!line.contains("ic="), "{line}");
    assert_eq!(line.split_whitespace().count(), 4, "{line}");
}

#[test]
fn a_negative_initial_condition_is_carried_rather_than_mistaken_for_nothing() {
    // An inductor's `ic` is signed -- the current from its first node to its second -- so a
    // "means nothing" test that compared magnitudes, or that treated any falsy value as
    // absent, would drop a real declaration.
    let model = storage_sheet(
        "L1",
        "passive.inductor",
        params(&[("L", json!(1e-3)), ("IC", json!(-2))]),
    );
    assert!(card(&netlist_of(&model), "L1").contains("ic=-2"));
}

// ---------------------------------------------------------------------------------------------
// The integrator's initial state and clamps
// ---------------------------------------------------------------------------------------------

/// A step driving an integrator, with whatever parameters the test gives the integrator.
fn integrator_sheet(p: Map<String, Value>) -> Model {
    let mut b = ModelBuilder::new("m", "An integrator reads its own parameters", 10);
    add(
        &mut b,
        "src1",
        "signal.step",
        Paradigm::SignalFlow,
        params(&[
            ("t_step", json!(1e-3)),
            ("before", json!(0)),
            ("after", json!(1)),
        ]),
    );
    add(
        &mut b,
        "int1",
        "control.integrator",
        Paradigm::SignalFlow,
        p,
    );
    b.connect(
        Endpoint::new("src1", "out"),
        Endpoint::new("int1", "in"),
        "signal",
        ConnectOptions::default(),
    )
    .unwrap();
    b.into_model()
}

#[test]
fn an_integrators_clamps_are_the_ones_the_sheet_declares() {
    let model = integrator_sheet(params(&[("lo", json!(-2.5)), ("hi", json!(7))]));
    let line = card(&netlist_of(&model), "int1");
    assert!(line.contains("clamp_lo=-2.5"), "{line}");
    assert!(line.contains("clamp_hi=7"), "{line}");
    assert!(
        !line.contains("1e30"),
        "the fixed sentinel must not survive a declared clamp: {line}"
    );
}

#[test]
fn an_integrators_declared_initial_state_reaches_the_card() {
    let model = integrator_sheet(params(&[("x0", json!(0.5))]));
    let line = card(&netlist_of(&model), "int1");
    // `kind=pid`'s `ic` is the *output* at t = 0, and for a pure integrator (kp = kd = 0,
    // ki = 1) the output is the state -- which is what "Integrator state at t = 0" means.
    assert!(line.contains("ic=0.5"), "{line}");
}

#[test]
fn an_integrator_that_declares_nothing_compiles_to_what_it_always_did() {
    // The sentinel clamps are not decoration: `general-mna`'s `kind=pid` reads `clamp_lo` and
    // `clamp_hi` unconditionally, so leaving them out would make every integrator sheet fail
    // to load. A document that carries no `lo`/`hi` gets the pair it used to get.
    let line = card(&netlist_of(&integrator_sheet(Map::new())), "int1");
    assert!(line.contains("clamp_lo=-1e30"), "{line}");
    assert!(line.contains("clamp_hi=1e30"), "{line}");
    assert!(
        !line.contains("ic="),
        "an undeclared initial state is no initial state: {line}"
    );
    assert!(line.contains("kp=0"), "{line}");
    assert!(line.contains("ki=1"), "{line}");
}

#[test]
fn an_integrator_at_the_catalogue_defaults_compiles_to_what_it_always_did() {
    // The same, but with the defaults written out -- which is how a sheet saved by the editor
    // actually arrives, so this is the case that must not change any recorded netlist.
    let line = card(
        &netlist_of(&integrator_sheet(params(&[
            ("x0", json!(0.0)),
            ("lo", json!(-1e30)),
            ("hi", json!(1e30)),
        ]))),
        "int1",
    );
    assert!(line.contains("clamp_lo=-1e30"), "{line}");
    assert!(line.contains("clamp_hi=1e30"), "{line}");
    assert!(!line.contains("ic="), "{line}");
}

// ---------------------------------------------------------------------------------------------
// The PID's retired form
// ---------------------------------------------------------------------------------------------

/// A step driving a PID, with whatever parameters the test gives it.
fn pid_sheet(extra: &[(&str, Value)]) -> Model {
    let mut p = params(&[
        ("kp", json!(1)),
        ("ki", json!(1)),
        ("kd", json!(0)),
        ("n", json!(100)),
        ("clamp_lo", json!(-10)),
        ("clamp_hi", json!(10)),
    ]);
    for (k, v) in extra {
        p.insert((*k).to_string(), v.clone());
    }
    let mut b = ModelBuilder::new("m", "A retired parameter is refused", 10);
    add(
        &mut b,
        "src1",
        "signal.step",
        Paradigm::SignalFlow,
        params(&[
            ("t_step", json!(1e-3)),
            ("before", json!(0)),
            ("after", json!(1)),
        ]),
    );
    add(&mut b, "pid1", "control.pid", Paradigm::SignalFlow, p);
    b.connect(
        Endpoint::new("src1", "out"),
        Endpoint::new("pid1", "in"),
        "signal",
        ConnectOptions::default(),
    )
    .unwrap();
    b.into_model()
}

#[test]
fn the_catalogue_no_longer_offers_a_form_this_engine_does_not_implement() {
    let entry = catalog()
        .components
        .into_iter()
        .find(|c| c.component.id == "control.pid")
        .expect("control.pid is in the catalogue");
    let value = serde_json::to_value(&entry.component).unwrap();
    let names: Vec<String> = value["params"]
        .as_array()
        .expect("a PID declares parameters")
        .iter()
        .map(|p| p["name"].as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        !names.contains(&"form".to_string()),
        "`form` chose between two transfer functions and the engine builds one: {names:?}"
    );
    // And the rest are still there, so this is a removal and not a casualty.
    for kept in ["kp", "ki", "kd", "n", "clamp_lo", "clamp_hi"] {
        assert!(
            names.contains(&kept.to_string()),
            "{kept} went missing: {names:?}"
        );
    }
}

#[test]
fn a_sheet_that_still_asks_for_the_ideal_form_is_refused_by_name() {
    let model = pid_sheet(&[("form", json!("ideal"))]);
    match compile(&model, "general-simulator") {
        Ok(out) => panic!(
            "compiled an unimplemented transfer function:\n{}",
            out.netlist
        ),
        Err(CompileError::RetiredParam {
            block,
            param,
            value,
            supported,
        }) => {
            assert_eq!(block, "pid1");
            assert_eq!(param, "form");
            assert_eq!(value, "ideal");
            assert_eq!(supported, vec!["parallel".to_string()]);
        }
        Err(other) => panic!("refused for the wrong reason: {other}"),
    }
}

#[test]
fn the_refusal_says_what_it_supports_rather_than_only_that_it_refused() {
    let said = compile(&pid_sheet(&[("form", json!("ideal"))]), "general-simulator")
        .expect_err("refused")
        .to_string();
    assert!(said.contains("pid1"), "{said}");
    assert!(said.contains("form"), "{said}");
    assert!(said.contains("ideal"), "{said}");
    assert!(said.contains("'parallel'"), "{said}");
}

#[test]
fn a_sheet_asking_for_the_form_the_engine_implements_still_compiles() {
    // The other half. A refusal that fired on any document mentioning `form` would break every
    // sheet saved while the field was offered -- which is most of them, since `parallel` was
    // its default.
    for form in [json!("parallel"), json!("")] {
        let line = card(&netlist_of(&pid_sheet(&[("form", form.clone())])), "pid1");
        assert!(line.contains("kind=pid"), "{line}");
        assert!(
            !line.contains("form="),
            "`form` is not a field any card has: {line}"
        );
    }
}

#[test]
fn a_sheet_with_no_form_at_all_compiles() {
    let line = card(&netlist_of(&pid_sheet(&[])), "pid1");
    assert!(line.contains("kp=1"), "{line}");
    assert!(!line.contains("form="), "{line}");
}

// ---------------------------------------------------------------------------------------------
// And the rule, swept rather than spot-checked
// ---------------------------------------------------------------------------------------------

/// Parameters that say what a block's ports *are*, which the editor draws and no card reads --
/// the same four the editor's own gate exempts, for the same reason.
const PORT_SHAPING: &[&str] = &["input_names", "output_names", "n_inputs", "n_operands"];

#[test]
fn no_component_offers_a_parameter_no_card_reads() {
    // The rule #110 states in those words: *"a symbol offering a field the compiler will not
    // read is a field a user fills in for nothing."* Swept here, in the crate that owns both
    // answers, rather than only from the editor's side after a release.
    let caps = capabilities();
    let mut offered_and_unread: Vec<String> = Vec::new();
    let mut checked = 0usize;

    for entry in &catalog().components {
        let Some(type_name) = entry.component.compiles_to.as_deref() else {
            continue;
        };
        let Some(type_caps) = caps.types.iter().find(|t| t.r#type == type_name) else {
            continue;
        };
        // A component that emits no card cannot have a card that reads its parameters, and
        // asking is the wrong question rather than a defect: a Goto's `tag` and an inport's
        // `id`/`kind` are consumed by the shared pipeline before any target is called
        // (decision 0006), and a scope's `t_window` is the editor's own. The editor's gate
        // skips these for the same reason -- `card: "nothing"` -- and none of them is in its
        // table of known disagreements.
        if matches!(type_caps.emits, Emits::Nothing) {
            continue;
        }
        let value = serde_json::to_value(&entry.component).unwrap();
        let declared: Vec<String> = value["params"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|p| {
                p["id"]
                    .as_str()
                    .or_else(|| p["name"].as_str())
                    .unwrap_or_default()
                    .to_string()
            })
            .collect();
        let read: Vec<&str> = type_caps.params.iter().map(|p| p.param.as_str()).collect();
        for name in declared {
            checked += 1;
            if read.contains(&name.as_str()) || PORT_SHAPING.contains(&name.as_str()) {
                continue;
            }
            offered_and_unread.push(format!("{}: '{name}'", entry.component.id));
        }
    }

    assert!(
        offered_and_unread.is_empty(),
        "{} parameter(s) are offered and read by no card:\n  {}",
        offered_and_unread.len(),
        offered_and_unread.join("\n  ")
    );
    assert!(
        checked >= 150,
        "only {checked} parameter(s) swept -- the loop is not running"
    );
}

#[test]
fn the_manifest_reports_the_element_fields_as_parameters_the_card_reads() {
    // The declaration half: carrying `ic` to the card and not saying so in the manifest would
    // leave the editor's gate reporting `param-never-read` on a parameter that is now read.
    for (type_name, param) in [
        ("passive.capacitor", "IC"),
        ("passive.inductor", "IC"),
        ("control.integrator", "x0"),
        ("control.integrator", "lo"),
        ("control.integrator", "hi"),
    ] {
        let type_caps = capabilities()
            .types
            .into_iter()
            .find(|t| t.r#type == type_name)
            .unwrap_or_else(|| panic!("{type_name} is in the manifest"));
        let found = type_caps.params.iter().find(|p| p.param == param);
        let found = found.unwrap_or_else(|| {
            panic!(
                "{type_name} does not report reading '{param}': {:?}",
                type_caps
                    .params
                    .iter()
                    .map(|p| &p.param)
                    .collect::<Vec<_>>()
            )
        });
        assert!(
            !found.required,
            "{type_name}'s '{param}' is omitted when unset, so it is not required"
        );
    }
}
