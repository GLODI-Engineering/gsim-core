//! A composite component: three devices inside, three independently editable values outside
//! (#112).
//!
//! The owner's words for what this is for:
//!
//! > *"I want the possibility to have a resistor which is not only a simple resistor, but a
//! > resistor with for example a series capacitance, a parallel capacitance, a series
//! > inductance, to model a real one. When you double click on them, they are not one
//! > component, but there are many in them, and you can choose the value of any one of them
//! > independently."*
//!
//! Everything in that sentence but the last clause already existed. A `SubcktDef` holds a body,
//! declares formal parameters and an instance overrides them (#111); the solver binds them
//! where the subcircuit is expanded (general-mna#63); a body's reference to its own formal is
//! left alone for the solver while a sheet parameter in the same body is resolved (#121). What
//! was missing was the link between *this outer name* and *that inner device's value*.
//!
//! # What promotion is, in one netlist
//!
//! ```text
//! .subckt RREAL p n R=1000 L=1e-06 C=1e-12
//! R1 p n_mid {R}
//! L1 n_mid n {L}
//! C1 p n {C}
//! .ends RREAL
//!
//! X1 A MID RREAL R=100 L=0.002
//! X2 MID 0 RREAL R=220
//! ```
//!
//! The definition's three formals and their defaults are *the inner devices' own values* — the
//! values a user sees when they open the composite. An instance names only what it changes.
//!
//! # Why it is a document transform and not an emitter feature
//!
//! [`gsim_core::promotion::apply`] rewrites a promoted definition into an ordinary parameterised
//! one and then gets out of the way, so the `.subckt` card's formal list, an instance's tail,
//! the refusal of an undeclared name, §5 substitution and the solver's binding all apply
//! unchanged. The tests below therefore assert the *netlist*, not the transform: if promotion
//! had been taught to the emitter instead, it would have had to be taught to an element card's
//! value, a block card's fields, a composite's expansion and the element fields #283 added —
//! four places it could have been forgotten, and three of them with no test that would notice.

use gsim_core::compile::{compile, CompileError};
use gsim_core::document::ModelParam as Formal;
use gsim_core::document::{
    ConnectOptions, Endpoint, Model, ModelBuilder, ModelParam, NewBlockSpec, NewSubcktInstanceSpec,
    Paradigm, PromotedParam, SubcktDef, SubcktPort, SUBCKT_BOUNDARY_TYPE,
};
use gsim_core::promotion::{apply, PromotionError};
use serde_json::{json, Map, Value};

const R_DEFAULT: f64 = 1000.0;
const L_DEFAULT: f64 = 1e-6;
const C_DEFAULT: f64 = 1e-12;

fn params(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect()
}

fn add(b: &mut ModelBuilder, id: &str, r#type: &str, p: Map<String, Value>) {
    b.add_block(NewBlockSpec {
        r#type: r#type.to_string(),
        paradigm: if r#type == SUBCKT_BOUNDARY_TYPE {
            Paradigm::SpiceSubckt
        } else {
            Paradigm::PhysicalNetwork
        },
        domain: if r#type == SUBCKT_BOUNDARY_TYPE {
            "mixed".to_string()
        } else {
            "physical-electrical".to_string()
        },
        id: Some(id.to_string()),
        params: p,
        ..Default::default()
    })
    .unwrap_or_else(|e| panic!("adding {id}: {e}"));
}

fn wire(b: &mut ModelBuilder, a: (&str, &str), z: (&str, &str), net: Option<&str>) {
    let mut options = ConnectOptions::default();
    if let Some(net) = net {
        options.net = Some(net.to_string());
    }
    b.connect(
        Endpoint::new(a.0, a.1),
        Endpoint::new(z.0, z.1),
        "physical-electrical",
        options,
    )
    .unwrap_or_else(|e| panic!("wiring {}.{} to {}.{}: {e}", a.0, a.1, z.0, z.1));
}

