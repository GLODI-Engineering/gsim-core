//! The `.gsim_sch` document/builder model — Phase 1's second deliverable (alongside GSF v2 in
//! [`crate::contract`]). Supersedes the editor's Python-only model package (`gsim_model`) —
//! its document, block, wire and builder modules.
//!
//! **Deliberately out of scope this phase**, matching the same boundary `packages/gsim-model`
//! already drew (not a new gap introduced here):
//! - Subsystem/hierarchy block authoring. A block's nested model is *read* — typed as
//!   [`SubsystemModel`] since gsim-core#88, so the compiler can flatten a virtual subsystem —
//!   but no builder method creates one, same as `gsim_model`.
//! - Parsing raw `.SUBCKT` *text* into a [`SubcktDef`] (there is no SPICE text reader here).
//!   Note the def itself is **not** opaque any more — unlike `gsim_model`'s `SubcktDef.body`,
//!   the `subckt` module's def has a structured `blocks`/`wires`/`instances` body; see that module's doc
//!   for why that divergence was necessary.
//! - `lines` (annotations), `nets` (named nets), `simulation` (analysis directives) — round-
//!   tripped as opaque JSON, not modeled in detail.
//! - Autolayout (a separate Phase 1 deliverable, not started).
//!
//! **Implemented beyond what `gsim_model` has today**: `connect()` actually enforces the
//! cross-paradigm boundary (`docs/specs/gsim-sch-format.md` §8.3) — see [`builder::BuilderError::CrossParadigm`]
//! — where `gsim_model` only ever referenced a `CrossParadigmWireError` in comments without
//! defining it (see `docs/decisions/0001-scope-and-naming.md`).

mod block;
mod builder;
pub mod canonical_json;
mod code_build;
mod model;
mod number_form;
mod paradigm;
pub mod port_compat;
mod subckt;
mod subsystem;
mod wire;

pub use block::{deserialize_comment, Block, BlockError, Mirror, NewBlock, BLOCK_DOMAINS};
pub use builder::{
    BuilderError, ConnectOptions, ModelBuilder, NewBlockSpec, NewSubcktInstanceSpec,
    SUBCKT_INSTANCE_TYPE,
};
pub use canonical_json::{ecma_number_text, to_canonical_pretty};
pub use code_build::{CodeBuild, CodeBuildStep, CodeDefine};
pub use model::{
    BusType, DocumentLoadError, GsimSchDocument, Model, ModelParam, ModelRole, WrongSchemaVersion,
};
pub use number_form::{attach, attach_block_params, declared_form, DeclaredForm, WrongForm};
pub use paradigm::Paradigm;
pub use port_compat::{CompatFailure, PortFacts, PortIncompat};
pub use subckt::{
    check_no_cyclic_defs, PromotedParam, SubcktDef, SubcktError, SubcktInstance, SubcktPort,
    SUBCKT_BOUNDARY_TYPE, SUBCKT_PORT_KINDS,
};
pub use subsystem::{ParamAlias, SubsystemModel, SubsystemPort};
pub use wire::{Endpoint, Wire};
