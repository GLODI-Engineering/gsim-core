//! Parameter **promotion**: a subcircuit definition declares that one of its inner devices'
//! values is a parameter of the outer component, under a name of its own.
//!
//! This is the compiler's half of the composite component ([gsim-core#112]), and the owner's
//! words for what a composite is for:
//!
//! > *"I want the possibility to have a resistor which is not only a simple resistor, but a
//! > resistor with for example a series capacitance, a parallel capacitance, a series
//! > inductance, to model a real one. When you double click on them, they are not one
//! > component, but there are many in them, and you can choose the value of any one of them
//! > independently."*
//!
//! A real resistor is two terminals outside, three devices inside, and three independently
//! editable values on the outer block. Everything in that sentence but the last clause already
//! existed: a `SubcktDef` holds a body, declares formal parameters, and an instance overrides
//! them (#111), and the solver binds them where the subcircuit is expanded (general-mna#63).
//! What was missing was the link between *this outer name* and *that inner device's value*.
//!
//! # What this pass does, and why it is a document transform rather than an emitter change
//!
//! [`apply`] rewrites the model so that a promoted definition looks exactly like a
//! hand-written parameterised one, and then gets out of the way:
//!
//! 1. each promotion appends a **formal** to the definition's own `params`, whose default is
//!    the inner device's current value — the value a user sees when they open the composite
//!    *is* the default, which is the only arrangement under which opening it and reading it
//!    cannot mislead;
//! 2. the inner device's parameter is replaced by a **reference** to that formal, `{<name>}`.
//!
//! After that, nothing downstream needs to know promotion exists. The `.subckt` card's formal
//! list, an instance's `name=value` tail, the refusal of a name the definition does not declare
//! (#111), the rule that leaves a body's reference to its own formal alone for the solver
//! (#121), and the solver's own binding (general-mna#63) all apply unchanged, because what they
//! are handed is an ordinary parameterised definition. The alternative — teaching the emitter to
//! consult a promotion table at every value lookup — would have had to be repeated for an
//! element card's value, a block card's fields, a composite's expansion, and the element fields
//! #283 added, and each of those is a place it could have been forgotten.
//!
//! It runs **before** [`crate::params`], so §5 substitution sees the reference with the formal
//! already declared and leaves it for the solver instead of reporting a parameter nothing
//! declares.
//!
//! # What it refuses
//!
//! A promotion that cannot be honoured is refused rather than dropped, for the reason every
//! other refusal in this crate gives: a promotion that silently does nothing is a field a user
//! sets on the outside of a component that changes nothing on the inside, and the simulation
//! still runs.
//!
//! [gsim-core#112]: https://github.com/GLODI-Engineering/gsim-core/issues/112

use serde_json::{json, Value};

use crate::document::{Model, ModelParam, PromotedParam, SubcktDef};

/// Why a promotion cannot be honoured.
#[derive(Debug, Clone, PartialEq)]
pub enum PromotionError {
    /// The named block is not in the definition's body.
    NoSuchBlock {
        def: String,
        name: String,
        block: String,
        known: Vec<String>,
    },
    /// The block is there and has no such parameter. Refused rather than created, because a
    /// parameter no card reads is exactly what #283 was about: the user would set a value on
    /// the outside and nothing inside would read it.
    NoSuchParam {
        def: String,
        name: String,
        block: String,
        param: String,
        known: Vec<String>,
    },
    /// Two promotions, or a promotion and a declared formal, claim one outer name. One of them
    /// would win and the other would vanish.
    DuplicateName { def: String, name: String },
    /// Two outer names drive the same inner value. Both would be declared, an instance could
    /// set both to different numbers, and the inner device would take whichever was applied
    /// last.
    SharedTarget {
        def: String,
        name: String,
        other: String,
        block: String,
        param: String,
    },
    /// The inner value is already an expression or a reference. Promotion would overwrite it,
    /// so the author's own parameterisation would disappear without a word.
    OverExpression {
        def: String,
        name: String,
        block: String,
        param: String,
        value: String,
    },
    /// The outer name is not usable as a parameter name in a netlist.
    InvalidName { def: String, name: String },
}