/// The real resistor: `R` in series with `L`, and `C` across the whole thing.
///
/// Built through the same body-as-a-model route the examples use, so this is the shape the
/// editor will produce rather than a hand-assembled struct.
fn real_resistor(promoted: Vec<PromotedParam>) -> SubcktDef {
    let mut def = SubcktDef::new("rreal", "RREAL")
        .expect("a valid def id")
        .with_ports([
            SubcktPort::new("p", "physical-electrical").unwrap(),
            SubcktPort::new("n", "physical-electrical").unwrap(),
        ])
        .with_promoted(promoted);
    let mut b = ModelBuilder::new("__rreal_body", "rreal", 10);
    add(&mut b, "rreal", SUBCKT_BOUNDARY_TYPE, Map::new());
    add(
        &mut b,
        "R1",
        "passive.resistor",
        params(&[("R", json!(R_DEFAULT))]),
    );
    add(
        &mut b,
        "L1",
        "passive.inductor",
        params(&[("L", json!(L_DEFAULT))]),
    );
    add(
        &mut b,
        "C1",
        "passive.capacitor",
        params(&[("C", json!(C_DEFAULT))]),
    );
    wire(&mut b, ("rreal", "p"), ("R1", "p"), None);
    wire(&mut b, ("R1", "n"), ("L1", "p"), Some("mid"));
    wire(&mut b, ("L1", "n"), ("rreal", "n"), None);
    wire(&mut b, ("C1", "p"), ("rreal", "p"), None);
    wire(&mut b, ("C1", "n"), ("rreal", "n"), None);
    let body = b.into_model();
    def.blocks = body.blocks;
    def.wires = body.wires;
    def
}

fn promotions() -> Vec<PromotedParam> {
    vec![
        PromotedParam {
            name: "R".to_string(),
            block: "R1".to_string(),
            param: "R".to_string(),
        },
        PromotedParam {
            name: "L".to_string(),
            block: "L1".to_string(),
            param: "L".to_string(),
        },
        PromotedParam {
            name: "C".to_string(),
            block: "C1".to_string(),
            param: "C".to_string(),
        },
    ]
}

/// Two real resistors in series across a 5 V source, each with its own values.
fn two_real_resistors(x1: Map<String, Value>, x2: Map<String, Value>) -> Model {
    two_real_resistors_from(real_resistor(promotions()), x1, x2)
}

fn two_real_resistors_from(
    def: SubcktDef,
    x1: Map<String, Value>,
    x2: Map<String, Value>,
) -> Model {
    let mut b = ModelBuilder::new("m", "Two real resistors", 10);
    b.add_subckt_def(def).expect("the def is accepted");
    add(
        &mut b,
        "Vin",
        "source.voltage.dc",
        params(&[("V", json!(5))]),
    );
    add(&mut b, "gnd", "routing.ground", Map::new());
    for (id, instance_params) in [("X1", x1), ("X2", x2)] {
        b.instantiate_subckt(NewSubcktInstanceSpec {
            params: instance_params,
            ..NewSubcktInstanceSpec::new("rreal", (0, 0)).with_id(id)
        })
        .expect("the instance is accepted");
    }
    wire(&mut b, ("Vin", "p"), ("X1", "p"), Some("VIN"));
    wire(&mut b, ("X1", "n"), ("X2", "p"), Some("MID"));
    wire(&mut b, ("X2", "n"), ("gnd", "gnd"), None);
    wire(&mut b, ("Vin", "n"), ("gnd", "gnd"), None);
    b.into_model()
}

fn netlist(model: &Model) -> String {
    compile(model, "general-simulator")
        .unwrap_or_else(|e| panic!("the sheet does not compile: {e}"))
        .netlist
}

fn line_starting(netlist: &str, prefix: &str) -> String {
    netlist
        .lines()
        .find(|l| l.split_whitespace().next() == Some(prefix))
        .unwrap_or_else(|| panic!("no line starting '{prefix}' in:\n{netlist}"))
        .to_string()
}

// ---------------------------------------------------------------------------------------------
// The definition
// ---------------------------------------------------------------------------------------------

#[test]
fn the_definition_declares_a_formal_for_every_promoted_value() {
    let model = two_real_resistors(Map::new(), Map::new());
    let header = line_starting(&netlist(&model), ".subckt");
    assert_eq!(
        header,
        format!(".subckt RREAL p n R={R_DEFAULT:?} L=1e-6 C=1e-12").replace("1000.0", "1000"),
        "the ports come first, then the formals in promotion order"
    );
}

#[test]
fn the_default_is_the_inner_devices_own_value() {
    // Not a second default stored beside the promotion: the value a user sees when they open
    // the composite *is* the default, which is the only arrangement under which opening it and
    // reading it cannot mislead.
    let mut def = real_resistor(promotions());
    def.blocks
        .iter_mut()
        .find(|b| b.id == "R1")
        .expect("R1 is in the body")
        .params
        .insert("R".to_string(), json!(47.5));
    let model = two_real_resistors_from(def, Map::new(), Map::new());
    assert!(
        line_starting(&netlist(&model), ".subckt").contains("R=47.5"),
        "{}",
        netlist(&model)
    );
}

