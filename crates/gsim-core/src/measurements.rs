//! A sheet's measurements: `simulation.measurements`, compiled to `kind=measure` cards (#254).
//!
//! A measurement is a statement about the run, the RMS of an input current or the THD of an
//! output voltage, evaluated by the engine over the finished trace and written to
//! `<netlist stem>.log`. It has no ports and stamps nothing, so it is a list on the sheet and
//! not a block on the canvas.
//!
//! ```json
//! "simulation": {
//!   "measurements": [
//!     {"name": "Vout_rms", "type": "rms", "out": "V(out)", "from": 0.02, "to": 0.04},
//!     {"name": "Iin", "type": "four", "out": "I(Vac)", "fundamental": 50, "harmonics": 9}
//!   ]
//! }
//! ```
//!
//! Each entry has a `name` (the result's name in the `.log`), a `type`, and the engine's own
//! fields for that type, spelled as the engine spells them, so a card is the entry written out
//! and nothing is translated. [`KINDS`] is the engine's field set per type, read from
//! general-simulator's `crates/general-simulator-cli/src/measure.rs`; it is published through
//! [`crate::compile::capabilities`] so a front end builds its form from it rather than from a
//! copy.
//!
//! Refused at compile time, so the deck the engine reads never carries one of these:
//! - an entry that is not an object, has no usable `name`, repeats a name, or names a `type`
//!   the engine does not have;
//! - a field the type does not take, a missing required field, a value of the wrong form, or
//!   two fields the type takes only one of;
//! - a signal reference that the netlist does not produce. The produced names are the engine's
//!   output columns: `V(<net>)` for every net but the reference, `I(<name>)` for the branch
//!   current of every `V`, `L`, `E` and `H` card, and the name of every signal block, including
//!   the extra names its `outputs=` list declares. [`crate::compile::provenance`] collects them
//!   while it walks the sheet.

use serde::Serialize;
use serde_json::{Map, Value};

use crate::document::Model;

pub mod text;
pub use text::{from_text, to_text, TextError};

/// The form a field's value takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "form", content = "choices", rename_all = "snake_case")]
pub enum FieldForm {
    /// A number, in SI units: a time in seconds, a frequency in hertz.
    Number,
    /// A whole number.
    Integer,
    /// The name of an output column: `V(<net>)`, `I(<element>)` or a signal block's name.
    Signal,
    /// Which crossing counts: a positive whole number (1 is the first) or `"last"`.
    Occurrence,
    /// One of a fixed set of words.
    Choice(&'static [&'static str]),
}

/// One field a measurement type takes.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct MeasureField {
    pub name: &'static str,
    #[serde(flatten)]
    pub form: FieldForm,
    pub required: bool,
    pub doc: &'static str,
}

/// One measurement type, as the engine evaluates it.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct MeasureKind {
    /// The engine's `type=` value.
    pub r#type: &'static str,
    pub doc: &'static str,
    /// What the `.log` holds for an entry named `NAME`.
    pub results: &'static str,
    pub fields: &'static [MeasureField],
    /// Groups of fields of which at most one may be given.
    pub at_most_one_of: &'static [&'static [&'static str]],
    /// Groups of fields of which exactly one must be given.
    pub one_of: &'static [&'static [&'static str]],
    /// `(field, group)`: when the field is given, exactly one of the group must be too.
    pub needs: &'static [(&'static str, &'static [&'static str])],
}

const fn f(name: &'static str, form: FieldForm, required: bool, doc: &'static str) -> MeasureField {
    MeasureField {
        name,
        form,
        required,
        doc,
    }
}

use FieldForm::{Integer, Number, Occurrence, Signal};

const OUT: MeasureField = f("out", Signal, true, "The signal measured.");
const FROM: MeasureField = f("from", Number, false, "Start of the window, in seconds.");
const TO: MeasureField = f("to", Number, false, "End of the window, in seconds.");
const TD: MeasureField = f(
    "td",
    Number,
    false,
    "Delay before the window opens, in seconds.",
);

/// A one-signal reduction over a window: `max`, `rms` and their kin.
macro_rules! reduction {
    ($type:literal, $doc:literal) => {
        MeasureKind {
            r#type: $type,
            doc: $doc,
            results: "NAME = the value",
            fields: &[OUT, FROM, TO, TD],
            at_most_one_of: &[],
            one_of: &[],
            needs: &[],
        }
    };
}

