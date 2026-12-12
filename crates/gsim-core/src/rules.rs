//! A sheet's run-time rules: `simulation.rules`, compiled to `kind=rule` cards (#261).
//!
//! A rating on a device (`i_max`, `v_max`, ...) is a datasheet limit written where the component
//! is declared, and it already compiles (`compile::spec`'s rating fields). A rule is a limit that
//! is not a device rating: a signal bound, a hold time, a forbidden switch state, an action
//! (`log`, `console`, `stop`, `pause`). The engine reads them as `kind=rule` cards
//! (general-simulator `crates/general-simulator-cli/src/rules.rs`, `parse_rule`):
//!
//! ```json
//! "simulation": {
//!   "rules": [
//!     {"name": "Ilim", "type": "above", "target": "I(L1)", "max": 60,
//!      "hold": 1e-6, "severity": "error", "action": "stop"}
//!   ]
//! }
//! ```
//!
//! compiles to
//!
//! ```text
//! Ilim kind=rule type=above action=stop hold=1e-6 max=60 severity=error target=I(L1)
//! ```
//!
//! `type` is checked against the engine's fourteen rule types, and each other key is passed
//! through as the field of that name: the engine's grammar per type is large (bounds,
//! qualifiers, switch lists, per-period measures) and the engine already refuses a missing or
//! malformed field with the rule and the field named, so this crate does not keep a second copy
//! of it to drift. What is checked here is what would make a card unreadable or ambiguous: a
//! name, a duplicate, an unknown type, a key or value that cannot be one token, and, on the four
//! bound types, a `target` the netlist does not produce, because that rule would watch nothing
//! and never fire.

use serde_json::Value;

use crate::document::Model;

/// The engine's rule types, in the order its own refusal lists them.
pub const TYPES: &[&str] = &[
    "above",
    "below",
    "outside",
    "inside",
    "forbidden_state",
    "required_path",
    "switch_timing",
    "rate_of_change",
    "body_diode",
    "commutation_order",
    "per_period",
    "efficiency",
    "zvs",
    "loss_closure",
];

/// The types whose `target` names one signal of the netlist.
const BOUND_TYPES: &[&str] = &["above", "below", "outside", "inside"];

/// One rule, as its card spells it.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetRule {
    pub name: String,
    pub r#type: String,
    /// Every other field, by key, each value as the card spells it.
    pub fields: Vec<(String, String)>,
    /// The signal a bound type watches.
    pub target: Option<String>,
}

/// Why `simulation.rules` was refused.
#[derive(Debug, Clone, PartialEq)]
pub struct RuleError {
    /// The entry's position in the list.
    pub index: usize,
    /// The entry's name, when it has a usable one.
    pub name: Option<String>,
    pub reason: String,
}

/// Every entry of `simulation.rules`. An absent list is no rule; anything else that is not a
/// list of objects is refused.
pub fn read(model: &Model) -> Result<Vec<SheetRule>, RuleError> {
    let Some(list) = model.simulation.get("rules") else {
        return Ok(Vec::new());
    };
    let Some(entries) = list.as_array() else {
        return Err(RuleError {
            index: 0,
            name: None,
            reason: "simulation.rules is not a list".to_string(),
        });
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let rule = read_one(index, entry)?;
        if !seen.insert(rule.name.to_ascii_lowercase()) {
            return Err(RuleError {
                index,
                name: Some(rule.name.clone()),
                reason: "has the name of an earlier rule (names are compared without case)"
                    .to_string(),
            });
        }
        out.push(rule);
    }
    Ok(out)
}

fn read_one(index: usize, entry: &Value) -> Result<SheetRule, RuleError> {
    let fail = |name: Option<&str>, reason: String| RuleError {
        index,
        name: name.map(str::to_string),
        reason,
    };
    let Some(object) = entry.as_object() else {
        return Err(fail(None, "is not an object".to_string()));
    };
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| crate::measurements::is_name(n))
        .ok_or_else(|| {
            fail(
                None,
                "needs a 'name' that starts with a letter and holds only letters, digits and '_'"
                    .to_string(),
            )
        })?;
    let named = |reason: String| fail(Some(name), reason);
    let type_name = object
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| named("has no 'type'".to_string()))?;
    if !TYPES.contains(&type_name) {
        return Err(named(format!(
            "has type '{type_name}', which the engine does not have. The types are: {}",
            TYPES.join(", ")
        )));
    }
    let mut fields = Vec::new();
    for (key, value) in object {
        if key == "name" || key == "type" {
            continue;
        }
        if key == "kind" {
            return Err(named(
                "sets 'kind', which is the card's own (kind=rule)".to_string(),
            ));
        }
        let well_formed = key.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && key
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !well_formed {
            return Err(named(format!(
                "sets '{key}', which is not a field name: lower case letters, digits and '_'"
            )));
        }
        let text = token(value).ok_or_else(|| {
            named(format!(
                "sets '{key}' to {value}, which is not one card token: a number, true or false, \
                 a text without spaces or '=', or a list of those"
            ))
        })?;
        fields.push((key.clone(), text));
    }
    let target = if BOUND_TYPES.contains(&type_name) {
        let target = fields
            .iter()
            .find(|(k, _)| k == "target")
            .map(|(_, v)| v.clone())
            .ok_or_else(|| {
                named(format!(
                    "bounds a signal (type '{type_name}') and needs a 'target' naming it"
                ))
            })?;
        Some(target)
    } else {
        None
    };
    Ok(SheetRule {
        name: name.to_string(),
        r#type: type_name.to_string(),
        fields,
        target,
    })
}

/// A value as one card token, or `None` when it cannot be one.
fn token(value: &Value) -> Option<String> {
    let text = |s: &str| {
        let ok = !s.is_empty() && !s.chars().any(|c| c.is_whitespace() || c == '=');
        ok.then(|| s.to_string())
    };
    match value {
        Value::String(s) => text(s.trim()),
        Value::Number(n) => Some(crate::compile::spec::render_value(&Value::Number(
            n.clone(),
        ))),
        Value::Bool(b) => Some(b.to_string()),
        Value::Array(items) if !items.is_empty() => {
            let parts: Option<Vec<String>> = items
                .iter()
                .map(|item| match item {
                    Value::Array(_) => None,
                    other => token(other),
                })
                .collect();
            parts.map(|p| p.join(","))
        }
        _ => None,
    }
}

/// The `kind=rule` card for one rule: name, kind, type, then the other fields in key order.
pub fn card(rule: &SheetRule) -> String {
    let mut tokens = vec![
        rule.name.clone(),
        "kind=rule".to_string(),
        format!("type={}", rule.r#type),
    ];
    tokens.extend(rule.fields.iter().map(|(k, v)| format!("{k}={v}")));
    tokens.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn token_of(v: Value) -> Option<String> {
        token(&v)
    }

    #[test]
    fn a_value_is_one_token_or_refused() {
        assert_eq!(token_of(json!(60)), Some("60".into()));
        assert_eq!(token_of(json!(1e-6)), Some("1e-6".into()));
        assert_eq!(token_of(json!("stop")), Some("stop".into()));
        assert_eq!(token_of(json!(true)), Some("true".into()));
        assert_eq!(token_of(json!(["S1", "S2"])), Some("S1,S2".into()));
        assert_eq!(token_of(json!("two words")), None);
        assert_eq!(token_of(json!("a=b")), None);
        assert_eq!(token_of(json!("")), None);
        assert_eq!(token_of(json!([])), None);
        assert_eq!(token_of(json!([["nested"]])), None);
        assert_eq!(token_of(json!(null)), None);
    }
}
