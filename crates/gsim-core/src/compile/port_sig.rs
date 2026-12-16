//! Port dimension signatures: what width a signal port carries, as the catalogue declares it.
//!
//! A component's `port_sigs` maps a port id (or `<prefix>*` for a group of indexed ports) to a
//! signature string. Nothing in the compiler reads them: they are data this library carries on
//! a front end's behalf, and the editor's signal-dimension overlay derives each wire's width
//! from them (#64). This module is the one definition of what a signature may say, so that the
//! catalogue guard and any consumer agree on it.
//!
//! A consumer reads it through [`resolve`] (one signature) and [`block_port_sigs`] (every
//! signature a component declares), which both bindings expose as `port_sig`/`port_sigs`
//! (`portSig`/`portSigs` in wasm, gsim-core#203): each signature comes back parsed into its form
//! and the names it refers to, with the width the block's parameters give where they give one.
//!
//! The closed vocabulary, each form a [`PortSig`] variant:
//!
//! | Form | Meaning | Allowed on |
//! |---|---|---|
//! | `[N]`, `[N,M]` | a literal width, every entry at least 1 | input or output |
//! | `inherit` | whatever drives it | input |
//! | `from(<port>)` | the width of one of this block's inputs | output |
//! | `sum(<port>*)` | the summed widths of a group of inputs | output |
//! | `partition(<port>, <param>)` | a slice of an input, sized by a parameter | output |
//! | `shape(<param>)` | a parameter value's own shape (`[len]`, or `[rows, cols]`) | output |
//! | `rows(<param>)` | the row count of a **matrix** parameter, as `[rows]` (#96) | output |
//! | `bus` | a bus, resolved by the bus blocks rather than by width | output |
//!
//! `rows(<param>)` exists for `control.state_space` and `control.discrete_state_space`, which
//! emit one vector signal as wide as their `c` matrix has rows (`TypeSpec::vector_output`).
//! `shape(c)` would say `[rows, cols]`, which is not what they emit.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Map, Value};

use super::library::{find_component, Component};

/// One parsed port signature. See the module header for the vocabulary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortSig {
    /// `[N]` or `[N,M]`.
    Literal(Vec<usize>),
    /// `inherit`.
    Inherit,
    /// `from(<port>)`.
    From(String),
    /// `sum(<port>*)`.
    Sum(String),
    /// `partition(<port>, <param>)`.
    Partition { port: String, param: String },
    /// `shape(<param>)`.
    Shape(String),
    /// `rows(<param>)`: the row count of a matrix parameter.
    Rows(String),
    /// `bus`.
    Bus,
}

/// A port or parameter name inside a signature: what the editor's own matcher accepts
/// (`\w+`), plus a trailing `*` where a group is meant.
fn name(s: &str, wildcard: bool) -> Option<String> {
    let s = s.trim();
    let body = if wildcard {
        s.strip_suffix('*').unwrap_or(s)
    } else {
        s
    };
    let ok = !body.is_empty()
        && body.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !body.starts_with(|c: char| c.is_ascii_digit());
    ok.then(|| s.to_string())
}

fn call<'a>(sig: &'a str, form: &str) -> Option<&'a str> {
    sig.strip_prefix(form)?.strip_prefix('(')?.strip_suffix(')')
}

