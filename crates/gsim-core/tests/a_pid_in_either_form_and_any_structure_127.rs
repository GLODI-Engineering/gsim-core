//! gsim-core#127: a `control.pid` is authored in either form and any structure, and always
//! compiles to the engine's one `kind=pid` card.
//!
//! The owner's decision (2026-12-08, on the issue) has two orthogonal axes:
//!
//! | axis | values | what it chooses |
//! |---|---|---|
//! | `structure` | `p`, `pi`, `pd`, `pid` (default) | which terms exist |
//! | `form` | `parallel` (default), `ideal` | how the surviving gains are written |
//!
//! The parallel form is $K_p + \frac{K_i}{s} + K_d s$. The ideal form is
//! $K_p \left(1 + \frac{1}{T_i s} + T_d s\right)$, which is the parallel form under
//! $K_i = K_p / T_i$ and $K_d = K_p T_d$, applied at emission time. So every combination is the
//! existing card with translated gains, and an absent term is a zero gain.
//!
//! $T_i = 0$ on an ideal-form controller that has an integral term is refused by name: it is
//! $K_i \to \infty$, not "no integral action". "No integral action" is spelled by choosing a
//! structure without one, so the refusal is unreachable for a P or a PD.
//!
//! Refusals are matched by their L4 `code`, the API a consumer branches on.

use gsim_core::compile::library::catalog;
use gsim_core::compile::{compile, CompileError};
use gsim_core::diagnostic::Diagnostic;
use gsim_core::document::{ConnectOptions, Endpoint, Model, ModelBuilder, NewBlockSpec, Paradigm};
use serde_json::{json, Map, Value};

fn params(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect()
}

/// A step driving one PID named `pid1`, carrying exactly the parameters given plus its clamps.
fn pid_sheet(pid: &[(&str, Value)]) -> Model {
    let mut b = ModelBuilder::new("m", "PID", 10);
    b.add_block(NewBlockSpec {
        r#type: "signal.step".to_string(),
        paradigm: Paradigm::SignalFlow,
        domain: "control".to_string(),
        id: Some("src1".to_string()),
        params: params(&[
            ("t_step", json!(1e-3)),
            ("before", json!(0)),
            ("after", json!(1)),
        ]),
        ..Default::default()
    })
    .unwrap();
    let mut p = params(&[("clamp_lo", json!(-10)), ("clamp_hi", json!(10))]);
    for (k, v) in pid {
        p.insert((*k).to_string(), v.clone());
    }
    b.add_block(NewBlockSpec {
        r#type: "control.pid".to_string(),
        paradigm: Paradigm::SignalFlow,
        domain: "control".to_string(),
        id: Some("pid1".to_string()),
        params: p,
        ..Default::default()
    })
    .unwrap();
    b.connect(
        Endpoint::new("src1", "out"),
        Endpoint::new("pid1", "in"),
        "signal",
        ConnectOptions::default(),
    )
    .unwrap();
    b.into_model()
}

/// The PID's card, or a panic carrying the refusal.
fn pid_card(pid: &[(&str, Value)]) -> String {
    let out =
        compile(&pid_sheet(pid), "general-simulator").unwrap_or_else(|e| panic!("refused: {e}"));
    out.netlist
        .lines()
        .find(|line| line.split_whitespace().next() == Some("pid1"))
        .unwrap_or_else(|| panic!("no card for pid1:\n{}", out.netlist))
        .to_string()
}

/// The refusal, as the code a consumer branches on, plus the error itself.
fn refusal(pid: &[(&str, Value)]) -> (String, CompileError) {
    match compile(&pid_sheet(pid), "general-simulator") {
        Ok(out) => panic!("compiled, expected a refusal:\n{}", out.netlist),
        Err(e) => (Diagnostic::from_compile_error(&e).code, e),
    }
}

