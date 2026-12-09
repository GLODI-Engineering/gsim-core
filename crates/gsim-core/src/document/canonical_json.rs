//! Writing a `.gsim_sch`: the format's key order, the format's number text.
//!
//! # Why `serde_json::to_string_pretty` is not this
//!
//! `save_document` is one of three writers of this format, and until omni-schematics#272 /
//! gsim-core#168 the three agreed about every number's *digits* and about nothing else.
//! `to_json_pretty` was `serde_json::to_string_pretty`, which means two of the format's rules
//! were decided by whatever `serde` and `serde_json` happened to do:
//!
//! 1. **Key order was struct field order**, and in two places that is not the schema's order.
//!    `Wire` declares `kind` between `to` and `waypoints`; the schema puts it after `net`.
//!    `Model` declares `subckt_defs` between `wires` and `lines`, and `role`/`code_build` after
//!    it; the schema puts `role` fourth and both of those last.
//! 2. **An opaque sub-object was written in a `BTreeMap`'s order.** [`super::Model::simulation`]
//!    is a `Map<String, Value>` — round-tripped, not modelled, see [`super`]'s scope note — so
//!    this crate wrote `{"analyses", "default_analysis"}` and every analysis entry as
//!    `{"id", "t_end", "t_start", "t_step", "type"}`, where the schema declares
//!    `default_analysis` first and `id, type, t_start, t_end, t_step`. There are no fields to
//!    reorder here, which is why the fix cannot be a field reshuffle.
//! 3. **The exponent threshold was `ryu`'s**, which is implementation-defined: `1e-5` came out
//!    `0.00001` and `1e-9` came out `1e-9`, switching on digit count rather than on a documented
//!    decimal exponent.
//!
//! # The rule, and where it is declared
//!
//! Both halves are declared once, by the repository that owns the format, and copied here byte
//! for byte — see `data/gsim-sch-canonical-form/README.md`.
//!
//! **Key order.** Every key the object's schema definition declares, in the order the schema
//! declares it; then every key it does not, in lexicographic order. `key-order.json` is read at
//! run time through `include_str!` and is what decides it, rather than struct field order — so a
//! field added in the wrong place cannot silently change the format, and a key this crate has
//! never heard of (`model.ports`, a field from a later format version, [`super::Model::extra`]'s
//! contents) lands after the declared ones in a defined place instead of wherever `serde`'s
//! `flatten` put it.
//!
//! The lexicographic half is not a leftover: a block's `params` and `ic`, `model.metadata` and a
//! solver's `method_options` are keyed by *data* — a parameter name, a node name — and no schema
//! can declare those. It is also what a `BTreeMap` already did, which is the one part of the
//! agreement this crate reached by accident.
//!
//! **Number text.** [`ecma_number_text`] — ECMAScript's `Number::toString`, ECMA-262 clause
//! 6.1.6.1.20. Of the three writers' native behaviours it is the only one normatively specified
//! in a public standard, which is the whole reason it was chosen: Python's two-digit exponent
//! padding is an artifact of the C library under `PyOS_double_to_string` and this crate's old
//! threshold was `ryu`'s, and neither is a rule you could hand someone writing a fourth writer.
//!
//! # What this does not decide
//!
//! Whether a number must *look* real — `48.0` rather than `48` — is the `number_form` module's
//! question and is settled before a value ever reaches here, at the boundary where the document
//! enters (#107). This module writes an `f64` as an `f64` and an integer as an integer; it never
//! widens or narrows one. The two meet only in the trailing `.0` that an integral `f64` takes,
//! which is why `numbers.json` carries two text columns per value.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Serialize;
use serde_json::{Map, Number, Value};

const KEY_ORDER_JSON: &str = include_str!("../../data/gsim-sch-canonical-form/key-order.json");

/// One object type of the format: its declared key order, and what its object-valued keys hold.
#[derive(Debug, Clone)]
struct CanonicalObject {
    keys: Vec<String>,
    children: BTreeMap<String, String>,
}

#[derive(Debug)]
struct Contract {
    root: String,
    objects: BTreeMap<String, CanonicalObject>,
}