impl PortSig {
    /// Parse one signature string; `None` when it is not a form the vocabulary has.
    pub fn parse(sig: &str) -> Option<PortSig> {
        let sig = sig.trim();
        if let Some(dims) = sig.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let dims: Option<Vec<usize>> = dims
                .split(',')
                .map(|d| d.trim().parse::<usize>().ok().filter(|n| *n >= 1))
                .collect();
            return dims.map(PortSig::Literal);
        }
        match sig {
            "inherit" => return Some(PortSig::Inherit),
            "bus" => return Some(PortSig::Bus),
            _ => {}
        }
        if let Some(arg) = call(sig, "from") {
            return name(arg, false).map(PortSig::From);
        }
        if let Some(arg) = call(sig, "sum") {
            return name(arg, true).map(PortSig::Sum);
        }
        if let Some(args) = call(sig, "partition") {
            let (port, param) = args.split_once(',')?;
            return Some(PortSig::Partition {
                port: name(port, false)?,
                param: name(param, false)?,
            });
        }
        if let Some(arg) = call(sig, "shape") {
            return name(arg, false).map(PortSig::Shape);
        }
        if let Some(arg) = call(sig, "rows") {
            return name(arg, false).map(PortSig::Rows);
        }
        None
    }

    /// The width this signature gives from the block's own parameters alone, or `None` when it
    /// needs the wiring (`inherit`, `from`, `sum`, `partition`, `bus`) or the parameter has no
    /// honest width.
    ///
    /// `rows(<param>)` reads the value as `general-mna`'s `parse_matrix_or_vector_shorthand`
    /// reads `c=` (`as_column = false`): a list of lists has one row per inner list, and a flat
    /// list is the SISO shorthand for **one** row. Anything else -- absent, empty, a number, a
    /// string -- has no rows to count, and resolves to nothing rather than to a guess.
    pub fn width_from_params(&self, params: &Map<String, Value>) -> Option<Vec<usize>> {
        match self {
            PortSig::Literal(dims) => Some(dims.clone()),
            PortSig::Shape(param) => match params.get(param)? {
                Value::Array(rows) => match rows.first() {
                    Some(Value::Array(first)) => Some(vec![rows.len(), first.len()]),
                    _ => Some(vec![rows.len()]),
                },
                _ => Some(vec![1]),
            },
            PortSig::Rows(param) => {
                let rows = params.get(param)?.as_array()?;
                match rows.first()? {
                    Value::Array(_) => Some(vec![rows.len()]),
                    // Flat-vector shorthand: one row.
                    _ => Some(vec![1]),
                }
            }
            _ => None,
        }
    }
}

impl PortSig {
    /// The form's name as the vocabulary spells it: `literal`, `inherit`, `from`, `sum`,
    /// `partition`, `shape`, `rows` or `bus`.
    pub fn form(&self) -> &'static str {
        match self {
            PortSig::Literal(_) => "literal",
            PortSig::Inherit => "inherit",
            PortSig::From(_) => "from",
            PortSig::Sum(_) => "sum",
            PortSig::Partition { .. } => "partition",
            PortSig::Shape(_) => "shape",
            PortSig::Rows(_) => "rows",
            PortSig::Bus => "bus",
        }
    }

    /// The port this form reads (`from`, `partition`), or the port group (`sum`, as `in*`).
    pub fn port(&self) -> Option<&str> {
        match self {
            PortSig::From(port) | PortSig::Sum(port) | PortSig::Partition { port, .. } => {
                Some(port)
            }
            _ => None,
        }
    }

    /// The block parameter this form reads (`partition`, `shape`, `rows`).
    pub fn param(&self) -> Option<&str> {
        match self {
            PortSig::Partition { param, .. } | PortSig::Shape(param) | PortSig::Rows(param) => {
                Some(param)
            }
            _ => None,
        }
    }
}

/// One signature as a front end needs it: parsed, and resolved as far as the block alone goes
/// (gsim-core#203).
///
/// The editor's signal-dimension overlay used to parse signature strings itself, and every form
/// added here had to be taught to it by hand. With this it reads `form`, `port` and `param` and
/// keeps only the graph walk -- `inherit`, `from`, `sum` and `partition` need the sheet's
/// wiring, which a block on its own does not have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedPortSig {
    /// The signature as written.
    pub sig: String,
    /// [`PortSig::form`], or `None` when the string is not a form the vocabulary has.
    pub form: Option<&'static str>,
    /// [`PortSig::port`]; omitted when the form names none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<String>,
    /// [`PortSig::param`]; omitted when the form names none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
    /// [`PortSig::width_from_params`]: the width the block's parameters give, or `None` when
    /// the form needs the wiring or the parameter has no honest width.
    pub width: Option<Vec<usize>>,
}