/// One worked set of numbers: $K_p = 2$, $T_i = 0.5$ s, $T_d = 0.01$ s, so $K_i = 4$ and
/// $K_d = 0.02$. Chosen so both quotients are exact in binary floating point, which makes
/// byte-identity a fair thing to ask of the two cards.
const KP: f64 = 2.0;
const TI: f64 = 0.5;
const TD: f64 = 0.01;
const KI: f64 = 4.0;
const KD: f64 = 0.02;

#[test]
fn an_ideal_pid_and_the_parallel_pid_with_the_translated_gains_emit_byte_identical_cards() {
    let ideal = pid_card(&[
        ("form", json!("ideal")),
        ("kp", json!(KP)),
        ("ti", json!(TI)),
        ("td", json!(TD)),
        ("n", json!(100)),
    ]);
    let parallel = pid_card(&[
        ("form", json!("parallel")),
        ("kp", json!(KP)),
        ("ki", json!(KI)),
        ("kd", json!(KD)),
        ("n", json!(100)),
    ]);
    assert_eq!(ideal, parallel);
    assert!(ideal.contains(" kp=2 ki=4 kd=0.02 n=100 "), "{ideal}");
}

#[test]
fn a_pd_in_each_form_emits_the_same_card_with_no_integral_term() {
    // A PD in ideal form is $K_p (1 + T_d s)$: it has no $T_i$, so none is given.
    let ideal = pid_card(&[
        ("structure", json!("pd")),
        ("form", json!("ideal")),
        ("kp", json!(KP)),
        ("td", json!(TD)),
        ("n", json!(100)),
    ]);
    let parallel = pid_card(&[
        ("structure", json!("pd")),
        ("form", json!("parallel")),
        ("kp", json!(KP)),
        ("kd", json!(KD)),
        ("n", json!(100)),
    ]);
    assert_eq!(ideal, parallel);
    assert!(ideal.contains(" kp=2 ki=0 kd=0.02 "), "{ideal}");
}

#[test]
fn a_structure_zeroes_the_terms_it_does_not_have_whatever_the_sheet_carries() {
    // The sheet carries all three gains; the structure is what decides which reach the card.
    let all = [
        ("kp", json!(3)),
        ("ki", json!(5)),
        ("kd", json!(7)),
        ("n", json!(100)),
    ];
    for (structure, want) in [
        ("p", " kp=3 ki=0 kd=0 "),
        ("pi", " kp=3 ki=5 kd=0 "),
        ("pd", " kp=3 ki=0 kd=7 "),
        ("pid", " kp=3 ki=5 kd=7 "),
    ] {
        let mut pid = all.to_vec();
        pid.push(("structure", json!(structure)));
        let card = pid_card(&pid);
        assert!(card.contains(want), "{structure}: {card}");
    }
}

#[test]
fn a_structure_needs_only_the_gains_it_has() {
    // A P carries no `ki`, `kd` or `n` at all and still compiles; the engine needs all four
    // fields, so the absent ones are written as the values that mean "no such term".
    let card = pid_card(&[("structure", json!("p")), ("kp", json!(3))]);
    assert!(card.contains(" kp=3 ki=0 kd=0 n="), "{card}");
    // A PI in ideal form needs $T_i$ and not $T_d$.
    let card = pid_card(&[
        ("structure", json!("pi")),
        ("form", json!("ideal")),
        ("kp", json!(KP)),
        ("ti", json!(TI)),
    ]);
    assert!(card.contains(" kp=2 ki=4 kd=0 "), "{card}");
}

#[test]
fn a_sheet_with_neither_axis_compiles_exactly_as_before() {
    // `pid` and `parallel` are the defaults, so every existing sheet keeps its card.
    let card = pid_card(&[
        ("kp", json!(1)),
        ("ki", json!(1)),
        ("kd", json!(0)),
        ("n", json!(100)),
    ]);
    assert!(
        card.ends_with("kind=pid kp=1 ki=1 kd=0 n=100 clamp_lo=-10 clamp_hi=10 in=src1"),
        "{card}"
    );
}

