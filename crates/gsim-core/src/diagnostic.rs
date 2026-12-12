//! L4 diagnostics — a refusal as a record, not a sentence.
//!
//! `docs/contract/l4-diagnostics.md` is the contract this implements, and
//! `docs/contract/fixtures/` is what pins it down. Read those two first: nothing here invents a
//! shape or a code.
//!
//! # Why this is in `gsim-core` and not in each binding
//!
//! Both bindings used to flatten a typed refusal into text, differently. `gsim-wasm` threw
//! `e.to_string()`, so the variant and every field were gone; `gsim-py` prefixed a stable
//! kebab-case keyword, so the *code* survived and every field still did not. Each consumer then
//! rebuilt the part it needed out of the English — the editor's canvas recovered which block to
//! outline with `/define '([^']+)'/`, which its own comment admitted was a guess.
//!
//! So the mapping from a variant to a code lives here, once, and both bindings carry the same
//! record. `AGENTS.md`'s "one implementation, thin bindings" rule, applied to the one thing the
//! bindings were each implementing their own half of.
//!
//! # What comes from where
//!
//! `code`, `where` and `fields` are built from the variant's **own data**. Only `message` goes
//! through `Display`, which is what `Display` is for (rule 1: the message is for a person and is
//! parsed by nobody). A field the variant does not carry is **omitted**, never defaulted — rule
//! 3, which is the rule that lets a consumer tell "nobody knows" from a real value.
//!
//! `where` stays in document terms: `blocks` and `port`, the two things this crate knows because
//! the user drew them. `element`, `net` and `netlist_line` are the engine's half of rule 2 and
//! are left for the engine to fill; a net name this crate *generated* is in `fields`, where a
//! consumer can read it without mistaking it for something the solver named.
//!
//! # The vocabulary is extracted from the functions below
//!
//! `docs/contract/codes.json` is generated from the mapping functions in this file by
//! `crates/gsim-core/tests/codes_json_is_generated_206.rs`, which fails when the committed file
//! differs, so the published vocabulary cannot drift from what is raised (gsim-core#206). It
//! reads a code out of every `known("<the-code>"` call, and it knows which function belongs to
//! which stage from its `MAPPERS` list. Two consequences for whoever edits this file: a code is
//! written as the first argument of `known` and never as a bare tuple, and a new helper function
//! that raises a code has to be added to `MAPPERS` — the test fails when a code it can see from
//! the file is not covered by a function it was told to read. After adding or removing a code,
//! regenerate the file with
//! `GSIM_REGENERATE_CODES=1 cargo test -p gsim-core --test codes_json_is_generated_206`.
//!
//! Every match here is exhaustive on purpose — no `_` arm anywhere, not even over the nested
//! error types. A new variant is then a compile error in this file rather than a diagnostic that
//! quietly says `unknown`, which is the difference between a vocabulary and a guess.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::compile::CompileError;
use crate::document::{
    BlockError, BuilderError, CompatFailure, Endpoint, PortIncompat, SubcktError, WrongForm,
};
use crate::initial_conditions::InitialConditionError;
use crate::params::ParamError;
use crate::promotion::PromotionError;

/// The `record` tag every diagnostic carries, so a reader of a mixed stream can tell what it is
/// holding before it looks at anything else.
pub const RECORD: &str = "diagnostic";

/// Which part of the pipeline refused. The contract's six, and no others: a consumer switches
/// exhaustively on this, so adding one is a `schema_version` bump.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Build,
    Compile,
    Usage,
    Io,
    Parse,
    Solve,
}

/// Two levels, deliberately. The contract declines to rank anything between them: a third would
/// be used inconsistently by the first two producers and would then mean nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

/// Where the failure is. Rule 2: a producer that knows document terms fills `blocks` and `port`;
/// one that knows only netlist terms fills `element`, `net` and `netlist_line`. Every field is
/// optional because every producer knows a different subset, and rule 3 spells not knowing by
/// leaving the field out.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Where {
    /// The drawn blocks this is about, in the document's own ids. More than one when the refusal
    /// is about a relationship — two objects claiming one netlist name, a reference landing on a
    /// peer's input.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<String>,
    /// A port of `blocks[0]`, when the refusal is about one port rather than the whole block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<String>,
    /// A netlist net. The engine's half of rule 2 — not filled by this crate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    /// A netlist element name. The engine's half of rule 2 — not filled by this crate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
    /// A line in the emitted netlist. The engine's half of rule 2 — not filled by this crate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub netlist_line: Option<u64>,
}

impl Where {
    /// True when this says nothing at all, so the whole `where` can be omitted rather than
    /// serialised as an empty object — an empty object would claim the producer looked.
    fn is_empty(&self) -> bool {
        *self == Where::default()
    }
}

/// When the failure happened, for a producer that runs in time. Nothing in this crate does: a
/// compile has no step number. Carried so the type can hold a recorded engine diagnostic, which
/// is what lets one reader read both.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct When {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u64>,
}

/// One diagnostic, serialising exactly to the L4 record.
///
/// Field order here is the contract's order, which `serde_json` preserves, so a recorded
/// fixture and a produced record read the same way side by side.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Diagnostic {
    /// Always [`RECORD`]. Present so a line of a mixed stream identifies itself.
    #[serde(default = "record_tag")]
    pub record: String,
    pub stage: Stage,
    /// The API (rule 1). Changing one is a breaking change; rewording [`Self::message`] is not.
    pub code: String,
    pub severity: Severity,
    /// The contract's `where`, named `at` here because `where` is a Rust keyword.
    #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Where>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<When>,
    /// Everything else the producer knows, under the names the producer's own data uses. A free
    /// map on purpose: pinning a shape per code would make every new field a contract change.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub fields: Map<String, Value>,
    /// For a person. Parsed by nobody — see rule 1.
    pub message: String,
    /// What to do about it, when the producer has something to say; omitted otherwise. This crate
    /// always says something: the hint is the code's [`HINTS`] template, rendered from
    /// `fields` (#249), so the `message` says what happened and the advice is never inside it
    /// (gsim-core#162).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

fn record_tag() -> String {
    RECORD.to_string()
}

