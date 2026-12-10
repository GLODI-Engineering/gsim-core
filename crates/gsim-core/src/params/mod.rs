//! `.gsim_sch` §5: resolving a sheet's parameter table, and substituting the result at every
//! §5.3 use site.
//!
//! This crate is the loader §5.2 means by "the loader evaluates expression strings against the
//! resolved `params` table", and until `GLODI-Engineering/gsim-core#94` it did neither. What it
//! did instead was emit the text: `{Rload * 2}` reached the deck as `{Rload * 2}`, where the
//! solver refused it with a message in its own vocabulary — `unexpected extra parameter '*'`.
//! A user who typed that in the inspector, watched its resolved-value readout say `14`, and
//! pressed Run was told that `*` is an unexpected extra parameter.
//!
//! # Substitution happens on the compile path, never on load
//!
//! This is the load-bearing choice in this module and it is worth stating before the code,
//! because the obvious reading of #94 — "the loader resolves and substitutes" — describes a
//! change that would destroy a user's work.
//!
//! `save_document` is a parse followed by a serialize (#78/#79), so anything substituted at
//! parse time is substituted *in the saved file*. A sheet written with `"R": "{Rload * 2}"`
//! would come back with `"R": 14`, and the parameterisation the user built — the thing that
//! makes one sheet serve a sweep — would be gone, silently, because they opened and saved it.
//!
//! So the document keeps the expression and the **netlist** gets the number.
//! [`crate::compile::compile_with`] resolves the table once and compiles a substituted *clone*;
//! nothing on disk changes. `docs/decisions/0005` drew the same line for a file path ("the path
//! is emitted exactly as written") and `0009` for a build's defines: what the document carries
//! is the user's declaration, and what the compiler emits is what that declaration resolves to.
//!
//! # What a consumer gets
//!
//! The resolved table is returned in [`crate::compile::CompileOutput::params`], so a front end
//! reads numbers from the compiler rather than evaluating §5.2 itself. That removes the
//! asymmetry `omni-schematics#199` describes, where the inspector showed a confident `14`
//! beside a field that could not compile — two implementations of one grammar, one of them not
//! a grammar at all.

mod grammar;
pub(crate) mod scope;

use crate::document::{Model, ModelParam};
use grammar::Expr;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub use grammar::ExprError as ParamExprError;

/// Where a value that failed to resolve was written, in the words the document uses for it, so
/// a message can say `block 'R1' parameter 'R'` rather than a JSON pointer.
#[derive(Debug, Clone, PartialEq)]
pub struct Site(pub String);

impl std::fmt::Display for Site {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ParamError {
    /// §5.2: "a `params` table is well-formed iff its dependency graph is a DAG. ... cycles are
    /// rejected with a clear error." Carries the cycle, in order, so the message can print the
    /// loop rather than name one arbitrary member of it.
    Cycle { cycle: Vec<String> },
    /// A §5.2 expression or a §5.1 reference that does not resolve — a syntax error, an
    /// undeclared name, a division by zero, a non-finite result.
    Unresolvable {
        site: Site,
        text: String,
        reason: String,
    },
    /// A `model.params` entry whose value is neither a number, a boolean, a §5.1/§5.2 string nor
    /// a structured constant — so there is nothing to resolve it to.
    NotAValue { name: String, value: Value },
}

impl std::fmt::Display for ParamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParamError::Cycle { cycle } => write!(
                f,
                "these sheet parameters are defined in terms of each other, so none of them has a value: {}",
                cycle.join(" -> ")
            ),
            ParamError::Unresolvable { site, text, reason } => {
                write!(f, "{site}: '{text}' cannot be resolved -- {reason}")
            }
            ParamError::NotAValue { name, value } => write!(
                f,
                "sheet parameter '{name}' has the value {value}, which is not a number, an expression or a reference"
            ),
        }
    }
}

impl std::error::Error for ParamError {}

/// A sheet's parameters, resolved. Numeric entries only: §5.2 evaluates to a number, and a
/// reference resolves to one.
///
/// A parameter whose value is a **structured constant** (an array — a lookup table, a matrix)
/// is kept separately rather than forced into this map,
/// because it is a legitimate value that no §5.2 expression can be written over. A reference to
/// one resolves; arithmetic on one is refused by the grammar, which has no array.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResolvedParams {
    numbers: BTreeMap<String, f64>,
    structured: BTreeMap<String, Value>,
}

