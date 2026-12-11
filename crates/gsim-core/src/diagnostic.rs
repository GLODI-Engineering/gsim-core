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
    /// What to do about it, when the producer has something to say; omitted otherwise. Filled
    /// from the error's own `hint()` ([`CompileError::hint`], [`BuilderError::hint`]), so the
    /// `message` says what happened and the advice is never inside it (gsim-core#162).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

fn record_tag() -> String {
    RECORD.to_string()
}

/// What one error variant knows about itself: its code, where it is in document terms, and its
/// own named fields. Built in one exhaustive match per error type, so the compiler is what
/// notices a new variant.
type Known = (&'static str, Where, Map<String, Value>);

impl Diagnostic {
    /// The record for a [`BuilderError`] — stage `build`, severity `error` (a builder error is
    /// always a refusal; nothing here is advisory).
    pub fn from_builder_error(e: &BuilderError) -> Diagnostic {
        let (code, at, fields) = builder_known(e);
        Diagnostic::new(Stage::Build, code, at, fields, e.to_string(), e.hint())
    }

    /// The record for a [`CompileError`] — stage `compile`, severity `error`.
    pub fn from_compile_error(e: &CompileError) -> Diagnostic {
        let (code, at, fields) = compile_known(e);
        Diagnostic::new(Stage::Compile, code, at, fields, e.to_string(), e.hint())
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
    let f = match e {
        BlockError::InvalidId(id) => fields([("id", json!(id))]),
        BlockError::InvalidType(type_name) => fields([("type", json!(type_name))]),
        BlockError::InvalidRotation(rotation) => fields([("rotation", json!(rotation))]),
    };
    known("invalid-block", nowhere(), f)
}

/// A definition's own refusals. The cycle keeps its own code, because the fix is different: a
/// cyclic `def_ref` graph is a document to restructure, an invalid id is a name to correct.
fn subckt_error_known(e: &SubcktError) -> Known {
    match e {
        SubcktError::InvalidDefId(id) => {
            known("invalid-subckt", nowhere(), fields([("def", json!(id))]))
        }
        SubcktError::InvalidPortKind { port, kind } => known(
            "invalid-subckt",
            Where {
                port: Some(port.clone()),
                ..Where::default()
            },
            fields([("kind", json!(kind))]),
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
        CompileError::UnknownType { block, type_name } => known(
            "unknown-type",
            at_block(block),
            fields([("type", json!(type_name))]),
        ),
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
        } => known(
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
        CompileError::BadParams(e) => param_error_known(e),
        CompileError::BadPromotion(e) => promotion_error_known(e),
        CompileError::BadInitialCondition(e) => initial_condition_known(e),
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
        } => known(
            "unknown-bus-type",
            at_block(block),
            fields([("bus_type", json!(bus_type)), ("declared", json!(declared))]),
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
    let f = match e {
        ParamError::Cycle { cycle } => fields([("cycle", json!(cycle))]),
        ParamError::Unresolvable { site, text, reason } => fields([
            ("site", json!(site.0)),
            ("text", json!(text)),
            ("reason", json!(reason)),
        ]),
        ParamError::NotAValue { name, value } => {
            fields([("name", json!(name)), ("value", value.clone())])
        }
    };
    known("bad-params", nowhere(), f)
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
    known("bad-promotion", at, f)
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
    known("bad-initial-condition", at, f)
}

/// One variant's answer, assembled.
///
/// Every arm in this module goes through this call rather than building the tuple inline,
/// because `tests/codes_json_is_generated_206.rs` generates the vocabulary by reading
/// `known("<code>"` out of this file — see the module doc. A code written any other way is a
/// code the contract is never told about, which is the drift the gate exists to catch.
fn known(code: &'static str, at: Where, fields: Map<String, Value>) -> Known {
    (code, at, fields)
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
        assert!(value.get("hint").is_none(), "{value}");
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
}
