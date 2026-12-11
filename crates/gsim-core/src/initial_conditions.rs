//! A sheet's initial conditions, compiled instead of round-tripped (#133).
//!
//! `model.simulation` is carried as opaque JSON — a conscious boundary, since an analysis
//! directive is the caller's business and not this crate's. An **initial condition is not an
//! analysis directive**. It is part of the circuit's definition, where it starts, exactly as a
//! capacitor's `ic=` is — and this crate already compiles that one.
//!
//! So this reads `simulation.initial_conditions` and leaves the rest of the map alone. The
//! alternative was what the code did before: accept the entry, round-trip it through save and
//! load, show it back to the user, and start the run from rest. `general-mna`'s own comment
//! about the same defect one repository down names the stake — *"the one outcome an initial
//! condition must never have."*
//!
//! Two kinds, which go to two different places:
//!
//! - `{"kind": "block", "block": …, "var": …, "value": …}` is **merged into that block's own
//!   parameters**, under the name the entry gives. That is where this compiler already reads an
//!   element's initial condition from: a capacitor's `ic=` comes from `params["IC"]` via
//!   [`crate::compile::spec::FieldSpec::ParamUnless`], not from the document's separate `ic`
//!   map. One mechanism, not two — and the `var` an entry names is the parameter a target
//!   already knows how to emit.
//! - `{"kind": "node", "name": …, "value": …}` names a net, and only a netlist target can spell
//!   that — `.IC V(<net>)=<value>` for `general-simulator`. [`node_entries`] hands them over;
//!   the emitter owns the spelling.

use serde_json::Value;

use crate::document::{Block, Model};

/// Why a sheet's initial conditions could not be compiled.
#[derive(Debug, Clone, PartialEq)]
pub enum InitialConditionError {
    /// `simulation.initial_conditions` is not a list.
    NotAList,
    /// An entry is not an object, or carries no usable `kind`.
    Malformed { index: usize },
    /// A `kind` this crate does not know. Refused rather than skipped: a new kind that silently
    /// does nothing is the defect this module exists to remove, wearing a newer coat.
    UnknownKind { index: usize, kind: String },
    /// A block entry naming a block the sheet does not have.
    UnknownBlock { index: usize, block: String },
    /// A block entry whose `var` the block's own parameters already set to a different value.
    ///
    /// Not merged silently and not overridden: the document says one thing twice and disagrees
    /// with itself, and picking a winner here would decide which number the run starts from on
    /// a coin toss the author never sees.
    Conflict {
        block: String,
        var: String,
        on_block: String,
        in_simulation: String,
    },
    /// A node entry with no name, or a value that is not a number.
    BadNodeEntry { index: usize, reason: String },
}

impl std::fmt::Display for InitialConditionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotAList => write!(f, "simulation.initial_conditions must be a list of entries"),
            Self::Malformed { index } => write!(
                f,
                "simulation.initial_conditions[{index}] is not an entry with a 'kind'"
            ),
            Self::UnknownKind { index, kind } => write!(
                f,
                "simulation.initial_conditions[{index}] has kind '{kind}', which this compiler \
                 does not know -- refusing rather than starting the run from rest, which is the \
                 one outcome an initial condition must never have"
            ),
            Self::UnknownBlock { index, block } => write!(
                f,
                "simulation.initial_conditions[{index}] sets an initial condition on block \
                 '{block}', which this sheet does not have"
            ),
            Self::Conflict {
                block,
                var,
                on_block,
                in_simulation,
            } => write!(
                f,
                "block '{block}' sets {var}={on_block} in its parameters and \
                 simulation.initial_conditions sets \
                 {var}={in_simulation} for the same block. The document disagrees with itself \
                 about where the run starts"
            ),
            Self::BadNodeEntry { index, reason } => {
                write!(f, "simulation.initial_conditions[{index}] {reason}")
            }
        }
    }
}

impl InitialConditionError {
    /// What to do about it: the L4 record's `hint` (#162), rendered from
    /// [`crate::diagnostic::HINTS`] (#249).
    pub fn hint(&self) -> Option<String> {
        crate::diagnostic::Diagnostic::from_compile_error(
            &crate::compile::CompileError::BadInitialCondition(Box::new(self.clone())),
        )
        .hint
    }
}