/// What one error variant knows about itself: its code, where it is in document terms, its own
/// named fields, and which of its code's [`HINTS`] templates says what to do about it. Built in
/// one exhaustive match per error type, so the compiler is what notices a new variant.
type Known = (&'static str, Where, Map<String, Value>, usize);

/// What to do about every code this crate raises, as templates (gsim-core#249).
///
/// One row per `(stage, code)`, and one or more templates per row: a code that covers several
/// cases (`invalid-block`'s id, type and rotation) has one template per case, and its arm in the
/// mapping below picks one with `with_hint`. A `{name}` in a template is a key of the record's
/// `fields`, rendered by [`render_hint`]: a string as it is, a number as written, an array as
/// `'a', 'b'`, and `{name|or}` as `'a' or 'b'`. A template never names a key its case does not
/// put in `fields`; a debug build panics when one does, so a test that raises the case fails.
///
/// The record's `hint` is **only** ever one of these, rendered, which is what lets
/// `docs/contract/codes.json` publish them: a messages page reads what to do from there and never
/// from a `Display` string. The message says what happened and the hint says what to do, so a
/// template does not repeat the message (#162). `the_hints_are_the_templates_249` in this file's
/// tests raises every case and checks both.
#[rustfmt::skip]
pub const HINTS: &[(Stage, &str, &[&str])] = &[
    // build
    (Stage::Build, "cross-paradigm", &["Route through a converter, routing, hierarchy or annotation block."]),
    (Stage::Build, "cyclic-subckt-def", &["Break the loop: a definition cannot hold an instance of itself, directly or through another definition."]),
    (Stage::Build, "dangling", &["Add the block first, or correct the block id the wire names."]),
    (Stage::Build, "duplicate", &["Give one of the two blocks another id."]),
    (Stage::Build, "duplicate-bus-type", &["Rename the new bus type, or change the existing '{name}' instead of adding a second."]),
    (Stage::Build, "duplicate-param", &["Rename the new sheet parameter, or change the existing '{name}' instead of adding a second."]),
    (Stage::Build, "duplicate-subckt-def", &["Give the new subcircuit definition an id no other definition uses."]),
    (Stage::Build, "duplicate-wire", &["Give the new wire an id no other wire uses, or leave its id out and one is chosen."]),
    (Stage::Build, "invalid-block", &[
        "Give the block an id that starts with a letter and holds only letters, digits, '_' and '-'.",
        "Use a type name as the component library spells it: lower case, dotted, for example 'passive.resistor'.",
        "Set the rotation to 0, 90, 180 or 270.",
        "Set the domain to '{closest}', the closest one the format lists.",
    ]),
    (Stage::Build, "invalid-subckt", &[
        "Give the definition an id that starts with a letter and holds only letters, digits, '_' and '-'.",
        "Give the port one of the subcircuit port kinds the message lists.",
    ]),
    (Stage::Build, "port-dim-mismatch", &["Make both ends carry the same dimension: reshape the signal, or connect a port of the matching width."]),
    (Stage::Build, "port-fan-in-on-signal", &["Remove wire '{existing_wire}' or this one. To combine two signals, wire both into a block that sums or selects them."]),
    (Stage::Build, "port-kind-mismatch", &["Insert a converter, or correct the wire's kind."]),
    (Stage::Build, "port-reserved-kind", &["Use a port kind of the current schema version in place of '{kind}'."]),
    (Stage::Build, "unknown-block", &["Correct the block id, or add the block first."]),
    (Stage::Build, "unknown-subckt-def", &["Add subcircuit definition '{def_ref}' to the sheet first, or correct the instance's definition id."]),
    (Stage::Build, "wrong-number-form", &["Write '{param}' in the form the component declares for it, for example a whole number for an integer parameter."]),
    // compile
    (Stage::Compile, "ambiguous-from-tag", &["Give each routing.goto its own tag, or keep only one of {candidates}."]),
    (Stage::Compile, "bad-code-build", &["Correct {at} in the sheet's build plan."]),
    (Stage::Compile, "bad-initial-condition", &[
        "Remove one of the two.",
        "Write simulation.initial_conditions as a list of entries.",
        "Give the entry at index {index} of simulation.initial_conditions a 'kind'.",
        "Change the entry at index {index} to kind 'node' or 'block', or remove it.",
        "Correct the block id in the entry at index {index}, or remove the entry.",
        "Give the node entry at index {index} a node name and a number.",
    ]),
    (Stage::Compile, "bad-rule", &[
        "Correct rule '{name}' in simulation.rules, or remove it.",
        "Correct the entry at index {index} of simulation.rules, or remove it.",
    ]),
    (Stage::Compile, "bad-measurement", &[
        "Correct measurement '{name}' in simulation.measurements, or remove it.",
        "Correct the entry at index {index} of simulation.measurements, or remove it.",
        "Correct the measurement text at column {column}.",
    ]),
    (Stage::Compile, "bad-params", &[
        "Give one parameter of the loop a number, so the others can be computed from it.",
        "Correct '{text}' at {site}.",
        "Give sheet parameter '{name}' a number, a boolean or an array of them.",
    ]),
    (Stage::Compile, "bad-promotion", &[
        "Promote from a block inside '{def}', or correct the block id '{block}'.",
        "Promote a parameter '{block}' has, or correct the name '{param}'.",
        "Remove one of the two declarations of '{name}'.",
        "Promote '{block}.{param}' under one name only.",
        "Promote another parameter, or give '{block}.{param}' a value in place of its expression.",
        "Rename '{name}' to a letter or underscore followed by letters, digits or underscores.",
    ]),
    (Stage::Compile, "bad-rating", &["Give rating '{field}' a value it accepts, or remove it."]),
    (Stage::Compile, "bus-type-mismatch", &["Give both blocks the same bus_type, or build a second bundle."]),
    (Stage::Compile, "conflicting-measurement-point", &["Remove one: the wire is the drawing, and the parameter is the older way of naming a net by hand."]),
    (Stage::Compile, "cyclic-bus", &["Wire the bundle in from a bus block upstream, not from the block's own output."]),
    (Stage::Compile, "cyclic-from-tag", &["Wire the connection directly, or put a block between the routing.goto and the routing.from."]),
    (Stage::Compile, "duplicate-bus-type", &["Remove one of the two declarations, or rename one and the blocks that use it."]),
    (Stage::Compile, "duplicate-name", &["Rename one of the two blocks."]),
    (Stage::Compile, "duplicate-net", &["Rename one net. A net name's non-alphanumeric characters each become '_', so 'V-OUT' and 'V_OUT' are the same name, and a hand-written net name shares its namespace with the generated 'n_<block>_<port>' form."]),
    (Stage::Compile, "floating-port", &["Wire the port to a node of the circuit."]),
    (Stage::Compile, "gate-drive", &[
        "Draw a source.voltage.signal with its p on '{switch}.g' and its n on '{switch}.s', and wire the gate signal to its 'u' input.",
        "Keep one driver on the gate of '{switch}'.",
        "Remove '{block}' from the gate, and wire the source.voltage.signal's p straight to '{switch}.g' and its n to '{switch}.s'.",
        "Drive the gate with a source.voltage.signal in place of '{block}': its p on '{switch}.g', its n on '{switch}.s'.",
        "Turn '{source}' round: its p on '{switch}.g' and its n on '{switch}.s'.",
        "Wire the n terminal of '{source}' to '{switch}.s', on net '{reference_net}'.",
        "Remove the wire from '{switch}.g' to the reference, and drive the gate with a source.voltage.signal across '{switch}.g' and '{switch}.s'.",
        "Draw a source.voltage.signal with its p on '{switch}.g' and its n on '{switch}.s', and wire '{peer}' to its 'u' input.",
    ]),
    (Stage::Compile, "indexed-ref-arity", &["Wire all {expected} of the block's indexed '{field}' ports, or declare fewer."]),
    (Stage::Compile, "invalid-bus-type", &["Fix the sheet's declaration of bus type '{bus_type}'."]),
    (Stage::Compile, "measures-a-net-nothing-stamps-into", &["Wire it to a node a component is connected to."]),
    (Stage::Compile, "missing-param", &["Give the block a value for '{param}'."]),
    (Stage::Compile, "not-a-bus-source", &["Drive the port from a routing.bus_creator or a routing.bus_assignment."]),
    (Stage::Compile, "pid-gain-not-a-number", &["Give '{param}' a number, or a sheet parameter that resolves to one."]),
    (Stage::Compile, "bad-sample-offset", &[
        "Set 'to' to 0, or give 'ts' a fixed period instead of 'variable'.",
        "Give 'ts' a sample period for the offset to shift, or set 'to' to 0.",
        "Set 'to' to at least 0 and less than the sample period {period}.",
    ]),
    (Stage::Compile, "pid-integral-time-zero", &["Give 'ti' a non-zero value, or choose structure 'p' or 'pd' for a controller without an integral term."]),
    (Stage::Compile, "ref-not-an-output", &["Fan out from the driving block's own output port instead of chaining from another consumer's input."]),
    (Stage::Compile, "retired-param", &["Set '{param}' to {accepted|or}."]),
    (Stage::Compile, "routing-kind-unsupported", &["Connect it through a named net instead."]),
    (Stage::Compile, "sig2phys-drives-a-node", &["To drive a voltage or a current into the circuit, draw a source.voltage.signal or a source.current.signal between the two nets and wire the signal '{converter}' reads to its 'u' input. A switch's gate is driven the same way, by a source.voltage.signal across its gate and source terminals."]),
    (Stage::Compile, "subsystem-bad-param", &["Correct the declaration of '{name}' in the subsystem's parameters."]),
    (Stage::Compile, "subsystem-boundary-missing", &["Point port '{port}' at a hierarchy.inport or hierarchy.outport inside the subsystem, or add one with id '{boundary_block}'."]),
    (Stage::Compile, "subsystem-bus-type-clash", &["Declare the same members in the same order, or rename one of them."]),
    (Stage::Compile, "subsystem-code-build-clash", &["Change the id of one of them."]),
    (Stage::Compile, "subsystem-duplicate-id", &["Give one of the two an id used nowhere else in the sheet."]),
    (Stage::Compile, "subsystem-param-clash", &["Remove one of them."]),
    (Stage::Compile, "subsystem-subckt-def-clash", &["Change the id of one of them."]),
    (Stage::Compile, "subsystem-unknown-port", &["Add '{port}' to the subsystem's ports, or wire to a port it declares."]),
    (Stage::Compile, "subsystem-unsupported-content", &["Correct or remove the '{key}' inside the subsystem."]),
    (Stage::Compile, "subsystem-wire-crosses-boundary", &["Cross the boundary through a subsystem port: wire to its hierarchy.inport or hierarchy.outport inside, and to the subsystem block outside."]),
    (Stage::Compile, "unconnected-ref", &["Wire the port to the output of the block it should read."]),
    (Stage::Compile, "unconnected-subckt-port", &["Wire the port to the net the definition expects there."]),
    (Stage::Compile, "undeclared-subckt-param", &["Remove '{param}' from the instance, or declare it on definition '{def}'."]),
    (Stage::Compile, "underivable-define", &[
        "Declare a sheet parameter named '{param}', or change the define's 'from' to name one this sheet declares.",
        "Give sheet parameter '{param}' a number, a boolean or an array of them.",
    ]),
    (Stage::Compile, "unknown-bus-member", &["Correct the name, or add '{member}' to the sheet's declaration of bus type '{bus_type}'."]),
    (Stage::Compile, "unknown-bus-type", &[
        "Declare bus type '{bus_type}' in the sheet, or name one it declares.",
        "Set the block's bus_type to a bus type the sheet declares.",
    ]),
    (Stage::Compile, "unknown-measured-signal", &[
        "Measure a signal the netlist produces. The closest: {closest}.",
        "Measure a signal the netlist produces: V(<net>) for a node voltage, I(<name>) for the current through an element (a source, an inductor, a resistor, a capacitor, a diode, a switch or a controlled source), or a signal block's name.",
    ]),
    (Stage::Compile, "unknown-port", &["Wire to one of the declared ports, {declared}, or correct the port name."]),
    (Stage::Compile, "unknown-subckt-def", &["Add subcircuit definition '{def_ref}' to the sheet, or point the instance at one it has."]),
    (Stage::Compile, "unknown-target", &["Compile for 'general-simulator', the one target this version knows."]),
    (Stage::Compile, "unknown-type", &[
        "'{type}' is in the component library, but this engine cannot compile it yet. Replace the block with a component that compiles, or remove it.",
        "Check the type name against the component library. The closest compilable types: {closest}.",
        "Check the type name against the component library: no compilable type is close to '{type}'.",
    ]),
    (Stage::Compile, "unknown-variant", &["Choose one of the values the component offers for '{param}'."]),
    (Stage::Compile, "unresolved-from-tag", &["Add a routing.goto with tag '{tag}' on the same port kind, or correct the tag."]),
    (Stage::Compile, "vector-output-port", &["Wire from the block's first output port instead."]),
];

/// The templates for one code, empty when the code has none (which a test refuses).
pub fn hint_templates(stage: Stage, code: &str) -> &'static [&'static str] {
    HINTS
        .iter()
        .find(|(s, c, _)| *s == stage && *c == code)
        .map(|(_, _, t)| *t)
        .unwrap_or(&[])
}

