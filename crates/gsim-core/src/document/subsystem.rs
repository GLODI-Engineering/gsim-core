//! A subsystem block's nested model — `.gsim_sch` §11, the `SubsystemModel` of the format's
//! schema.
//!
//! # Typed for reading, shaped for round-tripping
//!
//! Until gsim-core#88 a block's `subsystem` was an opaque value in [`super::Block::extra`]:
//! #78/#79 made it survive a round trip, and nothing read it. Flattening a
//! `hierarchy.subsystem.virtual` (`docs/decisions/0008`) needs to read it, and reading it is a
//! different obligation from round-tripping it, so this type has to meet both.
//!
//! It meets the second by typing **only what the compiler reads** and keeping presence exact:
//! every typed field is an `Option`, so a key the document omits stays omitted and a key it
//! writes as `[]` stays `[]`. Everything else the schema declares — `id`, `name`, `grid`,
//! `lines`, `simulation`, `metadata` — and any key from a newer writer lands in
//! [`SubsystemModel::extra`] verbatim. Key order is not this struct's concern at all:
//! [`super::canonical_json`] orders every object by the copied contract, not by field order.
//!
//! The typed fields are deliberately lenient where the schema is strict. A [`SubsystemPort`]
//! without a `boundary_block`, or a [`ParamAlias`] spelled with other keys, still loads — this
//! crate's own #78 fixture holds both — and is refused at *compile* time, by name, when
//! flattening actually needs the missing piece. Refusing it at load would turn a document that
//! opened yesterday into one that does not, over a field nothing reads unless it is compiled.

use super::block::Block;
use super::model::ModelParam;
use super::wire::Wire;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The nested model a `hierarchy.subsystem.*` block carries (§11.1).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SubsystemModel {
    /// The body's own parameter table (§5). Read only to refuse a non-empty one: what an inner
    /// parameter shadows is a scoping rule `docs/decisions/0008` does not make.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Vec<ModelParam>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocks: Option<Vec<Block>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wires: Option<Vec<Wire>>,
    /// §9 net declarations, as opaque as [`super::Model::nets`] is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nets: Option<Vec<Value>>,
    /// §11.3: which inner boundary block each port on the parent-side block is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ports: Option<Vec<SubsystemPort>>,
    /// §11.5. Read only to refuse a non-empty list — see [`ParamAlias`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_param_aliases: Option<Vec<ParamAlias>>,
    /// See [`super::Model::extra`]: `id`, `name`, `grid`, `lines`, `simulation`, `metadata`,
    /// `subckt_defs`, `code_build`, and anything a newer writer adds, kept verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl SubsystemModel {
    pub fn blocks(&self) -> &[Block] {
        self.blocks.as_deref().unwrap_or(&[])
    }

    pub fn wires(&self) -> &[Wire] {
        self.wires.as_deref().unwrap_or(&[])
    }

    pub fn ports(&self) -> &[SubsystemPort] {
        self.ports.as_deref().unwrap_or(&[])
    }
}

/// One port of a subsystem, seen from the parent (§11.3).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SubsystemPort {
    /// The port id a parent wire names on the subsystem block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Id of the `hierarchy.inport` / `hierarchy.outport` inside the body that this port is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary_block: Option<String>,
    /// `direction` and `kind`, which flattening does not need: the splice joins whatever meets
    /// at the port, and the wires already carry their kind (§8.4).
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One `parent_param_aliases` entry (§11.5): the parent's `parent` flows in as the body's
/// `child`.
///
/// Typed so that a compile can see the list is there, not so that it can apply it.
/// `docs/decisions/0008` §4 leaves aliases to "whatever authored them", and nothing authors a
/// non-empty one today — the editor's grouping writes `[]` — so a compile refuses a non-empty
/// list rather than guess at a resolution order nobody has decided.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ParamAlias {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Reads `"subsystem": null` as `Some(None)` and an absent key as `None`, so both survive.
///
/// The editor writes `"subsystem": null` on every block that is not a subsystem; a writer that
/// turned that into an absent key would be a difference between two writers of one format,
/// which `the_document_keeps_what_it_does_not_model_78.rs` asserts against.
pub(super) fn present_or_null<'de, D>(
    deserializer: D,
) -> Result<Option<Option<Box<SubsystemModel>>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<Box<SubsystemModel>>::deserialize(deserializer).map(Some)
}