/// A value read at a time, or when a signal crosses a threshold: `deriv` and `find`.
macro_rules! at_or_when {
    ($type:literal, $doc:literal) => {
        MeasureKind {
            r#type: $type,
            doc: $doc,
            results: "NAME = the value",
            fields: &[
                OUT,
                f("at", Number, false, "The time to read at, in seconds."),
                f(
                    "when",
                    Signal,
                    false,
                    "The signal whose crossing sets the time.",
                ),
                f("when_val", Number, false, "The level `when` crosses."),
                f("when_ref", Signal, false, "A signal `when` crosses."),
                FROM,
                TO,
                TD,
                f("rise", Occurrence, false, "Which rising crossing counts."),
                f("fall", Occurrence, false, "Which falling crossing counts."),
                f(
                    "cross",
                    Occurrence,
                    false,
                    "Which crossing, either way, counts.",
                ),
            ],
            at_most_one_of: &[&["when_val", "when_ref"], &["rise", "fall", "cross"]],
            one_of: &[&["at", "when"]],
            needs: &[("when", &["when_val", "when_ref"])],
        }
    };
}

/// A signal's switching measured against an on and an off level: `freq`, `on_time`,
/// `off_time`.
macro_rules! switching {
    ($type:literal, $doc:literal) => {
        MeasureKind {
            r#type: $type,
            doc: $doc,
            results: "NAME = the value",
            fields: &[
                OUT,
                f(
                    "on",
                    Number,
                    true,
                    "The level above which the signal is on.",
                ),
                f(
                    "off",
                    Number,
                    true,
                    "The level below which the signal is off.",
                ),
                FROM,
                TO,
                TD,
            ],
            at_most_one_of: &[],
            one_of: &[],
            needs: &[],
        }
    };
}

/// A signal compared with a reference signal: `err1`, `err2`.
macro_rules! relative_error {
    ($type:literal, $doc:literal) => {
        MeasureKind {
            r#type: $type,
            doc: $doc,
            results: "NAME = the value",
            fields: &[
                OUT,
                f("ref", Signal, true, "The reference signal."),
                f(
                    "minval",
                    Number,
                    false,
                    "Floor of the denominator, so a reference near 0 does not divide by 0.",
                ),
                f(
                    "ymin",
                    Number,
                    false,
                    "Ignore samples whose |reference| is below this.",
                ),
                f(
                    "ymax",
                    Number,
                    false,
                    "Ignore samples whose |reference| is above this.",
                ),
                // A comparison windows like any other measurement (#301). The engine compares
                // sample by sample rather than integrating, so until general-simulator#303 it
                // accepted `from=`/`to=` and read the whole run anyway; 0.20.1 honours them,
                // and `in_window` applies `max(from, td)` as the lower end exactly as a
                // reduction does.
                FROM,
                TO,
                TD,
            ],
            at_most_one_of: &[],
            one_of: &[],
            needs: &[],
        }
    };
}