/// The copied contract, parsed once.
///
/// Panics on a malformed file, and that is the right failure: the file is `include_str!`'d, so a
/// malformed one is a broken build of this crate rather than bad input, and
/// `the_contract_parses_and_names_the_types_it_must` below fails before any of this runs.
fn contract() -> &'static Contract {
    static CONTRACT: OnceLock<Contract> = OnceLock::new();
    CONTRACT.get_or_init(|| {
        let parsed: Value = serde_json::from_str(KEY_ORDER_JSON)
            .expect("data/gsim-sch-canonical-form/key-order.json is not valid JSON");
        let root = parsed["rule"]["root"]
            .as_str()
            .expect("key-order.json has no rule.root")
            .to_string();
        let mut objects = BTreeMap::new();
        for (name, entry) in parsed["objects"]
            .as_object()
            .expect("key-order.json has no objects table")
        {
            let keys = entry["keys"]
                .as_array()
                .unwrap_or_else(|| panic!("key-order.json: {name} has no keys"))
                .iter()
                .map(|key| {
                    key.as_str()
                        .unwrap_or_else(|| panic!("key-order.json: {name} has a non-string key"))
                        .to_string()
                })
                .collect();
            let mut children = BTreeMap::new();
            if let Some(declared) = entry["children"].as_object() {
                for (key, child) in declared {
                    if let Some(child) = child.as_str() {
                        children.insert(key.clone(), child.to_string());
                    }
                }
            }
            objects.insert(name.clone(), CanonicalObject { keys, children });
        }
        Contract { root, objects }
    })
}

/// `value` as ECMAScript's `Number::toString` writes it (ECMA-262 clause 6.1.6.1.20, radix 10).
///
/// Exponential form when and only when the algorithm's decimal exponent `n` satisfies `n < -6` or
/// `n >= 21` — equivalently `|x| < 1e-6` or `|x| >= 1e21`; then a lowercase `e`, a `+` or `-`
/// according to the exponent's sign, and the exponent's digits with **no zero padding**. Both
/// `+0.0` and `-0.0` are written `0`: the sign of a zero is not part of the format.
///
/// The digits come from `{:e}`, whose mantissa is the shortest decimal that reads back as the
/// same double — the same digits `ryu` gives `serde_json`, and the same `repr` gives Python. Only
/// the layout is written out here, because the layout is the part the three writers disagreed
/// about.
///
/// A non-finite value has no JSON form. This returns `None` for one rather than inventing `NaN`,
/// which no other reader of this format accepts; the caller writes `null`, which is what
/// `serde_json` does and what the document would have carried anyway.
pub fn ecma_number_text(value: f64) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    if value == 0.0 {
        return Some("0".to_string());
    }

    // `{:e}` is `<sign><d>[.<ddd>]e<exp>`, with the shortest round-trip mantissa.
    let scientific = format!("{value:e}");
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("Rust's LowerExp always writes an 'e'");
    let (sign, mantissa) = match mantissa.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", mantissa),
    };
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let count = digits.len() as i64;
    let exponent: i64 = exponent
        .parse()
        .expect("Rust's LowerExp always writes a decimal exponent");
    // ECMA-262's `n`: the value is `0.<digits> * 10**n`. `{:e}` normalises the mantissa to one
    // digit before the point, so its exponent is `n - 1`.
    let n = exponent + 1;

    let text = if count <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - count) as usize))
    } else if 0 < n && n <= 21 {
        let at = n as usize;
        format!("{}.{}", &digits[..at], &digits[at..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let power = n - 1;
        let mantissa = if count == 1 {
            digits
        } else {
            format!("{}.{}", &digits[..1], &digits[1..])
        };
        format!(
            "{mantissa}e{}{}",
            if power >= 0 { '+' } else { '-' },
            power.abs()
        )
    };
    Some(format!("{sign}{text}"))
}

/// One JSON number, as the format writes it.
///
/// An `f64` keeps a trailing `.0` when the ECMAScript text carries no `.` and no `e`, because
/// this crate's value *is* a real and a Python reader of `48` is told the author meant an integer
/// (#107). An integer is written as an integer. The two cases are `numbers.json`'s two text
/// columns.
fn number_text(number: &Number) -> String {
    if !number.is_f64() {
        return number.to_string();
    }
    let Some(value) = number.as_f64() else {
        return number.to_string();
    };
    match ecma_number_text(value) {
        None => "null".to_string(),
        Some(text) => {
            if text.contains('.') || text.contains('e') {
                text
            } else {
                format!("{text}.0")
            }
        }
    }
}

/// `keys`, in the order an object of type `definition` wants them.
fn ordered_keys<'a>(map: &'a Map<String, Value>, definition: Option<&str>) -> Vec<&'a String> {
    let declared = definition.and_then(|name| contract().objects.get(name));
    let Some(declared) = declared else {
        // A `serde_json::Map` is a `BTreeMap`, so its iteration order is already lexicographic.
        return map.keys().collect();
    };
    let mut ordered: Vec<&String> = declared
        .keys
        .iter()
        .filter_map(|key| map.get_key_value(key).map(|(key, _)| key))
        .collect();
    ordered.extend(
        map.keys()
            .filter(|key| !declared.keys.iter().any(|declared| declared == *key)),
    );
    ordered
}