/// One template with the record's `fields` put in. `Err` names the first placeholder `fields`
/// does not hold.
pub fn render_hint(template: &str, fields: &Map<String, Value>) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let close = rest[open..]
            .find('}')
            .map(|c| open + c)
            .ok_or_else(|| format!("unclosed '{{' in hint template: {template}"))?;
        let spec = &rest[open + 1..close];
        let (key, join) = match spec.split_once('|') {
            Some((key, "or")) => (key, " or "),
            Some((_, other)) => return Err(format!("unknown placeholder form '|{other}'")),
            None => (spec, ", "),
        };
        let value = fields.get(key).ok_or_else(|| key.to_string())?;
        out.push_str(&render_value(value, join));
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn render_value(value: &Value, join: &str) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(s) => format!("'{s}'"),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join(join),
        other => other.to_string(),
    }
}

/// The hint a record carries: its code's chosen template, rendered.
fn hint_for(stage: Stage, (code, _, fields, template): &Known) -> Option<String> {
    let text = hint_templates(stage, code).get(*template)?;
    match render_hint(text, fields) {
        Ok(hint) => Some(hint),
        Err(missing) => {
            debug_assert!(
                false,
                "{code}: hint template {template} names '{missing}', which its fields lack"
            );
            None
        }
    }
}

impl Diagnostic {
    /// The record for a [`BuilderError`] — stage `build`, severity `error` (a builder error is
    /// always a refusal; nothing here is advisory).
    pub fn from_builder_error(e: &BuilderError) -> Diagnostic {
        let known = builder_known(e);
        let hint = hint_for(Stage::Build, &known);
        let (code, at, fields, _) = known;
        Diagnostic::new(Stage::Build, code, at, fields, e.to_string(), hint)
    }

    /// The record for a [`CompileError`] — stage `compile`, severity `error`.
    pub fn from_compile_error(e: &CompileError) -> Diagnostic {
        let known = compile_known(e);
        let hint = hint_for(Stage::Compile, &known);
        let (code, at, fields, _) = known;
        Diagnostic::new(Stage::Compile, code, at, fields, e.to_string(), hint)
    }

    /// The record for a refused measurement line (#265): the code compile gives the same
    /// entry, `bad-measurement` or `unknown-measured-signal`, with the line's `column` (1-based,
    /// in characters) and the `field` at fault in `fields`.
    pub fn from_measurement_text(e: &crate::measurements::TextError) -> Diagnostic {
        let (code, at, mut fields, template) = compile_known(&e.error);
        fields.insert("column".to_string(), json!(e.column));
        if let Some(field) = &e.field {
            fields.insert("field".to_string(), json!(field));
        }
        // A line is not an entry of a list, so it has no index; it has a column.
        let template = if code == "bad-measurement" {
            fields.remove("index");
            2
        } else {
            template
        };
        let hint = hint_for(
            Stage::Compile,
            &(code, Where::default(), fields.clone(), template),
        );
        Diagnostic::new(Stage::Compile, code, at, fields, e.to_string(), hint)
    }

    fn new(
        stage: Stage,
        code: &str,
        at: Where,
        fields: Map<String, Value>,
        message: String,
        hint: Option<String>,
    ) -> Diagnostic {
        Diagnostic {
            record: record_tag(),
            stage,
            code: code.to_string(),
            severity: Severity::Error,
            at: if at.is_empty() { None } else { Some(at) },
            when: None,
            fields,
            message,
            hint,
        }
    }

    /// The message and the hint as one text, for a place that has room for one string only —
    /// an exception's text, a log line. A reader of the record shows the two apart instead.
    pub fn text(&self) -> String {
        match &self.hint {
            Some(hint) => format!("{}. {hint}", self.message),
            None => self.message.clone(),
        }
    }
}

/// Every [`BuilderError`] variant's code, place and fields.
///
/// Exhaustive, and the gate reads this body — see the module doc before restructuring it.
fn builder_known(e: &BuilderError) -> Known {
    match e {
        // A block id: the one duplicate that is a block, so the one that goes in `blocks`. The
        // other four kinds have their own codes since gsim-core#163, and carry their name in
        // `fields` with no `where`: none of them is a block, a port or a net.
        BuilderError::DuplicateId(id) => {
            known("duplicate", at_block(id), fields([("id", json!(id))]))
        }
        BuilderError::DuplicateSubcktDef(id) => known(
            "duplicate-subckt-def",
            nowhere(),
            fields([("id", json!(id))]),
        ),
        BuilderError::DuplicateParam(name) => known(
            "duplicate-param",
            nowhere(),
            fields([("name", json!(name))]),
        ),
        BuilderError::DuplicateBusType(name) => known(
            "duplicate-bus-type",
            nowhere(),
            fields([("name", json!(name))]),
        ),
        BuilderError::DuplicateWireId(id) => {
            known("duplicate-wire", nowhere(), fields([("id", json!(id))]))
        }
        BuilderError::DanglingWire { block } => known("dangling", at_block(block), no_fields()),
        // No block: the variant records the two paradigms and not the endpoints.
        BuilderError::CrossParadigm { from, to } => known(
            "cross-paradigm",
            nowhere(),
            fields([("from", json!(from)), ("to", json!(to))]),
        ),
        // One code per `port-compat.ts` reason rather than a single "port-incompatible": the
        // cases need different fixes (drop a v3-reserved kind / correct the wire kind / remove
        // the second driver / reshape the signal), so a caller branching on them is the expected
        // use.
        BuilderError::PortIncompatible(inc) => port_incompatible_known(inc),
        BuilderError::UnknownBlock(id) => known("unknown-block", at_block(id), no_fields()),
        BuilderError::Block(e) => block_error_known(e),
        BuilderError::UnknownSubcktDef(id) => known(
            "unknown-subckt-def",
            nowhere(),
            fields([("def_ref", json!(id))]),
        ),
        BuilderError::Subckt(e) => subckt_error_known(e),
        // The keyword a `gsim-tools` caller branches on when it wrote a value whose declared
        // form it cannot have -- today only a fractional value for an `integer` parameter
        // (#107).
        BuilderError::WrongNumberForm(WrongForm { block, param, said }) => known(
            "wrong-number-form",
            at_block(block),
            fields([("param", json!(param)), ("said", json!(said))]),
        ),
    }
}

/// The four refused-connection cases. `expected`/`found` are spelled as
/// `docs/contract/fixtures/build-port-kind-mismatch.json` records them rather than as
/// [`CompatFailure`] names them: the fixture is the contract, and a consumer reads it.
fn port_incompatible_known(inc: &PortIncompat) -> Known {
    let both = at_blocks(&[&inc.from.block, &inc.to.block]);
    match &inc.failure {
        // Which endpoint declares the reserved kind is not recorded, so both blocks are named
        // and no port is.
        CompatFailure::ReservedKind { kind } => known(
            "port-reserved-kind",
            both,
            fields([
                ("kind", json!(kind)),
                ("from", endpoint(&inc.from)),
                ("to", endpoint(&inc.to)),
            ]),
        ),
        CompatFailure::KindMismatch { at, declared } => known(
            "port-kind-mismatch",
            at_port(&at.block, &at.port),
            fields([("expected", json!(declared)), ("found", json!(inc.kind))]),
        ),
        CompatFailure::FanInOnSignal { at, existing_wire } => known(
            "port-fan-in-on-signal",
            at_port(&at.block, &at.port),
            fields([("existing_wire", json!(existing_wire))]),
        ),
        // `expected` is the source endpoint's dim, `actual` the sink's -- `canConnect`'s own
        // naming, kept.
        CompatFailure::DimMismatch { expected, actual } => known(
            "port-dim-mismatch",
            both,
            fields([
                ("expected", json!(expected)),
                ("actual", json!(actual)),
                ("from", endpoint(&inc.from)),
                ("to", endpoint(&inc.to)),
            ]),
        ),
    }
}

/// One code, four shapes of field: what the block said that was not usable.
fn block_error_known(e: &BlockError) -> Known {
    let (f, hint) = match e {
        BlockError::InvalidId(id) => (fields([("id", json!(id))]), 0),
        BlockError::InvalidType(type_name) => (fields([("type", json!(type_name))]), 1),
        BlockError::InvalidRotation(rotation) => (fields([("rotation", json!(rotation))]), 2),
        BlockError::InvalidDomain { domain, closest } => (
            fields([("domain", json!(domain)), ("closest", json!(closest))]),
            3,
        ),
    };
    with_hint(known("invalid-block", nowhere(), f), hint)
}

