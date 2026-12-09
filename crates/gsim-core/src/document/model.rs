//! The `.gsim_sch` model object and its top-level document wrapper. Field shape matches
//! `docs/specs/gsim-sch-format.md` §3-4. `lines` (annotations), `nets` (named nets), and
//! `simulation` (analysis directives) are round-tripped as opaque JSON in this phase — the same
//! conscious scope boundary `packages/gsim-model` drew (its own `Model.simulation` docstring
//! calls this "out of scope for the connectivity/builder work"), not a gap unique to this crate.

use super::block::Block;
use super::code_build::CodeBuild;
use super::subckt::SubcktDef;
use super::wire::Wire;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

fn default_grid() -> i64 {
    10
}

/// `.gsim_sch` §4.1: a hint, not a constraint. `"library"` means the document carries reusable
/// content (a stamp, `subckt_defs`, or both) rather than being a directly-simulatable top-level
/// schematic — nothing here validates that a stamp actually has dangling ports, nor lets a
/// schematic omit them. Absent on `Model::role` means `Schematic`, matching every other
/// forward-compatible field in this struct (`subckt_defs` included) — an invalid string value is
/// rejected by `serde`'s own enum deserialization, the same practical effect as
/// the editor's own `_check_role` in its `.gsim_sch` loader, achieved by typing rather than a
/// hand-written check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelRole {
    Schematic,
    Library,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelParam {
    pub name: String,
    /// A number, or a `"{expression}"` string per §5.1 — not this crate's `${{ }}` GSF v2
    /// grammar; `.gsim_sch`'s own `{...}` param-reference syntax is a separate, narrower
    /// mechanism (a bare cross-reference to another named param, not a general expression
    /// language) and is not evaluated by this crate in Phase 1.
    pub value: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<String>,
    /// See [`Model::extra`].
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One **bus type**: an ordered list of member names, declared once at document level and
/// referenced by name from every `routing.bus_*` block that carries that bundle.
///
/// Declared rather than inferred, which is the whole point — see
/// `docs/decisions/0011-the-bus-type.md`. A type read off whatever happens to be wired into a
/// `routing.bus_creator` would make a sheet's meaning depend on wire order; a type named at
/// document level means the same thing from wherever the bundle is read, including from inside
/// a [`SubcktDef`] body, which shares this one table.
///
/// `members` is **ordered**, and the order is part of the type: it fixes the document's
/// canonical form and the order a creator's input pins are drawn in. Nothing *selects* by that
/// order — a selector and an assignment both name the members they touch — so renaming a member
/// is an edit to one declaration and the names that reference it, never a silent reshuffle of
/// what a pin carries.
///
/// **Flat.** A member is one plain signal; a bundle may not contain a bundle. Decision 0011
/// records why, and what would have to be answered before that changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusType {
    /// The name a `routing.bus_*` block's `bus_type` parameter refers to.
    pub name: String,
    /// The members, in declared order. Names are unique and non-blank; a declaration that
    /// breaks either is refused at compile time rather than resolved by first match
    /// ([`crate::compile::CompileError::InvalidBusType`]).
    #[serde(default)]
    pub members: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<String>,
    /// See [`Model::extra`].
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl BusType {
    pub fn new(
        name: impl Into<String>,
        members: impl IntoIterator<Item = impl Into<String>>,
    ) -> BusType {
        BusType {
            name: name.into(),
            members: members.into_iter().map(Into::into).collect(),
            doc: None,
            extra: Map::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub name: String,
    #[serde(default = "default_grid")]
    pub grid: i64,
    #[serde(default)]
    pub params: Vec<ModelParam>,
    #[serde(default)]
    pub blocks: Vec<Block>,
    #[serde(default)]
    pub wires: Vec<Wire>,
    /// Reusable SPICE `.SUBCKT` definitions — see [`super::SubcktDef`]. Defaults to empty, matching
    /// the forward-compatible field style every other optional field here already uses, so a
    /// document written before this field existed still loads unchanged.
    #[serde(default)]
    pub subckt_defs: Vec<SubcktDef>,
    /// The bus types this document declares — see [`BusType`] and
    /// `docs/decisions/0011-the-bus-type.md`.
    ///
    /// Absent, not `[]`, when a document declares none: a sheet written before this field
    /// existed round-trips byte for byte, the same guarantee [`Self::role`] and
    /// [`Self::code_build`] carry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bus_types: Vec<BusType>,
    /// `None` means `Schematic` (§4.1) — and, on write, `None` stays absent from the emitted
    /// JSON (`skip_serializing_if`), not materialized to `"schematic"`, so the byte-exact
    /// roundtrip guarantee holds for every document written before this field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<ModelRole>,
    /// How this sheet's code blocks are built — see [`super::CodeBuild`] and
    /// `docs/decisions/0009`. `None`, and absent from the emitted JSON, for every document
    /// written before that record, which is why a sheet with no plan compiles byte for byte as
    /// it always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_build: Option<CodeBuild>,
    #[serde(default)]
    pub lines: Vec<Value>,
    #[serde(default)]
    pub nets: Vec<Value>,
    #[serde(default)]
    pub simulation: Map<String, Value>,
    #[serde(default)]
    pub metadata: Map<String, Value>,
    /// Every key of this object that the fields above do not model, kept verbatim.
    ///
    /// `save_document` is a parse followed by a serialize, and serde drops an unrecognised key
    /// at the *parse* step -- so before this field existed, loading and saving a document
    /// deleted `model.ports`, `model.parent_param_aliases`, `blocks[].subsystem` (an entire
    /// nested model) and `subckt_defs[].body` without a word, and without an error (#78). The
    /// editor writes all four. This crate models none of them, and
    /// `docs/decisions/0002-no-private-content.md`'s scope note plus this module's own
    /// "deliberately out of scope" list say it should not have to: **round-tripping is a
    /// separate obligation from understanding.** What the compiler does not interpret, the
    /// document still has to hand back.
    ///
    /// A catch-all rather than four typed fields, so the next field the format gains costs
    /// nothing here. The accepted cost is that a *misspelled* key now round-trips instead of
    /// being silently dropped -- for a format whose writer (an editor that may be newer than
    /// the engine reading it) that is the correct bias, because the alternative is deleting a
    /// user's work because we did not recognise it.
    ///
    /// Empty is the common case and emits nothing, so a document that uses none of this
    /// serializes exactly as it did before.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Model {
    pub fn new(id: impl Into<String>, name: impl Into<String>, grid: i64) -> Model {
        Model {
            id: id.into(),
            name: name.into(),
            grid,
            params: Vec::new(),
            blocks: Vec::new(),
            wires: Vec::new(),
            subckt_defs: Vec::new(),
            bus_types: Vec::new(),
            role: None,
            code_build: None,
            lines: Vec::new(),
            nets: Vec::new(),
            simulation: Map::new(),
            metadata: Map::new(),
            extra: Map::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GsimSchDocument {
    pub schema_version: u32,
    pub model: Model,
    /// See [`Model::extra`] -- the same obligation, at the document's own top level.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WrongSchemaVersion {
    pub found: u32,
}

impl std::fmt::Display for WrongSchemaVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "unsupported schema_version {} (only 2 is supported -- there is no v1 reader, per docs/specs/gsim-sch-format.md)",
            self.found
        )
    }
}

impl std::error::Error for WrongSchemaVersion {}

impl GsimSchDocument {
    pub fn new(model: Model) -> GsimSchDocument {
        GsimSchDocument {
            schema_version: 2,
            model,
            extra: Map::new(),
        }
    }

    /// Parses and checks `schema_version == 2` up front — matching
    /// `docs/specs/gsim-sch-format.md` §3's "the v2 loader rejects any other value. There is no
    /// v1 reader," rather than silently accepting an unrelated document shape.
    pub fn from_json(text: &str) -> Result<GsimSchDocument, DocumentLoadError> {
        let mut doc: GsimSchDocument = serde_json::from_str(text)?;
        if doc.schema_version != 2 {
            return Err(DocumentLoadError::WrongVersion(WrongSchemaVersion {
                found: doc.schema_version,
            }));
        }
        // Every block parameter takes the form its component declares, here at the boundary
        // where the document enters (#107). This is the arm that repairs a document rather than
        // merely refusing to make a new bad one: a sheet that arrives with `"R": 5` for a
        // parameter the library declares real is loaded with `5.0`, so `save_document` -- which
        // is a parse followed by a serialize and has no policy of its own -- writes it back
        // declared. The number is unchanged; 5 and 5.0 are the same double. What changes is
        // that a Python reader is no longer told the author meant an integer.
        //
        // At every level: a block inside a subsystem body is a block, and once the compiler
        // flattens a virtual subsystem it is emitted beside the top-level ones (gsim-core#88).
        attach_declared_forms(&mut doc.model.blocks)?;
        Ok(doc)
    }

    /// This document as a `.gsim_sch`, in the format's canonical form.
    ///
    /// Not `serde_json::to_string_pretty`, which it was until gsim-core#168: that wrote `serde`'s
    /// struct field order, a `BTreeMap`'s order inside [`Self::model`]'s opaque `simulation`, and
    /// `ryu`'s exponent threshold -- none of which is what `.gsim_sch` §17.4 and §17.5 say. The
    /// order and the number text now come from the contract in
    /// `data/gsim-sch-canonical-form/`, copied from the repository that owns the format and read
    /// by all three of its writers. See [`super::canonical_json`].
    pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
        super::canonical_json::to_canonical_pretty(self)
    }
}

/// #107's load-time form attachment, applied to `blocks` and to every subsystem body below them.
fn attach_declared_forms(blocks: &mut [Block]) -> Result<(), super::number_form::WrongForm> {
    for block in blocks {
        let params = std::mem::take(&mut block.params);
        block.params = super::number_form::attach_block_params(
            &block.r#type,
            &block.fidelity,
            &block.id,
            params,
        )?;
        if let Some(Some(body)) = &mut block.subsystem {
            if let Some(inner) = &mut body.blocks {
                attach_declared_forms(inner)?;
            }
        }
    }
    Ok(())
}

#[derive(Debug)]
pub enum DocumentLoadError {
    Json(serde_json::Error),
    WrongVersion(WrongSchemaVersion),
    /// A parameter's value cannot carry the form the library declares for it — today only a
    /// fractional value written to an `integer` parameter. Refused on load rather than
    /// truncated, because truncating silently is the defect #107 exists to end, and the message
    /// names the block and the parameter.
    WrongNumberForm(super::number_form::WrongForm),
}

impl From<serde_json::Error> for DocumentLoadError {
    fn from(e: serde_json::Error) -> Self {
        DocumentLoadError::Json(e)
    }
}

impl From<super::number_form::WrongForm> for DocumentLoadError {
    fn from(e: super::number_form::WrongForm) -> Self {
        DocumentLoadError::WrongNumberForm(e)
    }
}

impl std::fmt::Display for DocumentLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DocumentLoadError::Json(e) => write!(f, "{e}"),
            DocumentLoadError::WrongVersion(e) => write!(f, "{e}"),
            DocumentLoadError::WrongNumberForm(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for DocumentLoadError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_a_non_v2_schema_version() {
        let text = r#"{"schema_version":1,"model":{"id":"m","name":"M","blocks":[],"wires":[]}}"#;
        assert!(matches!(
            GsimSchDocument::from_json(text),
            Err(DocumentLoadError::WrongVersion(WrongSchemaVersion {
                found: 1
            }))
        ));
    }

    #[test]
    fn round_trips_an_empty_model() {
        let doc = GsimSchDocument::new(Model::new("m", "My Model", 10));
        let text = doc.to_json_pretty().unwrap();
        let reloaded = GsimSchDocument::from_json(&text).unwrap();
        assert_eq!(reloaded.model.id, "m");
        assert_eq!(reloaded.schema_version, 2);
    }

    #[test]
    fn role_defaults_to_absent_and_is_never_materialized_on_write() {
        let doc = GsimSchDocument::new(Model::new("m", "My Model", 10));
        assert_eq!(doc.model.role, None);
        let text = doc.to_json_pretty().unwrap();
        assert!(!text.contains("\"role\""));
        let reloaded = GsimSchDocument::from_json(&text).unwrap();
        assert_eq!(reloaded.model.role, None);
    }

    #[test]
    fn a_declared_bus_type_round_trips_and_is_absent_when_none_is_declared() {
        let doc = GsimSchDocument::new(Model::new("m", "My Model", 10));
        let text = doc.to_json_pretty().unwrap();
        assert!(
            !text.contains("\"bus_types\""),
            "a document declaring no bus type must serialise exactly as it did before the \
             field existed: {text}"
        );

        let mut model = Model::new("m", "My Model", 10);
        model.bus_types = vec![BusType::new("abc", ["a", "b", "c"])];
        let text = GsimSchDocument::new(model).to_json_pretty().unwrap();
        let reloaded = GsimSchDocument::from_json(&text).unwrap();
        assert_eq!(
            reloaded.model.bus_types,
            vec![BusType::new("abc", ["a", "b", "c"])],
            "the member order is part of the type, so it survives a round trip"
        );
    }

    #[test]
    fn role_round_trips_when_set_and_rejects_an_unknown_value() {
        let mut model = Model::new("m", "My Model", 10);
        model.role = Some(ModelRole::Library);
        let doc = GsimSchDocument::new(model);
        let text = doc.to_json_pretty().unwrap();
        assert!(text.contains("\"role\": \"library\""));
        let reloaded = GsimSchDocument::from_json(&text).unwrap();
        assert_eq!(reloaded.model.role, Some(ModelRole::Library));

        let bad = r#"{"schema_version":2,"model":{"id":"m","name":"M","blocks":[],"wires":[],"role":"gallery"}}"#;
        assert!(GsimSchDocument::from_json(bad).is_err());
    }
}