impl ResolvedParams {
    /// The resolved value of one parameter, as JSON, whichever kind it is.
    pub fn get(&self, name: &str) -> Option<Value> {
        if let Some(n) = self.numbers.get(name) {
            return Some(number(*n));
        }
        self.structured.get(name).cloned()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.numbers.contains_key(name) || self.structured.contains_key(name)
    }

    /// Every resolved parameter, for a consumer that wants the whole table — notably a front end
    /// showing a resolved-value readout, which is the thing that must not be a second
    /// implementation of §5.2.
    pub fn to_map(&self) -> Map<String, Value> {
        let mut out = Map::new();
        for (name, value) in &self.numbers {
            out.insert(name.clone(), number(*value));
        }
        for (name, value) in &self.structured {
            out.insert(name.clone(), value.clone());
        }
        out
    }

    pub fn names(&self) -> Vec<String> {
        self.to_map().keys().cloned().collect()
    }
}

/// `f64` to JSON, preferring an integer when the value is exactly one so that `1000` does not
/// become `1000.0` on an element card. `crate::fmt::stringify` makes the same choice for the
/// same reason; this keeps the two agreeing at the `Value` level rather than only at the string
/// level.
fn number(v: f64) -> Value {
    if v.fract() == 0.0 && v.abs() < 9.007_199_254_740_992e15 {
        return Value::from(v as i64);
    }
    serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number)
}

/// §5.1's three string forms. A value that is not a string is already resolved.
enum Form {
    /// `"{Rload * 2}"`
    Expression(String),
    /// `"Rload"`
    Reference(String),
    /// Anything else — a string that is a value in its own right, like a `cscript` block's
    /// `lib`. Deliberately *not* treated as a reference: §5.1's reference form matches an
    /// identifier, and `./ctrl.so` is not one.
    Literal,
}

fn classify(text: &str) -> Form {
    let trimmed = text.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('{') && trimmed.ends_with('}') {
        return Form::Expression(trimmed[1..trimmed.len() - 1].to_string());
    }
    let mut chars = trimmed.chars();
    let identifier = matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if identifier {
        return Form::Reference(trimmed.to_string());
    }
    Form::Literal
}

/// Resolves `model.params` topologically.
///
/// Note what is *not* here: no fixed-point iteration and no "resolve until nothing changes".
/// A cycle has to be a named error rather than a loop that stops making progress, because the
/// message is the deliverable — a user with `A = {B + 1}`, `B = {A + 1}` needs to be shown the
/// loop, not told that resolution gave up.
pub fn resolve_table(model: &Model) -> Result<ResolvedParams, ParamError> {
    let mut out = ResolvedParams::default();
    let mut pending: BTreeMap<&str, Expr> = BTreeMap::new();
    let mut order: Vec<&str> = Vec::new();

    for ModelParam { name, value, .. } in &model.params {
        match value {
            Value::Number(n) => {
                out.numbers
                    .insert(name.clone(), n.as_f64().unwrap_or_default());
            }
            Value::Bool(b) => {
                out.numbers.insert(name.clone(), f64::from(*b));
            }
            // A structured constant (`docs/decisions/0009` §3) is a value, not an expression.
            Value::Array(_) => {
                out.structured.insert(name.clone(), value.clone());
            }
            Value::String(text) => match classify(text) {
                Form::Expression(body) => {
                    let expr = grammar::parse(&body).map_err(|e| ParamError::Unresolvable {
                        site: Site(format!("sheet parameter '{name}'")),
                        text: text.clone(),
                        reason: e.message,
                    })?;
                    pending.insert(name.as_str(), expr);
                    order.push(name.as_str());
                }
                Form::Reference(target) => {
                    pending.insert(name.as_str(), Expr::Var(target));
                    order.push(name.as_str());
                }
                Form::Literal => {
                    return Err(ParamError::NotAValue {
                        name: name.clone(),
                        value: value.clone(),
                    })
                }
            },
            _ => {
                return Err(ParamError::NotAValue {
                    name: name.clone(),
                    value: value.clone(),
                })
            }
        }
    }

    // Kahn over the dependency graph, one pass per round; a round that settles nothing means
    // everything left is on, or behind, a cycle.
    let mut remaining: Vec<&str> = order;
    while !remaining.is_empty() {
        let mut settled_any = false;
        let mut still: Vec<&str> = Vec::new();
        for name in remaining {
            let expr = &pending[name];
            let ready = expr.dependencies().iter().all(|dep| {
                out.numbers.contains_key(dep.as_str()) || !pending.contains_key(dep.as_str())
            });
            if !ready {
                still.push(name);
                continue;
            }
            // A reference to a structured constant resolves to the constant itself: there is no
            // f64 for it, and §5.2 cannot do arithmetic on one anyway.
            if let Expr::Var(target) = expr {
                if let Some(value) = out.structured.get(target.as_str()) {
                    let value = value.clone();
                    out.structured.insert(name.to_string(), value);
                    settled_any = true;
                    continue;
                }
            }
            let value =
                grammar::eval(expr, &out.numbers).map_err(|e| ParamError::Unresolvable {
                    site: Site(format!("sheet parameter '{name}'")),
                    text: original(&model.params, name),
                    reason: e.message,
                })?;
            out.numbers.insert(name.to_string(), value);
            settled_any = true;
        }
        if !settled_any {
            return Err(ParamError::Cycle {
                cycle: shortest_cycle(&pending, &still),
            });
        }
        remaining = still;
    }

    Ok(out)
}

