//! The component library: what a front end shows, declared here.
//!
//! The front end used to keep its own component catalogue — labels, categories, port
//! geometry, parameter names and defaults — beside this crate's compile registry. Two
//! descriptions of the same components, maintained by hand, and they drifted: the catalogue
//! said a switch takes `r_off` while the registry's switch takes `g_off`, and a bridge
//! between them would have had to carry a reciprocal nobody would remember.
//!
//! So the engine owns both halves. [`catalog`] is the one description: each component's
//! presentation *and* whether this engine can compile it, which it answers by looking the
//! component's `compiles_to` up in [`REGISTRY`] rather than by
//! storing a second opinion about it.
//!
//! The data lives in `data/component-library.json`, embedded at build time. It is generated
//! from the front end's metadata as a one-time migration and edited here afterwards: this is
//! now the place a component's label or default is changed.
//!
//! # `ports.inputs` / `ports.outputs` address the two groups; they do not mean direction
//!
//! For an **electrical** terminal there is no direction to mean: current flows both ways, and
//! the library already declares a two-terminal source's `p` under `inputs` and its `n` under
//! `outputs`. The groups are how a `BlockMetadata` addresses two lists of ports, which is what
//! the front end's own `subckt-metadata.ts` says in as many words.
//!
//! What the two lists *do* carry is an **order**. Flattened, `inputs` then `outputs`, they are
//! a component's terminals in order — and for a component whose card is positional, that order
//! has to be the card's. A SPICE `E`/`G` card is `Exxx n+ n- nc+ nc-`, so
//! `source.dependent.vcvs` declares `p` under `inputs` and `n`, `cp`, `cn` under `outputs`:
//! the output pair first and the controlling pair second, matching
//! [`REGISTRY`]'s `node_ports` exactly. It was the other way round until
//! #281, and the grouping is what made that look tidy — the controlling pair is "input-like",
//! so it was declared first, and the catalogue then described an order the netlist does not
//! use. `tests/the_two_answers_agree_about_a_components_terminals_281.rs` holds every
//! component to the rule now, so a tidier-looking order fails the suite rather than the user.
//!
//! # A parameter's `type` says whether its value is real
//!
//! `number` means real-valued; `integer` means integral. The distinction is not decoration
//! and it is not a choice of input widget: it is what a writer of a `.gsim_sch` needs in
//! order to write the value, and nothing else can supply it. JSON has one number type and so
//! do Rust and JavaScript, so `48` and `48.0` are indistinguishable once parsed — but
//! `json.loads` reads the first as an `int` and the second as a `float`, and a Python
//! consumer of the document (`gsim-tools`, a user's own script) cannot un-see which it was
//! handed. A writer that emits `48` for a `number` has therefore changed a real-valued
//! parameter into an integer in the file. See GLODI-Engineering/omni-schematics#268.
//!
//! Two consequences for anyone editing the data file:
//!
//! * A `number`'s `default` is written in real form — `0.0`, not `0` — so that the default
//!   this library hands out is the same kind of value the declaration promises. An `integer`'s
//!   is written as an integer. `a_numeric_default_is_written_in_the_form_its_type_declares`
//!   holds both.
//! * `vector` and `matrix` name the container, not the element, so they say nothing about the
//!   numbers inside one. That is deliberate: a writer leaves those alone rather than assuming.
//!   Declaring the element kind would need a new field and no consumer has asked for one.
//!
//! # A parameter can be hidden by another's value: `visible_when`
//!
//! A parameter declaration — in a component's own `params` or in a tier's — may carry
//! `visible_when`, an object from the name of another parameter to the values under which this
//! one is shown:
//!
//! ```json
//! "visible_when": { "structure": ["pi", "pid"], "form": ["ideal"] }
//! ```
//!
//! The parameter is shown when, for **every** key, the controlling parameter's current value —
//! its default when the block does not carry it — is **one of** the listed values. A
//! parameter without `visible_when` is always shown.
//!
//! What hiding means, for a front end: the field is not rendered and its value is not checked,
//! but a value already in the document is **kept** — switching `control.pid` from PD to PID
//! gives back the `ti` the user typed before. This is deliberately not a fidelity tier, whose
//! switch removes what the new tier does not list (AGENTS.md invariant 6): a tier changes the
//! model, while a hidden parameter is one the compiler is promised not to read. That promise is
//! the half this crate owns, and `a_hidden_parameter_is_not_read_186.rs` holds it for
//! `control.pid`.
//!
//! The grammar is narrow on purpose, and `a_visibility_condition_names_choices_its_component_offers`
//! holds it: a key names an `enum` parameter declared in the same list, that is not itself
//! conditional (so one pass decides everything); each value is one of that parameter's
//! `choices`, listed once; and a parameter's condition is the same in the component's `params`
//! and in every tier. The editor's `block-metadata.schema.json` declares the same field
//! (GLODI-Engineering/omni-schematics#464), and CI validates this
//! catalogue against it.
//!
//! ## A port can carry the same condition (#296)
//!
//! A port declaration, in a component's `ports` or in a tier's, may carry `visible_when` with
//! the same grammar. Its keys name parameters of the list beside it: the component's `params`
//! for its `ports`, the tier's `params` for the tier's `ports`. A port's condition is the same in
//! every list that declares the port. `control.pid` and `control.discrete_pid` use it for their
//! clamp pins, `{"clamp": ["signal"]}`, so the pins are drawn only when the clamp follows them.
//!
//! What hiding means for a port: with its condition false, the port is absent. A front end does
//! not draw it and flags a wire still landing on it rather than dropping the wire (the editor
//! keeps the wire, so switching back reconnects it). The compiler does not read such a wire:
//! `a_fixed_clamp_does_not_read_its_hidden_pins_296` holds that for the PID.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use super::spec::{TypeSpec, REGISTRY};

/// Bumped when the shape of [`Catalog`] changes in a way a consumer must notice.
pub const CATALOG_SCHEMA_VERSION: u32 = 1;

const LIBRARY_JSON: &str = include_str!("../../data/component-library.json");

/// One component, exactly as the library file describes it.
///
/// What remains in `presentation` is deliberately loose [`serde_json::Value`]s: a port's offset
/// means nothing to this crate, and parsing it into a type here would only create something
/// else to keep in step with whatever draws it.
///
/// Decision 0010 moved the fields that were *only* drawing -- label, category, description,
/// tags, main_param, symbol -- to the front end that draws them. `ports` stays because a port
/// is also an electrical fact: its id, kind and direction are this crate's business even though
/// its side and offset are not.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Component {
    /// Stable identity — the component's type when it has one, else its name.
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#type: Option<String>,
    // `label`, `category`, `description`, `tags`, `main_param` and `symbol` were here until
    // decision 0010. They are the front end's: a symbol is a drawing, a category is how a
    // palette groups a list, and this crate has no opinion worth having about either. They now
    // live in `omni-schematics`' `apps/frontend/src/library/display-catalog.json`, which its
    // catalogue generator overlays onto what this crate declares.
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paradigm: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// The registry type this component compiles to, when one exists.
    ///
    /// This is the spelling bridge, and it lives on the component so that nothing outside
    /// this crate has to keep a parallel map. A sheet carries
    /// `physical-electrical.passive.resistor`; the registry calls it `passive.resistor`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compiles_to: Option<String>,
    #[serde(flatten)]
    pub presentation: serde_json::Map<String, serde_json::Value>,
}

/// A component as a consumer sees it: the library's description plus this engine's verdict.
#[derive(Debug, Clone, Serialize)]
pub struct CatalogEntry {
    #[serde(flatten)]
    pub component: Component,
    /// Whether this engine can compile it — `compiles_to` naming a live registry type.
    ///
    /// Not stored in the library file. Derived, so it cannot disagree with the registry.
    pub compilable: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Catalog {
    pub schema_version: u32,
    pub generator: String,
    pub components: Vec<CatalogEntry>,
}

#[derive(Debug, Deserialize)]
struct LibraryFile {
    #[allow(dead_code)]
    schema_version: u32,
    components: Vec<Component>,
}

/// The embedded catalogue, parsed once.
///
/// `pub(crate)` rather than private since #107: `document::number_form` asserts that a
/// component's own parameter declarations and its fidelity tiers' agree about type, which is
/// what lets its lookup read one of the two halves instead of carrying a branch no test can
/// reach. Still not `pub`: outside this crate the catalogue is [`catalog`]'s JSON, so that
/// consumers depend on a format rather than on a Rust type.
pub(crate) fn library() -> &'static Vec<Component> {
    static LIBRARY: OnceLock<Vec<Component>> = OnceLock::new();
    LIBRARY.get_or_init(|| {
        // A parse failure here is a broken build artefact, not a runtime condition: the file
        // is embedded from this repository and a test parses it.
        let parsed: LibraryFile = serde_json::from_str(LIBRARY_JSON)
            .expect("embedded component-library.json is not valid for LibraryFile");
        parsed.components
    })
}

fn spec_for(type_name: &str) -> Option<&'static TypeSpec> {
    REGISTRY.iter().find(|s| s.type_name == type_name)
}