fn child_definition(definition: Option<&str>, key: &str) -> Option<&'static str> {
    definition
        .and_then(|name| contract().objects.get(name))
        .and_then(|object| object.children.get(key))
        .map(String::as_str)
}

/// Two-space indent and the same shape `serde_json::to_string_pretty` produces, down to the empty
/// `{}` and `[]`. Only the key order and the number text differ, which is the point.
fn write_value(value: &Value, definition: Option<&str>, indent: usize, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => out.push_str(&number_text(number)),
        // Delegated so that every escape -- a quote, a control character, a lone surrogate --
        // is spelled exactly as every other reader of this format expects.
        Value::String(text) => out.push_str(&Value::String(text.clone()).to_string()),
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push_str("[\n");
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push_str(",\n");
                }
                push_indent(out, indent + 1);
                // An array index declares nothing: an element of `model.blocks` is a `Block`, so
                // the definition passes straight through.
                write_value(item, definition, indent + 1, out);
            }
            out.push('\n');
            push_indent(out, indent);
            out.push(']');
        }
        Value::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            for (at, key) in ordered_keys(map, definition).into_iter().enumerate() {
                if at > 0 {
                    out.push_str(",\n");
                }
                push_indent(out, indent + 1);
                out.push_str(&Value::String(key.clone()).to_string());
                out.push_str(": ");
                write_value(
                    &map[key],
                    child_definition(definition, key),
                    indent + 1,
                    out,
                );
            }
            out.push('\n');
            push_indent(out, indent);
            out.push('}');
        }
    }
}

fn push_indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