#[test]
fn the_inner_device_reads_the_formal_rather_than_a_number() {
    let model = two_real_resistors(Map::new(), Map::new());
    let netlist = netlist(&model);
    let body = netlist
        .split(".subckt RREAL")
        .nth(1)
        .and_then(|rest| rest.split(".ends").next())
        .expect("the body is between the two cards")
        .to_string();
    for (card, reference) in [("R1", "{R}"), ("L1", "{L}"), ("C1", "{C}")] {
        let line = line_starting(&body, card);
        assert!(
            line.ends_with(reference),
            "{card} should read {reference}: {line}"
        );
    }
}

#[test]
fn an_unpromoted_inner_value_stays_a_number() {
    // Promotion is per value, not per device: a composite whose capacitance is deliberately
    // fixed must stay fixed, and nothing about the other two promotions may touch it.
    let only_r = vec![promotions().into_iter().next().unwrap()];
    let model = two_real_resistors_from(real_resistor(only_r), Map::new(), Map::new());
    let netlist = netlist(&model);
    assert!(line_starting(&netlist, "R1").ends_with("{R}"), "{netlist}");
    assert!(
        line_starting(&netlist, "C1").ends_with("1e-12"),
        "{netlist}"
    );
    assert_eq!(
        line_starting(&netlist, ".subckt"),
        ".subckt RREAL p n R=1000",
        "only the promoted value becomes a formal"
    );
}

// ---------------------------------------------------------------------------------------------
// The instances — the acceptance criterion
// ---------------------------------------------------------------------------------------------

#[test]
fn two_instances_of_one_composite_carry_their_own_values() {
    // #112's own "done when": placed twice with different values, compiled to a netlist in
    // which both instances are correct and distinguishable.
    let model = two_real_resistors(
        params(&[("R", json!(100)), ("L", json!(2e-3))]),
        params(&[("R", json!(220))]),
    );
    let netlist = netlist(&model);
    let x1 = line_starting(&netlist, "X1");
    let x2 = line_starting(&netlist, "X2");
    assert_eq!(x1, "X1 VIN MID RREAL R=100 L=0.002");
    assert_eq!(x2, "X2 MID 0 RREAL R=220");
    assert_ne!(
        x1, x2,
        "two instances that compile identically are one instance"
    );
}

#[test]
fn an_instance_names_only_what_it_changes() {
    // A parameter an instance leaves alone is already on the `.subckt` card as the
    // definition's default, and repeating it on every call site would make a deck where the
    // two could silently disagree (#111's rule, inherited).
    let model = two_real_resistors(params(&[("L", json!(5e-3))]), Map::new());
    let netlist = netlist(&model);
    assert_eq!(line_starting(&netlist, "X1"), "X1 VIN MID RREAL L=0.005");
    assert_eq!(line_starting(&netlist, "X2"), "X2 MID 0 RREAL");
}

#[test]
fn an_instance_setting_a_name_the_composite_does_not_promote_is_refused() {
    // The promoted names are the definition's parameters, so #111's refusal covers them with
    // no extra machinery -- asserted because "with no extra machinery" is a claim.
    let model = two_real_resistors(params(&[("Resistance", json!(100))]), Map::new());
    match compile(&model, "general-simulator") {
        Err(CompileError::UndeclaredSubcktParam {
            param, declared, ..
        }) => {
            assert_eq!(param, "Resistance");
            assert_eq!(declared, vec!["R", "L", "C"]);
        }
        Err(other) => panic!("refused for the wrong reason: {other}"),
        Ok(out) => panic!("a mistyped outer name compiled:\n{}", out.netlist),
    }
}

#[test]
fn the_document_keeps_its_promotion_table() {
    // The transform is compile-time, exactly as §5 substitution is. If it rewrote the document
    // the user saves, the next save would delete the composite's own structure -- the editor
    // would no longer know which field drives which device, which is #275's whole input.
    let model = two_real_resistors(params(&[("R", json!(100))]), Map::new());
    let _ = netlist(&model);
    let def = &model.subckt_defs[0];
    assert_eq!(def.promoted.len(), 3);
    assert!(
        def.params.is_empty(),
        "the formals are added by the pass, not the document"
    );
    assert_eq!(
        def.blocks
            .iter()
            .find(|b| b.id == "R1")
            .and_then(|b| b.params.get("R")),
        Some(&json!(R_DEFAULT)),
        "the inner value in the document is still a number"
    );
}

