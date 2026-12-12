//! Every catalogue parameter that holds a quantity says what it is measured in (#250).
//!
//! The editor's dialog and gsim-tools show `component-library.json` verbatim, so a reader must
//! not need the engine's source to tell a time in seconds from one in microseconds, an angle in
//! degrees from one in radians, or a ratio from a percentage. Each tier parameter of a numeric
//! type (`number`, `integer`, `vector`, `matrix`) carries `unit`: an SI symbol, or `"1"` for a
//! dimensionless value. A value read on a signal is dimensionless, because a signal carries a
//! plain number: a gain, a clamp, a step's level, a signal source's amplitude. A table of
//! columns with different units names one unit per column, comma-separated (`"s, V"`).
//!
//! A string that holds a quantity (a sample period that may also be `variable`, a time shift
//! that may also be `auto`, SPICE PWL pairs) carries a unit too, and is listed below. A name,
//! a path, a choice or a flag carries none.
//!
//! The units were checked against how the engine reads each field; this test holds what was
//! found, and holds it against the parameter's own doc wherever the doc names a unit.

use std::collections::BTreeMap;

use serde_json::Value;

/// The symbols a unit may use. `1` is the SI unit of a dimensionless quantity.
const SYMBOLS: &[&str] = &[
    "1",
    "V",
    "A",
    "\u{3a9}",
    "S",
    "F",
    "H",
    "s",
    "Hz",
    "\u{b0}",
    "1/s",
    "rad/s",
    "Wb",
    "kg\u{b7}m\u{b2}",
    "N\u{b7}m\u{b7}s",
];

const NUMERIC: &[&str] = &["number", "integer", "vector", "matrix"];

/// String parameters whose value is a quantity, with the unit each must declare.
const QUANTITY_STRINGS: &[(&str, &str, &str)] = &[
    ("extensibility.cscript", "ts", "s"),
    ("extensibility.octblock", "ts", "s"),
    ("extensibility.octfunc", "ts", "s"),
    ("extensibility.pyblock", "ts", "s"),
    ("extensibility.pyfunc", "ts", "s"),
    ("source.file", "tshift", "s"),
    ("source.voltage.pwl", "points", "s, V"),
    ("source.current.pwl", "points", "s, A"),
];

/// Words a doc uses for a unit, and the symbol they mean.
const DOC_WORDS: &[(&str, &str)] = &[
    ("seconds", "s"),
    ("hertz", "Hz"),
    (" Hz", "Hz"),
    ("ohms", "\u{3a9}"),
    ("siemens", "S"),
    ("volts", "V"),
    ("amperes", "A"),
    ("farads", "F"),
    ("henries", "H"),
    ("degrees", "\u{b0}"),
    ("rad/s", "rad/s"),
    ("in 1/s", "1/s"),
];

struct Param {
    component: String,
    tier: String,
    id: String,
    kind: String,
    unit: Option<String>,
    doc: String,
}

fn params() -> Vec<Param> {
    let lib: Value = serde_json::from_str(include_str!("../data/component-library.json"))
        .expect("the catalogue is JSON");
    let mut out = Vec::new();
    for c in lib["components"].as_array().expect("components") {
        let component = c["id"].as_str().expect("id").to_string();
        let described: BTreeMap<&str, &str> = c["params"]
            .as_array()
            .map(|ps| {
                ps.iter()
                    .filter_map(|p| Some((p["name"].as_str()?, p["description"].as_str()?)))
                    .collect()
            })
            .unwrap_or_default();
        for f in c["fidelities"].as_array().into_iter().flatten() {
            let tier = f["tier"].as_str().unwrap_or("?").to_string();
            for p in f["params"].as_array().into_iter().flatten() {
                let id = p["id"].as_str().expect("param id").to_string();
                let doc = p["doc"]
                    .as_str()
                    .or_else(|| described.get(id.as_str()).copied())
                    .unwrap_or("")
                    .to_string();
                out.push(Param {
                    component: component.clone(),
                    tier: tier.clone(),
                    kind: p["type"].as_str().expect("param type").to_string(),
                    unit: p["unit"].as_str().map(str::to_string),
                    id,
                    doc,
                });
            }
        }
    }
    assert!(out.len() > 200, "read only {} parameters", out.len());
    out
}