fn original(declarations: &[ModelParam], name: &str) -> String {
    declarations
        .iter()
        .find(|p| p.name == name)
        .map(|p| match &p.value {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .unwrap_or_else(|| name.to_string())
}

/// Walks the stuck set to find one actual loop, so the message prints `A -> B -> A` rather than
/// every parameter that happens to be downstream of a cycle. A user shown the whole stuck set
/// has to work out which edge to cut; a user shown the loop does not.
fn shortest_cycle(pending: &BTreeMap<&str, Expr>, stuck: &[&str]) -> Vec<String> {
    for start in stuck {
        let mut path: Vec<String> = vec![(*start).to_string()];
        let mut seen: BTreeSet<String> = BTreeSet::new();
        seen.insert((*start).to_string());
        let mut current = *start;
        while let Some(expr) = pending.get(current) {
            let next = expr
                .dependencies()
                .into_iter()
                .find(|d| pending.contains_key(d.as_str()));
            let Some(next) = next else { break };
            if next == *start {
                path.push(next);
                return path;
            }
            if !seen.insert(next.clone()) {
                break;
            }
            path.push(next.clone());
            // `pending`'s keys borrow from the model, so step to the stored key rather than the
            // owned copy.
            match pending.keys().find(|k| **k == next.as_str()) {
                Some(k) => current = k,
                None => break,
            }
        }
    }
    // No two-way loop found (a self-reference, `A = {A + 1}`, lands here when it is the only
    // entry): report the stuck set, which is still the honest answer.
    stuck.iter().map(|s| (*s).to_string()).collect()
}

/// Returns a copy of `model` with every §5.3 use site substituted for its resolved value.
///
/// A clone rather than an in-place edit, and the module doc says why: the document on disk
/// keeps the user's expression.
pub fn substitute(model: &Model, table: &ResolvedParams) -> Result<Model, ParamError> {
    let mut out = model.clone();

    // The table itself first, so the invariant this function establishes is the simple one:
    // **after `substitute`, no §5.1 reference and no §5.2 expression remains anywhere in the
    // model.** Everything downstream -- element cards, `ic`, a build's `-D` bindings -- can then
    // read a value without knowing §5.2 exists, which is the whole point of resolving in one
    // place.
    for param in &mut out.params {
        if let Some(resolved) = table.get(&param.name) {
            param.value = resolved;
        }
    }

    let nothing_shadowed = BTreeSet::new();
    for block in &mut out.blocks {
        let at = |field: &str, key: &str| Site(format!("block '{}' {field} '{key}'", block.id));
        substitute_map(
            &mut block.params,
            table,
            &|k| at("parameter", k),
            &nothing_shadowed,
        )?;
        substitute_map(
            &mut block.ic,
            table,
            &|k| at("initial condition", k),
            &nothing_shadowed,
        )?;
    }

    // A `.subckt` definition's body is part of the model, and before `#121` this loop did not
    // exist -- so the invariant above held everywhere except inside a definition, where a
    // reference was emitted into the deck verbatim and failed two repositories away as a
    // symbol nothing declared.
    //
    // A definition brings a second scope with it, which is why this is not simply the loop
    // above repeated. A body's reference to one of the definition's **own** declared
    // parameters is not this crate's to resolve: the instance supplies it and the solver binds
    // it where the subcircuit is expanded (`general-mna#63`). Those names are therefore
    // shadowed here -- left exactly as written -- and everything else resolves against the
    // sheet's table as usual.
    for index in 0..out.subckt_defs.len() {
        let def_id = out.subckt_defs[index].id.clone();
        let formals: BTreeSet<String> = out.subckt_defs[index]
            .params
            .iter()
            .map(|p| p.name.clone())
            .collect();

        // The definition's own declared defaults resolve in the *sheet's* scope, with nothing
        // shadowed: a default is written in the document beside everything else, so
        // `Rv = "{Rload}"` is a sheet reference and means 330. A default naming another formal
        // of the same definition is not supported and says so, as an unresolvable reference
        // naming the definition and the parameter.
        for param in &mut out.subckt_defs[index].params {
            let site = Site(format!(
                "subcircuit '{def_id}' parameter '{}' default",
                param.name
            ));
            substitute_json(&mut param.value, table, &site, &nothing_shadowed)?;
        }

        for block in &mut out.subckt_defs[index].blocks {
            let block_id = block.id.clone();
            let at = |field: &str, key: &str| {
                Site(format!(
                    "subcircuit '{def_id}' block '{block_id}' {field} '{key}'"
                ))
            };
            substitute_map(&mut block.params, table, &|k| at("parameter", k), &formals)?;
            substitute_map(
                &mut block.ic,
                table,
                &|k| at("initial condition", k),
                &formals,
            )?;
        }

        // A nested instance's values are written at *its* call site, which is this
        // definition's body -- so they are read in this definition's scope, the same rule the
        // solver applies when it binds them one level further down.
        for instance in &mut out.subckt_defs[index].instances {
            let instance_id = instance.id.clone();
            substitute_map(
                &mut instance.params,
                table,
                &|k| {
                    Site(format!(
                        "subcircuit '{def_id}' instance '{instance_id}' parameter '{k}'"
                    ))
                },
                &formals,
            )?;
        }
    }

    // §5.3's third use site: "any numeric field" of an analysis directive. This crate does not
    // emit analysis directives, so substituting here changes no netlist today -- what it does
    // is stop `"t_end": "{T_sim}"` being *accepted in silence*, which is the half of #94 that
    // is not about the deck. A front end reads these from the substituted model and gets a
    // number; `omni-schematics#244` is the editor-side half of the same bug.
    let mut simulation = Value::Object(std::mem::take(&mut out.simulation));
    substitute_json(
        &mut simulation,
        table,
        &Site("a simulation directive".to_string()),
        &nothing_shadowed,
    )?;
    if let Value::Object(map) = simulation {
        out.simulation = map;
    }

    Ok(out)
}

fn substitute_map(
    map: &mut Map<String, Value>,
    table: &ResolvedParams,
    site: &dyn Fn(&str) -> Site,
    shadowed: &BTreeSet<String>,
) -> Result<(), ParamError> {
    for (key, value) in map.iter_mut() {
        substitute_json(value, table, &site(key), shadowed)?;
    }
    Ok(())
}

/// Substitutes in place, descending into arrays and objects so a matrix parameter whose entries
/// are references resolves element by element — `[[R, 0], [0, R]]` is a real way to write a
/// state-space matrix, and leaving the leaves alone would emit `R` into the deck.
fn substitute_json(
    value: &mut Value,
    table: &ResolvedParams,
    site: &Site,
    shadowed: &BTreeSet<String>,
) -> Result<(), ParamError> {
    match value {
        Value::String(text) => {
            let (body, expr) = match classify(text) {
                Form::Expression(body) => {
                    let parsed = grammar::parse(&body).map_err(|e| ParamError::Unresolvable {
                        site: site.clone(),
                        text: text.clone(),
                        reason: e.message,
                    })?;
                    // A name the enclosing subcircuit declares belongs to the scope the solver
                    // binds, not to this table. The expression is left exactly as written.
                    let shadowing: Vec<String> = parsed
                        .dependencies()
                        .into_iter()
                        .filter(|d| shadowed.contains(d))
                        .collect();
                    if !shadowing.is_empty() {
                        // Unless it also names a sheet parameter, in which case there is no
                        // one scope to read it in and guessing would be a silently different
                        // circuit.
                        let sheet: Vec<String> = parsed
                            .dependencies()
                            .into_iter()
                            .filter(|d| !shadowed.contains(d) && table.contains(d))
                            .collect();
                        if !sheet.is_empty() {
                            return Err(ParamError::Unresolvable {
                                site: site.clone(),
                                text: text.clone(),
                                reason: format!(
                                    "names both the subcircuit's own parameter(s) {} and the \
                                     sheet parameter(s) {}; a value is resolved in one scope or \
                                     the other. Pass the sheet parameter at the instance, or \
                                     make it the subcircuit parameter's default",
                                    shadowing.join(", "),
                                    sheet.join(", ")
                                ),
                            });
                        }
                        return Ok(());
                    }
                    (text.clone(), parsed)
                }
                Form::Reference(name) => {
                    // The same rule for the bare-identifier form. It would fall through to the
                    // "not a declared parameter, leave it alone" arm below and reach the deck
                    // unchanged either way -- but saying it here is what makes the shadowing
                    // rule one rule rather than two behaviours that happen to agree.
                    if shadowed.contains(&name) {
                        return Ok(());
                    }
                    // A §5.1 reference to a structured constant hands over the constant.
                    if let Some(resolved @ Value::Array(_)) = table.get(&name) {
                        *value = resolved;
                        return Ok(());
                    }
                    // A bare identifier that is not a declared parameter is left alone. It is
                    // how every netlist-level name is written -- `ts=variable`, a `kind=`
                    // variant, an output name -- and treating those as unresolved references
                    // would refuse almost every sheet.
                    if !table.contains(&name) {
                        return Ok(());
                    }
                    (text.clone(), Expr::Var(name))
                }
                Form::Literal => return Ok(()),
            };
            let resolved =
                grammar::eval(&expr, table.numbers()).map_err(|e| ParamError::Unresolvable {
                    site: site.clone(),
                    text: body,
                    reason: e.message,
                })?;
            *value = number(resolved);
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                substitute_json(item, table, site, shadowed)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for (_, item) in map.iter_mut() {
                substitute_json(item, table, site, shadowed)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

impl ResolvedParams {
    fn numbers(&self) -> &BTreeMap<String, f64> {
        &self.numbers
    }
}

// ---------------------------------------------------------------------------------------------
// §5.2 on a draft
// ---------------------------------------------------------------------------------------------

/// What one §5.1 declaration or §5.3 use site resolves to — or why it does not.
#[derive(Debug, Clone, PartialEq)]
pub enum Resolution {
    /// It resolved. Carries the value the deck would carry — so a caller *showing* this number
    /// and a caller *compiling* the same sheet are showing the same number by construction,
    /// not by agreement.
    To(Value),
    /// There was nothing to resolve. A literal (`./ctrl.so`, `10u`, `variable`), a bare name
    /// that is not a declared parameter, a half-typed `{3 +`: §5.1 gives none of them a
    /// meaning, and [`substitute`] leaves all of them exactly as written. This is not an
    /// error — most netlist-level fields are in this state, which is why the enum says so
    /// rather than returning one.
    AsWritten,
    /// It *is* an expression or a reference, and it does not resolve. Carries the error
    /// [`compile`](crate::compile::compile) would refuse the same sheet with.
    Refused(ParamError),
}

impl Resolution {
    /// The resolved value, if it resolved.
    pub fn value(&self) -> Option<&Value> {
        match self {
            Resolution::To(value) => Some(value),
            _ => None,
        }
    }

    /// Why it did not resolve, if it did not.
    pub fn refusal(&self) -> Option<&ParamError> {
        match self {
            Resolution::Refused(error) => Some(error),
            _ => None,
        }
    }

    /// This resolution as JSON — one of `{"resolved": <value>}`, `{"asWritten": true}` or
    /// `{"refused": "<message>"}`.
    ///
    /// The shape lives here rather than in each binding because `gsim-wasm` and `gsim-py` would
    /// otherwise each invent one, and a front end and a Python caller reading "the same" readout
    /// through different keys is the kind of drift this crate exists to stop. A tagged object
    /// rather than a bare value, because the three outcomes are not interchangeable: a caller
    /// must be able to tell "it resolved to nothing to show" from "it resolved to 0".
    pub fn to_json(&self) -> Value {
        match self {
            Resolution::To(value) => serde_json::json!({"resolved": value}),
            Resolution::AsWritten => serde_json::json!({"asWritten": true}),
            Resolution::Refused(error) => serde_json::json!({"refused": error.to_string()}),
        }
    }
}

/// A reading of a **draft**: what a parameter table and a set of written values resolve to,
/// with no model, no circuit and no compile.
#[derive(Debug, Clone, PartialEq)]
pub struct Readout {
    /// One entry per declaration handed in, by name.
    pub params: BTreeMap<String, Resolution>,
    /// One entry per written value handed in, under the key it was handed in under.
    pub values: BTreeMap<String, Resolution>,
}

impl Readout {
    /// The parameters that resolved, as a table — the `name -> value` map a front end shows
    /// beside a field. Refused and as-written declarations are absent rather than null.
    pub fn resolved_params(&self) -> Map<String, Value> {
        let mut out = Map::new();
        for (name, resolution) in &self.params {
            if let Some(value) = resolution.value() {
                out.insert(name.clone(), value.clone());
            }
        }
        out
    }

    /// The whole reading as JSON: `{"params": {...}, "values": {...}}`, each entry a
    /// [`Resolution::to_json`].
    pub fn to_json(&self) -> Value {
        let entries = |map: &BTreeMap<String, Resolution>| {
            map.iter()
                .map(|(name, resolution)| (name.clone(), resolution.to_json()))
                .collect::<Map<String, Value>>()
        };
        serde_json::json!({"params": entries(&self.params), "values": entries(&self.values)})
    }
}

/// Resolves a free-standing parameter table, and a set of written values against it — the
/// question an editor asks while the user is still typing.
///
/// # Why this exists next to [`resolve_table`] and [`crate::compile::CompileOutput`]
///
/// `#94` gave this crate §5.2 so that a front end would not have to implement it, and
/// `#137` reported what each block parameter resolved to. Neither was enough to delete the
/// editor's own evaluator, and `#106` records why: `block_params` is a product of a
/// **successful whole-document compile**. The inspector's readout answers on a sheet that is
/// usually half-drawn, so one undrawn wire anywhere — a floating port on an unrelated block —
/// blanked every readout on the panel. The editor kept a second §5.2 for the only case it
/// actually displayed, which is the asymmetry #94 set out to end.
///
/// So this function is deliberately not a compile. It takes what a front end has in its hands —
/// the sheet's `params` array and one block's written values — and answers in the same
/// vocabulary the compiler would. No circuit, no ports, no analyses, nothing to be incomplete.
///
/// # Tolerant where [`resolve_table`] is strict, and why both are right
///
/// `resolve_table` serves a compile, and a compile must refuse a sheet whose table does not
/// resolve: emitting a deck from a half-resolved table would be a silently different circuit.
/// A readout serves a person mid-edit, where one broken declaration is the normal state of
/// affairs and must not take the other twenty readouts down with it. Each declaration
/// therefore refuses only itself, and anything that depends on it is told so by name.
///
/// Use-site resolution is not a second implementation: it runs the compile path's own
/// `substitute_json` on a clone, so "the readout agrees with the netlist" is structural.
pub fn readout(declarations: &[ModelParam], values: &Map<String, Value>) -> Readout {
    let (table, params) = read_declarations(declarations);
    let mut values_out = BTreeMap::new();
    for (key, written) in values {
        let site = Site(format!("parameter '{key}'"));
        values_out.insert(key.clone(), read_use_site(written, &table, &site));
    }
    Readout {
        params,
        values: values_out,
    }
}

/// One §5.3 use site against an already-resolved table.
///
/// The compile path's [`substitute_json`] decides this, on a clone so nothing is mutated —
/// sharing the function rather than mirroring it is the whole point. Its three outcomes map
/// onto [`Resolution`]'s: it substituted something, it deliberately left the value alone, or it
/// refused.
fn read_use_site(written: &Value, table: &ResolvedParams, site: &Site) -> Resolution {
    let mut candidate = written.clone();
    match substitute_json(&mut candidate, table, site, &BTreeSet::new()) {
        Err(error) => Resolution::Refused(error),
        // A value that is not a string was already a value: report it rather than calling it
        // "as written", which would be true and useless.
        Ok(()) if candidate != *written || !written.is_string() => Resolution::To(candidate),
        Ok(()) => Resolution::AsWritten,
    }
}

/// [`resolve_table`]'s Kahn loop, reporting per declaration instead of stopping at the first
/// refusal. The readiness rule, the structured-constant rule and the cycle walk are the same
/// ones; what differs is that a refusal is recorded and the round carries on.
fn read_declarations(
    declarations: &[ModelParam],
) -> (ResolvedParams, BTreeMap<String, Resolution>) {
    let mut table = ResolvedParams::default();
    let mut out: BTreeMap<String, Resolution> = BTreeMap::new();
    let mut pending: BTreeMap<&str, Expr> = BTreeMap::new();
    let mut order: Vec<&str> = Vec::new();

    for ModelParam { name, value, .. } in declarations {
        let not_a_value = || {
            Resolution::Refused(ParamError::NotAValue {
                name: name.clone(),
                value: value.clone(),
            })
        };
        match value {
            Value::Number(n) => {
                let resolved = n.as_f64().unwrap_or_default();
                table.numbers.insert(name.clone(), resolved);
                out.insert(name.clone(), Resolution::To(number(resolved)));
            }
            Value::Bool(b) => {
                let resolved = f64::from(*b);
                table.numbers.insert(name.clone(), resolved);
                out.insert(name.clone(), Resolution::To(number(resolved)));
            }
            Value::Array(_) => {
                table.structured.insert(name.clone(), value.clone());
                out.insert(name.clone(), Resolution::To(value.clone()));
            }
            Value::String(text) => match classify(text) {
                Form::Expression(body) => match grammar::parse(&body) {
                    Ok(expr) => {
                        pending.insert(name.as_str(), expr);
                        order.push(name.as_str());
                    }
                    Err(e) => {
                        out.insert(
                            name.clone(),
                            Resolution::Refused(ParamError::Unresolvable {
                                site: Site(format!("sheet parameter '{name}'")),
                                text: text.clone(),
                                reason: e.message,
                            }),
                        );
                    }
                },
                Form::Reference(target) => {
                    pending.insert(name.as_str(), Expr::Var(target));
                    order.push(name.as_str());
                }
                Form::Literal => {
                    out.insert(name.clone(), not_a_value());
                }
            },
            _ => {
                out.insert(name.clone(), not_a_value());
            }
        }
    }

    let mut remaining = order;
    while !remaining.is_empty() {
        let mut settled_any = false;
        let mut still: Vec<&str> = Vec::new();
        for name in remaining {
            let expr = &pending[name];
            let dependencies = expr.dependencies();

            // A dependency that was itself refused will never arrive. Waiting for it would end
            // in the cycle arm below, reported as a loop that does not exist; evaluating
            // anyway would report `unknown identifier 'Rload'` for a parameter that *is*
            // declared. Naming the cause is the only answer that helps.
            let broken = dependencies
                .iter()
                .find(|dep| matches!(out.get(dep.as_str()), Some(Resolution::Refused(_))));
            if let Some(dep) = broken {
                out.insert(
                    name.to_string(),
                    Resolution::Refused(ParamError::Unresolvable {
                        site: Site(format!("sheet parameter '{name}'")),
                        text: original(declarations, name),
                        reason: format!("depends on '{dep}', which does not resolve"),
                    }),
                );
                settled_any = true;
                continue;
            }

            let ready = dependencies.iter().all(|dep| {
                table.numbers.contains_key(dep.as_str()) || !pending.contains_key(dep.as_str())
            });
            if !ready {
                still.push(name);
                continue;
            }
            if let Expr::Var(target) = expr {
                if let Some(constant) = table.structured.get(target.as_str()).cloned() {
                    table.structured.insert(name.to_string(), constant.clone());
                    out.insert(name.to_string(), Resolution::To(constant));
                    settled_any = true;
                    continue;
                }
            }
            match grammar::eval(expr, &table.numbers) {
                Ok(resolved) => {
                    table.numbers.insert(name.to_string(), resolved);
                    out.insert(name.to_string(), Resolution::To(number(resolved)));
                }
                Err(e) => {
                    out.insert(
                        name.to_string(),
                        Resolution::Refused(ParamError::Unresolvable {
                            site: Site(format!("sheet parameter '{name}'")),
                            text: original(declarations, name),
                            reason: e.message,
                        }),
                    );
                }
            }
            settled_any = true;
        }
        if !settled_any {
            // A round that settles nothing means everything left is on, or behind, a cycle.
            // Each of them is refused with the loop itself, which is the same message
            // `resolve_table` gives and the only one a user can act on.
            let cycle = shortest_cycle(&pending, &still);
            for name in &still {
                out.insert(
                    (*name).to_string(),
                    Resolution::Refused(ParamError::Cycle {
                        cycle: cycle.clone(),
                    }),
                );
            }
            break;
        }
        remaining = still;
    }

    (table, out)
}

impl From<&str> for Site {
    fn from(s: &str) -> Self {
        Site(s.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::GsimSchDocument;
    use serde_json::json;

    fn model(params: Value) -> Model {
        let doc = json!({
            "schema_version": 2,
            "model": { "id": "m", "name": "M", "params": params, "blocks": [], "wires": [] }
        });
        GsimSchDocument::from_json(&doc.to_string())
            .expect("parses")
            .model
    }

    #[test]
    fn a_table_resolves_in_dependency_order_not_document_order() {
        let m = model(json!([
            { "name": "Rseries", "value": "{Rload * 0.1}" },
            { "name": "Rload", "value": 1000 },
            { "name": "Rtotal", "value": "{Rload + Rseries}" }
        ]));
        let t = resolve_table(&m).unwrap();
        assert_eq!(t.get("Rload"), Some(json!(1000)));
        assert_eq!(t.get("Rseries"), Some(json!(100)));
        assert_eq!(t.get("Rtotal"), Some(json!(1100)));
    }

    #[test]
    fn a_bare_reference_resolves_too() {
        let m = model(json!([
            { "name": "Rload", "value": 1000 },
            { "name": "Rsense", "value": "Rload" }
        ]));
        assert_eq!(resolve_table(&m).unwrap().get("Rsense"), Some(json!(1000)));
    }

    #[test]
    fn a_cycle_is_rejected_and_the_message_prints_the_loop() {
        let m = model(json!([
            { "name": "A", "value": "{B + 1}" },
            { "name": "B", "value": "{A + 1}" }
        ]));
        let e = resolve_table(&m).unwrap_err();
        match &e {
            ParamError::Cycle { cycle } => {
                assert!(cycle.contains(&"A".to_string()) && cycle.contains(&"B".to_string()));
            }
            other => panic!("expected a cycle: {other}"),
        }
        let message = e.to_string();
        assert!(
            message.contains("A -> B -> A") || message.contains("B -> A -> B"),
            "{message}"
        );
    }

    #[test]
    fn a_self_reference_is_a_cycle_as_well() {
        let m = model(json!([{ "name": "A", "value": "{A + 1}" }]));
        assert!(matches!(resolve_table(&m), Err(ParamError::Cycle { .. })));
    }

    #[test]
    fn a_structured_constant_is_a_value_and_a_reference_to_one_hands_it_over() {
        let m = model(json!([
            { "name": "lut", "value": [1, 2, 3] },
            { "name": "alias", "value": "lut" }
        ]));
        let t = resolve_table(&m).unwrap();
        assert_eq!(t.get("lut"), Some(json!([1, 2, 3])));
        assert_eq!(t.get("alias"), Some(json!([1, 2, 3])));
    }

    #[test]
    fn a_whole_number_resolves_to_an_integer_so_a_card_does_not_carry_a_trailing_zero() {
        let m = model(json!([{ "name": "n", "value": "{2 * 500}" }]));
        assert_eq!(resolve_table(&m).unwrap().get("n"), Some(json!(1000)));
    }

    #[test]
    fn substitution_leaves_a_string_that_is_not_a_reference_alone() {
        let m = model(json!([{ "name": "R", "value": 10 }]));
        let table = resolve_table(&m).unwrap();
        let mut value = json!({ "lib": "./ctrl.so", "ts": "variable", "R": "R" });
        substitute_json(&mut value, &table, &Site("test".into()), &BTreeSet::new()).unwrap();
        assert_eq!(value["lib"], json!("./ctrl.so"));
        assert_eq!(value["ts"], json!("variable"));
        // And the one that *is* a declared parameter resolves.
        assert_eq!(value["R"], json!(10));
    }

    #[test]
    fn a_matrix_of_references_resolves_leaf_by_leaf() {
        let m = model(json!([{ "name": "k", "value": 4 }]));
        let table = resolve_table(&m).unwrap();
        let mut value = json!([["k", 0], [0, "{k / 2}"]]);
        substitute_json(&mut value, &table, &Site("test".into()), &BTreeSet::new()).unwrap();
        assert_eq!(value, json!([[4, 0], [0, 2]]));
    }
}