/// The measurement types general-simulator evaluates, and the fields each takes.
pub const KINDS: &[MeasureKind] = &[
    reduction!("max", "The largest value in the window."),
    reduction!("min", "The smallest value in the window."),
    reduction!("max_at", "The time of the largest value in the window."),
    reduction!("min_at", "The time of the smallest value in the window."),
    reduction!(
        "pp",
        "Peak to peak: largest minus smallest value in the window."
    ),
    reduction!("avg", "The time-weighted average over the window."),
    reduction!("rms", "The time-weighted RMS over the window."),
    reduction!("integ", "The integral over the window."),
    at_or_when!(
        "deriv",
        "The time derivative, at a time or when a signal crosses a threshold."
    ),
    at_or_when!(
        "find",
        "The value, at a time or when a signal crosses a threshold."
    ),
    MeasureKind {
        r#type: "when",
        doc: "The time at which the signal crosses a level or another signal.",
        results: "NAME = the time, in seconds",
        fields: &[
            OUT,
            f("when_val", Number, false, "The level crossed."),
            f("when_ref", Signal, false, "A signal crossed."),
            FROM,
            TO,
            TD,
            f("rise", Occurrence, false, "Which rising crossing counts."),
            f("fall", Occurrence, false, "Which falling crossing counts."),
            f(
                "cross",
                Occurrence,
                false,
                "Which crossing, either way, counts.",
            ),
        ],
        at_most_one_of: &[&["rise", "fall", "cross"]],
        one_of: &[&["when_val", "when_ref"]],
        needs: &[],
    },
    MeasureKind {
        r#type: "trig_targ",
        doc: "The time from a trigger event to a target event: a rise time, a delay.",
        results: "NAME = target time minus trigger time, in seconds",
        fields: &[
            f(
                "trig_at",
                Number,
                false,
                "The trigger as a fixed time, in seconds.",
            ),
            f(
                "trig_var",
                Signal,
                false,
                "The signal whose crossing is the trigger.",
            ),
            f("trig_val", Number, false, "The level `trig_var` crosses."),
            f("trig_ref", Signal, false, "A signal `trig_var` crosses."),
            f(
                "trig_frac_max",
                Number,
                false,
                "The level as a fraction of `trig_var`'s maximum, 0.1 for 10 %.",
            ),
            f(
                "trig_from",
                Number,
                false,
                "Start of the trigger window, in seconds.",
            ),
            f(
                "trig_to",
                Number,
                false,
                "End of the trigger window, in seconds.",
            ),
            f(
                "trig_td",
                Number,
                false,
                "Delay before the trigger window, in seconds.",
            ),
            f(
                "trig_rise",
                Occurrence,
                false,
                "Which rising crossing triggers.",
            ),
            f(
                "trig_fall",
                Occurrence,
                false,
                "Which falling crossing triggers.",
            ),
            f(
                "trig_cross",
                Occurrence,
                false,
                "Which crossing, either way, triggers.",
            ),
            f(
                "targ_at",
                Number,
                false,
                "The target as a fixed time, in seconds.",
            ),
            f(
                "targ_var",
                Signal,
                false,
                "The signal whose crossing is the target.",
            ),
            f("targ_val", Number, false, "The level `targ_var` crosses."),
            f("targ_ref", Signal, false, "A signal `targ_var` crosses."),
            f(
                "targ_frac_max",
                Number,
                false,
                "The level as a fraction of `targ_var`'s maximum, 0.9 for 90 %.",
            ),
            f(
                "targ_from",
                Number,
                false,
                "Start of the target window, in seconds.",
            ),
            f(
                "targ_to",
                Number,
                false,
                "End of the target window, in seconds.",
            ),
            f(
                "targ_td",
                Number,
                false,
                "Delay before the target window, in seconds.",
            ),
            f(
                "targ_rise",
                Occurrence,
                false,
                "Which rising crossing is the target.",
            ),
            f(
                "targ_fall",
                Occurrence,
                false,
                "Which falling crossing is the target.",
            ),
            f(
                "targ_cross",
                Occurrence,
                false,
                "Which crossing, either way, is the target.",
            ),
        ],
        at_most_one_of: &[
            &["trig_val", "trig_ref", "trig_frac_max"],
            &["trig_rise", "trig_fall", "trig_cross"],
            &["targ_val", "targ_ref", "targ_frac_max"],
            &["targ_rise", "targ_fall", "targ_cross"],
        ],
        one_of: &[&["trig_at", "trig_var"], &["targ_at", "targ_var"]],
        needs: &[
            ("trig_var", &["trig_val", "trig_ref", "trig_frac_max"]),
            ("targ_var", &["targ_val", "targ_ref", "targ_frac_max"]),
        ],
    },
    switching!("freq", "The switching frequency, in hertz."),
    switching!("on_time", "The average time on per cycle, in seconds."),
    switching!("off_time", "The average time off per cycle, in seconds."),
    MeasureKind {
        r#type: "four",
        doc: "Fourier analysis at a fundamental frequency: each harmonic's magnitude and phase, \
              and the THD.",
        results: "NAME_dc; NAME_h<k>_mag and NAME_h<k>_phase_deg for k = 1 to harmonics - 1; \
                  NAME_thd_percent when harmonics is 3 or more",
        fields: &[
            OUT,
            f(
                "fundamental",
                Number,
                true,
                "The fundamental frequency, in hertz.",
            ),
            f(
                "harmonics",
                Integer,
                true,
                "How many terms, the DC term included: 5 gives DC and harmonics 1 to 4.",
            ),
            FROM,
            TO,
            TD,
        ],
        at_most_one_of: &[],
        one_of: &[],
        needs: &[],
    },
    relative_error!(
        "err1",
        "The mean relative error of the signal against a reference."
    ),
    relative_error!(
        "err2",
        "The RMS relative error of the signal against a reference."
    ),
    MeasureKind {
        r#type: "error",
        doc: "A norm of the difference between the signal and a reference.",
        results: "NAME = the value",
        fields: &[
            OUT,
            f("ref", Signal, true, "The reference signal."),
            f(
                "norm",
                FieldForm::Choice(&["l1", "l2", "infnorm"]),
                false,
                "Which norm; l2 when left out.",
            ),
            // See the note in `relative_error!`: the same window, for the same reason (#301).
            FROM,
            TO,
            TD,
        ],
        at_most_one_of: &[],
        one_of: &[],
        needs: &[],
    },
];

