//! A measurement's text form: one line in the engine's own syntax (#265).
//!
//! ```text
//! Vout_rms type=rms out=V(vout) from=20m to=40m
//! ```
//!
//! The editor shows `simulation.measurements` two ways, a panel and a text view, and the two
//! must agree exactly. So the text form is written and read here, once, and not by a second
//! parser in the editor. The line is the `kind=measure` card the compiler writes without its
//! `kind=measure`: the name, then `type=`, then the type's fields in [`super::KINDS`] order.
//! A line that carries `kind=measure`, pasted from a netlist, is read the same way.
//!
//! **Numbers** are written with the engine's suffixes, `20m` for 0.02, and read with the
//! engine's grammar: `general-simulator`'s `rules::parse_number`, which reads every number of a
//! `kind=measure` card. `M` and `m` are both milli and mega is `MEG`, so `1M` is 0.001. A
//! suffixed value is read by writing it with an exponent and parsing that, as the engine does,
//! so `20m` is the same `f64` as `0.02` and [`to_text`] then [`from_text`] gives back every
//! number bit for bit.
//!
//! **Columns** count from 1, in characters, and point at the token at fault: the value for a
//! value of the wrong form, the field for a field the type does not take, one past the end of
//! the line for a field that is missing.

use std::collections::BTreeSet;
use std::fmt;

use serde_json::{Map, Value};

use super::{closest, kind, read_one, spell, FieldForm, MeasureField};
use crate::compile::CompileError;

/// Why a line was refused.
#[derive(Debug, Clone, PartialEq)]
pub struct TextError {
    /// The refusal, as compile would report it for the same entry: `BadMeasurement` or
    /// `UnknownMeasuredSignal`. Its index is 0: a line is one entry.
    pub error: Box<CompileError>,
    /// 1-based, in characters. One past the end of the line for a field that is missing.
    pub column: usize,
    /// The field at fault, when the refusal is about one.
    pub field: Option<String>,
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &*self.error {
            CompileError::BadMeasurement {
                name: None, reason, ..
            } => write!(f, "the line {reason}"),
            other => write!(f, "{other}"),
        }
    }
}

impl std::error::Error for TextError {}

