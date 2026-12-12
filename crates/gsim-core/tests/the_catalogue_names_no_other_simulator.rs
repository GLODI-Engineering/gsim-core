//! No text the catalogue carries names another simulator (gsim-core#248).
//!
//! The catalogue's `doc` strings, labels and descriptions reach users verbatim: the editor's
//! inspector and gsim-tools print them. Four source descriptions said "using <another
//! simulator's name> SIN() semantics", which is both a claim about a product this project does
//! not test against and the wrong reference: the semantics are SPICE's, the standard every such
//! tool implements. So the rule is the documentation rule, made executable: say "SPICE" for the
//! standard netlist language and its waveform conventions, and name no other tool.
//!
//! It checks both the committed library and `catalog_json()`, the bytes a front end receives,
//! because the second adds derived text the first does not hold, and every hint template in
//! `gsim_core::diagnostic::HINTS`, which every front end shows as "what to do" (#249).

use gsim_core::compile::capabilities::capabilities_json;
use gsim_core::compile::library::catalog_json;
use gsim_core::diagnostic::HINTS;
use regex::Regex;
use serde_json::Value;

/// Circuit and system simulators a user might mistake this project's semantics for. Matched as
/// whole words, case-insensitively. "SPICE" itself is the name of the standard and is allowed.
const OTHER_SIMULATORS: &[&str] = &[
    "ngspice",
    "LTspice",
    "PSpice",
    "HSPICE",
    "Xyce",
    "Spectre",
    "PLECS",
    "PSIM",
    "Simulink",
    "Simscape",
    "SIMetrix",
    "Qucs",
    "QucsStudio",
    "Multisim",
    "TINA-TI",
    "Micro-Cap",
    "OrCAD",
    "Saber",
    "SystemVision",
    "MATLAB",
    "Falstad",
    "CircuitLab",
];

fn pattern() -> Regex {
    let alternatives: Vec<String> = OTHER_SIMULATORS.iter().map(|n| regex::escape(n)).collect();
    Regex::new(&format!(r"(?i)\b(?:{})\b", alternatives.join("|"))).expect("a valid pattern")
}

/// Every string in `value`, keys included, with the JSON path that reaches it.
fn strings<'a>(value: &'a Value, path: String, out: &mut Vec<(String, &'a str)>) {
    match value {
        Value::String(s) => out.push((path, s)),
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                strings(item, format!("{path}[{i}]"), out);
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                let here = format!("{path}.{key}");
                out.push((format!("{here} (key)"), key.as_str()));
                strings(item, here, out);
            }
        }
        _ => {}
    }
}

/// The offending strings in one JSON document, as `path: text` lines.
fn offenders(json: &str) -> (usize, Vec<String>) {
    let value: Value = serde_json::from_str(json).expect("the catalogue is JSON");
    let mut all = Vec::new();
    strings(&value, "$".to_string(), &mut all);
    let re = pattern();
    let bad = all
        .iter()
        .filter(|(_, s)| re.is_match(s))
        .map(|(path, s)| format!("{path}: {s}"))
        .collect();
    (all.len(), bad)
}

#[test]
fn no_catalogue_string_names_another_simulator() {
    let library = include_str!("../data/component-library.json");
    for (what, json) in [
        ("data/component-library.json", library.to_string()),
        ("catalog_json()", catalog_json()),
        // The measurement types and their field docs are user text too (#254).
        ("capabilities_json()", capabilities_json()),
    ] {
        let (checked, bad) = offenders(&json);
        // Not vacuous: an empty or unparsed catalogue is a failure, not a pass.
        assert!(
            checked > 1000,
            "{what}: only {checked} strings read; is the catalogue empty?"
        );
        assert!(
            bad.is_empty(),
            "{what} names another simulator in {} string(s). Say \"SPICE\" for the standard \
             and its waveform conventions, and name no other tool:\n  {}",
            bad.len(),
            bad.join("\n  ")
        );
    }
}

#[test]
fn no_hint_template_names_another_simulator() {
    let re = pattern();
    let bad: Vec<String> = HINTS
        .iter()
        .flat_map(|(stage, code, templates)| {
            templates
                .iter()
                .map(move |t| (format!("{stage:?} {code}"), *t))
        })
        .filter(|(_, t)| re.is_match(t))
        .map(|(at, t)| format!("{at}: {t}"))
        .collect();
    assert!(!HINTS.is_empty(), "no hint template was read");
    assert!(
        bad.is_empty(),
        "a hint template names another simulator. Say \"SPICE\" for the standard, and name no \
         other tool:\n  {}",
        bad.join("\n  ")
    );
}

#[test]
fn the_pattern_catches_what_it_is_for_and_allows_spice() {
    let re = pattern();
    assert!(re.is_match("using ngspice SIN() semantics"));
    assert!(re.is_match("as in LTSPICE"));
    assert!(re.is_match("a Simulink-style block"));
    assert!(!re.is_match("using SPICE SIN() semantics"));
    assert!(!re.is_match("a .spice netlist"));
    assert!(!re.is_match("subcircuit"));
}