/// The type named `name`, if the engine has it.
pub fn kind(name: &str) -> Option<&'static MeasureKind> {
    KINDS.iter().find(|k| k.r#type == name)
}

/// One measurement, checked against its type and ready to be written as a card.
#[derive(Debug, Clone, PartialEq)]
pub struct Measurement {
    pub name: String,
    pub r#type: &'static str,
    /// `(field, value as the card spells it)`, in the type's field order.
    pub fields: Vec<(&'static str, String)>,
    /// `(field, signal)` for every field naming a signal.
    pub signals: Vec<(&'static str, String)>,
}

/// Why `simulation.measurements` was refused, before any signal is looked up.
#[derive(Debug, Clone, PartialEq)]
pub struct MeasurementError {
    /// The entry's position in the list.
    pub index: usize,
    /// The entry's name, when it has a usable one.
    pub name: Option<String>,
    /// The field the reason is about, when it is about one: a field the type does not take,
    /// a value of the wrong form, a required field that is missing, the second of two fields
    /// the type takes only one of. The text form reads it to say which column is wrong.
    pub field: Option<String>,
    pub reason: String,
}

/// Every entry of `simulation.measurements`, checked against [`KINDS`]. An absent list is no
/// measurement; anything else that is not a list of objects is refused.
pub fn read(model: &Model) -> Result<Vec<Measurement>, MeasurementError> {
    let Some(list) = model.simulation.get("measurements") else {
        return Ok(Vec::new());
    };
    let Some(entries) = list.as_array() else {
        return Err(MeasurementError {
            index: 0,
            name: None,
            field: None,
            reason: "simulation.measurements is not a list".to_string(),
        });
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let m = read_one(index, entry)?;
        if !seen.insert(m.name.to_ascii_lowercase()) {
            return Err(MeasurementError {
                index,
                name: Some(m.name.clone()),
                field: Some("name".to_string()),
                reason: format!("the name '{}' is used by an earlier measurement", m.name),
            });
        }
        out.push(m);
    }
    Ok(out)
}

pub(crate) fn read_one(index: usize, entry: &Value) -> Result<Measurement, MeasurementError> {
    let fail = |name: Option<&str>, field: Option<&str>, reason: String| MeasurementError {
        index,
        name: name.map(str::to_string),
        field: field.map(str::to_string),
        reason,
    };
    let Some(object) = entry.as_object() else {
        return Err(fail(None, None, "is not an object".to_string()));
    };
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| is_name(n))
        .ok_or_else(|| {
            fail(
                None,
                Some("name"),
                "needs a 'name' that starts with a letter and holds only letters, digits and '_'"
                    .to_string(),
            )
        })?;
    let named = |field: &str, reason: String| fail(Some(name), Some(field), reason);
    let type_name = object
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| named("type", "has no 'type'".to_string()))?;
    let kind = kind(type_name).ok_or_else(|| {
        named(
            "type",
            format!(
                "has type '{type_name}', which the engine does not measure. The types are: {}",
                KINDS
                    .iter()
                    .map(|k| k.r#type)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
    })?;

    for key in object.keys() {
        if key != "name" && key != "type" && !kind.fields.iter().any(|f| f.name == key) {
            return Err(named(
                key,
                format!(
                    "sets '{key}', which a '{type_name}' measurement does not take. It takes: {}",
                    kind.fields
                        .iter()
                        .map(|f| f.name)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ));
        }
    }
    let given = |field: &str| object.contains_key(field);
    for field in kind.fields.iter().filter(|f| f.required) {
        if !given(field.name) {
            return Err(named(field.name, format!("needs '{}'", field.name)));
        }
    }
    for group in kind.at_most_one_of {
        let set: Vec<&str> = group.iter().copied().filter(|f| given(f)).collect();
        if set.len() > 1 {
            return Err(named(
                set[1],
                format!(
                    "sets {}, of which a '{type_name}' measurement takes one",
                    quoted(&set)
                ),
            ));
        }
    }
    for group in kind.one_of {
        let set: Vec<&str> = group.iter().copied().filter(|f| given(f)).collect();
        if set.len() != 1 {
            // Two given: the second is the one to take out. None given: the first is the one
            // to add, and it is not on the line, so the text form points past the end.
            let field = set.get(1).unwrap_or(&group[0]);
            return Err(named(
                field,
                format!("needs exactly one of {}", quoted(group)),
            ));
        }
    }
    for (field, group) in kind.needs {
        if given(field) && group.iter().filter(|f| given(f)).count() != 1 {
            return Err(named(
                field,
                format!(
                    "sets '{field}', which needs exactly one of {}",
                    quoted(group)
                ),
            ));
        }
    }

    let mut fields = Vec::new();
    let mut signals = Vec::new();
    for field in kind.fields {
        let Some(value) = object.get(field.name) else {
            continue;
        };
        let text = spell(field, value).ok_or_else(|| {
            named(
                field.name,
                format!(
                    "sets '{}' to {value}, which is not {}",
                    field.name,
                    describe(field.form)
                ),
            )
        })?;
        if field.form == Signal {
            signals.push((field.name, text.clone()));
        }
        fields.push((field.name, text));
    }
    Ok(Measurement {
        name: name.to_string(),
        r#type: kind.r#type,
        fields,
        signals,
    })
}

/// A measurement's name becomes a card name and a `.log` key, so it is one token.
pub(crate) fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The value as a card field spells it, or `None` when it is not of the field's form.
fn spell(field: &MeasureField, value: &Value) -> Option<String> {
    match field.form {
        Number => value
            .as_f64()
            .filter(|v| v.is_finite())
            .map(crate::compile::spec::format_number),
        Integer => value.as_u64().map(|v| v.to_string()),
        Signal => value
            .as_str()
            .filter(|s| !s.is_empty() && !s.chars().any(char::is_whitespace))
            .map(str::to_string),
        Occurrence => match value {
            Value::Number(n) => n.as_u64().filter(|n| *n > 0).map(|n| n.to_string()),
            Value::String(s) if s.eq_ignore_ascii_case("last") => Some("last".to_string()),
            _ => None,
        },
        FieldForm::Choice(choices) => value
            .as_str()
            .filter(|s| choices.contains(s))
            .map(str::to_string),
    }
}

fn describe(form: FieldForm) -> String {
    match form {
        Number => "a finite number".to_string(),
        Integer => "a whole number".to_string(),
        Signal => "a signal name with no spaces".to_string(),
        Occurrence => "a positive whole number or \"last\"".to_string(),
        FieldForm::Choice(choices) => format!("one of {}", quoted(choices)),
    }
}

fn quoted(names: &[&str]) -> String {
    names
        .iter()
        .map(|n| format!("'{n}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The `kind=measure` card for one measurement.
pub fn card(m: &Measurement) -> String {
    let mut card = format!("{} kind=measure type={}", m.name, m.r#type);
    for (field, value) in &m.fields {
        card.push_str(&format!(" {field}={value}"));
    }
    card
}

/// Up to `n` produced names closest to `wanted`, closest first. Case is ignored when comparing
/// and kept in the answer, since the engine matches a column name exactly.
pub fn closest<'a>(
    wanted: &str,
    produced: impl Iterator<Item = &'a String>,
    n: usize,
) -> Vec<String> {
    let wanted = wanted.to_ascii_lowercase();
    let mut scored: Vec<(usize, &String)> = produced
        .map(|name| (distance(&wanted, &name.to_ascii_lowercase()), name))
        .collect();
    scored.sort();
    let limit = wanted.chars().count().max(3) / 2 + 1;
    scored
        .into_iter()
        .filter(|(d, _)| *d <= limit)
        .take(n)
        .map(|(_, name)| name.clone())
        .collect()
}

/// Edit distance, by characters.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// The JSON object a measurement field is published as. Kept beside [`KINDS`] so the two
/// cannot disagree about a field's spelling.
pub fn kinds_json() -> Vec<Map<String, Value>> {
    KINDS
        .iter()
        .map(|k| match serde_json::to_value(k) {
            Ok(Value::Object(map)) => map,
            _ => unreachable!("a MeasureKind serialises to an object"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn model_with(measurements: Value) -> Model {
        let mut model = crate::document::ModelBuilder::new("m", "M", 10).into_model();
        model
            .simulation
            .insert("measurements".to_string(), measurements);
        model
    }

    fn reason(measurements: Value) -> String {
        read(&model_with(measurements)).unwrap_err().reason
    }

    #[test]
    fn an_entry_becomes_a_card_with_the_engines_own_field_names() {
        let read = read(&model_with(json!([
            {"name": "Vrms", "type": "rms", "out": "V(out)", "from": 0.02, "to": 0.04},
            {"name": "I", "type": "four", "out": "I(V1)", "fundamental": 50, "harmonics": 5},
            {"name": "Tr", "type": "trig_targ", "trig_var": "V(out)", "trig_frac_max": 0.1,
             "trig_rise": 1, "targ_var": "V(out)", "targ_frac_max": 0.9, "targ_rise": "last"},
        ])))
        .unwrap();
        let cards: Vec<String> = read.iter().map(card).collect();
        assert_eq!(
            cards[0],
            "Vrms kind=measure type=rms out=V(out) from=0.02 to=0.04"
        );
        assert_eq!(
            cards[1],
            "I kind=measure type=four out=I(V1) fundamental=50 harmonics=5"
        );
        assert_eq!(
            cards[2],
            "Tr kind=measure type=trig_targ trig_var=V(out) trig_frac_max=0.1 trig_rise=1 \
             targ_var=V(out) targ_frac_max=0.9 targ_rise=last"
        );
        assert_eq!(
            read[2].signals,
            vec![
                ("trig_var", "V(out)".to_string()),
                ("targ_var", "V(out)".to_string())
            ]
        );
    }

    #[test]
    fn what_the_engine_would_refuse_is_refused_here_first() {
        assert!(reason(json!({"x": 1})).contains("not a list"));
        assert!(reason(json!([{"type": "rms"}])).contains("'name'"));
        assert!(reason(json!([{"name": "a", "type": "thd"}])).contains("does not measure"));
        assert!(reason(json!([{"name": "a", "type": "rms"}])).contains("needs 'out'"));
        assert!(
            reason(json!([{"name": "a", "type": "rms", "out": "V(x)", "fundamental": 50}]))
                .contains("does not take")
        );
        assert!(
            reason(json!([{"name": "a", "type": "find", "out": "V(x)"}]))
                .contains("exactly one of 'at', 'when'")
        );
        assert!(reason(json!([
            {"name": "a", "type": "find", "out": "V(x)", "when": "V(y)"}
        ]))
        .contains("needs exactly one of 'when_val', 'when_ref'"));
        assert!(reason(json!([
            {"name": "a", "type": "when", "out": "V(x)", "when_val": 1, "rise": 1, "fall": 2}
        ]))
        .contains("takes one"));
        assert!(reason(json!([
            {"name": "a", "type": "four", "out": "V(x)", "fundamental": 50, "harmonics": 2.5}
        ]))
        .contains("whole number"));
        assert!(reason(json!([
            {"name": "a", "type": "rms", "out": "V(x)"},
            {"name": "A", "type": "avg", "out": "V(x)"}
        ]))
        .contains("earlier measurement"));
    }

    #[test]
    fn no_list_is_no_measurement() {
        let model = crate::document::ModelBuilder::new("m", "M", 10).into_model();
        assert_eq!(read(&model).unwrap(), Vec::new());
    }

    #[test]
    fn the_closest_names_are_near_ones_only() {
        let produced = [
            "V(out)".to_string(),
            "V(in)".to_string(),
            "I(V1)".to_string(),
        ];
        assert_eq!(closest("V(OUT1)", produced.iter(), 3)[0], "V(out)");
        assert!(closest("something_else_entirely", produced.iter(), 3).is_empty());
    }

    #[test]
    fn every_kind_names_each_field_once_and_its_groups_name_its_fields() {
        for k in KINDS {
            let names: Vec<&str> = k.fields.iter().map(|f| f.name).collect();
            let unique: std::collections::BTreeSet<&str> = names.iter().copied().collect();
            assert_eq!(names.len(), unique.len(), "{}: a field twice", k.r#type);
            let groups = k
                .at_most_one_of
                .iter()
                .chain(k.one_of)
                .flat_map(|g| g.iter())
                .chain(
                    k.needs
                        .iter()
                        .flat_map(|(f, g)| std::iter::once(f).chain(g.iter())),
                );
            for field in groups {
                assert!(
                    unique.contains(field),
                    "{}: a group names '{field}'",
                    k.r#type
                );
            }
        }
    }
}