/// The line for one `simulation.measurements` entry. An entry compile would refuse is refused
/// here too, with the same reason, so a line is never written for an entry that cannot run.
pub fn to_text(entry: &Value) -> Result<String, super::MeasurementError> {
    let m = read_one(0, entry)?;
    let object = entry.as_object().expect("read_one accepted an object");
    let kind = kind(m.r#type).expect("read_one accepted the type");
    let mut line = format!("{} type={}", m.name, m.r#type);
    for field in kind.fields {
        let Some(value) = object.get(field.name) else {
            continue;
        };
        let text = match field.form {
            FieldForm::Number => spice_text(value.as_f64().expect("read_one accepted a number")),
            _ => spell(field, value).expect("read_one accepted the value"),
        };
        line.push_str(&format!(" {}={text}", field.name));
    }
    Ok(line)
}

/// One token of a line: its text, and the column of its first character.
struct Token<'a> {
    text: &'a str,
    column: usize,
}

fn tokens(line: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut start: Option<(usize, usize)> = None;
    let mut column = 0;
    for (byte, c) in line.char_indices() {
        column += 1;
        if c.is_whitespace() {
            if let Some((b, col)) = start.take() {
                out.push(Token {
                    text: &line[b..byte],
                    column: col,
                });
            }
        } else if start.is_none() {
            start = Some((byte, column));
        }
    }
    if let Some((b, col)) = start {
        out.push(Token {
            text: &line[b..],
            column: col,
        });
    }
    out
}

/// The entry a line spells. When `produced` is given, every signal the line reads must be one
/// of those names, which is what [`crate::compile::produced_signals`] returns for the sheet.
///
/// Numbers come back as JSON reals, whole numbers and occurrences as JSON integers, and every
/// other value as a string, so the entry is the one [`to_text`] was given, numbers equal as
/// numbers.
pub fn from_text(
    line: &str,
    produced: Option<&BTreeSet<String>>,
) -> Result<Map<String, Value>, TextError> {
    let end = line.chars().count() + 1;
    let tokens = tokens(line);
    let bad = |name: Option<&str>, column: usize, field: Option<&str>, reason: String| TextError {
        error: Box::new(CompileError::BadMeasurement {
            index: 0,
            name: name.map(str::to_string),
            reason,
        }),
        column,
        field: field.map(str::to_string),
    };

    let Some(first) = tokens.first() else {
        return Err(bad(
            None,
            1,
            Some("name"),
            "is empty. A measurement starts with its name".to_string(),
        ));
    };
    if first.text.contains('=') {
        return Err(bad(
            None,
            first.column,
            Some("name"),
            format!(
                "starts with '{}'. A measurement starts with its name",
                first.text
            ),
        ));
    }
    let name = first.text;

    // `field -> (value text, column of the field, column of the value)`, in line order.
    let mut given: Vec<(&str, &str, usize, usize)> = Vec::new();
    for token in &tokens[1..] {
        let Some((key, value)) = token.text.split_once('=') else {
            return Err(bad(
                Some(name),
                token.column,
                None,
                format!("has '{}', which is not field=value", token.text),
            ));
        };
        if key.is_empty() {
            return Err(bad(
                Some(name),
                token.column,
                None,
                format!("has '{}', which names no field", token.text),
            ));
        }
        let value_column = token.column + key.chars().count() + 1;
        if value.is_empty() {
            return Err(bad(
                Some(name),
                value_column,
                Some(key),
                format!("sets '{key}' to nothing"),
            ));
        }
        if given.iter().any(|(k, ..)| *k == key) {
            return Err(bad(
                Some(name),
                token.column,
                Some(key),
                format!("sets '{key}' twice"),
            ));
        }
        given.push((key, value, token.column, value_column));
    }
    // A card's `kind=measure`, pasted from a netlist, says nothing a line does not already say.
    if let Some(i) = given.iter().position(|(k, ..)| *k == "kind") {
        let (_, value, _, value_column) = given[i];
        if value != "measure" {
            return Err(bad(
                Some(name),
                value_column,
                Some("kind"),
                format!("sets 'kind' to '{value}'. A measurement is kind=measure"),
            ));
        }
        given.remove(i);
    }

    let mut entry = Map::new();
    entry.insert("name".to_string(), Value::String(name.to_string()));
    let kind = given
        .iter()
        .find(|(k, ..)| *k == "type")
        .and_then(|(_, v, ..)| kind(v));
    for &(key, text, _, value_column) in &given {
        let field = kind.and_then(|k| k.fields.iter().find(|f| f.name == key));
        let value = match field {
            Some(field) => value_of(field, text).ok_or_else(|| {
                bad(
                    Some(name),
                    value_column,
                    Some(key),
                    format!(
                        "sets '{key}' to '{text}', which is not {}",
                        super::describe(field.form)
                    ),
                )
            })?,
            // `type`, and a field the type does not take: kept as written, so the entry check
            // below refuses it with compile's own reason.
            None => Value::String(text.to_string()),
        };
        entry.insert(key.to_string(), value);
    }

    let column_of = |field: Option<&str>, at_value: bool| {
        field
            .and_then(|f| given.iter().find(|(k, ..)| *k == f))
            .map_or(
                end,
                |&(_, _, key_column, value_column)| {
                    if at_value {
                        value_column
                    } else {
                        key_column
                    }
                },
            )
    };
    let m = read_one(0, &Value::Object(entry.clone())).map_err(|e| {
        let column = match e.field.as_deref() {
            Some("name") => first.column,
            // A type the engine does not have is the value's fault.
            Some("type") => column_of(Some("type"), true),
            field => column_of(field, false),
        };
        TextError {
            error: Box::new(CompileError::BadMeasurement {
                index: 0,
                name: e.name,
                reason: e.reason,
            }),
            column,
            field: e.field,
        }
    })?;

    if let Some(produced) = produced {
        for (field, signal) in &m.signals {
            if !produced.contains(signal) {
                return Err(TextError {
                    error: Box::new(CompileError::UnknownMeasuredSignal {
                        measurement: m.name.clone(),
                        field: field.to_string(),
                        signal: signal.clone(),
                        closest: closest(signal, produced.iter(), 3),
                    }),
                    column: column_of(Some(field), true),
                    field: Some(field.to_string()),
                });
            }
        }
    }
    Ok(entry)
}

/// A value's text read as its field's form, or `None` when it is not of that form.
fn value_of(field: &MeasureField, text: &str) -> Option<Value> {
    match field.form {
        FieldForm::Number => parse_number(text).map(Value::from),
        FieldForm::Integer => text.parse::<u64>().ok().map(Value::from),
        FieldForm::Occurrence if text.eq_ignore_ascii_case("last") => {
            Some(Value::String("last".to_string()))
        }
        FieldForm::Occurrence => text.parse::<u64>().ok().filter(|n| *n > 0).map(Value::from),
        FieldForm::Signal | FieldForm::Choice(_) => {
            let value = Value::String(text.to_string());
            spell(field, &value).map(|_| value)
        }
    }
}

/// The engine's number grammar, as `general-simulator`'s `rules::parse_number` reads a
/// `kind=measure` field (general-simulator 0.18.0). The one difference: a value that is not
/// finite is refused, as [`super::read`] refuses one in a document, where the engine would read
/// `inf` and fail later.
pub fn parse_number(raw: &str) -> Option<f64> {
    let raw = raw.trim();
    let value = raw.parse::<f64>().ok().or_else(|| suffixed(raw))?;
    value.is_finite().then_some(value)
}

fn suffixed(raw: &str) -> Option<f64> {
    // Longest first: `meg` must win over `m`, and `mil` too.
    const POWERS: &[(&str, i32)] = &[
        ("meg", 6),
        ("t", 12),
        ("g", 9),
        ("k", 3),
        ("m", -3),
        ("u", -6),
        ("n", -9),
        ("p", -12),
        ("f", -15),
    ];
    let lowered = raw.to_ascii_lowercase();
    if let Some(head) = lowered.strip_suffix("mil") {
        if let Ok(value) = head.parse::<f64>() {
            return Some(value * 25.4e-6);
        }
    }
    for (suffix, exponent) in POWERS {
        if let Some(head) = lowered.strip_suffix(suffix) {
            if head.parse::<f64>().is_ok() {
                if let Ok(value) = format!("{head}e{exponent}").parse::<f64>() {
                    return Some(value);
                }
            }
        }
    }
    None
}

/// `x` with an engineering suffix: `20m`, `1.5k`, `2MEG`, `0`. The digits are the shortest that
/// read back as `x`, moved past the decimal point as text, so [`parse_number`] gives back `x`
/// exactly. Outside the suffixes' range, femto to tera, the exponent form: `1e-18`.
pub fn spice_text(x: f64) -> String {
    if x == 0.0 {
        // `-0` reads back as -0.0, so the sign survives the round trip too.
        return if x.is_sign_negative() { "-0" } else { "0" }.to_string();
    }
    if x < 0.0 {
        return format!("-{}", spice_text(-x));
    }
    // `{:e}` is the shortest round-trip form: `2e-2`, `1.2345e3`.
    let scientific = format!("{x:e}");
    let (mantissa, exponent) = scientific.split_once('e').expect("{:e} writes an exponent");
    let exponent: i32 = exponent.parse().expect("{:e} writes an integer exponent");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let engineering = exponent.div_euclid(3) * 3;
    let suffix = match engineering {
        -15 => "f",
        -12 => "p",
        -9 => "n",
        -6 => "u",
        -3 => "m",
        0 => "",
        3 => "k",
        6 => "MEG",
        9 => "G",
        12 => "T",
        _ => return scientific,
    };
    // The decimal point goes after `shift + 1` digits, shift being 0, 1 or 2.
    let whole = (exponent - engineering) as usize + 1;
    let mut digits = digits;
    while digits.len() < whole {
        digits.push('0');
    }
    let (int, frac) = digits.split_at(whole);
    if frac.is_empty() {
        format!("{int}{suffix}")
    } else {
        format!("{int}.{frac}{suffix}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A deterministic stream of bits, so a failure here is the same failure on every run.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0 ^ (self.0 >> 29)
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    #[test]
    fn a_number_is_written_with_the_engines_suffixes() {
        for (x, text) in [
            (0.02, "20m"),
            (0.04, "40m"),
            (50.0, "50"),
            (1500.0, "1.5k"),
            (2e6, "2MEG"),
            (3e-7, "300n"),
            (4.7e-12, "4.7p"),
            (1e-15, "1f"),
            (1e12, "1T"),
            (999.0, "999"),
            (0.1, "100m"),
            (123456.0, "123.456k"),
            (-0.5, "-500m"),
            (0.0, "0"),
            (-0.0, "-0"),
            (1e-18, "1e-18"),
            (1e15, "1e15"),
        ] {
            assert_eq!(spice_text(x), text, "{x}");
            assert_eq!(parse_number(text), Some(x), "{text}");
        }
    }

    #[test]
    fn every_number_reads_back_as_the_same_bits() {
        let mut rng = Lcg(0x5eed265);
        let mut checked = 0;
        for _ in 0..200_000 {
            let x = f64::from_bits(rng.next());
            if !x.is_finite() {
                continue;
            }
            let text = spice_text(x);
            let back = parse_number(&text).unwrap_or_else(|| panic!("{x:e}: '{text}' unread"));
            assert_eq!(back.to_bits(), x.to_bits(), "{x:e} -> {text} -> {back:e}");
            checked += 1;
        }
        // And numbers a person writes, which random bits almost never are.
        for mantissa in 1..2000u32 {
            for exponent in -20..=16 {
                let x: f64 = format!("{mantissa}e{exponent}").parse().unwrap();
                let back = parse_number(&spice_text(x)).unwrap();
                assert_eq!(back.to_bits(), x.to_bits(), "{x:e}");
                checked += 1;
            }
        }
        assert!(checked > 250_000, "{checked}");
    }

    #[test]
    fn the_grammar_is_the_engines() {
        for (text, x) in [
            ("1M", 1e-3),
            ("1MEG", 1e6),
            ("1meg", 1e6),
            ("300n", 300e-9),
            ("2.5u", 2.5e-6),
            ("1mil", 25.4e-6),
            ("1e3", 1e3),
            (".5", 0.5),
            ("+60", 60.0),
        ] {
            assert_eq!(parse_number(text), Some(x), "{text}");
        }
        // The engine reads a number with nothing after its suffix; a unit after it is not one.
        for text in ["1kohm", "1x", "k", "", "inf", "nan", "1e400"] {
            assert_eq!(parse_number(text), None, "{text}");
        }
    }

    #[test]
    fn the_line_is_the_card_without_kind_measure() {
        let entry = json!({"name": "Vout_rms", "type": "rms", "out": "V(vout)",
                           "from": 0.02, "to": 0.04});
        assert_eq!(
            to_text(&entry).unwrap(),
            "Vout_rms type=rms out=V(vout) from=20m to=40m"
        );
        let entry = json!({"name": "Iin", "type": "four", "out": "I(Vac)", "harmonics": 9,
                           "fundamental": 50});
        // The type's field order, not the entry's.
        assert_eq!(
            to_text(&entry).unwrap(),
            "Iin type=four out=I(Vac) fundamental=50 harmonics=9"
        );
        let back = from_text("Iin type=four out=I(Vac) fundamental=50 harmonics=9", None).unwrap();
        assert_eq!(back["fundamental"], json!(50.0));
        assert_eq!(back["harmonics"], json!(9));
    }

    #[test]
    fn a_pasted_card_reads_as_its_line() {
        let card = "Vout_rms kind=measure type=rms out=V(vout) from=0.02 to=0.04";
        let line = "Vout_rms type=rms out=V(vout) from=20m to=40m";
        assert_eq!(
            from_text(card, None).unwrap(),
            from_text(line, None).unwrap()
        );
    }

    #[test]
    fn an_entry_compile_refuses_has_no_line() {
        let e = to_text(&json!({"name": "V", "type": "rms"})).unwrap_err();
        assert_eq!(e.reason, "needs 'out'");
        assert_eq!(e.field.as_deref(), Some("out"));
    }

    /// `(line, column, field, reason contains)`.
    fn refused(line: &str) -> (usize, Option<String>, String) {
        let e = from_text(line, None).unwrap_err();
        (e.column, e.field.clone(), e.to_string())
    }

    #[test]
    fn a_refused_line_says_which_column() {
        // 1234567890123456789012345678901234567890
        // V type=rms out=V(a) frm=1m
        let cases: &[(&str, usize, Option<&str>, &str)] = &[
            ("", 1, Some("name"), "the line is empty"),
            ("   type=rms", 4, Some("name"), "starts with 'type=rms'"),
            ("1V type=rms out=V(a)", 1, Some("name"), "needs a 'name'"),
            (
                "V type=rms out=V(a) frm=1m",
                21,
                Some("frm"),
                "does not take",
            ),
            ("V type=rms out=V(a) from=", 26, Some("from"), "to nothing"),
            (
                "V type=rms out=V(a) from=1x",
                26,
                Some("from"),
                "not a finite number",
            ),
            ("V type=rms out=V(a) bare", 21, None, "not field=value"),
            ("V type=rms out=V(a) =3", 21, None, "names no field"),
            ("V type=rms out=V(a) to=1 to=2", 26, Some("to"), "twice"),
            ("V type=rms", 11, Some("out"), "needs 'out'"),
            ("V out=V(a)", 11, Some("type"), "has no 'type'"),
            ("V type=rmz out=V(a)", 8, Some("type"), "does not measure"),
            ("V kind=element type=rms", 8, Some("kind"), "kind=measure"),
            (
                "W type=when out=V(a) when_val=1 when_ref=V(b)",
                33,
                Some("when_ref"),
                "exactly one of",
            ),
            (
                "W type=when out=V(a)",
                21,
                Some("when_val"),
                "exactly one of",
            ),
            (
                "F type=find out=V(a) at=1 rise=0",
                32,
                Some("rise"),
                "positive whole",
            ),
            (
                "E type=error out=V(a) ref=V(b) norm=l3",
                37,
                Some("norm"),
                "one of",
            ),
            (
                "H type=four out=V(a) fundamental=50 harmonics=2.5",
                47,
                Some("harmonics"),
                "whole",
            ),
        ];
        let mut wrong = Vec::new();
        for (line, column, field, says) in cases {
            let (got_column, got_field, message) = refused(line);
            if got_column != *column || got_field.as_deref() != *field || !message.contains(says) {
                wrong.push(format!(
                    "{line:?}: column {got_column}, field {got_field:?}, '{message}'; wanted \
                     column {column}, field {field:?}, '{says}'"
                ));
            }
        }
        assert_eq!(wrong, Vec::<String>::new());
    }

    #[test]
    fn a_signal_the_sheet_does_not_produce_is_refused_at_its_column() {
        let produced: BTreeSet<String> =
            ["V(out)", "I(Vac)"].iter().map(|s| s.to_string()).collect();
        let e = from_text("V type=rms out=V(otu)", Some(&produced)).unwrap_err();
        assert_eq!(e.column, 16);
        assert_eq!(e.field.as_deref(), Some("out"));
        match &*e.error {
            CompileError::UnknownMeasuredSignal { closest, .. } => {
                assert_eq!(closest.first().map(String::as_str), Some("V(out)"))
            }
            other => panic!("{other:?}"),
        }
        assert!(from_text("V type=rms out=V(out)", Some(&produced)).is_ok());
        // Without the names, the signal is taken as written.
        assert!(from_text("V type=rms out=V(otu)", None).is_ok());
    }

    /// Two entries are the same when their keys and strings are, and their numbers are equal as
    /// numbers: `50` and `50.0` are one frequency.
    fn same_entry(a: &Map<String, Value>, b: &Map<String, Value>) -> bool {
        a.len() == b.len()
            && a.iter().all(|(k, va)| match (va, b.get(k)) {
                (Value::Number(x), Some(Value::Number(y))) => {
                    x.as_f64().map(f64::to_bits) == y.as_f64().map(f64::to_bits)
                }
                (x, Some(y)) => x == y,
                (_, None) => false,
            })
    }

    fn random_value(rng: &mut Lcg, form: FieldForm) -> Value {
        match form {
            FieldForm::Number => {
                let mantissa = rng.below(1_000_000) as f64 / 1000.0;
                let exponent = rng.below(30) as i32 - 15;
                let sign = if rng.below(4) == 0 { -1.0 } else { 1.0 };
                let x: f64 = format!("{}e{exponent}", sign * mantissa).parse().unwrap();
                if rng.below(5) == 0 {
                    Value::from(f64::from_bits(rng.next() >> 2).min(1e300))
                } else {
                    Value::from(x)
                }
            }
            FieldForm::Integer => Value::from(rng.below(64)),
            FieldForm::Occurrence => {
                if rng.below(4) == 0 {
                    Value::from("last")
                } else {
                    Value::from(1 + rng.below(9))
                }
            }
            FieldForm::Signal => {
                let names = ["V(out)", "I(Vac)", "PWM1", "V(n_C1_p)", "ctrl_y2"];
                Value::from(names[rng.below(names.len() as u64) as usize])
            }
            FieldForm::Choice(choices) => {
                Value::from(choices[rng.below(choices.len() as u64) as usize])
            }
        }
    }

    #[test]
    fn every_type_reads_back_the_entry_it_wrote() {
        let mut rng = Lcg(265);
        let mut problems = Vec::new();
        for k in super::super::KINDS {
            let mut accepted = 0;
            for attempt in 0..20_000 {
                let mut entry = Map::new();
                entry.insert("name".into(), Value::from(format!("M{attempt}")));
                entry.insert("type".into(), Value::from(k.r#type));
                for field in k.fields {
                    if field.required || rng.below(10) < 3 {
                        entry.insert(field.name.into(), random_value(&mut rng, field.form));
                    }
                }
                let entry_value = Value::Object(entry.clone());
                let Ok(line) = to_text(&entry_value) else {
                    continue; // The draw broke one of the type's rules; draw again.
                };
                accepted += 1;
                match from_text(&line, None) {
                    Ok(back) if same_entry(&back, &entry) => {}
                    Ok(back) => problems.push(format!("{entry_value} -> {line} -> {back:?}")),
                    Err(e) => problems.push(format!("{entry_value} -> {line} -> {e}")),
                }
                if accepted == 200 {
                    break;
                }
            }
            if accepted < 50 {
                problems.push(format!("{}: only {accepted} entries drawn", k.r#type));
            }
        }
        assert_eq!(problems, Vec::<String>::new());
    }
}
