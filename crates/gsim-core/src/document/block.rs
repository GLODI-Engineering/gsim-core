//! A block instance in a `.gsim_sch` model. Field shape matches
//! `docs/specs/gsim-sch-format.md` §6 and `packages/gsim-model`'s existing `Block` (audited
//! before writing this — same id/type patterns, same required fields).

use super::paradigm::Paradigm;
use super::subsystem::SubsystemModel;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mirror {
    #[default]
    None,
    X,
    Y,
}

const VALID_ROTATIONS: [i64; 4] = [0, 90, 180, 270];

fn default_fidelity() -> String {
    "ideal".to_string()
}

fn id_pattern() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z][A-Za-z0-9_-]*$").unwrap())
}

fn type_pattern() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-z][a-z0-9_-]*(\.[a-z][a-z0-9_-]*)+$").unwrap())
}

/// Deserializes a comment slot ([`Block::comment_before`]/[`Block::comment_after`]) from either
/// a JSON array of lines or a single JSON string.
///
/// Authoring a comment as one string — `"loop gain\nretuned after the step test"` — is the
/// natural spelling in every binding, so the JSON contract accepts it rather than forcing callers
/// to pre-split. It is stored (and re-serialized) as the array form; a stored entry that still
/// contains newlines is split at emit time, so both spellings produce the same netlist.
pub fn deserialize_comment<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    Ok(match Option::<OneOrMany>::deserialize(deserializer)? {
        None => Vec::new(),
        Some(OneOrMany::One(line)) => vec![line],
        Some(OneOrMany::Many(lines)) => lines,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum BlockError {
    InvalidId(String),
    InvalidType(String),
    InvalidRotation(i64),
    /// A domain the `.gsim_sch` schema's `PortKind` does not list (#267), with the listed one
    /// closest to it.
    InvalidDomain {
        domain: String,
        closest: &'static str,
    },
}

/// Every value a block's `domain` may take: the `.gsim_sch` schema's `PortKind` enum, in its
/// order. `tests/every_catalogue_type_is_a_valid_block_262.rs` holds this list to the copied
/// schema.
pub const BLOCK_DOMAINS: [&str; 12] = [
    "signal",
    "signal-bus",
    "function-call",
    "physical-electrical",
    "physical-translational",
    "physical-rotational",
    "physical-thermal",
    "physical-signal",
    "mixed",
    "reserved.physical-magnetic",
    "reserved.physical-hydraulic",
    "reserved.physical-fluid",
];

/// The listed domain closest to `domain`: one that contains it, `electrical` in
/// `physical-electrical`, else the nearest by edit distance.
fn closest_domain(domain: &str) -> &'static str {
    let lower = domain.to_ascii_lowercase();
    if let Some(d) = BLOCK_DOMAINS
        .iter()
        .find(|d| !lower.is_empty() && d.contains(lower.as_str()))
    {
        return d;
    }
    BLOCK_DOMAINS
        .iter()
        .min_by_key(|d| edit_distance(&lower, d))
        .expect("the list is not empty")
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

impl std::fmt::Display for BlockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BlockError::InvalidId(id) => write!(f, "invalid block id '{id}'"),
            BlockError::InvalidType(t) => write!(f, "invalid block type '{t}'"),
            BlockError::InvalidRotation(r) => {
                write!(f, "invalid rotation {r} (must be one of 0, 90, 180, 270)")
            }
            BlockError::InvalidDomain { domain, .. } => write!(
                f,
                "invalid block domain '{domain}': the .gsim_sch format lists {}",
                BLOCK_DOMAINS.join(", ")
            ),
        }
    }
}