impl std::fmt::Display for PromotionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PromotionError::NoSuchBlock {
                def,
                name,
                block,
                known,
            } => write!(
                f,
                "'{def}' promotes '{name}' from block '{block}', which is not in its body ({})",
                known.join(", ")
            ),
            PromotionError::NoSuchParam {
                def,
                name,
                block,
                param,
                known,
            } => write!(
                f,
                "'{def}' promotes '{name}' from '{block}.{param}', and '{block}' has no parameter '{param}' ({})",
                if known.is_empty() {
                    "it has none".to_string()
                } else {
                    format!("it has {}", known.join(", "))
                }
            ),
            PromotionError::DuplicateName { def, name } => write!(
                f,
                "'{def}' declares the parameter '{name}' twice -- one of the two would win and the other would vanish"
            ),
            PromotionError::SharedTarget {
                def,
                name,
                other,
                block,
                param,
            } => write!(
                f,
                "'{def}' promotes both '{name}' and '{other}' from '{block}.{param}' -- an instance could set them to different values and only one could take effect"
            ),
            PromotionError::OverExpression {
                def,
                name,
                block,
                param,
                value,
            } => write!(
                f,
                "'{def}' promotes '{name}' from '{block}.{param}', whose value is already the expression '{value}' -- promoting it would discard that expression"
            ),
            PromotionError::InvalidName { def, name } => write!(
                f,
                "'{def}' promotes '{name}', which is not a usable parameter name (a letter or underscore followed by letters, digits or underscores)"
            ),
        }
    }
}

impl std::error::Error for PromotionError {}

/// Whether a promoted name can be written on a `.subckt` card and referenced in a body.
///
/// The same identifier shape `general-mna`'s substitution scans for -- it rewrites
/// `[A-Za-z_][A-Za-z0-9_]*` inside an expression segment, so a name outside that shape would be
/// declared on the card and never substituted into the body.
fn is_usable_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Whether a value is already a §5.1 reference or a §5.2 expression, in any of the spellings
/// this format accepts.
fn is_expression(value: &Value) -> bool {
    match value {
        Value::String(text) => {
            let trimmed = text.trim();
            trimmed.starts_with('{') || trimmed.starts_with("${{") || trimmed.starts_with('\'')
        }
        _ => false,
    }
}

/// Applies every definition's promotions, returning the rewritten model.
///
/// The model on disk keeps its promotion table: this is a compile-time transform, exactly as
/// [`crate::params::substitute`] is, so that the document a user saves still says *which inner
/// value* each outer name drives and the editor can go on offering it.
pub fn apply(model: &Model) -> Result<Model, PromotionError> {
    if model.subckt_defs.iter().all(|d| d.promoted.is_empty()) {
        return Ok(model.clone());
    }
    let mut out = model.clone();
    for def in &mut out.subckt_defs {
        apply_to_def(def)?;
    }
    Ok(out)
}

fn apply_to_def(def: &mut SubcktDef) -> Result<(), PromotionError> {
    if def.promoted.is_empty() {
        return Ok(());
    }
    let def_name = def.name.clone();
    let promoted: Vec<PromotedParam> = def.promoted.clone();
    // Every name the definition will declare, checked as the list grows so that the first
    // collision is reported rather than the last.
    let mut names: Vec<String> = def.params.iter().map(|p| p.name.clone()).collect();
    let mut targets: Vec<(String, String, String)> = Vec::new();

    for promotion in &promoted {
        let PromotedParam {
            name,
            block: block_id,
            param,
        } = promotion;

        if !is_usable_name(name) {
            return Err(PromotionError::InvalidName {
                def: def_name,
                name: name.clone(),
            });
        }
        if names.iter().any(|n| n == name) {
            return Err(PromotionError::DuplicateName {
                def: def_name,
                name: name.clone(),
            });
        }
        if let Some((other, _, _)) = targets.iter().find(|(_, b, p)| b == block_id && p == param) {
            return Err(PromotionError::SharedTarget {
                def: def_name,
                name: name.clone(),
                other: other.clone(),
                block: block_id.clone(),
                param: param.clone(),
            });
        }

        let Some(block) = def.blocks.iter_mut().find(|b| b.id == *block_id) else {
            return Err(PromotionError::NoSuchBlock {
                def: def_name,
                name: name.clone(),
                block: block_id.clone(),
                known: def.blocks.iter().map(|b| b.id.clone()).collect(),
            });
        };
        let Some(current) = block.params.get(param).cloned() else {
            return Err(PromotionError::NoSuchParam {
                def: def_name,
                name: name.clone(),
                block: block_id.clone(),
                param: param.clone(),
                known: block.params.keys().cloned().collect(),
            });
        };
        if is_expression(&current) {
            return Err(PromotionError::OverExpression {
                def: def_name,
                name: name.clone(),
                block: block_id.clone(),
                param: param.clone(),
                value: match &current {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                },
            });
        }

        // The inner value becomes the formal's default, and the inner device now reads the
        // formal. From here on this definition is indistinguishable from one whose author
        // typed `{R}` into the resistor and `R=1000` onto the `.subckt` card by hand.
        block
            .params
            .insert(param.clone(), json!(format!("{{{name}}}")));
        def.params.push(ModelParam {
            name: name.clone(),
            value: current,
            // The inner device's own declaration carries the unit and the documentation; a
            // second copy here would be one more thing to keep in step, and the editor reads
            // the promotion table to find the device anyway.
            unit: None,
            doc: None,
            extra: serde_json::Map::new(),
        });
        names.push(name.clone());
        targets.push((name.clone(), block_id.clone(), param.clone()));
    }
    Ok(())
}