#[test]
fn an_ideal_pid_with_an_integral_time_of_zero_is_refused_by_name() {
    let (code, error) = refusal(&[
        ("form", json!("ideal")),
        ("kp", json!(KP)),
        ("ti", json!(0)),
        ("td", json!(TD)),
        ("n", json!(100)),
    ]);
    assert_eq!(code, "pid-integral-time-zero", "{error}");
    let said = error.to_string();
    assert!(said.contains("pid1"), "{said}");
    assert!(said.contains("'ti'"), "{said}");
    // It says why, and (in the hint, #162) what to do instead.
    assert!(said.contains("infinite"), "{said}");
    let hint = error.hint().expect("the refusal says what to do");
    assert!(hint.contains("'pd'"), "{hint}");
}

#[test]
fn the_refusal_is_unreachable_for_a_structure_without_an_integral_term() {
    // A PD has no $T_i$, so a stale `ti: 0` left on the sheet means nothing and is not read.
    let card = pid_card(&[
        ("structure", json!("pd")),
        ("form", json!("ideal")),
        ("kp", json!(KP)),
        ("ti", json!(0)),
        ("td", json!(TD)),
        ("n", json!(100)),
    ]);
    assert!(card.contains(" ki=0 "), "{card}");
}

#[test]
fn an_ideal_pid_missing_its_integral_time_is_a_missing_param() {
    let (code, error) = refusal(&[
        ("form", json!("ideal")),
        ("kp", json!(KP)),
        ("td", json!(TD)),
        ("n", json!(100)),
    ]);
    assert_eq!(code, "missing-param", "{error}");
    assert!(error.to_string().contains("ti"), "{error}");
}

#[test]
fn an_ideal_pid_whose_gain_is_not_a_number_is_refused_rather_than_guessed() {
    // The translation is arithmetic, and `"10u"` is text this crate does not parse. The
    // parallel form passes such a token through to the engine untouched; the ideal form
    // cannot, so it says so.
    let (code, error) = refusal(&[
        ("form", json!("ideal")),
        ("kp", json!(KP)),
        ("ti", json!("10u")),
        ("td", json!(TD)),
        ("n", json!(100)),
    ]);
    assert_eq!(code, "pid-gain-not-a-number", "{error}");
    assert!(error.to_string().contains("10u"), "{error}");
}

#[test]
fn an_unknown_structure_or_form_is_an_unknown_variant() {
    for (param, value) in [("structure", "pidd"), ("form", "series")] {
        let (code, error) = refusal(&[
            (param, json!(value)),
            ("kp", json!(1)),
            ("ki", json!(1)),
            ("kd", json!(0)),
            ("n", json!(100)),
        ]);
        assert_eq!(code, "unknown-variant", "{param}: {error}");
    }
}

#[test]
fn the_catalogue_offers_both_axes_with_the_defaults_that_keep_old_sheets() {
    let entry = catalog()
        .components
        .into_iter()
        .find(|c| c.component.id == "control.pid")
        .expect("control.pid is in the catalogue");
    let value = serde_json::to_value(&entry.component).unwrap();
    let params = value["params"]
        .as_array()
        .expect("a PID declares parameters");
    let find = |name: &str| {
        params
            .iter()
            .find(|p| p["name"] == name)
            .unwrap_or_else(|| panic!("no '{name}' in {params:?}"))
            .clone()
    };
    let structure = find("structure");
    assert_eq!(structure["choices"], json!(["p", "pi", "pd", "pid"]));
    assert_eq!(structure["default"], json!("pid"));
    let form = find("form");
    assert_eq!(form["choices"], json!(["parallel", "ideal"]));
    assert_eq!(form["default"], json!("parallel"));
    for name in ["kp", "ki", "kd", "ti", "td", "n", "clamp_lo", "clamp_hi"] {
        find(name);
    }
}