/// Parse `sig` and resolve it against one block's `params`. Never fails: a string outside the
/// vocabulary comes back with `form: None`.
pub fn resolve(sig: &str, params: &Map<String, Value>) -> ResolvedPortSig {
    let parsed = PortSig::parse(sig);
    ResolvedPortSig {
        sig: sig.to_string(),
        form: parsed.as_ref().map(PortSig::form),
        port: parsed.as_ref().and_then(|p| p.port()).map(str::to_string),
        param: parsed.as_ref().and_then(|p| p.param()).map(str::to_string),
        width: parsed.as_ref().and_then(|p| p.width_from_params(params)),
    }
}

/// Every signature the library declares for `type_name` (its id, legacy type or alias),
/// resolved against `params`, keyed as `port_sigs` keys them (`in*` covers a group).
///
/// `None` when the library does not describe the type; an empty map when it declares no
/// signatures (an electrical component, say).
pub fn block_port_sigs(
    type_name: &str,
    params: &Map<String, Value>,
) -> Option<BTreeMap<String, ResolvedPortSig>> {
    let component = find_component(type_name)?;
    Some(
        port_sigs_of(component)
            .into_iter()
            .map(|(key, sig)| (key, resolve(&sig, params)))
            .collect(),
    )
}

/// One signal port as the signature rules see it: its id (`<template>*` for a variadic group)
/// and whether it is an input.
struct SignalPort {
    id: String,
    input: bool,
}

/// Every signal port `component` declares, variadic groups included as `<template>*`.
///
/// A port carrying `domain_from` is skipped: its domain is a parameter's value, so it is not
/// knowably a signal port. A port whose `kind.domain` is not `signal` is skipped too --
/// `source.voltage.signal`'s `p` is `physical-electrical`, and an acausal connection has no
/// width.
fn signal_ports(component: &Component) -> Vec<SignalPort> {
    fn is_signal(port: &Value) -> bool {
        port.get("domain_from").is_none()
            && port
                .get("kind")
                .and_then(|k| k.get("domain"))
                .and_then(|d| d.as_str())
                == Some("signal")
    }

    let Some(groups) = component.presentation.get("ports") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (group, input) in [("inputs", true), ("outputs", false)] {
        let Some(list) = groups.get(group).and_then(|g| g.as_array()) else {
            continue;
        };
        for port in list.iter().filter(|p| is_signal(p)) {
            if let Some(id) = port.get("id").and_then(|v| v.as_str()) {
                out.push(SignalPort {
                    id: id.to_string(),
                    input,
                });
            }
        }
    }
    for (group, input) in [("variadic_inputs", true), ("variadic_outputs", false)] {
        let Some(template) = groups.get(group).and_then(|g| g.get("template")) else {
            continue;
        };
        if !is_signal(template) {
            continue;
        }
        if let Some(id) = template.get("id").and_then(|v| v.as_str()) {
            // `resolve-ports.ts` names an expanded port `<template.id><index>`, so the only
            // signature that can cover the group is the wildcard.
            out.push(SignalPort {
                id: format!("{id}*"),
                input,
            });
        }
    }
    out
}

/// Does `key` (a `port_sigs` key, possibly `in*`) cover the port `id` (possibly `in*`)?
pub fn covers(key: &str, id: &str) -> bool {
    if key == id {
        return true;
    }
    match key.strip_suffix('*') {
        // `in*` covers `in0`, and covers the variadic group `in*` itself.
        Some(prefix) => id.strip_suffix('*').unwrap_or(id).starts_with(prefix),
        None => false,
    }
}