impl std::error::Error for BlockError {}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Block {
    pub id: String,
    pub r#type: String,
    pub paradigm: Paradigm,
    pub domain: String,
    #[serde(default = "default_fidelity")]
    pub fidelity: String,
    pub position: (i64, i64),
    #[serde(default)]
    pub rotation: i64,
    #[serde(default)]
    pub mirror: Mirror,
    #[serde(default)]
    pub params: Map<String, Value>,
    #[serde(default)]
    pub ic: Map<String, Value>,
    /// Datasheet limits written on this component, emitted as trailing `key=value` tokens on
    /// its element card: `i_max`, `i_sat`, `v_max` and the `hold` / `on_violation` / `severity`
    /// modifiers (`crate::compile::spec::RATING_FIELDS`).
    ///
    /// **A sibling of `params`, not an entry in it.** A rating is not a model parameter: it is
    /// what the part is rated for, and it stays true when the model under it changes. Switching
    /// a component's fidelity tier *removes* the parameters the target tier does not declare,
    /// so a rating stored in `params` would silently vanish the first time someone moved an
    /// inductor from `ideal` to `spice` — losing a limit without saying so, which is worse than
    /// never having offered it.
    ///
    /// Validated at compile time, not here: whether a given device can carry a current rating
    /// depends on the registry (`TypeSpec::ratings`), which `Block` has no access to.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub ratings: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Free-text authoring comment emitted *above* this block's card(s) in a compiled netlist.
    ///
    /// One entry per comment line (an entry containing `\n` is split further at emit time, so a
    /// single multi-line string is also accepted); empty vec — the default — means no comment.
    /// Purely an annotation: it never affects nets, params or validation, and it round-trips
    /// through `.gsim_sch` JSON like any other optional field.
    #[serde(
        default,
        deserialize_with = "deserialize_comment",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub comment_before: Vec<String>,
    /// Free-text authoring comment emitted *below* this block's card(s) — see
    /// [`Block::comment_before`]. An independent slot: a block may carry either, both or neither.
    #[serde(
        default,
        deserialize_with = "deserialize_comment",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub comment_after: Vec<String>,
    /// The file the user edits to change this block's behaviour — a `cscript` block's `.c`,
    /// which its `lib` parameter does **not** name because `lib` is the compiled artifact.
    ///
    /// **A sibling of `params`, not an entry in it**, for the reason [`Block::ratings`] is:
    /// it is not a model parameter, no `TypeSpec` field emits it onto a card, and switching
    /// fidelity tier removes the parameters the target tier does not declare — so a source path
    /// stored in `params` would vanish the first time someone touched the tier dropdown.
    ///
    /// Settles this crate's half of `GLODI-Engineering/omni-schematics#222`: without it the
    /// editor finds a `cscript` block's source by trying `blocks/<stem>.c`, then the library's
    /// own directory, then `<stem>.c`, then `src/<stem>.c` — a convention it has to tell the
    /// user it is guessing at, and one that reaches no project whose sources live in `code/`.
    /// Never emitted into a netlist: `general-mna` rejects an unknown field on a `kind=cscript`
    /// card outright (`docs/decisions/0009` §5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The id of the [`super::CodeBuildStep`] that produces this block's artifact, in the
    /// sheet's [`super::Model::code_build`]. `None` — the overwhelmingly common case, and every
    /// document written before `docs/decisions/0009` — means nothing builds this block and
    /// whatever its `lib` names is used as found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    /// `Some(def_id)` exactly when `paradigm == Paradigm::SpiceSubckt`: names which
    /// [`super::SubcktDef`] this block instantiates. A subckt-instance block's own wireable
    /// ports are exactly that def's `ports[].id` list.
    ///
    /// Populated by [`super::ModelBuilder::instantiate_subckt`], which is also where the
    /// `def_id`-actually-exists check lives — `Block::new` has no access to the document's def
    /// list, and `connect()` deliberately does not validate port existence against a catalogue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subckt_ref: Option<String>,
    /// The nested model of a `hierarchy.subsystem.*` block (§11), typed since gsim-core#88 so
    /// that a `hierarchy.subsystem.virtual` can be flattened by the compiler.
    ///
    /// Three states, because the format has three: `None` is an absent key, `Some(None)` is
    /// `"subsystem": null` (which the editor writes on every other block), and `Some(Some(_))`
    /// is a body. Each is written back as it was read. See [`super::SubsystemModel`] for how
    /// the body itself keeps what it does not model.
    #[serde(
        default,
        deserialize_with = "super::subsystem::present_or_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub subsystem: Option<Option<Box<SubsystemModel>>>,
    /// See [`super::Model::extra`].
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

pub struct NewBlock {
    pub id: String,
    pub r#type: String,
    pub paradigm: Paradigm,
    pub domain: String,
    pub fidelity: Option<String>,
    pub position: (i64, i64),
    pub rotation: i64,
    pub mirror: Mirror,
    pub params: Map<String, Value>,
    pub ic: Map<String, Value>,
    /// See [`Block::ratings`]. Empty is the overwhelmingly common case.
    pub ratings: Map<String, Value>,
    pub label: Option<String>,
    pub comment_before: Vec<String>,
    pub comment_after: Vec<String>,
    /// See [`Block::source`] / [`Block::build`]. `None` for both is the common case.
    pub source: Option<String>,
    pub build: Option<String>,
    pub subckt_ref: Option<String>,
}

impl Block {
    /// The nested model, when this block carries one — `None` for an absent key and for
    /// `"subsystem": null` alike.
    pub fn subsystem_model(&self) -> Option<&SubsystemModel> {
        self.subsystem.as_ref()?.as_deref()
    }