// ---------------------------------------------------------------------------------------------
// What is refused
// ---------------------------------------------------------------------------------------------

fn refusal(promoted: Vec<PromotedParam>) -> PromotionError {
    let model = two_real_resistors_from(real_resistor(promoted), Map::new(), Map::new());
    match apply(&model) {
        Ok(_) => panic!("this promotion was accepted"),
        Err(e) => e,
    }
}

fn one(name: &str, block: &str, param: &str) -> PromotedParam {
    PromotedParam {
        name: name.to_string(),
        block: block.to_string(),
        param: param.to_string(),
    }
}

#[test]
fn promoting_from_a_block_that_is_not_in_the_body_is_refused() {
    let said = refusal(vec![one("R", "R9", "R")]);
    assert!(matches!(said, PromotionError::NoSuchBlock { .. }), "{said}");
    let text = said.to_string();
    assert!(text.contains("R9"), "{text}");
    assert!(
        text.contains("R1"),
        "it lists what the body does have: {text}"
    );
}

#[test]
fn promoting_a_parameter_the_block_does_not_have_is_refused() {
    // The silent version of this is the worst outcome available: an outer field that a user
    // sets and no inner device reads, which is #283's defect wearing a composite's clothes.
    let said = refusal(vec![one("Resistance", "R1", "resistance")]);
    assert!(matches!(said, PromotionError::NoSuchParam { .. }), "{said}");
    let text = said.to_string();
    assert!(text.contains("R1.resistance"), "{text}");
    assert!(
        text.contains("it has R"),
        "it lists what the block does have: {text}"
    );
}

#[test]
fn two_promotions_claiming_one_outer_name_are_refused() {
    let said = refusal(vec![one("R", "R1", "R"), one("R", "L1", "L")]);
    assert!(
        matches!(said, PromotionError::DuplicateName { .. }),
        "{said}"
    );
}

#[test]
fn a_promotion_colliding_with_a_declared_formal_is_refused() {
    let mut def = real_resistor(vec![one("R", "R1", "R")]);
    def.params.push(ModelParam {
        name: "R".to_string(),
        value: json!(10),
        unit: None,
        doc: None,
        extra: Map::new(),
    });
    let model = two_real_resistors_from(def, Map::new(), Map::new());
    match apply(&model) {
        Err(PromotionError::DuplicateName { name, .. }) => assert_eq!(name, "R"),
        Err(other) => panic!("refused for the wrong reason: {other}"),
        Ok(_) => panic!("a promotion silently shadowed a declared formal"),
    }
}

#[test]
fn two_outer_names_driving_one_inner_value_are_refused() {
    // Both would be declared, an instance could set them to different numbers, and the inner
    // device would take whichever was applied last.
    let said = refusal(vec![one("R", "R1", "R"), one("Rser", "R1", "R")]);
    assert!(
        matches!(said, PromotionError::SharedTarget { .. }),
        "{said}"
    );
    let text = said.to_string();
    assert!(text.contains("R1.R"), "{text}");
    assert!(text.contains("Rser"), "{text}");
}

#[test]
fn promoting_over_an_expression_the_author_wrote_is_refused() {
    // The inner value is already parameterised -- by a sheet parameter, or by a formal the
    // author declared by hand. Promotion would overwrite it, and the author's parameterisation
    // would disappear without a word.
    let mut def = real_resistor(vec![one("R", "R1", "R")]);
    def.blocks
        .iter_mut()
        .find(|b| b.id == "R1")
        .unwrap()
        .params
        .insert("R".to_string(), json!("{Rload}"));
    let model = two_real_resistors_from(def, Map::new(), Map::new());
    match apply(&model) {
        Err(PromotionError::OverExpression { value, .. }) => assert_eq!(value, "{Rload}"),
        Err(other) => panic!("refused for the wrong reason: {other}"),
        Ok(_) => panic!("a promotion discarded an expression"),
    }
}

#[test]
fn a_name_that_cannot_be_written_on_a_subckt_card_is_refused() {
    // `general-mna` substitutes `[A-Za-z_][A-Za-z0-9_]*` inside an expression segment, so a
    // name outside that shape would be declared on the card and never substituted into the
    // body: the deck would parse and the value would not arrive.
    for bad in ["2R", "R-ser", "R ser", ""] {
        let said = refusal(vec![one(bad, "R1", "R")]);
        assert!(
            matches!(said, PromotionError::InvalidName { .. }),
            "{bad:?} was accepted as a parameter name: {said}"
        );
    }
}