/// `document` as a `.gsim_sch`, pretty-printed in the format's canonical form.
///
/// `value` is the document already serialised to a [`Value`] tree, which is where the ordering
/// and the number text are applied: a `Value`'s object is a `BTreeMap` and cannot carry an order
/// of its own, so the order has to be imposed on the way out rather than on the way in.
pub fn to_canonical_pretty<T: Serialize>(document: &T) -> Result<String, serde_json::Error> {
    let value = serde_json::to_value(document)?;
    let mut out = String::new();
    write_value(&value, Some(contract().root.as_str()), 0, &mut out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_contract_parses_and_names_the_types_it_must() {
        // Before anything below is believed. A copied file that moved or shrank would otherwise
        // make every assertion in this module vacuous -- `ordered_keys` answers "lexicographic"
        // for a definition it cannot find, which is a silent, plausible wrong answer.
        let contract = contract();
        assert_eq!(contract.root, "Document");
        assert!(
            contract.objects.len() >= 30,
            "only {} object types in the copied contract",
            contract.objects.len()
        );
        for name in ["Document", "Model", "Block", "Wire", "SimulationDirective"] {
            assert!(contract.objects.contains_key(name), "{name} is missing");
        }
        assert_eq!(
            contract.objects["Document"].keys,
            vec!["schema_version", "model"]
        );
    }

    #[test]
    fn the_four_cases_the_issue_was_opened_over() {
        // omni-schematics#272's table, which this crate used to answer `1e-9`, `0.00001`, `5e-6`
        // and `4.000000000000001e-6` to.
        assert_eq!(ecma_number_text(1e-9).unwrap(), "1e-9");
        assert_eq!(ecma_number_text(1e-5).unwrap(), "0.00001");
        assert_eq!(ecma_number_text(5e-6).unwrap(), "0.000005");
        assert_eq!(
            ecma_number_text(4.000000000000001e-6).unwrap(),
            "0.000004000000000000001"
        );
    }

    #[test]
    fn the_boundaries_the_rule_turns_on() {
        assert_eq!(ecma_number_text(1e-6).unwrap(), "0.000001");
        assert_eq!(ecma_number_text(1e-7).unwrap(), "1e-7");
        assert_eq!(ecma_number_text(1e20).unwrap(), "100000000000000000000");
        assert_eq!(ecma_number_text(1e21).unwrap(), "1e+21");
    }

    #[test]
    fn a_zero_has_no_sign_and_a_non_finite_has_no_form() {
        assert_eq!(ecma_number_text(0.0).unwrap(), "0");
        assert_eq!(ecma_number_text(-0.0).unwrap(), "0");
        assert_eq!(ecma_number_text(f64::NAN), None);
        assert_eq!(ecma_number_text(f64::INFINITY), None);
        assert_eq!(ecma_number_text(f64::NEG_INFINITY), None);
    }

    #[test]
    fn an_integral_real_keeps_its_point_and_an_integer_does_not_gain_one() {
        // The two columns of `numbers.json`, and the line between this module and
        // `super::number_form`: the form is already decided, and this only writes it.
        assert_eq!(number_text(&Number::from_f64(48.0).unwrap()), "48.0");
        assert_eq!(number_text(&Number::from(48i64)), "48");
        assert_eq!(number_text(&Number::from_f64(-0.0).unwrap()), "0.0");
        assert_eq!(number_text(&Number::from_f64(1e21).unwrap()), "1e+21");
    }

    #[test]
    fn every_double_round_trips_through_its_own_text() {
        // The digits are the contract's other half and come from `{:e}`. A layout bug that
        // dropped or duplicated a digit would pass every assertion above for the values it
        // happened not to cover, so sweep the exponent range instead.
        let mut value = 1e-320_f64;
        while value < f64::MAX / 16.0 {
            for scale in [1.0, 1.5, 9.87654321012345] {
                let x = value * scale;
                if !x.is_finite() {
                    continue;
                }
                let text = ecma_number_text(x).unwrap();
                let back: f64 = text.parse().unwrap_or_else(|e| panic!("{text}: {e}"));
                assert_eq!(back.to_bits(), x.to_bits(), "{x:e} wrote {text}");
                assert_eq!(ecma_number_text(-x).unwrap(), format!("-{text}"));
            }
            value *= 16.0;
        }
    }

    #[test]
    fn a_declared_key_comes_first_and_an_undeclared_one_sorts_after_it() {
        let value = json!({
            "label": "a", "id": "w1", "zzz": 1, "aaa": 2,
            "from": {"port": "p", "block": "b"},
            "to": {"port": "p", "block": "c"},
            "kind": "signal", "net": null, "pinned": false, "waypoints": []
        });
        let mut out = String::new();
        write_value(&value, Some("Wire"), 0, &mut out);
        let keys: Vec<&str> = out
            .lines()
            .filter_map(|line| line.trim().strip_prefix('"'))
            .filter_map(|rest| rest.split_once("\":"))
            .map(|(key, _)| key)
            .collect();
        assert_eq!(
            keys,
            vec![
                "id",
                "from",
                "block",
                "port",
                "to",
                "block",
                "port",
                "waypoints",
                "pinned",
                "net",
                "kind",
                "label",
                "aaa",
                "zzz"
            ]
        );
    }

    #[test]
    fn an_object_the_contract_knows_nothing_about_is_written_lexicographically() {
        // `model.metadata` and an annotation's `style` are free-form, and a parameter table is
        // keyed by a parameter name. Nothing can declare those, so the only order three writers
        // in three languages can agree on is the one on the names.
        let value = json!({"v_gs_th": 0.5, "r_on": 0.01, "body_v_f": 0.6});
        let mut out = String::new();
        write_value(&value, None, 0, &mut out);
        assert_eq!(
            out,
            "{\n  \"body_v_f\": 0.6,\n  \"r_on\": 0.01,\n  \"v_gs_th\": 0.5\n}"
        );
    }

    #[test]
    fn an_empty_object_and_an_empty_array_are_written_the_way_serde_json_writes_them() {
        // This writer's output has to be comparable byte for byte with the editor's, so every
        // byte that is not a key order or a number must be what `to_string_pretty` would emit.
        let value = json!({"ic": {}, "params": [], "nested": [[1, 2], []]});
        let mut out = String::new();
        write_value(&value, None, 0, &mut out);
        assert_eq!(out, serde_json::to_string_pretty(&value).unwrap());
    }

    #[test]
    fn a_string_is_escaped_exactly_as_serde_json_escapes_it() {
        let value = json!({"a": "quote \" backslash \\ newline \n tab \t \u{1}", "b": "éü—"});
        let mut out = String::new();
        write_value(&value, None, 0, &mut out);
        assert_eq!(out, serde_json::to_string_pretty(&value).unwrap());
    }
}