/// Every component this engine knows about, each saying whether it can be compiled.
///
/// Components it cannot compile are included rather than hidden. A palette that silently
/// dropped them would be telling the user those components do not exist, when what is true is
/// that this engine has no model for them yet — a different statement, and the one worth
/// showing.
pub fn catalog() -> Catalog {
    let components = library()
        .iter()
        .map(|component| CatalogEntry {
            compilable: component
                .compiles_to
                .as_deref()
                .is_some_and(|t| spec_for(t).is_some()),
            component: component.clone(),
        })
        .collect();
    Catalog {
        schema_version: CATALOG_SCHEMA_VERSION,
        generator: format!("gsim-core {}", env!("CARGO_PKG_VERSION")),
        components,
    }
}

/// The component a name refers to: its id, its `type`, or any alias it answers to.
///
/// Documents already on disk name components the way the front end's catalogue did
/// (`physical-electrical.passive.resistor`), while the library is now keyed the way the engine
/// names them (`passive.resistor`). Those older spellings are kept as aliases, and this is
/// what makes a saved sheet still resolve.
pub fn find_component(name: &str) -> Option<&'static Component> {
    library().iter().find(|c| {
        c.id == name || c.r#type.as_deref() == Some(name) || c.aliases.iter().any(|a| a == name)
    })
}

/// The port-kind domain the library declares for one port of one component.
///
/// `None` when nothing is knowable: an unrecognised component or port, or a port carrying
/// `domain_from` — a subsystem boundary port, whose domain is a parameter's *value*, so the
/// library genuinely does not know it.
///
/// Why this exists, given that a [`crate::document::Wire`] already carries a `kind`: §8.4 makes
/// that field a *duplicate* of the endpoints' port kind, so schema validation never needs the
/// catalogue — and a duplicate can be wrong. Real documents spell a wire into a signal port
/// `physical-electrical`, this repository's own `buck_state_space_pi` example among them, and a
/// net invented for a causal connection is a node `general-simulator`'s grammar cannot express
/// (#80, #77). This is how `build_scope` asks the one description that cannot be wrong.
///
/// Variadic ports resolve through their group's template: `resolve-ports.ts` names an expanded
/// port `<template.id><index>`, so `in3` on a `control.sum` answers with the template's domain.
pub fn port_domain(type_name: &str, port: &str) -> Option<&'static str> {
    let component = find_component(type_name)?;
    let groups = component.presentation.get("ports")?;

    let domain_of = |declared: &'static serde_json::Value| -> Option<&'static str> {
        if declared.get("domain_from").is_some() {
            return None;
        }
        declared.get("kind")?.get("domain")?.as_str()
    };

    for group in ["inputs", "outputs"] {
        if let Some(list) = groups.get(group).and_then(|g| g.as_array()) {
            if let Some(declared) = list
                .iter()
                .find(|p| p.get("id").and_then(|v| v.as_str()) == Some(port))
            {
                return domain_of(declared);
            }
        }
    }
    for group in ["variadic_inputs", "variadic_outputs"] {
        let Some(template) = groups.get(group).and_then(|g| g.get("template")) else {
            continue;
        };
        let Some(prefix) = template.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(index) = port.strip_prefix(prefix) else {
            continue;
        };
        if !index.is_empty() && index.chars().all(|c| c.is_ascii_digit()) {
            return domain_of(template);
        }
    }
    None
}

/// The fixed port ids the library declares for a component, in declaration order.
///
/// `None` when the component is unrecognised or declares a variadic group, because then the
/// list is not the whole answer and a caller must not treat an absent id as undeclared. Used to
/// refuse a wire on a ground block's undeclared port (gsim-core#201).
pub fn declared_ports(type_name: &str) -> Option<Vec<&'static str>> {
    let component = find_component(type_name)?;
    let groups = component.presentation.get("ports")?;
    if ["variadic_inputs", "variadic_outputs"]
        .iter()
        .any(|g| groups.get(*g).is_some_and(|v| !v.is_null()))
    {
        return None;
    }
    let mut ids = Vec::new();
    for group in ["inputs", "outputs"] {
        if let Some(list) = groups.get(group).and_then(|g| g.as_array()) {
            ids.extend(
                list.iter()
                    .filter_map(|p| p.get("id").and_then(|v| v.as_str())),
            );
        }
    }
    Some(ids)
}

/// Library types whose pins the document's bus types count, so only [`block_ports_in`], which
/// is handed the model, can list them.
///
/// A `routing.bus_creator` has one `in<i>` pin per member of the bus type it names, in declared
/// order, and bus types are declared in the document (`model.bus_types`), not here. Since
/// gsim-core#226 the library says so in the contract's own words: its `variadic_inputs` is
/// counted `count_of: "bus_members"` (omni-schematics#454). This list is the set of components
/// declaring such a group, and `the_document_declared_ports_are_the_bus_member_groups` holds it
/// to that.
pub const DOCUMENT_DECLARED_PORTS: &[&str] = &["routing.bus_creator"];