#[test]
fn a_definition_with_no_promotions_is_untouched() {
    // The pass must be invisible to every document that does not use it, which is all of them
    // until the editor's half lands.
    let model = two_real_resistors_from(real_resistor(Vec::new()), Map::new(), Map::new());
    let before = serde_json::to_string(&model).unwrap();
    let after =
        serde_json::to_string(&apply(&model).expect("no promotions, nothing to refuse")).unwrap();
    assert_eq!(before, after);
    let netlist = netlist(&model);
    assert_eq!(line_starting(&netlist, ".subckt"), ".subckt RREAL p n");
    assert!(line_starting(&netlist, "R1").ends_with("1000"), "{netlist}");
}

// ---------------------------------------------------------------------------------------------
// The order the pass runs in, which is a design claim and therefore needs a test
// ---------------------------------------------------------------------------------------------

#[test]
fn promotion_runs_before_sheet_parameters_are_substituted() {
    // The two orders are indistinguishable for every deck above, and differ for exactly one:
    // an inner value that is a *sheet* parameter reference.
    //
    // Promotion first -- what this crate does -- sees `{Rload}` and refuses, because promoting
    // over it would discard the author's own parameterisation. Substitution first would resolve
    // `{Rload}` to 330 and hand promotion a plain number, which it would then overwrite without
    // a word: the sheet parameter would stop driving the device and nothing would say so. That
    // is the silent case, so it is the one with a test.
    let mut def = real_resistor(vec![one("R", "R1", "R")]);
    def.blocks
        .iter_mut()
        .find(|b| b.id == "R1")
        .unwrap()
        .params
        .insert("R".to_string(), json!("{Rload}"));
    let mut model = two_real_resistors_from(def, Map::new(), Map::new());
    model.params.push(Formal {
        name: "Rload".to_string(),
        value: json!(330),
        unit: None,
        doc: None,
        extra: Map::new(),
    });
    // The sheet parameter really does resolve -- so the refusal below is about the promotion,
    // not about an undeclared name.
    let mut resolvable = model.clone();
    resolvable.subckt_defs[0].promoted.clear();
    assert!(
        line_starting(&netlist(&resolvable), "R1").ends_with("330"),
        "without the promotion, the sheet parameter resolves: {}",
        netlist(&resolvable)
    );

    match compile(&model, "general-simulator") {
        Err(CompileError::BadPromotion(boxed)) => match *boxed {
            PromotionError::OverExpression { value, .. } => assert_eq!(value, "{Rload}"),
            other => panic!("refused for the wrong reason: {other}"),
        },
        Err(other) => panic!("refused for the wrong reason: {other}"),
        Ok(out) => panic!(
            "promotion silently replaced a sheet parameter with its own formal:\n{}",
            out.netlist
        ),
    }
}

#[test]
fn a_body_may_promote_one_value_and_read_a_sheet_parameter_in_another() {
    // The two mechanisms coexist in one body, which is the arrangement #121 settled: a
    // reference to the definition's own formal is left for the solver, and a reference to a
    // sheet parameter is resolved here. Promotion creates the first kind, so this asserts the
    // formals it adds are treated as formals and not as sheet references.
    let mut def = real_resistor(vec![one("R", "R1", "R")]);
    def.blocks
        .iter_mut()
        .find(|b| b.id == "C1")
        .unwrap()
        .params
        .insert("C".to_string(), json!("{Cpar}"));
    let mut model = two_real_resistors_from(def, params(&[("R", json!(100))]), Map::new());
    model.params.push(Formal {
        name: "Cpar".to_string(),
        value: json!(4.7e-9),
        unit: None,
        doc: None,
        extra: Map::new(),
    });
    let netlist = netlist(&model);
    assert!(
        line_starting(&netlist, "R1").ends_with("{R}"),
        "the promoted value stays a reference for the solver: {netlist}"
    );
    assert!(
        line_starting(&netlist, "C1").ends_with("4.7e-9"),
        "the sheet parameter is resolved here: {netlist}"
    );
    assert_eq!(
        line_starting(&netlist, ".subckt"),
        ".subckt RREAL p n R=1000"
    );
    assert_eq!(line_starting(&netlist, "X1"), "X1 VIN MID RREAL R=100");
}