/// A definition's own refusals. The cycle keeps its own code, because the fix is different: a
/// cyclic `def_ref` graph is a document to restructure, an invalid id is a name to correct.
fn subckt_error_known(e: &SubcktError) -> Known {
    match e {
        SubcktError::InvalidDefId(id) => {
            known("invalid-subckt", nowhere(), fields([("def", json!(id))]))
        }
        SubcktError::InvalidPortKind { port, kind } => with_hint(
            known(
                "invalid-subckt",
                Where {
                    port: Some(port.clone()),
                    ..Where::default()
                },
                fields([("kind", json!(kind))]),
            ),
            1,
        ),
        SubcktError::CyclicDefReference { cycle } => known(
            "cyclic-subckt-def",
            nowhere(),
            fields([("cycle", json!(cycle))]),
        ),
    }
}

/// Every [`CompileError`] variant's code, place and fields.
///
/// Exhaustive, and the gate reads this body — see the module doc before restructuring it.
fn compile_known(e: &CompileError) -> Known {
    match e {
        // `closest` is derived here rather than carried by the variant: the compilable types
        // nearest the name, which the hint lists (#249). Its first template is for a type the
        // library offers and the registry cannot compile yet, where a near name is no help.
        CompileError::UnknownType { block, type_name } => {
            let closest = crate::compile::spec::closest_types(type_name, 3);
            let hint = if crate::compile::spec::lookup(type_name).is_none()
                && crate::compile::library::find_component(type_name).is_some()
            {
                0
            } else if closest.is_empty() {
                2
            } else {
                1
            };
            with_hint(
                known(
                    "unknown-type",
                    at_block(block),
                    fields([("type", json!(type_name)), ("closest", json!(closest))]),
                ),
                hint,
            )
        }
        // A caller's typo rather than a document's defect, which is why it names no block.
        CompileError::UnknownTarget(target) => known(
            "unknown-target",
            nowhere(),
            fields([("target", json!(target))]),
        ),
        CompileError::FloatingPort { block, port } => {
            known("floating-port", at_port(block, port), no_fields())
        }
        CompileError::UnconnectedRef { block, port } => {
            known("unconnected-ref", at_port(block, port), no_fields())
        }
        CompileError::MissingParam { block, param } => known(
            "missing-param",
            at_block(block),
            fields([("param", json!(param))]),
        ),
        // The net is in `fields`, not in `where`: this crate generated that name, and rule 2
        // reserves `where.net` for a producer reading a netlist it was given.
        CompileError::MeasuresANetNothingStampsInto { block, port, net } => known(
            "measures-a-net-nothing-stamps-into",
            at_port(block, port),
            fields([("net", json!(net))]),
        ),
        // Two blocks, and `converter` repeated in `fields` so a consumer can tell which of them
        // is which. `port` belongs to the second.
        CompileError::Sig2PhysDrivesANode {
            converter,
            net,
            block,
            port,
        } => known(
            "sig2phys-drives-a-node",
            Where {
                blocks: vec![converter.clone(), block.clone()],
                port: Some(port.clone()),
                ..Where::default()
            },
            fields([("converter", json!(converter)), ("net", json!(net))]),
        ),
        // `net` is this crate's name for the gate's net, so it is in `fields`; it is omitted
        // for a gate on no net. `problem` says which case, and picks the hint.
        CompileError::GateDrive {
            switch,
            net,
            problem,
        } => {
            use crate::compile::GateProblem as P;
            let (case, mut extra, hint): (&str, Map<String, Value>, usize) = match problem.as_ref()
            {
                P::NoDriver => ("no-driver", no_fields(), 0),
                P::TwoDrivers { first, second } => (
                    "two-drivers",
                    fields([("first", json!(first)), ("second", json!(second))]),
                    1,
                ),
                P::Unrepresentable {
                    block,
                    port,
                    type_name,
                } => (
                    "unrepresentable",
                    fields([
                        ("block", json!(block)),
                        ("port", json!(port)),
                        ("type", json!(type_name)),
                    ]),
                    2,
                ),
                P::CurrentSource { block } => {
                    ("current-source", fields([("block", json!(block))]), 3)
                }
                P::Reversed { source } => ("reversed", fields([("source", json!(source))]), 4),
                P::WrongReference {
                    source,
                    source_net,
                    reference_net,
                } => (
                    "wrong-reference",
                    fields([
                        ("source", json!(source)),
                        ("source_net", json!(source_net)),
                        ("reference_net", json!(reference_net)),
                    ]),
                    5,
                ),
                P::TiedToReference => ("tied-to-reference", no_fields(), 6),
                P::SignalWired { peer } => ("signal-wired", fields([("peer", json!(peer))]), 7),
            };
            extra.insert("switch".to_string(), json!(switch));
            extra.insert("problem".to_string(), json!(case));
            if !net.is_empty() {
                extra.insert("net".to_string(), json!(net));
            }
            with_hint(known("gate-drive", at_port(switch, "g"), extra), hint)
        }
        CompileError::ConflictingMeasurementPoint {
            block,
            port,
            param,
            wired_net,
            param_value,
        } => known(
            "conflicting-measurement-point",
            at_port(block, port),
            fields([
                ("param", json!(param)),
                ("wired_net", json!(wired_net)),
                ("param_value", json!(param_value)),
            ]),
        ),
        // The blocks the define is compiled into (#161): resolved from the sheet's table, but
        // those are what a front end can put on the canvas.
        CompileError::UnderivableDefine {
            define,
            param,
            reason,
            blocks,
        } => with_hint(
            known(
                "underivable-define",
                Where {
                    blocks: blocks.clone(),
                    ..Where::default()
                },
                fields([
                    ("define", json!(define)),
                    ("param", json!(param)),
                    ("reason", json!(reason)),
                ]),
            ),
            // Absent from the table, or there and not a value: two different fixes.
            if reason.starts_with(crate::compile::code_build::ABSENT) {
                0
            } else {
                1
            },
        ),
        CompileError::BadParams(e) => param_error_known(e),
        CompileError::BadPromotion(e) => promotion_error_known(e),
        CompileError::BadInitialCondition(e) => initial_condition_known(e),
        // A measurement is not a block, so no `where`; the entry is found by its index.
        CompileError::BadMeasurement {
            index,
            name,
            reason,
        } => {
            let mut f = fields([("index", json!(index)), ("reason", json!(reason))]);
            let hint = match name {
                Some(name) => {
                    f.insert("name".to_string(), json!(name));
                    0
                }
                None => 1,
            };
            with_hint(known("bad-measurement", nowhere(), f), hint)
        }
        // A rule is not a block either; the entry is found by its index.
        CompileError::BadRule {
            index,
            name,
            reason,
        } => {
            let mut f = fields([("index", json!(index)), ("reason", json!(reason))]);
            let hint = match name {
                Some(name) => {
                    f.insert("name".to_string(), json!(name));
                    0
                }
                None => 1,
            };
            with_hint(known("bad-rule", nowhere(), f), hint)
        }
        CompileError::UnknownMeasuredSignal {
            measurement,
            field,
            signal,
            closest,
        } => with_hint(
            known(
                "unknown-measured-signal",
                nowhere(),
                fields([
                    ("measurement", json!(measurement)),
                    ("field", json!(field)),
                    ("signal", json!(signal)),
                    ("closest", json!(closest)),
                ]),
            ),
            if closest.is_empty() { 1 } else { 0 },
        ),
        CompileError::BadCodeBuild { at, reason } => known(
            "bad-code-build",
            nowhere(),
            fields([("at", json!(at)), ("reason", json!(reason))]),
        ),
        CompileError::UnknownSubcktDef { block, def_ref } => known(
            "unknown-subckt-def",
            at_block(block),
            fields([("def_ref", json!(def_ref))]),
        ),
        CompileError::UnconnectedSubcktPort { block, port } => {
            known("unconnected-subckt-port", at_port(block, port), no_fields())
        }
        // `accepted` rather than the variant's `supported`, as
        // `docs/contract/fixtures/compile-retired-param.json` records it.
        CompileError::RetiredParam(r) => known(
            "retired-param",
            at_block(&r.block),
            fields([
                ("type", json!(r.type_name)),
                ("param", json!(r.param)),
                ("value", json!(r.value)),
                ("accepted", json!(r.supported)),
            ]),
        ),
        CompileError::UndeclaredSubcktParam {
            block,
            def,
            param,
            declared,
        } => known(
            "undeclared-subckt-param",
            at_block(block),
            fields([
                ("def", json!(def)),
                ("param", json!(param)),
                ("declared", json!(declared)),
            ]),
        ),
        CompileError::PidIntegralTimeZero { block } => known(
            "pid-integral-time-zero",
            at_block(block),
            fields([("param", json!("ti"))]),
        ),
        CompileError::BadSampleOffset {
            block,
            rule,
            offset,
            period,
        } => {
            let mut f = fields([
                ("param", json!("to")),
                ("rule", json!(rule)),
                ("offset", json!(offset)),
            ]);
            if let Some(period) = period {
                f.insert("period".to_string(), json!(period));
            }
            let hint = match *rule {
                "variable" => 0,
                "out-of-range" => 2,
                _ => 1,
            };
            with_hint(known("bad-sample-offset", at_block(block), f), hint)
        }
        CompileError::PidGainNotANumber {
            block,
            param,
            value,
        } => known(
            "pid-gain-not-a-number",
            at_block(block),
            fields([("param", json!(param)), ("value", json!(value))]),
        ),
        CompileError::UnknownVariant {
            block,
            param,
            value,
        } => known(
            "unknown-variant",
            at_block(block),
            fields([("param", json!(param)), ("value", json!(value))]),
        ),
        CompileError::VectorOutputPort {
            block,
            port,
            type_name,
        } => known(
            "vector-output-port",
            at_port(block, port),
            fields([("type", json!(type_name))]),
        ),
        CompileError::IndexedRefArity {
            block,
            field,
            expected,
            connected,
        } => known(
            "indexed-ref-arity",
            at_block(block),
            fields([
                ("field", json!(field)),
                ("expected", json!(expected)),
                ("connected", json!(connected)),
            ]),
        ),
        CompileError::UnresolvedFromTag { block, tag } => known(
            "unresolved-from-tag",
            at_block(block),
            fields([("tag", json!(tag))]),
        ),
        CompileError::AmbiguousFromTag {
            block,
            tag,
            candidates,
        } => known(
            "ambiguous-from-tag",
            at_block(block),
            fields([("tag", json!(tag)), ("candidates", json!(candidates))]),
        ),
        CompileError::CyclicFromTag { block, tag } => known(
            "cyclic-from-tag",
            at_block(block),
            fields([("tag", json!(tag))]),
        ),
        CompileError::SubsystemDuplicateId { id, first, second } => known(
            "subsystem-duplicate-id",
            nowhere(),
            fields([
                ("id", json!(id)),
                ("first", json!(first)),
                ("second", json!(second)),
            ]),
        ),
        CompileError::SubsystemWireCrossesBoundary {
            wire,
            block,
            wire_in,
            block_in,
        } => known(
            "subsystem-wire-crosses-boundary",
            at_block(block),
            fields([
                ("wire", json!(wire)),
                ("wire_in", json!(wire_in)),
                ("block_in", json!(block_in)),
            ]),
        ),
        CompileError::UnknownPort {
            block,
            r#type,
            port,
            declared,
        } => known(
            "unknown-port",
            at_port(block, port),
            fields([("type", json!(r#type)), ("declared", json!(declared))]),
        ),
        // The same code as a type's undeclared port (#209): to a consumer it is the same
        // mistake, and `definition` in place of `type` says where the declared list came from.
        CompileError::SubcktInstanceUnknownPort {
            block,
            definition,
            port,
            declared,
        } => known(
            "unknown-port",
            at_port(block, port),
            fields([
                ("definition", json!(definition)),
                ("declared", json!(declared)),
            ]),
        ),
        CompileError::SubsystemUnknownPort { block, port } => known(
            "subsystem-unknown-port",
            at_block(block),
            fields([("port", json!(port))]),
        ),
        CompileError::SubsystemBoundaryMissing {
            block,
            port,
            boundary_block,
        } => known(
            "subsystem-boundary-missing",
            at_block(block),
            fields([
                ("port", json!(port)),
                ("boundary_block", json!(boundary_block)),
            ]),
        ),
        CompileError::SubsystemUnsupportedContent { block, key } => known(
            "subsystem-unsupported-content",
            at_block(block),
            fields([("key", json!(key))]),
        ),
        CompileError::SubsystemParamClash {
            block,
            name,
            first,
            second,
        } => known(
            "subsystem-param-clash",
            at_block(block),
            fields([
                ("name", json!(name)),
                ("first", json!(first)),
                ("second", json!(second)),
            ]),
        ),
        CompileError::SubsystemBadParam {
            block,
            name,
            reason,
        } => known(
            "subsystem-bad-param",
            at_block(block),
            fields([("name", json!(name)), ("reason", json!(reason))]),
        ),
        // `first`/`second` are owners: a subsystem block's id, which goes in `blocks`, or
        // `<top level>`, which is not a block and so does not.
        CompileError::SubsystemSubcktDefClash { id, first, second } => known(
            "subsystem-subckt-def-clash",
            at_owners(first, second),
            fields([
                ("id", json!(id)),
                ("first", json!(first)),
                ("second", json!(second)),
            ]),
        ),
        CompileError::SubsystemCodeBuildClash { id, first, second } => known(
            "subsystem-code-build-clash",
            at_owners(first, second),
            fields([
                ("id", json!(id)),
                ("first", json!(first)),
                ("second", json!(second)),
            ]),
        ),
        CompileError::SubsystemBusTypeClash(c) => known(
            "subsystem-bus-type-clash",
            at_owners(&c.first, &c.second),
            fields([
                ("name", json!(c.name)),
                ("first", json!(c.first)),
                ("first_members", json!(c.first_members)),
                ("second", json!(c.second)),
                ("second_members", json!(c.second_members)),
            ]),
        ),
        CompileError::RoutingKindUnsupported {
            block,
            type_name,
            kind,
        } => known(
            "routing-kind-unsupported",
            at_block(block),
            fields([("type", json!(type_name)), ("kind", json!(kind))]),
        ),
        CompileError::RefNotAnOutput {
            block,
            port,
            peer_block,
            peer_port,
        } => known(
            "ref-not-an-output",
            Where {
                blocks: vec![block.clone(), peer_block.clone()],
                port: Some(port.clone()),
                ..Where::default()
            },
            fields([
                ("peer_block", json!(peer_block)),
                ("peer_port", json!(peer_port)),
            ]),
        ),
        // `first`/`second` are dotted block paths, so they are document terms and belong in
        // `blocks`. `def` is omitted at the top level rather than sent as null (rule 3).
        CompileError::DuplicateName(c) => {
            let mut f = fields([
                ("name", json!(c.name)),
                ("first", json!(c.first)),
                ("first_role", json!(c.first_role)),
                ("second", json!(c.second)),
                ("second_role", json!(c.second_role)),
            ]);
            if let Some(def) = &c.def {
                f.insert("def".to_string(), json!(def));
            }
            known("duplicate-name", at_blocks(&[&c.first, &c.second]), f)
        }
        // A net has no id of its own: `first`/`second` are lists of `block.port`, which is not a
        // block id, so nothing goes in `blocks`.
        CompileError::DuplicateNet(c) => known(
            "duplicate-net",
            nowhere(),
            fields([
                ("name", json!(c.name)),
                ("first", json!(c.first)),
                ("second", json!(c.second)),
            ]),
        ),
        CompileError::BadRating {
            block,
            field,
            reason,
        } => known(
            "bad-rating",
            at_block(block),
            fields([("field", json!(field)), ("reason", json!(reason))]),
        ),
        // The five bus refusals, one code each, because the fix differs every time: declare the
        // type, repair the declaration, correct a name, agree on one type, rewire the source.
        // `bus_type` is in `fields` and never in `where`: it is a document-level declaration,
        // not a block, and `where.blocks` holds blocks.
        CompileError::UnknownBusType {
            block,
            bus_type,
            declared,
        } => with_hint(
            known(
                "unknown-bus-type",
                at_block(block),
                fields([("bus_type", json!(bus_type)), ("declared", json!(declared))]),
            ),
            if bus_type.is_empty() { 1 } else { 0 },
        ),
        // No `where`: a declaration is not a block, a port or a net, and the contract has no
        // slot for one. The name and both member lists are in `fields` (#228).
        CompileError::BusTypeDeclaredTwice {
            name,
            first_members,
            second_members,
        } => known(
            "duplicate-bus-type",
            nowhere(),
            fields([
                ("name", json!(name)),
                ("first_members", json!(first_members)),
                ("second_members", json!(second_members)),
            ]),
        ),
        // The blocks that use the type, which may be none (#230): a declaration has no place
        // of its own.
        CompileError::InvalidBusType {
            blocks,
            bus_type,
            reason,
        } => known(
            "invalid-bus-type",
            Where {
                blocks: blocks.clone(),
                ..Where::default()
            },
            fields([("bus_type", json!(bus_type)), ("reason", json!(reason))]),
        ),
        CompileError::UnknownBusMember(m) => known(
            "unknown-bus-member",
            at_block(&m.block),
            fields([
                ("param", json!(m.param)),
                ("member", json!(m.member)),
                ("bus_type", json!(m.bus_type)),
                ("declared", json!(m.declared)),
            ]),
        ),
        // Both blocks: the mismatch is a relationship, and an editor outlines the pair.
        CompileError::BusTypeMismatch {
            block,
            bus_type,
            source_block,
            source_bus_type,
        } => known(
            "bus-type-mismatch",
            at_blocks(&[block, source_block]),
            fields([
                ("bus_type", json!(bus_type)),
                ("source_block", json!(source_block)),
                ("source_bus_type", json!(source_bus_type)),
            ]),
        ),
        CompileError::NotABusSource {
            block,
            port,
            source_block,
            source_type,
        } => known(
            "not-a-bus-source",
            Where {
                blocks: vec![block.clone(), source_block.clone()],
                port: Some(port.clone()),
                ..Where::default()
            },
            fields([
                ("source_block", json!(source_block)),
                ("source_type", json!(source_type)),
            ]),
        ),
        CompileError::CyclicBus { block, member } => known(
            "cyclic-bus",
            at_block(block),
            fields([("member", json!(member))]),
        ),
    }
}

/// A sheet's parameter table, refused. One code — the fix is always to the table — with the
/// failing site's own data under it.
fn param_error_known(e: &ParamError) -> Known {
    let (f, hint) = match e {
        ParamError::Cycle { cycle } => (fields([("cycle", json!(cycle))]), 0),
        ParamError::Unresolvable { site, text, reason } => (
            fields([
                ("site", json!(site.0)),
                ("text", json!(text)),
                ("reason", json!(reason)),
            ]),
            1,
        ),
        ParamError::NotAValue { name, value } => {
            (fields([("name", json!(name)), ("value", value.clone())]), 2)
        }
    };
    with_hint(known("bad-params", nowhere(), f), hint)
}

/// A definition's promotion, refused. `def` and `name` are on every variant; `block` names a
/// block inside the definition's body, which is a document term, so it goes in `blocks` too.
fn promotion_error_known(e: &PromotionError) -> Known {
    let (at, f) = match e {
        PromotionError::NoSuchBlock {
            def,
            name,
            block,
            known,
        } => (
            at_block(block),
            fields([
                ("def", json!(def)),
                ("name", json!(name)),
                ("block", json!(block)),
                ("known", json!(known)),
            ]),
        ),
        PromotionError::NoSuchParam {
            def,
            name,
            block,
            param,
            known,
        } => (
            at_block(block),
            fields([
                ("def", json!(def)),
                ("name", json!(name)),
                ("block", json!(block)),
                ("param", json!(param)),
                ("known", json!(known)),
            ]),
        ),
        PromotionError::DuplicateName { def, name } => (
            nowhere(),
            fields([("def", json!(def)), ("name", json!(name))]),
        ),
        PromotionError::SharedTarget {
            def,
            name,
            other,
            block,
            param,
        } => (
            at_block(block),
            fields([
                ("def", json!(def)),
                ("name", json!(name)),
                ("other", json!(other)),
                ("block", json!(block)),
                ("param", json!(param)),
            ]),
        ),
        PromotionError::OverExpression {
            def,
            name,
            block,
            param,
            value,
        } => (
            at_block(block),
            fields([
                ("def", json!(def)),
                ("name", json!(name)),
                ("block", json!(block)),
                ("param", json!(param)),
                ("value", json!(value)),
            ]),
        ),
        PromotionError::InvalidName { def, name } => (
            nowhere(),
            fields([("def", json!(def)), ("name", json!(name))]),
        ),
    };
    // One template per case, in `HINTS`' order.
    let hint = match e {
        PromotionError::NoSuchBlock { .. } => 0,
        PromotionError::NoSuchParam { .. } => 1,
        PromotionError::DuplicateName { .. } => 2,
        PromotionError::SharedTarget { .. } => 3,
        PromotionError::OverExpression { .. } => 4,
        PromotionError::InvalidName { .. } => 5,
    };
    with_hint(known("bad-promotion", at, f), hint)
}

/// A sheet's `simulation.initial_conditions`, refused. `index` is the entry's position in the
/// document's own list, which is how a front end finds it again.
fn initial_condition_known(e: &InitialConditionError) -> Known {
    let (at, f) = match e {
        InitialConditionError::NotAList => (nowhere(), no_fields()),
        InitialConditionError::Malformed { index } => {
            (nowhere(), fields([("index", json!(index))]))
        }
        InitialConditionError::UnknownKind { index, kind } => (
            nowhere(),
            fields([("index", json!(index)), ("kind", json!(kind))]),
        ),
        InitialConditionError::UnknownBlock { index, block } => (
            at_block(block),
            fields([("index", json!(index)), ("block", json!(block))]),
        ),
        InitialConditionError::Conflict {
            block,
            var,
            on_block,
            in_simulation,
        } => (
            at_block(block),
            fields([
                ("block", json!(block)),
                ("var", json!(var)),
                ("on_block", json!(on_block)),
                ("in_simulation", json!(in_simulation)),
            ]),
        ),
        InitialConditionError::BadNodeEntry { index, reason } => (
            nowhere(),
            fields([("index", json!(index)), ("reason", json!(reason))]),
        ),
    };
    // One template per case, in `HINTS`' order.
    let hint = match e {
        InitialConditionError::Conflict { .. } => 0,
        InitialConditionError::NotAList => 1,
        InitialConditionError::Malformed { .. } => 2,
        InitialConditionError::UnknownKind { .. } => 3,
        InitialConditionError::UnknownBlock { .. } => 4,
        InitialConditionError::BadNodeEntry { .. } => 5,
    };
    with_hint(known("bad-initial-condition", at, f), hint)
}

/// One variant's answer, assembled.
///
/// Every arm in this module goes through this call rather than building the tuple inline,
/// because `tests/codes_json_is_generated_206.rs` generates the vocabulary by reading
/// `known("<code>"` out of this file — see the module doc. A code written any other way is a
/// code the contract is never told about, which is the drift the gate exists to catch.
fn known(code: &'static str, at: Where, fields: Map<String, Value>) -> Known {
    (code, at, fields, 0)
}

/// The same answer, with its code's `template`-th [`HINTS`] entry as the hint, for a code that
/// covers several cases. Wraps a `known(...)` call rather than replacing it, so the code is
/// still written where the codes generator reads it.
fn with_hint((code, at, fields, _): Known, template: usize) -> Known {
    (code, at, fields, template)
}

/// A wire's endpoint as `block.port`, for a refusal whose `where` names two blocks and so cannot
/// name one port.
fn endpoint(at: &Endpoint) -> Value {
    json!(format!("{}.{}", at.block, at.port))
}

/// Rule 3: a producer that knows no place says so by sending no `where` at all.
fn nowhere() -> Where {
    Where::default()
}

fn at_block(block: &str) -> Where {
    Where {
        blocks: vec![block.to_string()],
        ..Where::default()
    }
}

/// The owners of a hoisted id that are subsystem blocks; `<top level>` is not a block.
fn at_owners(first: &str, second: &str) -> Where {
    let owners: Vec<&str> = [first, second]
        .into_iter()
        .filter(|o| *o != crate::compile::hierarchy::TOP)
        .collect();
    at_blocks(&owners)
}

fn at_blocks(blocks: &[&str]) -> Where {
    Where {
        blocks: blocks.iter().map(|b| (*b).to_string()).collect(),
        ..Where::default()
    }
}

fn at_port(block: &str, port: &str) -> Where {
    Where {
        blocks: vec![block.to_string()],
        port: Some(port.to_string()),
        ..Where::default()
    }
}

fn fields<const N: usize>(pairs: [(&str, Value); N]) -> Map<String, Value> {
    pairs
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}

fn no_fields() -> Map<String, Value> {
    Map::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_carries_its_fields_not_only_its_code() {
        let e = CompileError::UnknownType {
            block: "r1".to_string(),
            type_name: "passive.resistance".to_string(),
        };
        let d = Diagnostic::from_compile_error(&e);
        assert_eq!(d.record, RECORD);
        assert_eq!(d.stage, Stage::Compile);
        assert_eq!(d.code, "unknown-type");
        assert_eq!(d.severity, Severity::Error);
        assert_eq!(d.at.as_ref().unwrap().blocks, vec!["r1".to_string()]);
        assert_eq!(d.fields["type"], json!("passive.resistance"));
        // The message is the error's own, unchanged: rewording it is not a breaking change,
        // and nothing above came out of it.
        assert_eq!(d.message, e.to_string());
    }

    #[test]
    fn a_place_the_producer_does_not_know_is_omitted_not_empty() {
        let d = Diagnostic::from_compile_error(&CompileError::UnknownTarget("ngspice".to_string()));
        let value = serde_json::to_value(&d).unwrap();
        assert!(
            value.get("where").is_none(),
            "rule 3: absence is spelled by omitting the field, got {value}"
        );
        assert!(value.get("when").is_none(), "{value}");
        assert_eq!(value["fields"]["target"], json!("ngspice"));
    }

    #[test]
    fn a_refusal_with_nothing_to_add_still_says_where_it_is() {
        let d = Diagnostic::from_builder_error(&BuilderError::DanglingWire {
            block: "ghost".to_string(),
        });
        let value = serde_json::to_value(&d).unwrap();
        assert_eq!(value["where"], json!({"blocks": ["ghost"]}));
        assert!(
            value.get("fields").is_none(),
            "an empty map claims the producer looked and found nothing: {value}"
        );
    }

    /// One of every case this crate can refuse with, so that every hint template is rendered
    /// at least once. A new variant does not break the build here, but it fails
    /// `the_hints_are_the_templates_249` whenever it brings a code or template nobody raises.
    fn every_case() -> Vec<Diagnostic> {
        use crate::compile::{
            BusTypeClash, NameCollision, NetCollision, RetiredValue, UnknownMember,
        };
        use crate::document::Paradigm;
        use crate::initial_conditions::InitialConditionError as Ic;
        use crate::params::Site;
        use crate::promotion::PromotionError as Pr;
        let s = |x: &str| x.to_string();
        let v = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let ep = |b: &str, p: &str| Endpoint::new(b, p);
        let inc = |failure| {
            BuilderError::PortIncompatible(Box::new(PortIncompat {
                from: ep("a", "out"),
                to: ep("b", "in"),
                kind: s("signal"),
                failure,
            }))
        };
        let build = vec![
            BuilderError::DuplicateId(s("R1")),
            BuilderError::DuplicateSubcktDef(s("d")),
            BuilderError::DuplicateParam(s("k")),
            BuilderError::DuplicateBusType(s("meas")),
            BuilderError::DuplicateWireId(s("w1")),
            BuilderError::DanglingWire { block: s("X") },
            BuilderError::CrossParadigm {
                from: Paradigm::SignalFlow,
                to: Paradigm::PhysicalNetwork,
            },
            inc(CompatFailure::ReservedKind { kind: s("thermal") }),
            inc(CompatFailure::KindMismatch {
                at: ep("b", "in"),
                declared: s("physical-electrical"),
            }),
            inc(CompatFailure::FanInOnSignal {
                at: ep("b", "in"),
                existing_wire: s("w0"),
            }),
            inc(CompatFailure::DimMismatch {
                expected: vec![2],
                actual: vec![1],
            }),
            BuilderError::UnknownBlock(s("X")),
            BuilderError::Block(BlockError::InvalidId(s("1x"))),
            BuilderError::Block(BlockError::InvalidType(s("Resistor"))),
            BuilderError::Block(BlockError::InvalidRotation(45)),
            BuilderError::Block(BlockError::InvalidDomain {
                domain: s("electrical"),
                closest: "physical-electrical",
            }),
            BuilderError::UnknownSubcktDef(s("d")),
            BuilderError::Subckt(SubcktError::InvalidDefId(s("1d"))),
            BuilderError::Subckt(SubcktError::InvalidPortKind {
                port: s("p"),
                kind: s("wobbly"),
            }),
            BuilderError::Subckt(SubcktError::CyclicDefReference {
                cycle: v(&["a", "b", "a"]),
            }),
            BuilderError::WrongNumberForm(WrongForm {
                block: s("c"),
                param: s("modulus"),
                said: s("2.5 is not a whole number"),
            }),
        ];
        let bc = |e| CompileError::BadInitialCondition(Box::new(e));
        let bp = |e| CompileError::BadPromotion(Box::new(e));
        let mut compile = vec![
            // unknown-type: a misspelling with near names, and a name near nothing. The third
            // case, a library component the registry lacks, is added below when one exists.
            CompileError::UnknownType {
                block: s("b"),
                type_name: s("passive.resistr"),
            },
            CompileError::UnknownType {
                block: s("b"),
                type_name: s("zzzzzzzzzzzzzzzzzzzz.qqqqqqqqqqqqqqqqq"),
            },
            CompileError::UnknownTarget(s("other")),
            CompileError::FloatingPort {
                block: s("R1"),
                port: s("p"),
            },
            CompileError::UnconnectedRef {
                block: s("g"),
                port: s("in"),
            },
            CompileError::MissingParam {
                block: s("R1"),
                param: s("R"),
            },
            CompileError::MeasuresANetNothingStampsInto {
                block: s("vm"),
                port: s("p"),
                net: s("n1"),
            },
            CompileError::Sig2PhysDrivesANode {
                converter: s("cv"),
                net: s("n1"),
                block: s("R1"),
                port: s("p"),
            },
            CompileError::GateDrive {
                switch: s("SW"),
                net: s("n_SW_g"),
                problem: Box::new(crate::compile::GateProblem::NoDriver),
            },
            CompileError::GateDrive {
                switch: s("SW"),
                net: s("n_SW_g"),
                problem: Box::new(crate::compile::GateProblem::TwoDrivers {
                    first: s("VG1.p"),
                    second: s("VG2.p"),
                }),
            },
            CompileError::GateDrive {
                switch: s("SW"),
                net: s("n_SW_g"),
                problem: Box::new(crate::compile::GateProblem::Unrepresentable {
                    block: s("Rg"),
                    port: s("p2"),
                    type_name: s("passive.resistor"),
                }),
            },
            CompileError::GateDrive {
                switch: s("SW"),
                net: s("n_SW_g"),
                problem: Box::new(crate::compile::GateProblem::CurrentSource { block: s("IG") }),
            },
            CompileError::GateDrive {
                switch: s("SW"),
                net: s("n_SW_g"),
                problem: Box::new(crate::compile::GateProblem::Reversed { source: s("VG") }),
            },
            CompileError::GateDrive {
                switch: s("SW"),
                net: s("n_SW_g"),
                problem: Box::new(crate::compile::GateProblem::WrongReference {
                    source: s("VG"),
                    source_net: s("0"),
                    reference_net: s("SWN"),
                }),
            },
            CompileError::GateDrive {
                switch: s("SW"),
                net: s("0"),
                problem: Box::new(crate::compile::GateProblem::TiedToReference),
            },
            CompileError::GateDrive {
                switch: s("SW"),
                net: s(""),
                problem: Box::new(crate::compile::GateProblem::SignalWired {
                    peer: s("MOD.main"),
                }),
            },
            CompileError::ConflictingMeasurementPoint {
                block: s("vm"),
                port: s("p"),
                param: s("node"),
                wired_net: s("a"),
                param_value: s("b"),
            },
            CompileError::UnderivableDefine {
                define: s("L_F"),
                param: s("L_f"),
                reason: format!(
                    "{} -- this sheet declares none",
                    crate::compile::code_build::ABSENT
                ),
                blocks: v(&["c"]),
            },
            CompileError::UnderivableDefine {
                define: s("L_F"),
                param: s("L_f"),
                reason: s("a string, not a number"),
                blocks: vec![],
            },
            CompileError::BadParams(ParamError::Cycle {
                cycle: v(&["a", "b", "a"]),
            }),
            CompileError::BadParams(ParamError::Unresolvable {
                site: Site(s("params.k")),
                text: s("{1 +}"),
                reason: s("syntax"),
            }),
            CompileError::BadParams(ParamError::NotAValue {
                name: s("k"),
                value: json!({"x": 1}),
            }),
            bp(Pr::NoSuchBlock {
                def: s("d"),
                name: s("R"),
                block: s("r9"),
                known: v(&["r1"]),
            }),
            bp(Pr::NoSuchParam {
                def: s("d"),
                name: s("R"),
                block: s("r1"),
                param: s("Q"),
                known: v(&["R"]),
            }),
            bp(Pr::DuplicateName {
                def: s("d"),
                name: s("R"),
            }),
            bp(Pr::SharedTarget {
                def: s("d"),
                name: s("R"),
                other: s("R2"),
                block: s("r1"),
                param: s("R"),
            }),
            bp(Pr::OverExpression {
                def: s("d"),
                name: s("R"),
                block: s("r1"),
                param: s("R"),
                value: s("{2*k}"),
            }),
            bp(Pr::InvalidName {
                def: s("d"),
                name: s("1R"),
            }),
            bc(Ic::Conflict {
                block: s("c"),
                var: s("v"),
                on_block: s("1"),
                in_simulation: s("2"),
            }),
            bc(Ic::NotAList),
            bc(Ic::Malformed { index: 0 }),
            bc(Ic::UnknownKind {
                index: 1,
                kind: s("wire"),
            }),
            bc(Ic::UnknownBlock {
                index: 2,
                block: s("x"),
            }),
            bc(Ic::BadNodeEntry {
                index: 3,
                reason: s("has no name"),
            }),
            CompileError::BadRule {
                index: 0,
                name: Some(s("Ilim")),
                reason: s("has no 'type'"),
            },
            CompileError::BadRule {
                index: 2,
                name: None,
                reason: s("is not an object"),
            },
            CompileError::BadMeasurement {
                index: 0,
                name: Some(s("Vrms")),
                reason: s("needs 'out'"),
            },
            CompileError::BadMeasurement {
                index: 1,
                name: None,
                reason: s("is not an object"),
            },
            CompileError::UnknownMeasuredSignal {
                measurement: s("Vrms"),
                field: s("out"),
                signal: s("V(otu)"),
                closest: v(&["V(out)"]),
            },
            CompileError::UnknownMeasuredSignal {
                measurement: s("Vrms"),
                field: s("out"),
                signal: s("nothing_like_it"),
                closest: vec![],
            },
            CompileError::BadCodeBuild {
                at: s("code_build.steps[0]"),
                reason: s("has no command"),
            },
            CompileError::UnknownSubcktDef {
                block: s("x1"),
                def_ref: s("d"),
            },
            CompileError::UnconnectedSubcktPort {
                block: s("x1"),
                port: s("p"),
            },
            CompileError::RetiredParam(Box::new(RetiredValue {
                block: s("pid"),
                type_name: s("control.pid"),
                param: s("form"),
                value: s("ideal"),
                supported: v(&["parallel"]),
            })),
            CompileError::UndeclaredSubcktParam {
                block: s("x1"),
                def: s("d"),
                param: s("k"),
                declared: vec![],
            },
            CompileError::PidIntegralTimeZero { block: s("pid") },
            CompileError::BadSampleOffset {
                block: s("ctl"),
                rule: "variable",
                offset: s("1e-5"),
                period: Some(s("variable")),
            },
            CompileError::BadSampleOffset {
                block: s("ctl"),
                rule: "no-period",
                offset: s("1e-5"),
                period: None,
            },
            CompileError::BadSampleOffset {
                block: s("ctl"),
                rule: "out-of-range",
                offset: s("2e-4"),
                period: Some(s("1e-4")),
            },
            CompileError::PidGainNotANumber {
                block: s("pid"),
                param: s("kp"),
                value: s("fast"),
            },
            CompileError::UnknownVariant {
                block: s("b"),
                param: s("op"),
                value: s("xor3"),
            },
            CompileError::VectorOutputPort {
                block: s("m"),
                port: s("y2"),
                type_name: s("math.mux"),
            },
            CompileError::IndexedRefArity {
                block: s("sum"),
                field: s("in"),
                expected: 3,
                connected: 2,
            },
            CompileError::UnresolvedFromTag {
                block: s("f"),
                tag: s("A"),
            },
            CompileError::AmbiguousFromTag {
                block: s("f"),
                tag: s("A"),
                candidates: v(&["g1", "g2"]),
            },
            CompileError::CyclicFromTag {
                block: s("f"),
                tag: s("A"),
            },
            CompileError::SubsystemDuplicateId {
                id: s("R1"),
                first: s("the sheet"),
                second: s("'sub'"),
            },
            CompileError::UnknownPort {
                block: s("R1"),
                r#type: s("passive.resistor"),
                port: s("q"),
                declared: v(&["p", "n"]),
            },
            CompileError::SubcktInstanceUnknownPort {
                block: s("x1"),
                definition: s("d"),
                port: s("q"),
                declared: v(&["a"]),
            },
            CompileError::SubsystemUnknownPort {
                block: s("sub"),
                port: s("q"),
            },
            CompileError::SubsystemWireCrossesBoundary {
                wire: s("w"),
                block: s("R1"),
                wire_in: s("the sheet"),
                block_in: s("'sub'"),
            },
            CompileError::SubsystemBoundaryMissing {
                block: s("sub"),
                port: s("in1"),
                boundary_block: s("ip1"),
            },
            CompileError::SubsystemUnsupportedContent {
                block: s("sub"),
                key: s("params"),
            },
            CompileError::SubsystemParamClash {
                block: s("sub"),
                name: s("k"),
                first: s("params"),
                second: s("defines"),
            },
            CompileError::SubsystemBadParam {
                block: s("sub"),
                name: s("k"),
                reason: s("is not a number"),
            },
            CompileError::SubsystemSubcktDefClash {
                id: s("d"),
                first: s("a"),
                second: s("b"),
            },
            CompileError::SubsystemCodeBuildClash {
                id: s("st"),
                first: s("a"),
                second: s("b"),
            },
            CompileError::SubsystemBusTypeClash(Box::new(BusTypeClash {
                name: s("meas"),
                first: s("a"),
                first_members: v(&["x"]),
                second: s("b"),
                second_members: v(&["y"]),
            })),
            CompileError::RoutingKindUnsupported {
                block: s("g"),
                type_name: s("routing.goto"),
                kind: s("physical-electrical"),
            },
            CompileError::RefNotAnOutput {
                block: s("g"),
                port: s("in"),
                peer_block: s("h"),
                peer_port: s("in"),
            },
            CompileError::DuplicateName(Box::new(NameCollision {
                name: s("Rload"),
                first: s("Rload"),
                first_role: s("an element card"),
                second: s("load"),
                second_role: s("an element card"),
                def: None,
            })),
            CompileError::DuplicateNet(Box::new(NetCollision {
                name: s("V_OUT"),
                first: v(&["a.p"]),
                second: v(&["b.p"]),
            })),
            CompileError::UnknownBusType {
                block: s("bc"),
                bus_type: s("meas"),
                declared: vec![],
            },
            CompileError::UnknownBusType {
                block: s("bc"),
                bus_type: s(""),
                declared: v(&["meas"]),
            },
            CompileError::InvalidBusType {
                blocks: vec![],
                bus_type: s("meas"),
                reason: s("has no member"),
            },
            CompileError::BusTypeDeclaredTwice {
                name: s("meas"),
                first_members: v(&["x"]),
                second_members: v(&["y"]),
            },
            CompileError::UnknownBusMember(Box::new(UnknownMember {
                block: s("sel"),
                param: s("select"),
                member: s("i_1"),
                bus_type: s("meas"),
                declared: v(&["i_l"]),
            })),
            CompileError::BusTypeMismatch {
                block: s("sel"),
                bus_type: s("a"),
                source_block: s("bc"),
                source_bus_type: s("b"),
            },
            CompileError::NotABusSource {
                block: s("sel"),
                port: s("in"),
                source_block: s("k"),
                source_type: s("source.const"),
            },
            CompileError::CyclicBus {
                block: s("asg"),
                member: s("x"),
            },
            CompileError::BadRating {
                block: s("R1"),
                field: s("i_max"),
                reason: s("is negative"),
            },
        ];
        if let Some(type_name) = catalogue_only_type() {
            compile.push(CompileError::UnknownType {
                block: s("b"),
                type_name,
            });
        }
        build
            .iter()
            .map(Diagnostic::from_builder_error)
            .chain(compile.iter().map(Diagnostic::from_compile_error))
            .chain(
                // A measurement line (#265): the same codes, with a column.
                [
                    "V type=rms",
                    "V type=rms out=V(otu)",
                    "V type=rms out=nothing_like_it",
                ]
                .iter()
                .map(|line| {
                    let produced = ["V(out)".to_string()].into_iter().collect();
                    let e = crate::measurements::from_text(line, Some(&produced))
                        .expect_err("each line is refused");
                    Diagnostic::from_measurement_text(&e)
                }),
            )
            .collect()
    }

    /// A type the component library offers and the registry cannot compile, when there is one.
    /// Invariant 9 says there is none, and then `unknown-type`'s first template cannot be
    /// reached through a record: the test renders it from an `unknown-type` record's fields
    /// instead, so it is still proven to render.
    fn catalogue_only_type() -> Option<String> {
        crate::compile::library::catalog()
            .components
            .iter()
            .map(|c| c.component.id.clone())
            .find(|id| crate::compile::spec::lookup(id).is_none())
    }

    /// `template` as a pattern: each placeholder stands for any non-empty text.
    fn template_pattern(template: &str) -> regex::Regex {
        let mut pattern = String::from("^");
        let mut rest = template;
        while let Some(open) = rest.find('{') {
            pattern.push_str(&regex::escape(&rest[..open]));
            let close = open + rest[open..].find('}').expect("a closed placeholder");
            pattern.push_str("(.+)");
            rest = &rest[close + 1..];
        }
        pattern.push_str(&regex::escape(rest));
        pattern.push('$');
        regex::Regex::new(&pattern).expect("a valid pattern")
    }

    #[test]
    fn the_hints_are_the_templates_249() {
        use std::collections::BTreeSet;
        let mut used = BTreeSet::new();
        let mut problems = Vec::new();
        for d in every_case() {
            let templates = hint_templates(d.stage, &d.code);
            let Some(hint) = &d.hint else {
                problems.push(format!("{:?} {}: no hint", d.stage, d.code));
                continue;
            };
            match templates
                .iter()
                .position(|t| template_pattern(t).is_match(hint))
            {
                Some(i) => {
                    used.insert((format!("{:?}", d.stage), d.code.clone(), i));
                }
                None => problems.push(format!(
                    "{:?} {}: hint {hint:?} is none of its templates",
                    d.stage, d.code
                )),
            }
            // The message says what happened, the hint what to do (#162).
            if d.message.contains(hint.as_str()) {
                problems.push(format!("{}: the hint is inside the message", d.code));
            }
        }
        if catalogue_only_type().is_none() {
            let d = Diagnostic::from_compile_error(&CompileError::UnknownType {
                block: "b".to_string(),
                type_name: "passive.resistr".to_string(),
            });
            let template = hint_templates(Stage::Compile, "unknown-type")[0];
            match render_hint(template, &d.fields) {
                Ok(_) => {
                    used.insert(("Compile".to_string(), "unknown-type".to_string(), 0));
                }
                Err(missing) => problems.push(format!("unknown-type template 0 lacks '{missing}'")),
            }
        }
        for (stage, code, templates) in HINTS {
            if templates.is_empty() {
                problems.push(format!("{stage:?} {code}: a row with no template"));
            }
            for i in 0..templates.len() {
                if !used.contains(&(format!("{stage:?}"), code.to_string(), i)) {
                    problems.push(format!(
                        "{stage:?} {code}: template {i} is never rendered by any case here"
                    ));
                }
            }
        }
        assert!(problems.is_empty(), "\n{}", problems.join("\n"));
    }

    #[test]
    fn a_placeholder_renders_strings_numbers_and_lists() {
        let f = fields([("a", json!("x")), ("n", json!(3)), ("l", json!(["p", "q"]))]);
        assert_eq!(
            render_hint("{a} {n} {l} {l|or}", &f).unwrap(),
            "x 3 'p', 'q' 'p' or 'q'"
        );
        assert_eq!(render_hint("{missing}", &f), Err("missing".to_string()));
    }
}