impl std::error::Error for InitialConditionError {}

/// One node initial condition, resolved to a name and a number.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeInitialCondition {
    /// The net as the author named it, before any target's own sanitising.
    pub net: String,
    pub value: f64,
}

fn entries(model: &Model) -> Result<&[Value], InitialConditionError> {
    match model.simulation.get("initial_conditions") {
        None => Ok(&[]),
        Some(Value::Array(list)) => Ok(list.as_slice()),
        Some(_) => Err(InitialConditionError::NotAList),
    }
}

/// How a value is rendered when it has to be compared or written out as text.
fn render(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The model with every `kind: "block"` entry merged into that block's own `ic` map.
///
/// Run before §5 substitution, like [`crate::promotion::apply`], so a merged value is an
/// ordinary `ic` entry by the time anything else looks — and so exactly one mechanism carries an
/// initial condition from here on.
pub fn apply(model: &Model) -> Result<Model, InitialConditionError> {
    let list = entries(model)?;
    if list.is_empty() {
        return Ok(model.clone());
    }

    let mut merged = model.clone();
    for (index, entry) in list.iter().enumerate() {
        let object = entry
            .as_object()
            .ok_or(InitialConditionError::Malformed { index })?;
        let kind = object
            .get("kind")
            .and_then(Value::as_str)
            .ok_or(InitialConditionError::Malformed { index })?;
        match kind {
            // Handled by `node_entries`, which the netlist target calls: a net name is only
            // spellable by something that knows the dialect.
            "node" => {}
            "block" => {
                let block_id = object
                    .get("block")
                    .and_then(Value::as_str)
                    .ok_or(InitialConditionError::Malformed { index })?;
                let var = object
                    .get("var")
                    .and_then(Value::as_str)
                    .ok_or(InitialConditionError::Malformed { index })?;
                let value = object
                    .get("value")
                    .ok_or(InitialConditionError::Malformed { index })?;
                let block: &mut Block = merged
                    .blocks
                    .iter_mut()
                    .find(|b| b.id == block_id)
                    .ok_or_else(|| InitialConditionError::UnknownBlock {
                        index,
                        block: block_id.to_string(),
                    })?;
                if let Some(already) = block.params.get(var) {
                    if render(already) != render(value) {
                        return Err(InitialConditionError::Conflict {
                            block: block_id.to_string(),
                            var: var.to_string(),
                            on_block: render(already),
                            in_simulation: render(value),
                        });
                    }
                }
                block.params.insert(var.to_string(), value.clone());
            }
            other => {
                return Err(InitialConditionError::UnknownKind {
                    index,
                    kind: other.to_string(),
                })
            }
        }
    }
    Ok(merged)
}

/// Every `kind: "node"` entry, in document order.
///
/// Separate from [`apply`] because only a netlist target can spell one, and because the net a
/// name refers to is a question about the compiled scope rather than about the document.
pub fn node_entries(model: &Model) -> Result<Vec<NodeInitialCondition>, InitialConditionError> {
    let mut found = Vec::new();
    for (index, entry) in entries(model)?.iter().enumerate() {
        let Some(object) = entry.as_object() else {
            return Err(InitialConditionError::Malformed { index });
        };
        if object.get("kind").and_then(Value::as_str) != Some("node") {
            continue;
        }
        let net = object
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
            .ok_or_else(|| InitialConditionError::BadNodeEntry {
                index,
                reason: "names no net".to_string(),
            })?;
        // A string is accepted and parsed, because §5.2 leaves a resolved parameter reference as
        // text and a sheet may well write `{V_START}`; anything that is not then a number is
        // refused rather than emitted, since `.IC V(x)={V_START}` is a deck the solver rejects
        // one repository later, naming neither the sheet nor the entry.
        let value = match object.get("value") {
            Some(Value::Number(number)) => number.as_f64(),
            Some(Value::String(text)) => text.trim().parse::<f64>().ok(),
            _ => None,
        }
        .ok_or_else(|| InitialConditionError::BadNodeEntry {
            index,
            reason: format!(
                "sets net '{net}' to a value that is not a number, so there is nothing to start \
                 the run from"
            ),
        })?;
        found.push(NodeInitialCondition {
            net: net.to_string(),
            value,
        });
    }
    Ok(found)
}