fn quantity_string(p: &Param) -> Option<&'static str> {
    QUANTITY_STRINGS
        .iter()
        .find(|(c, id, _)| *c == p.component && *id == p.id)
        .map(|(_, _, unit)| *unit)
}

fn name(p: &Param) -> String {
    format!("{} ({} tier) {}", p.component, p.tier, p.id)
}

#[test]
fn every_numeric_parameter_declares_a_unit() {
    let missing: Vec<String> = params()
        .iter()
        .filter(|p| NUMERIC.contains(&p.kind.as_str()) && p.unit.is_none())
        .map(name)
        .collect();
    assert!(
        missing.is_empty(),
        "these numeric parameters say neither what they are measured in nor that they are \
         dimensionless (\"unit\": \"1\"):\n  {}",
        missing.join("\n  ")
    );
}

#[test]
fn every_unit_is_built_from_the_known_symbols() {
    let bad: Vec<String> = params()
        .iter()
        .filter_map(|p| {
            let unit = p.unit.as_deref()?;
            let ok = unit.split(", ").all(|u| SYMBOLS.contains(&u));
            (!ok).then(|| format!("{}: {unit:?}", name(p)))
        })
        .collect();
    assert!(bad.is_empty(), "unknown units:\n  {}", bad.join("\n  "));
}

#[test]
fn a_string_holding_a_quantity_declares_its_unit_and_no_other_non_number_does() {
    let mut wrong = Vec::new();
    for p in params() {
        if NUMERIC.contains(&p.kind.as_str()) {
            continue;
        }
        match (quantity_string(&p), p.unit.as_deref()) {
            (Some(want), Some(got)) if want == got => {}
            (Some(want), got) => wrong.push(format!("{} wants {want:?}, has {got:?}", name(&p))),
            (None, Some(got)) => wrong.push(format!(
                "{} is a {}, not a quantity, yet declares {got:?}; list it in QUANTITY_STRINGS \
                 if it holds one",
                name(&p),
                p.kind
            )),
            (None, None) => {}
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_parameter_has_one_unit_in_every_tier() {
    let mut seen: BTreeMap<(String, String), (String, Option<String>)> = BTreeMap::new();
    let mut differ = Vec::new();
    for p in params() {
        let key = (p.component.clone(), p.id.clone());
        match seen.get(&key) {
            Some((tier, unit)) if *unit != p.unit => differ.push(format!(
                "{} {}: {:?} in {tier}, {:?} in {}",
                p.component, p.id, unit, p.unit, p.tier
            )),
            Some(_) => {}
            None => {
                seen.insert(key, (p.tier.clone(), p.unit.clone()));
            }
        }
    }
    assert!(differ.is_empty(), "{}", differ.join("\n"));
}

#[test]
fn a_unit_agrees_with_the_unit_its_doc_names() {
    let mut disagree = Vec::new();
    for p in params() {
        let Some(unit) = p.unit.as_deref() else {
            continue;
        };
        let symbols: Vec<&str> = unit.split(", ").collect();
        for (word, symbol) in DOC_WORDS {
            if p.doc.contains(word) && !symbols.contains(symbol) {
                disagree.push(format!(
                    "{}: the doc says {word:?} but the unit is {unit:?}",
                    name(&p)
                ));
            }
        }
    }
    assert!(disagree.is_empty(), "{}", disagree.join("\n"));
}

#[test]
fn the_checks_catch_what_they_are_for() {
    let bare = Param {
        component: "c".into(),
        tier: "ideal".into(),
        id: "t".into(),
        kind: "number".into(),
        unit: Some("1".into()),
        doc: "Delay in seconds.".into(),
    };
    let symbols: Vec<&str> = bare.unit.as_deref().unwrap().split(", ").collect();
    assert!(DOC_WORDS
        .iter()
        .any(|(w, s)| bare.doc.contains(w) && !symbols.contains(s)));
    assert!(!"us".split(", ").all(|u| SYMBOLS.contains(&u)));
    assert!("s, V".split(", ").all(|u| SYMBOLS.contains(&u)));
}