/// The signal ports of `component` that no `port_sigs` key covers, as `<id>:<port>`.
pub fn uncovered_ports(component: &Component) -> Vec<String> {
    let sigs = port_sigs_of(component);
    signal_ports(component)
        .into_iter()
        .filter(|port| !sigs.iter().any(|(key, _)| covers(key, &port.id)))
        .map(|port| format!("{}:{}", component.id, port.id))
        .collect()
}

fn port_sigs_of(component: &Component) -> Vec<(String, String)> {
    component
        .presentation
        .get("port_sigs")
        .and_then(|v| v.as_object())
        .map(|map| {
            map.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

/// Every way `component`'s declared `port_sigs` are malformed against the ports and parameters
/// it actually declares, one sentence each; empty when they are all well-formed.
///
/// A wrong signature is worse than a missing one: a missing one draws nothing, a wrong one
/// draws a width the engine never produces. So a signature naming a port or a parameter that is
/// not there, or a parameter of the wrong kind, is a problem here rather than at draw time.
pub fn problems(component: &Component) -> Vec<String> {
    let ports = signal_ports(component);
    let params: Vec<(&str, Option<&str>)> = component
        .presentation
        .get("params")
        .and_then(|p| p.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|p| {
                    Some((
                        p.get("name")?.as_str()?,
                        p.get("type").and_then(Value::as_str),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let param_type = |named: &str| params.iter().find(|(n, _)| *n == named).map(|(_, t)| *t);
    let names_an_input = |named: &str| {
        ports
            .iter()
            .any(|p| p.input && (covers(named, &p.id) || covers(&p.id, named)))
    };

    let mut wrong = Vec::new();
    for (key, sig) in port_sigs_of(component) {
        let Some(port) = ports.iter().find(|p| covers(&key, &p.id)) else {
            wrong.push(format!(
                "{}: `port_sigs` key '{key}' matches no signal port",
                component.id
            ));
            continue;
        };
        let complain = |what: &str| format!("{}:{key} = '{sig}' -- {what}", component.id);

        let Some(parsed) = PortSig::parse(&sig) else {
            wrong.push(complain(
                "not a form the signature language has (a literal width like `[1]` or `[2,3]`, \
                 `inherit`, `from`, `sum`, `partition`, `shape`, `rows` or `bus`)",
            ));
            continue;
        };

        match &parsed {
            PortSig::Literal(_) => continue,
            PortSig::Inherit => {
                // An output declared `inherit` is unresolvable by construction: the editor's
                // `dim-propagate.ts` resolves an output from `from`/`sum`/`partition`/a literal
                // only, reports the port as unresolved, and returns `dim-unresolved` for the
                // **whole sheet** -- so one of these silences the overlay everywhere.
                if !port.input {
                    wrong.push(complain("`inherit` on an output port resolves to nothing"));
                }
                continue;
            }
            _ => {}
        }

        if port.input {
            wrong.push(complain(
                "an input port takes a literal width or `inherit`; the deriving forms describe \
                 an output",
            ));
            continue;
        }

        match parsed {
            PortSig::From(named) | PortSig::Sum(named) | PortSig::Partition { port: named, .. } => {
                if !names_an_input(&named) {
                    wrong.push(complain(&format!(
                        "names '{named}', which is not an input port of this component"
                    )));
                }
            }
            PortSig::Shape(param) => {
                if param_type(&param).is_none() {
                    wrong.push(complain(&format!(
                        "`shape` names the parameter '{param}', which this component does not \
                         declare"
                    )));
                }
            }
            PortSig::Rows(param) => match param_type(&param) {
                None => wrong.push(complain(&format!(
                    "`rows` names the parameter '{param}', which this component does not \
                     declare"
                ))),
                Some(Some("matrix")) => {}
                Some(other) => wrong.push(complain(&format!(
                    "`rows` names the parameter '{param}', which is not a matrix (its type is \
                     {})",
                    other.map_or("undeclared".to_string(), |t| format!("`{t}`"))
                ))),
            },
            PortSig::Literal(_) | PortSig::Inherit | PortSig::Bus => {}
        }
    }
    wrong
}