/// Every port id `block` has as it is configured, or `None` when that cannot be decided.
///
/// The list a wire endpoint is checked against before it is allowed into a net
/// (`compile::check_ports`, gsim-core#205). It is meant to be a *superset* of the truth, so
/// that a port missing from it is certainly not a port of the block: a refusal built on it must
/// never turn a valid sheet away. So it is the union of two descriptions of the block, each
/// read for this instance:
///
/// * **The library's**, as the editor reads it (`resolve-ports.ts`): the ports of the fidelity
///   tier the block is at -- or, at a tier the component does not declare, of every tier and
///   the component together -- plus each variadic group expanded to `<template><i>` for
///   `i < count`, the count read from the group's `count_from` parameter (its default when the
///   block does not carry it).
/// * **The compiler's** ([`spec::lookup`](super::spec::lookup)): every port a card reads,
///   including an indexed list's `<prefix><i>` for `i <` its [`Arity`](super::spec::Arity).
///   `logic.gate` and the state-space blocks are why this half is needed: the library lists a
///   fixed `in0`/`in1` and `in0`, while the compiler reads as many inputs as `n_operands` or
///   the `b` matrix says.
///
/// `None` -- the library cannot say -- when:
///
/// * it is a subcircuit instance (`subckt_ref`), whose ports its definition declares (the
///   compiler checks those against the definition instead, gsim-core#209);
/// * a group is counted by a bus type's members (`count_of: "bus_members"`,
///   [`DOCUMENT_DECLARED_PORTS`]) and no model was given to read the bus types from -- use
///   [`block_ports_in`] -- or the block names no bus type the model declares, which the
///   compiler refuses as `unknown-bus-type` rather than as a port;
/// * the library does not describe its type (`routing.junction`, `spice-subckt.boundary`, an
///   unknown type, which is refused as such elsewhere);
/// * a count cannot be read: its parameter holds an unresolved expression or a value of the
///   wrong shape, so how many ports the group has is not known until the solver binds it.
///
/// A virtual subsystem's ports are its document's, too, but it is flattened away before this
/// is asked (`hierarchy::flatten`, which refuses an undeclared subsystem port itself).
pub fn block_ports(block: &crate::document::Block) -> Option<Vec<String>> {
    if block.subckt_ref.is_some() {
        return None;
    }
    component_ports(find_component(&block.r#type)?, block, None)
}

/// [`block_ports`] for a block on `model`'s sheet, which is what a group counted by a bus
/// type's members needs: `routing.bus_creator`'s `in0`..`in{n-1}`, one per member of the type
/// its `bus_type` names, as `compile::bus` reads them (gsim-core#226).
pub fn block_ports_in(
    block: &crate::document::Block,
    model: &crate::document::Model,
) -> Option<Vec<String>> {
    if block.subckt_ref.is_some() {
        return None;
    }
    component_ports(
        find_component(&block.r#type)?,
        block,
        Some(&model.bus_types),
    )
}

/// [`block_ports`] for a given component: the half that reads a library entry, split out so a
/// test can hand it an entry the embedded library does not hold (one whose tiers disagree).
fn component_ports<'a>(
    component: &'a Component,
    block: &crate::document::Block,
    bus_types: Option<&[crate::document::BusType]>,
) -> Option<Vec<String>> {
    // Each port with where it sorts in the reported list: inputs, then outputs, then the ports
    // only the compiler names. The first mention of an id decides its place.
    const INPUT: u8 = 0;
    const OUTPUT: u8 = 1;
    const COMPILER: u8 = 2;
    let mut ports: Vec<(String, u8)> = Vec::new();
    let push = |ports: &mut Vec<(String, u8)>, id: &str, rank: u8| {
        if !ports.iter().any(|(p, _)| p == id) {
            ports.push((id.to_string(), rank));
        }
    };
    let ids_of = |list: Option<&'a serde_json::Value>| -> Vec<(&'a str, Option<&'a str>)> {
        list.and_then(|l| l.as_array())
            .map(|l| {
                l.iter()
                    .filter_map(|p| {
                        let id = p.get("id")?.as_str()?;
                        Some((id, p.get("direction").and_then(|d| d.as_str())))
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    // A tier's ports are one flat list, each saying its direction.
    let tier_rank = |direction: Option<&str>| {
        if direction == Some("in") {
            INPUT
        } else {
            OUTPUT
        }
    };
    let groups = component.presentation.get("ports");
    let tiers: Vec<&serde_json::Value> = component
        .presentation
        .get("fidelities")
        .and_then(|f| f.as_array())
        .map(|f| f.iter().collect())
        .unwrap_or_default();
    let own_tier = tiers.iter().find(|t| {
        t.get("tier").and_then(|v| v.as_str()) == Some(block.fidelity.as_str())
            && t.get("ports").is_some_and(|p| p.is_array())
    });
    match own_tier {
        Some(tier) => {
            for (id, direction) in ids_of(tier.get("ports")) {
                push(&mut ports, id, tier_rank(direction));
            }
        }
        None => {
            for (group, rank) in [("inputs", INPUT), ("outputs", OUTPUT)] {
                for (id, _) in ids_of(groups.and_then(|g| g.get(group))) {
                    push(&mut ports, id, rank);
                }
            }
            for tier in &tiers {
                for (id, direction) in ids_of(tier.get("ports")) {
                    push(&mut ports, id, tier_rank(direction));
                }
            }
        }
    }
    for (group, rank) in [("variadic_inputs", INPUT), ("variadic_outputs", OUTPUT)] {
        let Some(variadic) = groups.and_then(|g| g.get(group)).filter(|v| !v.is_null()) else {
            continue;
        };
        let prefix = variadic.get("template")?.get("id")?.as_str()?;
        let param = variadic.get("count_from")?.as_str()?;
        let declaration = component
            .presentation
            .get("params")
            .and_then(|p| p.as_array())
            .and_then(|p| {
                p.iter()
                    .find(|d| d.get("name").and_then(|v| v.as_str()) == Some(param))
            });
        let value = block
            .params
            .get(param)
            .or_else(|| declaration.and_then(|d| d.get("default")));
        let integral = declaration
            .and_then(|d| d.get("type"))
            .and_then(|t| t.as_str())
            == Some("integer");
        let count = match variadic.get("count_of").and_then(|v| v.as_str()) {
            Some("columns") => matrix_columns(value?)?,
            Some("bus_members") => bus_members(value?, bus_types?)?,
            _ => variadic_count(value?, integral)?,
        };
        for i in 0..count {
            push(&mut ports, &format!("{prefix}{i}"), rank);
        }
    }
    if let Some(spec) = super::spec::lookup(&block.r#type) {
        for id in spec_ports(spec, block)? {
            push(&mut ports, &id, COMPILER);
        }
    }
    ports.sort_by_key(|(_, rank)| *rank);
    Some(ports.into_iter().map(|(id, _)| id).collect())
}

/// The member count of the bus type `value` names, for a group declared
/// `count_of: "bus_members"` (gsim-core#226), read the way `compile::bus::declared_type` reads
/// it: the name trimmed, an exact match in `model.bus_types`.
///
/// `None` for a blank or undeclared name: the compiler refuses that block as
/// `unknown-bus-type`, which says what is wrong; refusing its wires as unknown ports first
/// would bury that under a symptom.
fn bus_members(value: &serde_json::Value, bus_types: &[crate::document::BusType]) -> Option<usize> {
    let named = value.as_str()?.trim();
    bus_types
        .iter()
        .find(|declared| !named.is_empty() && declared.name == named)
        .map(|declared| declared.members.len())
}

/// A matrix's column count, for a group declared `count_of: "columns"` (gsim-core#213): its
/// first row's length, one column for a flat array (general-mna's SISO shorthand), none for an
/// empty one. The same reading as the compiler's `Arity::MatrixCols` and the editor's
/// `resolve-ports.ts`.
fn matrix_columns(value: &serde_json::Value) -> Option<usize> {
    let rows = value.as_array()?;
    Some(match rows.first() {
        Some(serde_json::Value::Array(first)) => first.len(),
        Some(_) => 1,
        None => 0,
    })
}

/// How many ports a `count_from` value gives, the way the editor counts them
/// (`resolve-ports.ts`' `variadicCount`): a number is the count, a string one port per
/// character, an array one per entry.
///
/// `None` for anything else, and for a string that is still an expression (`{n}`), or one
/// standing in for an integer: its characters say nothing about the count it will resolve to.
fn variadic_count(value: &serde_json::Value, integral: bool) -> Option<usize> {
    match value {
        serde_json::Value::Number(n) => {
            let n = n.as_f64()?;
            (n.is_finite() && n >= 0.0).then_some(n.trunc() as usize)
        }
        serde_json::Value::String(s) if !integral && !s.contains('{') => Some(s.chars().count()),
        serde_json::Value::Array(items) => Some(items.len()),
        _ => None,
    }
}

/// Every port a [`TypeSpec`] reads for `block`, or `None` when an indexed list's length
/// cannot be read off the block.
fn spec_ports(spec: &TypeSpec, block: &crate::document::Block) -> Option<Vec<String>> {
    use super::spec::{FieldSpec, SubNode};
    let mut ports: Vec<String> = spec
        .node_ports
        .iter()
        .chain(spec.unstamped_ports)
        .chain(spec.output_ports)
        .map(|p| p.to_string())
        .collect();
    let indexed = |ports: &mut Vec<String>, prefix: &str, n: usize| {
        ports.extend((0..n).map(|i| format!("{prefix}{i}")));
    };
    if let Some(dynamic) = spec.dynamic_outputs {
        indexed(&mut ports, dynamic.prefix, dynamic.arity.count(block)?);
    }
    let mut fields: Vec<&FieldSpec> = spec.element_fields.iter().collect();
    if let Some(kind) = &spec.kind {
        fields.extend(kind.fields.iter());
    }
    while let Some(field) = fields.pop() {
        match field {
            FieldSpec::NetOrParam { port, .. }
            | FieldSpec::Ref { port, .. }
            | FieldSpec::PrevRef { port, .. }
            | FieldSpec::GateDrive { port, .. }
            | FieldSpec::OptionalRef { port, .. } => ports.push(port.to_string()),
            FieldSpec::Refs { ports: refs, .. } => ports.extend(refs.iter().map(|p| p.to_string())),
            FieldSpec::RefsIndexed { prefix, arity, .. } => {
                indexed(&mut ports, prefix, arity.count(block)?)
            }
            FieldSpec::Guarded { inner, .. } => fields.push(inner),
            _ => {}
        }
    }
    for element in spec.expansion.unwrap_or_default() {
        for node in element.nodes {
            if let SubNode::Port(port) = node {
                ports.push(port.to_string());
            }
        }
    }
    Some(ports)
}

/// [`catalog`] as JSON.
pub fn catalog_json() -> String {
    serde_json::to_string_pretty(&catalog()).expect("Catalog serialises")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn the_embedded_library_parses() {
        // Derived rather than a magic number. The bound used to be `> 200`, which was a
        // truncated-read check while the library held 240 components of which 164 compiled
        // nowhere. Since #59 it holds exactly what this engine compiles, so the size is a
        // consequence of the registry: every type a target emits, plus the universal
        // components a front end has to be *told how to draw* -- a Goto, a From, a ground,
        // both catalogue spellings of a scope, and the two subsystem boundary ports.
        //
        // Two universals are deliberately absent, which is why this is not simply
        // `REGISTRY.len()`, and the line between them and the seven is what a front end needs
        // rather than who performs the gesture. A `routing.junction` is spliced in by drawing
        // onto a conductor and is drawn as a dot by the editor's own wire renderer; a
        // `spice-subckt.boundary` is a pseudo-block this crate invents for a def's interface
        // and no front end ever sees one. Neither has anything to read out of a catalogue.
        //
        // The boundary ports are the case that drew the line (#63). They are not placed by a
        // user any more than a junction is -- grouping blocks into a subsystem synthesizes one
        // per crossing wire -- but `group-blocks.ts` builds them with
        // `createBlockFromMetadata(catalog["hierarchy.inport"])`, so it needs their ports,
        // their symbol and their `id`/`kind` params from here. Leaving them out made Ctrl+G
        // return `null` and do nothing at all. See `docs/decisions/0007`.
        //
        // `the_registry_is_not_drifting_further_from_the_library` exempts every structural
        // type for that reason; this counts the ones a catalogue has to describe.
        //
        // The three bus blocks joined the seven in #89: a `routing.bus_creator`,
        // `routing.bus_selector` and `routing.bus_assignment` are placed from a palette and
        // parametrised in an inspector, so a front end needs their ports, their pins' origin
        // and their `bus_type`/`select`/`assign` parameters from here -- while `super::bus`
        // resolves all three away before any target sees one. See
        // `docs/decisions/0011-the-bus-type.md`.
        //
        // `hierarchy.subsystem.virtual` made eleven in #88: the editor draws one, and
        // `super::hierarchy` flattens it away before any target is called.
        const DESCRIBED_UNIVERSALS: usize = 11;
        let emittable = REGISTRY.iter().filter(|s| !s.structural).count();
        assert_eq!(
            library().len(),
            emittable + DESCRIBED_UNIVERSALS,
            "the embedded library did not parse whole, or a type was added on one side only"
        );
    }

    /// Every parameter declaration in the library, as `(component id, where, param)`.
    ///
    /// Both halves, because a component declares its parameters twice: once in its own
    /// `params` for an inspector to lay out, and once per `fidelities[].params` for the tier a
    /// block is actually placed at. A guard that read one of them would leave the other free
    /// to say something else.
    fn every_param_declaration() -> Vec<(&'static str, String, &'static serde_json::Value)> {
        let mut found = Vec::new();
        for component in library() {
            if let Some(list) = component
                .presentation
                .get("params")
                .and_then(|p| p.as_array())
            {
                for param in list {
                    found.push((component.id.as_str(), "params".to_string(), param));
                }
            }
            for tier in component
                .presentation
                .get("fidelities")
                .and_then(|f| f.as_array())
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                let name = tier
                    .get("tier")
                    .and_then(|t| t.as_str())
                    .unwrap_or("<unnamed>");
                for param in tier
                    .get("params")
                    .and_then(|p| p.as_array())
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                {
                    found.push((component.id.as_str(), format!("fidelity {name}"), param));
                }
            }
        }
        found
    }

    /// A `number`'s default is spelled as a real; an `integer`'s is spelled as an integer.
    ///
    /// The declaration and the default have to say the same thing, because a Python reader of
    /// this catalogue can tell them apart and a Rust or JavaScript one cannot. 210 of the
    /// library's `number` defaults were written `0`, `5`, `-100` — so
    /// `examples/_builder.py`'s `defaults_for` handed a *Python int* to every example it
    /// generated for a parameter declared real, and the document it wrote said `"g_on": 5`
    /// for a conductance in siemens. See the module doc and
    /// GLODI-Engineering/omni-schematics#268.
    ///
    /// `serde_json` keeps the two apart in a parsed `Number`, which is why this can be asked
    /// of the embedded library rather than of the file's text.
    #[test]
    fn a_numeric_default_is_written_in_the_form_its_type_declares() {
        let mut wrong: Vec<String> = Vec::new();
        for (id, origin, param) in every_param_declaration() {
            let Some(declared) = param.get("type").and_then(|t| t.as_str()) else {
                continue; // `a_component_carries_what_a_front_end_needs_to_draw_it` requires it
            };
            let Some(default) = param.get("default") else {
                continue; // a parameter with no default has nothing to spell
            };
            let name = param
                .get("name")
                .or_else(|| param.get("id"))
                .and_then(|n| n.as_str())
                .unwrap_or("<unnamed>");
            let ok = match declared {
                "number" => default.is_f64(),
                "integer" => default.is_i64() || default.is_u64(),
                _ => true,
            };
            if !ok {
                wrong.push(format!(
                    "{id} @ {origin}: '{name}' is declared {declared} and its default is {default}"
                ));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} default(s) contradict their own declaration:\n  {}",
            wrong.len(),
            wrong.join("\n  ")
        );
    }

    /// A parameter is declared the same type wherever it is declared.
    ///
    /// A front end asks the tier first and the component's own `params` as a fallback, so the
    /// two disagreeing would make the answer depend on which one happened to be consulted —
    /// and for a real-versus-integer answer that is the difference between writing `0.0` and
    /// writing `0` into somebody's file.
    #[test]
    fn a_parameter_is_declared_one_type_everywhere_it_appears() {
        let mut seen: BTreeMap<(&str, String), &str> = BTreeMap::new();
        let mut clashes: Vec<String> = Vec::new();
        for (id, origin, param) in every_param_declaration() {
            let (Some(name), Some(declared)) = (
                param
                    .get("name")
                    .or_else(|| param.get("id"))
                    .and_then(|n| n.as_str()),
                param.get("type").and_then(|t| t.as_str()),
            ) else {
                continue;
            };
            match seen.insert((id, name.to_string()), declared) {
                Some(first) if first != declared => clashes.push(format!(
                    "{id}: '{name}' is {first} elsewhere and {declared} in {origin}"
                )),
                _ => {}
            }
        }
        assert!(
            clashes.is_empty(),
            "{} parameter(s) are declared two types:\n  {}",
            clashes.len(),
            clashes.join("\n  ")
        );
    }

    /// Every way a component's `visible_when` declarations break the grammar the module doc
    /// states, as one line each. Takes the components rather than reading [`library`] so that
    /// the guard can be shown failing on a broken copy.
    ///
    /// A parameter's condition names a parameter of its own list. A port's condition names a
    /// parameter of the list beside it: the component's `params` for its `ports`, a tier's
    /// `params` for that tier's `ports` (#296).
    fn visible_when_violations(components: &[Component]) -> Vec<String> {
        let name_of = |item: &serde_json::Value| -> Option<String> {
            item.get("name")
                .or_else(|| item.get("id"))
                .and_then(|n| n.as_str())
                .map(str::to_string)
        };
        let empty: Vec<serde_json::Value> = Vec::new();
        let mut wrong = Vec::new();
        for c in components {
            let own_params = c
                .presentation
                .get("params")
                .and_then(|p| p.as_array())
                .unwrap_or(&empty);
            // Each list a condition can be declared in: where it is, what it is ("parameter" or
            // "port"), its items, and the parameters a condition there may name.
            type Lists<'a> = Vec<(
                String,
                &'static str,
                Vec<&'a serde_json::Value>,
                &'a Vec<serde_json::Value>,
            )>;
            let mut lists: Lists = Vec::new();
            if let Some(list) = c.presentation.get("params").and_then(|p| p.as_array()) {
                lists.push((
                    "params".to_string(),
                    "parameter",
                    list.iter().collect(),
                    list,
                ));
            }
            let groups = c.presentation.get("ports");
            let own_ports: Vec<&serde_json::Value> = ["inputs", "outputs"]
                .iter()
                .filter_map(|g| {
                    groups
                        .and_then(|ports| ports.get(*g))
                        .and_then(|l| l.as_array())
                })
                .flatten()
                .collect();
            if !own_ports.is_empty() {
                lists.push(("ports".to_string(), "port", own_ports, own_params));
            }
            for tier in c
                .presentation
                .get("fidelities")
                .and_then(|f| f.as_array())
                .into_iter()
                .flatten()
            {
                let name = tier.get("tier").and_then(|t| t.as_str()).unwrap_or("?");
                let tier_params = tier
                    .get("params")
                    .and_then(|p| p.as_array())
                    .unwrap_or(&empty);
                if let Some(list) = tier.get("params").and_then(|p| p.as_array()) {
                    lists.push((
                        format!("fidelity {name}"),
                        "parameter",
                        list.iter().collect(),
                        list,
                    ));
                }
                if let Some(list) = tier.get("ports").and_then(|p| p.as_array()) {
                    lists.push((
                        format!("fidelity {name} ports"),
                        "port",
                        list.iter().collect(),
                        tier_params,
                    ));
                }
            }
            // The condition each item carries, per list, to compare the lists afterwards.
            type Seen<'a> =
                BTreeMap<(&'static str, String), Vec<(String, Option<&'a serde_json::Value>)>>;
            let mut conditions: Seen = BTreeMap::new();
            for (origin, what, items, controllers) in &lists {
                for item in items {
                    let Some(name) = name_of(item) else { continue };
                    let condition = item.get("visible_when");
                    conditions
                        .entry((what, name.clone()))
                        .or_default()
                        .push((origin.clone(), condition));
                    let Some(condition) = condition else { continue };
                    let here = if *what == "port" {
                        format!("{} @ {origin}: port '{name}'", c.id)
                    } else {
                        format!("{} @ {origin}: '{name}'", c.id)
                    };
                    let Some(terms) = condition.as_object().filter(|t| !t.is_empty()) else {
                        wrong.push(format!("{here}: visible_when is not a non-empty object"));
                        continue;
                    };
                    for (key, allowed) in terms {
                        let Some(controller) = controllers
                            .iter()
                            .find(|p| name_of(p).as_deref() == Some(key))
                        else {
                            wrong.push(format!("{here}: depends on '{key}', not declared here"));
                            continue;
                        };
                        if *what == "parameter" && key == &name {
                            wrong.push(format!("{here}: depends on itself"));
                        }
                        if controller.get("type").and_then(|t| t.as_str()) != Some("enum") {
                            wrong.push(format!("{here}: depends on '{key}', which is not an enum"));
                        }
                        if controller.get("visible_when").is_some() {
                            wrong.push(format!(
                                "{here}: depends on '{key}', which is itself conditional"
                            ));
                        }
                        let choices: Vec<&str> = controller
                            .get("choices")
                            .and_then(|c| c.as_array())
                            .into_iter()
                            .flatten()
                            .filter_map(|v| v.as_str())
                            .collect();
                        let Some(values) = allowed.as_array().filter(|v| !v.is_empty()) else {
                            wrong.push(format!("{here}: '{key}' lists no values"));
                            continue;
                        };
                        let mut seen = Vec::new();
                        for value in values {
                            match value.as_str() {
                                Some(v) if !choices.contains(&v) => wrong.push(format!(
                                    "{here}: '{key}' has no choice '{v}' (it has {choices:?})"
                                )),
                                Some(v) if seen.contains(&v) => {
                                    wrong.push(format!("{here}: '{key}' lists '{v}' twice"))
                                }
                                Some(v) => seen.push(v),
                                None => wrong.push(format!("{here}: '{key}' lists {value}")),
                            }
                        }
                    }
                }
            }
            for ((what, name), found) in conditions {
                let (first_origin, first) = &found[0];
                let label = if what == "port" {
                    format!("port '{name}'")
                } else {
                    format!("'{name}'")
                };
                for (origin, condition) in &found[1..] {
                    if condition != first {
                        wrong.push(format!(
                            "{}: {label} is visible_when {first:?} in {first_origin} and \
                             {condition:?} in {origin}",
                            c.id
                        ));
                    }
                }
            }
        }
        wrong
    }

    /// Every `visible_when` follows the grammar in the module doc, and says the same thing in a
    /// component's own `params` and in each of its tiers (#186).
    #[test]
    fn a_visibility_condition_names_choices_its_component_offers() {
        let wrong = visible_when_violations(library());
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The guard catches the two mistakes a hand edit makes: a choice spelled wrong, and a
    /// condition changed in one list and not the other.
    #[test]
    fn a_misspelled_or_one_sided_visibility_condition_is_caught() {
        let mut components: Vec<Component> = library().to_vec();
        let pid = components
            .iter_mut()
            .find(|c| c.id == "control.pid")
            .expect("the library has a PID");
        let ki = pid.presentation["params"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|p| p["name"] == "ki")
            .expect("a PID declares ki");
        ki["visible_when"]["form"] = serde_json::json!(["paralel"]);
        let wrong = visible_when_violations(&components);
        assert!(
            wrong.iter().any(
                |w| w.starts_with("control.pid @ params: 'ki': 'form' has no choice 'paralel'")
            ),
            "{wrong:?}"
        );
        assert!(
            wrong
                .iter()
                .any(|w| w.starts_with("control.pid: 'ki' is visible_when")),
            "{wrong:?}"
        );
    }

    /// A port's condition is held to the same grammar, against the parameters beside it, and
    /// says the same in the component's `ports` and in each tier's (#296).
    #[test]
    fn a_ports_visibility_condition_is_held_like_a_parameters() {
        let mut components: Vec<Component> = library().to_vec();
        let pid = components
            .iter_mut()
            .find(|c| c.id == "control.pid")
            .expect("the library has a PID");
        let hi = pid.presentation["ports"]["inputs"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|p| p["id"] == "clamp_hi")
            .expect("a PID declares the clamp_hi pin");
        hi["visible_when"]["clamp"] = serde_json::json!(["signl"]);
        let wrong = visible_when_violations(&components);
        assert!(
            wrong.iter().any(|w| w.starts_with(
                "control.pid @ ports: port 'clamp_hi': 'clamp' has no choice 'signl'"
            )),
            "{wrong:?}"
        );
        assert!(
            wrong
                .iter()
                .any(|w| w.starts_with("control.pid: port 'clamp_hi' is visible_when")),
            "{wrong:?}"
        );

        let mut components: Vec<Component> = library().to_vec();
        let pid = components
            .iter_mut()
            .find(|c| c.id == "control.pid")
            .expect("the library has a PID");
        let lo = pid.presentation["ports"]["inputs"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|p| p["id"] == "clamp_lo")
            .expect("a PID declares the clamp_lo pin");
        lo["visible_when"] = serde_json::json!({"mode": ["signal"]});
        let wrong = visible_when_violations(&components);
        assert!(
            wrong.iter().any(|w| w
                == "control.pid @ ports: port 'clamp_lo': depends on 'mode', not declared here"),
            "a port condition naming a parameter the component lacks is caught: {wrong:?}"
        );
    }

    #[test]
    fn every_compiles_to_names_a_real_registry_type() {
        // The drift guard. A component pointing at a type the registry does not have would
        // report itself compilable-looking in the file and fail at compile time instead, which
        // is the exact failure mode this module exists to remove.
        let dangling: Vec<_> = library()
            .iter()
            .filter_map(|c| c.compiles_to.as_deref().map(|t| (c.id.as_str(), t)))
            .filter(|(_, t)| spec_for(t).is_none())
            .collect();
        assert!(dangling.is_empty(), "no such registry type: {dangling:?}");
    }

    /// Every way a fidelity tier's port can disagree with where its component draws it.
    ///
    /// A component declares its ports twice: at component level, which the editor draws from,
    /// and per fidelity tier (`fidelities[].ports`), which the fidelity-swap UI reads. The two
    /// levels agreed only because every edit so far moved both -- #83 nearly shipped component
    /// offsets moved with a tier left at the old value (#93). A tier may leave the offset out
    /// (the two-pin passives' `behavioral` and `spice` tiers do); one it declares is the
    /// component's, on the component's side.
    ///
    /// Whether an offset clears its face's corners is not checked here: the bbox it is measured
    /// against is the front end's since decision 0010, and so is that rule, in omni-schematics'
    /// `the-editor-owns-what-it-draws.test.ts` and `gen-engine-catalog.mjs` (#223). A tier
    /// offset is held to its component's above, so the component's corner check covers it.
    fn tier_offset_disagreements(components: &[Component]) -> Vec<String> {
        let mut wrong = Vec::new();
        for c in components {
            let at_component = |id: &str| {
                ["inputs", "outputs"].iter().find_map(|group| {
                    c.presentation
                        .get("ports")?
                        .get(*group)?
                        .as_array()?
                        .iter()
                        .find(|p| p.get("id").and_then(|v| v.as_str()) == Some(id))
                })
            };
            let tiers = c
                .presentation
                .get("fidelities")
                .and_then(|f| f.as_array())
                .into_iter()
                .flatten();
            for tier in tiers {
                let name = tier.get("tier").and_then(|v| v.as_str()).unwrap_or("?");
                let ports = tier
                    .get("ports")
                    .and_then(|p| p.as_array())
                    .into_iter()
                    .flatten();
                for port in ports {
                    let Some(offset) = port.get("offset").and_then(|v| v.as_f64()) else {
                        continue;
                    };
                    let id = port
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("<unnamed>");
                    let here = format!("{} tier '{name}' port '{id}'", c.id);
                    let own = at_component(id);
                    let side = port.get("side").and_then(|v| v.as_str());
                    if let Some(own) = own {
                        let theirs = own.get("offset").and_then(|v| v.as_f64());
                        if theirs != Some(offset) {
                            wrong.push(format!(
                                "{here}: offset {offset}, the component draws it at {theirs:?}"
                            ));
                        }
                        let their_side = own.get("side").and_then(|v| v.as_str());
                        if side.is_some() && side != their_side {
                            wrong.push(format!(
                                "{here}: side {side:?}, the component draws it on {their_side:?}"
                            ));
                        }
                    }
                }
            }
        }
        wrong
    }

    #[test]
    fn a_tier_port_offset_is_its_components() {
        let wrong = tier_offset_disagreements(library());
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The guard is only worth having if it catches #83's near miss: a component-level offset
    /// moved and its tier's left behind.
    #[test]
    fn moving_a_component_offset_without_its_tier_is_caught() {
        let mut components: Vec<Component> = library().to_vec();
        let resistor = components
            .iter_mut()
            .find(|c| c.id == "passive.resistor")
            .expect("the library has a resistor");
        resistor.presentation["ports"]["inputs"][0]["offset"] = serde_json::json!(25);
        let wrong = tier_offset_disagreements(&components);
        assert!(
            wrong
                .iter()
                .any(|w| w.starts_with("passive.resistor tier 'ideal' port 'p': offset 20")),
            "{wrong:?}"
        );
    }

    /// A bus block's pins come from where decision 0011 says they come from.
    ///
    /// Two ordinary variadic groups — `count_from` a parameter of the block, a selector's
    /// `select` and an assignment's `assign` — and, for the creator, **none at all**.
    ///
    /// A `routing.bus_creator` has one input pin per member of the **declared type**, and
    /// answer 4 of that record forbids the block from declaring the membership itself. The
    /// editor's own contract (`block-metadata.schema.json`'s `variadic_inputs`, which the
    /// catalogue is validated against in CI) requires `count_from` to name a parameter of the
    /// block, so there is no honest value to put there: `count_from: "bus_type"` would draw one
    /// pin per *character* of the type's name. The group is therefore absent, and the creator's
    /// pins are a gap on the **editor** side — the follow-up issue decision 0011 records.
    ///
    /// Gated rather than written in prose because the absence looks like an oversight, and the
    /// obvious repair is the one thing that must not be done.
    #[test]
    fn a_bus_components_pins_come_from_what_decision_0011_says() {
        let group_of = |id: &str, group: &str| -> &'static serde_json::Value {
            find_component(id)
                .unwrap_or_else(|| panic!("{id} is in the library"))
                .presentation
                .get("ports")
                .and_then(|ports| ports.get(group))
                .unwrap_or_else(|| panic!("{id} declares no {group}"))
        };
        let params_of = |id: &str| -> Vec<String> {
            find_component(id)
                .unwrap_or_else(|| panic!("{id} is in the library"))
                .presentation
                .get("params")
                .and_then(|p| p.as_array())
                .map(|list| {
                    list.iter()
                        .filter_map(|p| p.get("name")?.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };

        for id in [
            "routing.bus_creator",
            "routing.bus_selector",
            "routing.bus_assignment",
        ] {
            assert!(
                params_of(id).contains(&"bus_type".to_string()),
                "{id} must carry the parameter that names its declared type"
            );
        }

        let creator_ports = find_component("routing.bus_creator")
            .expect("the creator is in the library")
            .presentation
            .get("ports")
            .expect("it declares ports");
        // A creator's pin count is the declared type's member count, which no parameter of
        // the block may carry (decision 0011, answer 4). Until omni-schematics#454 the contract
        // could only count the block's own parameter, and `count_from: "bus_type"` would have
        // drawn a pin per character of the type's name, so this asserted the group *absent*.
        // `count_of: "bus_members"` says what is counted, and the group is now required, so the
        // declaration cannot quietly disappear (gsim-core#226).
        let group = creator_ports
            .get("variadic_inputs")
            .expect("the creator declares one input per member of its bus type");
        assert_eq!(group["count_from"], "bus_type", "{group}");
        assert_eq!(group["count_of"], "bus_members", "{group}");
        assert_eq!(group["template"]["id"], "in", "{group}");
        assert!(
            creator_ports
                .get("outputs")
                .and_then(|outputs| outputs.as_array())
                .is_some_and(|outputs| outputs.len() == 1),
            "the creator declares exactly one port a catalogue can describe: the bundle"
        );

        for (id, group, param) in [
            ("routing.bus_selector", "variadic_outputs", "select"),
            ("routing.bus_assignment", "variadic_inputs", "assign"),
        ] {
            assert_eq!(
                group_of(id, group)
                    .get("count_from")
                    .and_then(|v| v.as_str()),
                Some(param),
                "{id}'s pins are one per entry of its own '{param}' list"
            );
            assert!(
                params_of(id).contains(&param.to_string()),
                "{id} must declare the '{param}' list its pins are counted from"
            );
        }
    }

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<_> = library().iter().map(|c| c.id.as_str()).collect();
        let before = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), before, "duplicate component ids");
    }

    #[test]
    fn a_component_carries_what_a_front_end_needs_to_draw_it() {
        let r = library()
            .iter()
            .find(|c| c.id == "passive.resistor")
            .expect("the resistor is in the library");
        // Half of what this used to assert moved out with decision 0010: the label and the
        // symbol are the front end's, and `omni-schematics`' `the-editor-owns-what-it-draws`
        // asserts every placeable component has a label. What is left is this crate's half --
        // the registry spelling, and the ports and parameters a front end needs to ask for it.
        assert_eq!(r.compiles_to.as_deref(), Some("passive.resistor"));
        for key in ["ports", "params"] {
            assert!(
                r.presentation.contains_key(key),
                "the resistor has no {key} to draw from"
            );
        }
    }

    /// Every node port a `TypeSpec` asks for is a port the component actually declares.
    ///
    /// This is the guard the `p1`/`p2` versus `p`/`n` split got through (#27, #4): the library
    /// said a resistor's pins are `p` and `n`, `TWO_PIN` in `compile::spec` said `p1` and `p2`,
    /// and nothing compared the two — so a sheet wired as the palette invited failed with
    /// `floating-port: port 'R1.p1' needs a node`, naming a port the sheet never used. The type
    /// lists are guarded in both directions above; this is the level below them, the port names
    /// inside one component.
    ///
    /// Checked against the component's own `ports` and against **every fidelity tier's** ports,
    /// because a tier carries its own port list and is what a placed block is an instance of.
    #[test]
    fn every_node_port_a_spec_requires_is_declared_by_its_component() {
        fn port_ids(value: Option<&serde_json::Value>) -> Vec<String> {
            let mut ids = Vec::new();
            match value {
                // Component level: grouped by direction, `{"inputs": [...], "outputs": [...]}`.
                Some(serde_json::Value::Object(groups)) => {
                    for group in groups.values() {
                        if let Some(list) = group.as_array() {
                            ids.extend(
                                list.iter()
                                    .filter_map(|p| p.get("id")?.as_str().map(str::to_string)),
                            );
                        }
                    }
                }
                // Tier level: one flat list.
                Some(serde_json::Value::Array(list)) => ids.extend(
                    list.iter()
                        .filter_map(|p| p.get("id")?.as_str().map(str::to_string)),
                ),
                _ => {}
            }
            ids
        }

        let mut missing: Vec<String> = Vec::new();
        for component in library() {
            let Some(type_name) = component.compiles_to.as_deref() else {
                continue;
            };
            let Some(spec) = crate::compile::lookup(type_name) else {
                continue; // guarded by `every_compiles_to_names_a_real_registry_type`
            };
            if spec.node_ports.is_empty() {
                continue;
            }

            let declared = port_ids(component.presentation.get("ports"));
            for wanted in spec.node_ports {
                if !declared.iter().any(|d| d == wanted) {
                    missing.push(format!(
                        "{}: spec wants node port '{}', component declares [{}]",
                        component.id,
                        wanted,
                        declared.join(", ")
                    ));
                }
            }

            if let Some(tiers) = component
                .presentation
                .get("fidelities")
                .and_then(|f| f.as_array())
            {
                for tier in tiers {
                    let name = tier
                        .get("tier")
                        .and_then(|t| t.as_str())
                        .unwrap_or("<unnamed>");
                    let at_tier = port_ids(tier.get("ports"));
                    if at_tier.is_empty() {
                        continue;
                    }
                    for wanted in spec.node_ports {
                        if !at_tier.iter().any(|d| d == wanted) {
                            missing.push(format!(
                                "{} @ {}: spec wants node port '{}', tier declares [{}]",
                                component.id,
                                name,
                                wanted,
                                at_tier.join(", ")
                            ));
                        }
                    }
                }
            }
        }

        assert!(
            missing.is_empty(),
            "{} component/port disagreements:\n  {}",
            missing.len(),
            missing.join("\n  ")
        );
    }

    /// Every parameter the registry **requires** is offered by the tier a user actually gets.
    ///
    /// The level below the port guard above, and the other half of #15. Two of its four items
    /// were this: `control.pid` required `n`, `clamp_lo` and `clamp_hi` while the `ideal` tier
    /// offered `anti_windup`, and `control.sum`'s `signs` was a string where the emitter read
    /// an array. A block dropped from the palette with its own defaults untouched then failed
    /// at Run with `missing-param` or `indexed-ref-arity`, naming something the user never
    /// chose.
    ///
    /// Only `kind=` card fields are checked, because that is where a required parameter is
    /// declared per type; an element card's value comes from [`ElementTail`], whose own
    /// parameter is checked by the compile sweep in
    /// `tests/library_compiles_at_every_tier.rs`.
    #[test]
    fn every_required_parameter_is_offered_by_every_tier() {
        fn required_params(spec: &crate::compile::TypeSpec) -> Vec<&'static str> {
            let Some(kind) = spec.kind.as_ref() else {
                return Vec::new();
            };
            kind.fields
                .iter()
                .filter_map(|f| match f {
                    crate::compile::spec::FieldSpec::Param {
                        param,
                        required: true,
                        ..
                    }
                    | crate::compile::spec::FieldSpec::ParamList {
                        param,
                        required: true,
                        ..
                    } => Some(*param),
                    _ => None,
                })
                .collect()
        }

        let mut missing: Vec<String> = Vec::new();
        for component in library() {
            let Some(type_name) = component.compiles_to.as_deref() else {
                continue;
            };
            let Some(spec) = crate::compile::lookup(type_name) else {
                continue;
            };
            let wanted = required_params(spec);
            if wanted.is_empty() {
                continue;
            }

            let Some(tiers) = component
                .presentation
                .get("fidelities")
                .and_then(|f| f.as_array())
            else {
                continue;
            };
            for tier in tiers {
                let name = tier
                    .get("tier")
                    .and_then(|t| t.as_str())
                    .unwrap_or("<unnamed>");
                let offered: Vec<String> = tier
                    .get("params")
                    .and_then(|p| p.as_array())
                    .map(|list| {
                        list.iter()
                            .filter_map(|p| p.get("id")?.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                for want in &wanted {
                    if !offered.iter().any(|o| o == want) {
                        missing.push(format!(
                            "{} @ {}: emitter requires '{}', tier offers [{}]",
                            component.id,
                            name,
                            want,
                            offered.join(", ")
                        ));
                    }
                }
            }
        }

        assert!(
            missing.is_empty(),
            "{} required parameters a tier does not offer:\n  {}",
            missing.len(),
            missing.join("\n  ")
        );
    }

    #[test]
    fn compilable_is_derived_from_the_registry_not_stored() {
        // Asserted as the derivation itself rather than by example: for every component,
        // `compilable` is exactly whether `spec::lookup` finds a `TypeSpec`. Nothing is read
        // from the data file, so the flag cannot disagree with what the compiler will do.
        //
        // This used to be pinned with a resistor (compilable) and a MOSFET (not), the MOSFET
        // standing for "in the library, honestly marked unsupported". Since #59 the library
        // holds only what this engine compiles, so no such component exists to point at --
        // `every_component_resolves_under_its_own_id` is now what catches an entry the
        // registry does not back.
        for entry in &catalog().components {
            let id = &entry.component.id;
            assert_eq!(
                entry.compilable,
                crate::compile::spec::lookup(id).is_some(),
                "{id}: the catalogue's `compilable` disagrees with `spec::lookup`"
            );
        }
    }

    /// Registry types no component points at — compilable by the engine, unreachable from a
    /// palette. Printed by the test below so the list is visible rather than implied.
    fn registry_types_without_a_component() -> Vec<&'static str> {
        let reachable: Vec<&str> = library()
            .iter()
            .filter_map(|c| c.compiles_to.as_deref())
            .collect();
        let mut orphans: Vec<&str> = REGISTRY
            .iter()
            .filter(|s| !s.structural)
            .map(|s| s.type_name)
            .filter(|t| !reachable.contains(t))
            .collect();
        orphans.sort_unstable();
        orphans
    }

    #[test]
    fn the_registry_is_not_drifting_further_from_the_library() {
        // Both directions matter. The library naming a type the registry lacks is caught
        // above; this is the other way round — a type this engine can compile that no
        // component can place, so a user cannot reach it from a schematic at all.
        //
        // Zero, and it stays zero: adding a registry type without a component to place it
        // puts the two descriptions back out of step, which is what the single library was
        // for. A type the engine can compile and no palette can reach is not reachable by a
        // user at all.
        let orphans = registry_types_without_a_component();
        assert!(
            orphans.is_empty(),
            "{} registry types have no component to place them:\n  {}",
            orphans.len(),
            orphans.join("\n  ")
        );
    }

    /// Every component resolves under **its own id** -- the name a saved document carries.
    ///
    /// Not the same question as the guard above, which walks the other direction through
    /// `compiles_to`. `compiles_to` is a *claim* in the data file; `spec::lookup` is what the
    /// compiler runs, and it resolves an unknown spelling by finding the component and then
    /// matching `component.id` against the registry. The two disagreed, and nothing said so:
    ///
    /// ```text
    /// lookup=false  find_component.id=Some("physical-electrical.passive.transformer")
    /// lookup=true   find_component.id=None   <- physical_electrical.passive.transformer
    /// ```
    ///
    /// The library spelled the transformer and the mutual inductor with a **hyphen** and the
    /// registry with an **underscore**, so each was split into two unreachable halves: the
    /// drawable name failed `UnknownType`, and the compilable name had no component to place
    /// it. Both carried `compiles_to` pointing at the registry's spelling, so the guard above
    /// was satisfied the entire time and two components were unusable in either direction.
    ///
    /// This is the guard that makes "the library is exactly what this engine compiles" true
    /// under the resolver a document actually goes through, rather than under a field that
    /// only promises it.
    #[test]
    fn every_component_resolves_under_its_own_id() {
        let mut unresolvable: Vec<&str> = library()
            .iter()
            .filter(|c| crate::compile::spec::lookup(&c.id).is_none())
            .map(|c| c.id.as_str())
            .collect();
        unresolvable.sort_unstable();
        assert!(
            unresolvable.is_empty(),
            "{} components cannot be compiled under the name a document saves:\n  {}",
            unresolvable.len(),
            unresolvable.join("\n  ")
        );
    }

    /// Every component resolves under its **`name`** -- the type string a front end places.
    ///
    /// The sibling of `every_component_resolves_under_its_own_id`, one field across. That guard
    /// was written for the transformer, whose library spelling and registry spelling disagreed
    /// by one character, and it asks about `id`. A front end does not place by `id`:
    /// `omni-schematics`' `library/insert.ts` builds a block with `type: metadata.name`, and
    /// `loadCatalog` keys the palette by `name`, `type` and every alias -- so a component whose
    /// `name` resolves nowhere inserts happily and leaves a block nothing downstream can
    /// compile.
    ///
    /// Two did. `signal-flow.sink.scope` and `signal-flow.source.step` are the only entries
    /// whose `name` differs from their `id` (underscored where the id is hyphenated), and the
    /// underscored spelling was in none of the three fields `find_component` matches. Measured
    /// on a 0.6.2 wheel rather than reasoned about:
    ///
    /// ```text
    /// signal-flow.sink.scope     OK
    /// signal_flow.sink.scope     FAIL unknown-type: block 'x1' has type
    ///                                 'signal_flow.sink.scope', which no netlist emitter knows
    /// ```
    ///
    /// Fixed by making each `name` an alias of its own component, which is what an alias is for:
    /// a spelling a saved sheet carries. The alternative -- renaming `name` to match `id` --
    /// would orphan every sheet already saved with the underscored type.
    #[test]
    fn every_component_resolves_under_the_name_a_front_end_places_it_by() {
        let mut unresolvable: Vec<&str> = library()
            .iter()
            .filter(|c| crate::compile::spec::lookup(&c.name).is_none())
            .map(|c| c.name.as_str())
            .collect();
        unresolvable.sort_unstable();
        assert!(
            unresolvable.is_empty(),
            "{} component name(s) cannot be compiled, so placing one from a palette leaves a \
             block that fails at Run naming a type the user never typed:\n  {}",
            unresolvable.len(),
            unresolvable.join("\n  ")
        );
    }

    #[test]
    fn a_sheet_saved_under_the_old_spelling_still_finds_its_component() {
        // The library used to describe many components twice -- once under the engine's name
        // and once under the front end's -- with the same ports, symbol and parameters. The
        // duplicates were merged under the engine's name, which is only safe because every
        // spelling the other entry answered to became an alias. Documents on disk carry those
        // spellings, so this is the test that stops the merge from orphaning saved work.
        for old_name in [
            "physical-electrical.passive.resistor",
            "physical_electrical.passive.resistor",
            "resistor",
            "R",
        ] {
            let found =
                find_component(old_name).unwrap_or_else(|| panic!("nothing answers to {old_name}"));
            assert_eq!(
                found.id, "passive.resistor",
                "{old_name} resolved elsewhere"
            );
        }
        assert_eq!(
            find_component("passive.resistor").map(|c| c.id.as_str()),
            Some("passive.resistor")
        );
        assert!(find_component("no.such.component").is_none());
    }

    // `a_main_parameter_names_one_of_the_components_own_parameters` was here. `main_param` left
    // this crate with the other five display fields in #115, so the rule's loop found no
    // `main_param` on any of the 78 components, skipped every one of them and reported success
    // -- a fifth gate passing while checking nothing. It is `omni-schematics`'
    // `the-editor-owns-what-it-draws.test.ts` now, where the field it is about lives, and the
    // parameter it names still comes from here: a cross-catalogue assertion that neither side
    // could make alone, which is what gsim-core#110 asserts in both directions.

    #[test]
    fn the_catalog_covers_the_components_a_schematic_actually_uses() {
        let catalog = catalog();
        let compilable = catalog.components.iter().filter(|c| c.compilable).count();
        assert!(
            compilable >= 26,
            "only {compilable} components can be compiled"
        );
    }

    // `no_two_components_share_a_label` was here. It is `omni-schematics`'
    // `the-editor-owns-what-it-draws.test.ts` now, moved with the labels it is about --
    // including its finding, that two pairs shared one and the real-VS-Code sweep clicking all
    // 68 palette entries is what found them rather than reading the data.

    // --- `port_sigs`: a signal port says what it carries, or nothing says it ----------------
    //
    // `port_sigs` is a per-port *dimension* signature that nothing in the compiler reads: it is
    // data this library carries on a front end's behalf, like a symbol or a label, and the
    // editor's signal-dimension overlay (FE-65) derives a wire's width from it. The overlay
    // needs a signature on **every** block along a path, so one missing entry silences the
    // whole sheet -- which is what 45 missing entries did (#64).
    //
    // The closed vocabulary and the well-formedness rules are `super::port_sig`'s; these two
    // guards hold every component in the library to them. What makes this worth a guard rather
    // than a bulk fill: a *wrong* signature is worse than a missing one. A missing one draws
    // nothing; a wrong one draws a width the engine never produces, confidently, which is this
    // project's recurring failure mode.

    /// Signal ports that deliberately carry **no** signature, with the reason.
    ///
    /// Not a to-do list. Each of these is a width this engine really has and the signature
    /// language really cannot name, so the honest entry is the absent one: the overlay then
    /// draws nothing for that wire instead of drawing a number that is wrong.
    ///
    /// * `hierarchy.inport`, `hierarchy.outport` -- their single port declares
    ///   `domain_from: "kind"`, so the author picks the domain from five choices and the port
    ///   may not be a signal port at all. A dimension is a signal-domain concept; declaring one
    ///   for a port that may be `physical-electrical` would be declaring it for a port that has
    ///   none.
    /// * `routing.from` -- a From's width is whatever its matched `routing.goto` was handed, and
    ///   the pairing is by the `tag` parameter's *value*, across blocks. No signature can name
    ///   another block's port.
    ///
    /// `control.state_space` and `control.discrete_state_space` were here until #96 gave the
    /// language `rows(<param>)`; they now declare `out0: rows(c)`.
    ///
    /// Not in this list, and deliberately out of the guard's scope: `ideal.switch`'s `g` gate
    /// port, the one signal port on a `physical-electrical` component. The overlay skips a
    /// block whose paradigm is not `signal-flow` before it ever looks at a port, so a signature
    /// there could not be read by the one consumer this field exists for.
    const NO_SIGNATURE_IS_THE_HONEST_ANSWER: &[&str] =
        &["hierarchy.inport", "hierarchy.outport", "routing.from"];

    /// Components whose ports a dimension signature is meaningful for: the signal-domain ones,
    /// and the two `mixed` converters, which have a signal port on one side.
    fn signal_domain_components() -> Vec<&'static Component> {
        library()
            .iter()
            .filter(|c| matches!(c.domain.as_deref(), Some("signal") | Some("mixed")))
            .collect()
    }

    #[test]
    fn every_signal_port_declares_a_dimension_signature() {
        let missing: Vec<String> = signal_domain_components()
            .into_iter()
            .filter(|c| !NO_SIGNATURE_IS_THE_HONEST_ANSWER.contains(&c.id.as_str()))
            .flat_map(crate::compile::port_sig::uncovered_ports)
            .collect();
        assert!(
            missing.is_empty(),
            "{} signal port(s) carry no dimension signature, so the editor's FE-65 overlay \
             resolves nothing for any sheet they appear on (#64). Give each one a signature, or \
             add the component to `NO_SIGNATURE_IS_THE_HONEST_ANSWER` with the reason:\n  {}",
            missing.len(),
            missing.join("\n  ")
        );
    }

    #[test]
    fn the_components_without_a_signature_still_have_none() {
        // The list above is a claim about the data; one that gained a signature leaves it.
        for id in NO_SIGNATURE_IS_THE_HONEST_ANSWER {
            let component = find_component(id).unwrap_or_else(|| panic!("{id} is gone"));
            assert!(
                !component.presentation.contains_key("port_sigs"),
                "{id} declares `port_sigs` now; take it out of NO_SIGNATURE_IS_THE_HONEST_ANSWER"
            );
        }
    }

    #[test]
    fn a_declared_signature_is_well_formed_against_the_ports_it_names() {
        // The other half, and the one a bulk fill would have failed: a signature naming a port
        // or a parameter that is not there resolves to nothing at best, and to a width the
        // engine never produces at worst.
        let wrong: Vec<String> = signal_domain_components()
            .into_iter()
            .flat_map(crate::compile::port_sig::problems)
            .collect();
        assert!(
            wrong.is_empty(),
            "{} malformed port signature(s):\n  {}",
            wrong.len(),
            wrong.join("\n  ")
        );
    }

    /// A block of `type_name` at `fidelity`, carrying `params` and, when given, `subckt_ref`.
    fn placed(
        type_name: &str,
        fidelity: &str,
        params: serde_json::Value,
        subckt_ref: Option<&str>,
    ) -> crate::document::Block {
        serde_json::from_value(serde_json::json!({
            "id": "B1", "type": type_name, "paradigm": "signal-flow", "domain": "signal",
            "fidelity": fidelity, "position": [0, 0], "params": params,
            "subckt_ref": subckt_ref,
        }))
        .expect("a minimal block deserialises")
    }

    #[test]
    fn block_ports_leaves_what_it_cannot_decide_unchecked() {
        // gsim-core#205: each of these is unchecked on purpose. Refusing a wire on them would
        // need a declaration the library does not hold, so `None` is the honest answer.
        let none = serde_json::json!({});
        let cases = [
            // Its ports are its definition's.
            placed("passive.resistor", "ideal", none.clone(), Some("rpart")),
            // Not described by the library at all.
            placed("routing.junction", "ideal", none.clone(), None),
            placed("spice-subckt.boundary", "ideal", none.clone(), None),
            placed("no.such.type", "ideal", none.clone(), None),
            // One pin per member of a bus type the document declares.
            placed("routing.bus_creator", "n_a", none, None),
            // A count that is still an expression: how many ports, the solver decides.
            placed(
                "control.sum",
                "ideal",
                serde_json::json!({"signs": "{s}"}),
                None,
            ),
            placed(
                "control.product",
                "ideal",
                serde_json::json!({"n_inputs": "{n}"}),
                None,
            ),
            placed(
                "logic.gate",
                "ideal",
                serde_json::json!({"op": "and", "n_operands": "{n}"}),
                None,
            ),
        ];
        for block in &cases {
            assert_eq!(block_ports(block), None, "{} is decided", block.r#type);
        }
        assert_eq!(DOCUMENT_DECLARED_PORTS, ["routing.bus_creator"]);
    }

    #[test]
    fn the_document_declared_ports_are_the_bus_member_groups() {
        let counted_by_members: Vec<&str> = library()
            .iter()
            .filter(|c| {
                c.presentation
                    .get("ports")
                    .and_then(|p| p.get("variadic_inputs"))
                    .and_then(|g| g.get("count_of"))
                    .and_then(|v| v.as_str())
                    == Some("bus_members")
            })
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(counted_by_members, DOCUMENT_DECLARED_PORTS);
    }

    #[test]
    fn block_ports_reads_the_block_as_configured() {
        let ports = |t: &str, params: serde_json::Value| {
            block_ports(&placed(t, "ideal", params, None)).expect("decidable")
        };
        assert_eq!(ports("passive.resistor", serde_json::json!({})), ["p", "n"]);
        assert_eq!(ports("routing.ground", serde_json::json!({})), ["gnd"]);
        // A variadic group counts from its parameter.
        assert_eq!(
            ports("control.sum", serde_json::json!({"signs": "+-+"})),
            ["in0", "in1", "in2", "out"]
        );
        assert_eq!(
            ports("control.product", serde_json::json!({"n_inputs": 2})),
            ["in0", "in1", "out"]
        );
        // A gate's inputs are a variadic group counted by `n_operands` since #210.
        assert_eq!(
            ports(
                "logic.gate",
                serde_json::json!({"op": "and", "n_operands": 4})
            ),
            ["in0", "in1", "in2", "in3", "out"]
        );
        // A state-space block takes one input per column of `b`, declared as a group counted
        // by columns since #213, so `in1` ranks as an input. A flat `b` is one column.
        assert_eq!(
            ports(
                "control.state_space",
                serde_json::json!({"a": [[0, 0], [0, 0]], "b": [[1, 0, 0], [0, 1, 0]], "c": [[1, 0]]})
            ),
            ["in0", "in1", "in2", "out0"]
        );
        assert_eq!(
            ports(
                "control.discrete_state_space",
                serde_json::json!({"a": [[0, 0], [0, 0]], "b": [1, 0], "c": [[1, 0]]})
            ),
            ["in0", "out0"]
        );
    }

    #[test]
    fn a_tier_decides_its_own_ports_and_an_undeclared_tier_takes_every_one() {
        // No component in the library has tiers that disagree about ports today, so this one
        // is made up: a two-terminal part whose `sensed` tier adds a sense pin.
        let component: Component = serde_json::from_value(serde_json::json!({
            "id": "test.tiered", "name": "test.tiered",
            "ports": {
                "inputs": [{"id": "p"}],
                "outputs": [{"id": "n"}]
            },
            "fidelities": [
                {"tier": "ideal", "ports": [
                    {"id": "p", "direction": "in"}, {"id": "n", "direction": "out"}
                ]},
                {"tier": "sensed", "ports": [
                    {"id": "p", "direction": "in"}, {"id": "s", "direction": "out"},
                    {"id": "n", "direction": "out"}
                ]}
            ]
        }))
        .unwrap();
        let at = |tier: &str| {
            component_ports(
                &component,
                &placed("test.tiered", tier, serde_json::json!({}), None),
                None,
            )
        };
        assert_eq!(at("ideal").unwrap(), ["p", "n"]);
        assert_eq!(at("sensed").unwrap(), ["p", "s", "n"]);
        assert_eq!(at("nonesuch").unwrap(), ["p", "n", "s"]);
    }

    #[test]
    fn every_indexed_port_list_the_compiler_reads_is_declared_as_a_variadic_group() {
        // gsim-core#210. The editor draws a component's ports from this library
        // (`resolve-ports.ts`), so an `in0..in{n-1}` list the compiler reads has to be a
        // variadic group here, counted by the same parameter, or the editor draws too few
        // pins and refuses a wire to the rest. `logic.gate` was declared with a fixed
        // `in0`/`in1` while the compiler read `n_operands` of them.
        use super::super::spec::{Arity, FieldSpec};
        let mut wrong = Vec::new();
        for spec in REGISTRY {
            let mut lists: Vec<(&str, &str, Arity)> = Vec::new();
            if let Some(dynamic) = spec.dynamic_outputs {
                lists.push(("variadic_outputs", dynamic.prefix, dynamic.arity));
            }
            let mut fields: Vec<&FieldSpec> = spec.element_fields.iter().collect();
            if let Some(kind) = &spec.kind {
                fields.extend(kind.fields.iter());
            }
            while let Some(field) = fields.pop() {
                match field {
                    FieldSpec::RefsIndexed { prefix, arity, .. } => {
                        lists.push(("variadic_inputs", prefix, *arity))
                    }
                    FieldSpec::Guarded { inner, .. } => fields.push(inner),
                    _ => {}
                }
            }
            if lists.is_empty() {
                continue;
            }
            let Some(component) = find_component(spec.type_name) else {
                continue;
            };
            for (group, prefix, arity) in lists {
                let param = arity.param();
                // What the compiler counts, in the contract's words: a matrix's columns, or a
                // parameter's entries (the default, so it may be left out).
                let want_of = matches!(arity, Arity::MatrixCols(_)).then_some("columns");
                let declared = component
                    .presentation
                    .get("ports")
                    .and_then(|p| p.get(group))
                    .filter(|g| !g.is_null());
                let template = declared
                    .and_then(|g| g.get("template"))
                    .and_then(|t| t.get("id"))
                    .and_then(|v| v.as_str());
                let count_from = declared
                    .and_then(|g| g.get("count_from"))
                    .and_then(|v| v.as_str());
                let count_of = declared
                    .and_then(|g| g.get("count_of"))
                    .and_then(|v| v.as_str())
                    .filter(|of| *of != "entries");
                if template != Some(prefix) || count_from != Some(param) || count_of != want_of {
                    wrong.push(format!(
                        "{}: the compiler reads {prefix}0..{prefix}{{n-1}} counted by the {} of \
                         `{param}`, the library's {group} is template {template:?} counted by \
                         {count_from:?} (count_of {count_of:?})",
                        spec.type_name,
                        want_of.unwrap_or("entries")
                    ));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