    /// Validates id/type patterns and rotation before construction — matching
    /// `gsim_model.block.Block._validate_id_and_type`'s fail-fast-at-construction behavior,
    /// not deferred to a later schema pass.
    pub fn new(spec: NewBlock) -> Result<Block, BlockError> {
        if !id_pattern().is_match(&spec.id) {
            return Err(BlockError::InvalidId(spec.id));
        }
        if !type_pattern().is_match(&spec.r#type) {
            return Err(BlockError::InvalidType(spec.r#type));
        }
        if !VALID_ROTATIONS.contains(&spec.rotation) {
            return Err(BlockError::InvalidRotation(spec.rotation));
        }
        // A document opened from disk is not checked here, only a block being made: a sheet
        // saved before #267 still opens, and the compiler reads either spelling.
        if !BLOCK_DOMAINS.contains(&spec.domain.as_str()) {
            return Err(BlockError::InvalidDomain {
                closest: closest_domain(&spec.domain),
                domain: spec.domain,
            });
        }
        Ok(Block {
            id: spec.id,
            r#type: spec.r#type,
            paradigm: spec.paradigm,
            domain: spec.domain,
            fidelity: spec.fidelity.unwrap_or_else(default_fidelity),
            position: spec.position,
            rotation: spec.rotation,
            mirror: spec.mirror,
            params: spec.params,
            ic: spec.ic,
            ratings: spec.ratings,
            label: spec.label,
            comment_before: spec.comment_before,
            comment_after: spec.comment_after,
            source: spec.source,
            build: spec.build,
            subckt_ref: spec.subckt_ref,
            subsystem: None,
            extra: Map::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(id: &str, r#type: &str) -> NewBlock {
        NewBlock {
            id: id.to_string(),
            r#type: r#type.to_string(),
            paradigm: Paradigm::PhysicalNetwork,
            domain: "physical-electrical".to_string(),
            fidelity: None,
            position: (0, 0),
            rotation: 0,
            mirror: Mirror::None,
            params: Map::new(),
            ic: Map::new(),
            ratings: Map::new(),
            label: None,
            comment_before: Vec::new(),
            comment_after: Vec::new(),
            source: None,
            build: None,
            subckt_ref: None,
        }
    }

    #[test]
    fn rejects_invalid_id_and_type_patterns() {
        assert!(matches!(
            Block::new(spec("1bad", "passive.resistor")),
            Err(BlockError::InvalidId(_))
        ));
        assert!(matches!(
            Block::new(spec("r1", "NotDotted")),
            Err(BlockError::InvalidType(_))
        ));
    }

    #[test]
    fn rejects_off_grid_rotation() {
        let mut s = spec("r1", "passive.resistor");
        s.rotation = 45;
        assert!(matches!(
            Block::new(s),
            Err(BlockError::InvalidRotation(45))
        ));
    }

    #[test]
    fn a_comment_slot_accepts_either_a_string_or_a_list_and_defaults_to_empty() {
        let base = r#"{"id":"R1","type":"passive.resistor","paradigm":"physical-network",
                       "domain":"physical-electrical","position":[0,0]"#;
        let plain: Block = serde_json::from_str(&format!("{base}}}")).unwrap();
        assert!(plain.comment_before.is_empty() && plain.comment_after.is_empty());

        let one: Block =
            serde_json::from_str(&format!(r#"{base},"comment_before":"a\nb"}}"#)).unwrap();
        assert_eq!(one.comment_before, vec!["a\nb".to_string()]);

        let many: Block =
            serde_json::from_str(&format!(r#"{base},"comment_after":["a","b"]}}"#)).unwrap();
        assert_eq!(many.comment_after, vec!["a".to_string(), "b".to_string()]);

        // Empty slots stay out of the serialized document entirely.
        let json = serde_json::to_string(&plain).unwrap();
        assert!(!json.contains("comment_"), "{json}");
        let json = serde_json::to_string(&many).unwrap();
        assert!(json.contains(r#""comment_after":["a","b"]"#), "{json}");
    }

    #[test]
    fn a_subsystem_key_is_read_and_written_back_in_whichever_of_its_three_states_it_was() {
        let base = r#"{"id":"S1","type":"hierarchy.subsystem.virtual","paradigm":"hierarchy",
                       "domain":"signal","position":[0,0]"#;
        let absent: Block = serde_json::from_str(&format!("{base}}}")).unwrap();
        assert!(absent.subsystem.is_none());
        assert!(!serde_json::to_string(&absent)
            .unwrap()
            .contains(r#""subsystem":"#));

        let null: Block = serde_json::from_str(&format!(r#"{base},"subsystem":null}}"#)).unwrap();
        assert!(matches!(null.subsystem, Some(None)));
        assert!(serde_json::to_string(&null)
            .unwrap()
            .contains(r#""subsystem":null"#));

        let body = r#""subsystem":{"id":"in","blocks":[],"ports":[{"id":"in1","direction":"in",
                      "kind":"signal","boundary_block":"b1"}],"future":1}"#;
        let full: Block = serde_json::from_str(&format!("{base},{body}}}")).unwrap();
        let model = full.subsystem_model().unwrap();
        assert_eq!(model.ports()[0].boundary_block.as_deref(), Some("b1"));
        assert!(model.wires.is_none(), "an absent key stays absent");
        let json = serde_json::to_string(&full).unwrap();
        assert!(
            json.contains(r#""future":1"#) && !json.contains("wires"),
            "{json}"
        );
    }

    #[test]
    fn defaults_fidelity_to_ideal() {
        let b = Block::new(spec("r1", "passive.resistor")).unwrap();
        assert_eq!(b.fidelity, "ideal");
    }
}
