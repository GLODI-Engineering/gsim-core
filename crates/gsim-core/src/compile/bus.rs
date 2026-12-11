//! Bus lowering — a bundle resolved into the N plain signals it was built from, at compile
//! time, so the emitted netlist contains no bus block and no bundle.
//!
//! `docs/decisions/0011-the-bus-type.md` is the record this implements; read it first, because
//! every shape here is one of its four answers and none of them is re-opened by code.
//!
//! # The three blocks
//!
//! * **`routing.bus_creator`** takes one member of the declared type per input pin, in declared
//!   order (`in0`..`in{n-1}`), and drives the bundle out of its `out` port.
//! * **`routing.bus_selector`** reads a bundle on its `in` port and breaks out the members its
//!   `select` list **names**, one per output pin (`out0`..`out{m-1}`).
//! * **`routing.bus_assignment`** reads a bundle on its `in` port, replaces the members its
//!   `assign` list names (`set0`..`set{k-1}`) and passes every other member through from that
//!   same input. It never fabricates a member and never invents a default: an unnamed member
//!   comes from the bundle it was handed, and there is nowhere else for it to come from.
//!
//! All three are registered `structural` in [`super::spec`], exactly as `routing.goto` and
//! `routing.from` are, so [`super::Scope::emittable`] never offers one to a target. **The
//! engine gains no bundle concept**: `general-simulator`'s `kind=` grammar takes one signal
//! reference per field, and after this pass that is all it is ever handed.
//!
//! # What resolution produces
//!
//! One entry per selector output port: `(selector id, out<i>) -> the endpoint that really
//! drives that member`. [`super::Scope::ref_name`] consults it, so a `field=` reference landing
//! on a selector's pin renders the upstream driver's own output name — the same shape
//! [`super::routing`]'s redirect table has, for the same reason.
//!
//! The chase is complete rather than one hop: an assignment that does not name the member is
//! followed back to whatever handed *it* the bundle, a `routing.from` carrying a `signal-bus`
//! wire is followed through its matched `routing.goto` (both are in
//! [`super::routing::is_routable_kind`]'s list), and a member driven by another bundle's member
//! is resolved through that bundle too. What a target sees is a plain driver endpoint.
//!
//! # What is refused, and when
//!
//! A bus block's **declaration** is checked for every bus block in the scope, whether or not
//! anything reads its bundle — a block naming a type the document does not declare, or
//! selecting a member that type does not list, is a mistake worth reporting on the block the
//! user mistyped rather than on the far end of a wire. A **connection** is checked where it is
//! read: a member whose creator pin is unwired is `UnconnectedRef` naming that pin, and only
//! when something selects that member, which is the same bound `routing.resolve_scope` draws
//! around a Goto nobody reads.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::{spec, CompileError, Scope, UnknownMember};
use crate::document::{Block, BusType, Endpoint, Model};

pub const CREATOR_TYPE: &str = "routing.bus_creator";
pub const SELECTOR_TYPE: &str = "routing.bus_selector";
pub const ASSIGNMENT_TYPE: &str = "routing.bus_assignment";

/// The parameter all three blocks carry: the name of the document-level [`BusType`].
pub const BUS_TYPE_PARAM: &str = "bus_type";
/// The selector's ordered list of member names, one per output pin.
pub const SELECT_PARAM: &str = "select";
/// The assignment's ordered list of member names it replaces, one per `set<i>` pin.
pub const ASSIGN_PARAM: &str = "assign";

/// The bundle input of a selector and of an assignment.
pub const BUNDLE_IN_PORT: &str = "in";
/// The bundle output of a creator and of an assignment.
pub const BUNDLE_OUT_PORT: &str = "out";
/// `in0`..`in{n-1}`: a creator's member inputs, one per member of the declared type.
pub const CREATOR_MEMBER_PREFIX: &str = "in";
/// `out0`..`out{m-1}`: a selector's member outputs, one per entry of `select`.
pub const SELECTOR_OUT_PREFIX: &str = "out";
/// `set0`..`set{k-1}`: an assignment's replacement inputs, one per entry of `assign`.
pub const ASSIGNMENT_MEMBER_PREFIX: &str = "set";

/// What [`resolve_scope`] produces: `(selector block id, output port id)` -> the endpoint that
/// really drives that member.
pub type BusSources = BTreeMap<(String, String), Endpoint>;

pub fn is_bus_block(block: &Block) -> bool {
    matches!(
        block.r#type.as_str(),
        CREATOR_TYPE | SELECTOR_TYPE | ASSIGNMENT_TYPE
    )
}

/// The ordered member names a parameter holds.
///
/// Two spellings, because both reach this crate: a JSON array (`["a", "b"]`), which is what a
/// list-typed parameter is declared as, and a comma-separated string (`"a, b"`), which is what
/// a text field produces. Entries are trimmed and blanks dropped; a value that is neither a
/// list nor a string is read as the single name it renders to, so `select: 3` is reported as
/// selecting a member called `3` — which is what the author has to fix — rather than silently
/// selecting nothing.
///
/// Deliberately **not** the same reading as [`spec::Arity::ParamLen`]'s string arm, which counts
/// characters because `control.sum`'s `signs` is `"++"`. A name list is commas; that is why
/// [`spec::Arity::NameListLen`] exists and calls this.
pub fn name_list(value: Option<&Value>) -> Vec<String> {
    let Some(value) = value else {
        return Vec::new();
    };
    let names: Vec<String> = match value {
        Value::Null => Vec::new(),
        Value::Array(items) => items.iter().map(spec::render_value).collect(),
        Value::String(text) => text.split(',').map(str::to_string).collect(),
        other => vec![spec::render_value(other)],
    };
    names
        .into_iter()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .collect()
}

/// The members a selector breaks out, in pin order.
pub fn selected(block: &Block) -> Vec<String> {
    name_list(block.params.get(SELECT_PARAM))
}

/// The members an assignment replaces, in pin order.
pub fn assigned(block: &Block) -> Vec<String> {
    name_list(block.params.get(ASSIGN_PARAM))
}

/// Refuses a bus type name declared twice in `model.bus_types` (gsim-core#228), whether or
/// not any block refers to it: the declaration is ambiguous on its own.
pub fn refuse_a_name_declared_twice(model: &Model) -> Result<(), CompileError> {
    for (i, later) in model.bus_types.iter().enumerate() {
        if let Some(first) = model.bus_types[..i].iter().find(|b| b.name == later.name) {
            return Err(CompileError::BusTypeDeclaredTwice {
                name: later.name.clone(),
                first_members: first.members.clone(),
                second_members: later.members.clone(),
            });
        }
    }
    Ok(())
}

/// Refuses a malformed bus type declaration, whether or not any block uses it (owner's
/// decision, gsim-core#230): no members, a blank member name, or one name twice. The record
/// names the type, and lists the bus blocks that refer to it so an editor can outline them.
pub fn refuse_a_malformed_declaration(model: &Model) -> Result<(), CompileError> {
    for bus in &model.bus_types {
        if let Err(reason) = well_formed(bus) {
            let users = model
                .blocks
                .iter()
                .chain(model.subckt_defs.iter().flat_map(|d| d.blocks.iter()))
                .filter(|b| is_bus_block(b))
                .filter(|b| {
                    b.params
                        .get(BUS_TYPE_PARAM)
                        .and_then(Value::as_str)
                        .map(str::trim)
                        == Some(bus.name.as_str())
                })
                .map(|b| b.id.clone())
                .collect();
            return Err(CompileError::InvalidBusType {
                blocks: users,
                bus_type: bus.name.clone(),
                reason,
            });
        }
    }
    Ok(())
}

/// The declared type a bus block refers to, or the refusal naming what the document does
/// declare.
pub fn declared_type<'a>(model: &'a Model, block: &Block) -> Result<&'a BusType, CompileError> {
    let named = block
        .params
        .get(BUS_TYPE_PARAM)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    model
        .bus_types
        .iter()
        .find(|declared| !named.is_empty() && declared.name == named)
        .ok_or_else(|| CompileError::UnknownBusType {
            block: block.id.clone(),
            bus_type: named.to_string(),
            declared: model.bus_types.iter().map(|t| t.name.clone()).collect(),
        })
}

/// Why a declaration cannot be resolved against, whatever is wired to it, or `Ok`.
///
/// Refused rather than worked around: an empty member list is a bundle with nothing in it, and
/// a repeated or blank name makes "select by name" ambiguous — which would make the first
/// match win and the other member unreachable, with nothing on screen to say so.
fn well_formed(bus: &BusType) -> Result<(), String> {
    let refuse = Err;
    if bus.members.is_empty() {
        return refuse("declares no members, so there is nothing in the bundle".to_string());
    }
    let mut seen = BTreeSet::new();
    for member in &bus.members {
        if member.trim().is_empty() {
            return refuse("declares a member with a blank name".to_string());
        }
        if !seen.insert(member.as_str()) {
            return refuse(format!(
                "declares '{member}' twice, so selecting it by name is ambiguous"
            ));
        }
    }
    Ok(())
}

/// Every bus block's own declaration, checked before any wire is followed.
pub fn validate_scope(blocks: &[Block], model: &Model) -> Result<(), CompileError> {
    for block in blocks.iter().filter(|b| is_bus_block(b)) {
        // Already well formed: `refuse_a_malformed_declaration` checked every declaration
        // before any scope was built (#230).
        let bus = declared_type(model, block)?;
        let (param, names) = match block.r#type.as_str() {
            SELECTOR_TYPE => (SELECT_PARAM, selected(block)),
            ASSIGNMENT_TYPE => (ASSIGN_PARAM, assigned(block)),
            // A creator's pins *are* the declared members, in declared order, so it names none
            // of them and has nothing further to check.
            _ => continue,
        };
        for member in names {
            if !bus.members.contains(&member) {
                return Err(CompileError::UnknownBusMember(Box::new(UnknownMember {
                    block: block.id.clone(),
                    param: param.to_string(),
                    member,
                    bus_type: bus.name.clone(),
                    declared: bus.members.clone(),
                })));
            }
        }
    }
    Ok(())
}

/// Resolves every selector output in one scope to the endpoint that really drives that member.
///
/// Runs as part of `build_scope`, after Goto/From lowering (the chase follows a
/// `signal-bus` wire through a matched pair) and before any target can call
/// [`super::Scope::ref_name`].
pub fn resolve_scope(scope: &Scope<'_>, model: &Model) -> Result<BusSources, CompileError> {
    validate_scope(scope.blocks, model)?;
    let mut sources = BusSources::new();
    for selector in scope.blocks.iter().filter(|b| b.r#type == SELECTOR_TYPE) {
        let bus = declared_type(model, selector)?;
        for (i, member) in selected(selector).into_iter().enumerate() {
            let mut seen = BTreeSet::new();
            let source = source_of_member(scope, model, selector, bus, &member, &mut seen)?;
            sources.insert(
                (selector.id.clone(), format!("{SELECTOR_OUT_PREFIX}{i}")),
                source,
            );
        }
    }
    Ok(sources)
}

/// Follows `member` of the bundle wired into `reader`'s `in` port back to its real driver.
///
/// `seen` holds every bundle port already visited on this chase, so a bundle assigned (however
/// indirectly) from itself is refused instead of looping.
fn source_of_member(
    scope: &Scope<'_>,
    model: &Model,
    reader: &Block,
    bus: &BusType,
    member: &str,
    seen: &mut BTreeSet<(String, String)>,
) -> Result<Endpoint, CompileError> {
    let mut at = Endpoint::new(&reader.id, BUNDLE_IN_PORT);
    loop {
        if !seen.insert((at.block.clone(), at.port.clone())) {
            return Err(CompileError::CyclicBus {
                block: reader.id.clone(),
                member: member.to_string(),
            });
        }
        let peer = driver_of(scope, &at)?;
        let source = match scope.block(&peer.block) {
            Some(block) if is_bus_block(block) => block,
            Some(block) => {
                return Err(CompileError::NotABusSource {
                    block: at.block.clone(),
                    port: at.port.clone(),
                    source_block: block.id.clone(),
                    source_type: block.r#type.clone(),
                })
            }
            // A wire naming a block this scope does not have: the same answer every other
            // reference gets for it, rather than a bus-specific one about a block nobody can
            // look at.
            None => {
                return Err(CompileError::RefNotAnOutput {
                    block: at.block.clone(),
                    port: at.port.clone(),
                    peer_block: peer.block.clone(),
                    peer_port: peer.port.clone(),
                })
            }
        };
        let source_bus = declared_type(model, source)?;
        if source_bus.name != bus.name {
            return Err(CompileError::BusTypeMismatch {
                block: at.block.clone(),
                bus_type: bus.name.clone(),
                source_block: source.id.clone(),
                source_bus_type: source_bus.name.clone(),
            });
        }
        match source.r#type.as_str() {
            CREATOR_TYPE => {
                let index = bus
                    .members
                    .iter()
                    .position(|m| m == member)
                    .expect("the member was checked against this type's own list");
                let port = format!("{CREATOR_MEMBER_PREFIX}{index}");
                return real_driver(scope, model, source, &port, seen);
            }
            ASSIGNMENT_TYPE => {
                if let Some(index) = assigned(source).iter().position(|m| m == member) {
                    let port = format!("{ASSIGNMENT_MEMBER_PREFIX}{index}");
                    return real_driver(scope, model, source, &port, seen);
                }
                // Untouched by this assignment, so it comes from the bundle this one was
                // handed -- the pass-through that makes a partial assignment mean something.
                at = Endpoint::new(&source.id, BUNDLE_IN_PORT);
            }
            // A selector drives plain signals, so a bundle cannot come from one.
            _ => {
                return Err(CompileError::NotABusSource {
                    block: at.block.clone(),
                    port: at.port.clone(),
                    source_block: source.id.clone(),
                    source_type: source.r#type.clone(),
                })
            }
        }
    }
}

/// What drives `(block, port)`, with a `routing.from` already substituted for the real source
/// behind its matched `routing.goto`.
fn driver_of(scope: &Scope<'_>, at: &Endpoint) -> Result<Endpoint, CompileError> {
    let peer = scope
        .peer_of(&at.block, &at.port)
        .ok_or_else(|| CompileError::UnconnectedRef {
            block: at.block.clone(),
            port: at.port.clone(),
        })?;
    Ok(scope.from_source.get(&peer.block).unwrap_or(peer).clone())
}

/// The plain-signal driver of one member pin: whatever is wired to it, or — when that is
/// another bundle's member — that member's own driver.
fn real_driver(
    scope: &Scope<'_>,
    model: &Model,
    consumer: &Block,
    port: &str,
    seen: &mut BTreeSet<(String, String)>,
) -> Result<Endpoint, CompileError> {
    let at = Endpoint::new(&consumer.id, port);
    let peer = driver_of(scope, &at)?;
    let Some(source) = scope.block(&peer.block) else {
        return Ok(peer);
    };
    if source.r#type != SELECTOR_TYPE {
        return Ok(peer);
    }
    let names = selected(source);
    let index = peer
        .port
        .strip_prefix(SELECTOR_OUT_PREFIX)
        .and_then(|i| i.parse::<usize>().ok())
        .filter(|i| *i < names.len())
        .ok_or_else(|| CompileError::RefNotAnOutput {
            block: at.block.clone(),
            port: at.port.clone(),
            peer_block: peer.block.clone(),
            peer_port: peer.port.clone(),
        })?;
    let source_bus = declared_type(model, source)?;
    source_of_member(scope, model, source, source_bus, &names[index], seen)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::compile;
    use crate::document::{ConnectOptions, ModelBuilder, NewBlockSpec, Paradigm};
    use serde_json::{json, Map};

    fn params(pairs: &[(&str, Value)]) -> Map<String, Value> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.clone()))
            .collect()
    }

    fn add(b: &mut ModelBuilder, id: &str, type_name: &str, params: Map<String, Value>) {
        let paradigm = if type_name.starts_with("routing.bus_") {
            Paradigm::Routing
        } else {
            Paradigm::SignalFlow
        };
        b.add_block(NewBlockSpec {
            r#type: type_name.to_string(),
            paradigm,
            domain: "signal".to_string(),
            id: Some(id.to_string()),
            params,
            ..Default::default()
        })
        .unwrap_or_else(|e| panic!("adding {id}: {e}"));
    }

    fn wire(b: &mut ModelBuilder, from: (&str, &str), to: (&str, &str), kind: &str) {
        b.connect(
            Endpoint::new(from.0, from.1),
            Endpoint::new(to.0, to.1),
            kind,
            ConnectOptions::default(),
        )
        .unwrap_or_else(|e| panic!("wiring {}.{} -> {}.{}: {e}", from.0, from.1, to.0, to.1));
    }

    /// A sheet declaring one two-member bus type, with a driver per member and a reader whose
    /// card carries an `in=` reference — which is where a resolved member becomes visible.
    fn sheet() -> ModelBuilder {
        let mut b = ModelBuilder::new("m", "Bus", 10);
        b.declare_bus_type("meas", ["v", "i"]).expect("declaring");
        for id in ["v_src", "i_src", "other"] {
            add(&mut b, id, "source.const", params(&[("value", json!(1.0))]));
        }
        add(
            &mut b,
            "reader",
            "control.gain",
            params(&[("k", json!(2.0))]),
        );
        b
    }

    /// A creator with both members driven, bundling onto `out`.
    fn creator(b: &mut ModelBuilder, id: &str, bus_type: &str) {
        add(
            b,
            id,
            CREATOR_TYPE,
            params(&[("bus_type", json!(bus_type))]),
        );
        wire(b, ("v_src", "out"), (id, "in0"), "signal");
        wire(b, ("i_src", "out"), (id, "in1"), "signal");
    }

    fn selector(b: &mut ModelBuilder, id: &str, bus_type: &str, select: Value) {
        add(
            b,
            id,
            SELECTOR_TYPE,
            params(&[("bus_type", json!(bus_type)), ("select", select)]),
        );
    }

    fn netlist(b: ModelBuilder) -> Result<String, CompileError> {
        compile(&b.into_model(), "general-simulator").map(|out| out.netlist)
    }

    /// The reader's card, which is where an `in=` reference to a resolved member shows up.
    fn reader_card(netlist: &str) -> String {
        netlist
            .lines()
            .map(str::trim)
            .find(|line| line.split_whitespace().next() == Some("reader"))
            .unwrap_or_else(|| panic!("no card for the reader:\n{netlist}"))
            .to_string()
    }

    #[test]
    fn a_name_list_is_an_array_or_a_comma_separated_string() {
        assert_eq!(name_list(Some(&json!(["a", "b"]))), vec!["a", "b"]);
        assert_eq!(name_list(Some(&json!("a, b"))), vec!["a", "b"]);
        // Blanks are dropped from either spelling, so a trailing comma is not a member.
        assert_eq!(name_list(Some(&json!("a, , b,"))), vec!["a", "b"]);
        assert_eq!(name_list(Some(&json!([]))), Vec::<String>::new());
        assert_eq!(name_list(None), Vec::<String>::new());
        // Not a list at all: read as the single name it renders to, so it is reported as a
        // member that does not exist rather than selecting nothing.
        assert_eq!(name_list(Some(&json!(3))), vec!["3"]);
    }

    #[test]
    fn a_selected_member_resolves_to_the_signal_wired_into_the_creator() {
        let mut b = sheet();
        creator(&mut b, "bus1", "meas");
        selector(&mut b, "sel1", "meas", json!(["i"]));
        wire(&mut b, ("bus1", "out"), ("sel1", "in"), "signal-bus");
        wire(&mut b, ("sel1", "out0"), ("reader", "in"), "signal");
        let card = reader_card(&netlist(b).expect("the sheet compiles"));
        assert!(card.contains("in=i_src"), "{card}");
    }

    #[test]
    fn a_member_an_assignment_does_not_name_passes_through_from_the_bundle_it_was_handed() {
        // The answer to "what is a partially-assigned bus": `v` is untouched, so it comes from
        // the creator two hops upstream and from nowhere else -- no default is invented.
        let mut b = sheet();
        creator(&mut b, "bus1", "meas");
        add(
            &mut b,
            "asg1",
            ASSIGNMENT_TYPE,
            params(&[("bus_type", json!("meas")), ("assign", json!(["i"]))]),
        );
        wire(&mut b, ("bus1", "out"), ("asg1", "in"), "signal-bus");
        wire(&mut b, ("other", "out"), ("asg1", "set0"), "signal");
        selector(&mut b, "sel1", "meas", json!(["v", "i"]));
        wire(&mut b, ("asg1", "out"), ("sel1", "in"), "signal-bus");
        wire(&mut b, ("sel1", "out0"), ("reader", "in"), "signal");
        let card = reader_card(&netlist(b).expect("the sheet compiles"));
        assert!(card.contains("in=v_src"), "{card}");
    }

    #[test]
    fn an_assigned_member_resolves_to_the_replacement_not_to_what_the_creator_was_handed() {
        let mut b = sheet();
        creator(&mut b, "bus1", "meas");
        add(
            &mut b,
            "asg1",
            ASSIGNMENT_TYPE,
            params(&[("bus_type", json!("meas")), ("assign", json!(["i"]))]),
        );
        wire(&mut b, ("bus1", "out"), ("asg1", "in"), "signal-bus");
        wire(&mut b, ("other", "out"), ("asg1", "set0"), "signal");
        selector(&mut b, "sel1", "meas", json!(["i"]));
        wire(&mut b, ("asg1", "out"), ("sel1", "in"), "signal-bus");
        wire(&mut b, ("sel1", "out0"), ("reader", "in"), "signal");
        let card = reader_card(&netlist(b).expect("the sheet compiles"));
        assert!(card.contains("in=other"), "{card}");
    }

    #[test]
    fn a_bundle_may_travel_by_tag() {
        // `signal-bus` is in `routing::ROUTABLE_KINDS`, so a Goto may carry a bundle. The chase
        // follows that hop through the redirect table Goto/From lowering already built.
        let mut b = sheet();
        creator(&mut b, "bus1", "meas");
        add(
            &mut b,
            "g1",
            "routing.goto",
            params(&[("tag", json!("BUS"))]),
        );
        add(
            &mut b,
            "f1",
            "routing.from",
            params(&[("tag", json!("BUS"))]),
        );
        wire(&mut b, ("bus1", "out"), ("g1", "in"), "signal-bus");
        selector(&mut b, "sel1", "meas", json!(["i"]));
        wire(&mut b, ("f1", "out"), ("sel1", "in"), "signal-bus");
        wire(&mut b, ("sel1", "out0"), ("reader", "in"), "signal");
        let card = reader_card(&netlist(b).expect("the sheet compiles"));
        assert!(card.contains("in=i_src"), "{card}");
    }

    #[test]
    fn a_member_driven_by_another_bundles_member_resolves_through_both() {
        // Flat means a bundle holds no bundle (answer 2). It does not mean a *member* cannot
        // come from another bundle: that member is a plain signal like any other driver.
        let mut b = sheet();
        creator(&mut b, "bus1", "meas");
        selector(&mut b, "sel1", "meas", json!(["i"]));
        wire(&mut b, ("bus1", "out"), ("sel1", "in"), "signal-bus");
        add(
            &mut b,
            "bus2",
            CREATOR_TYPE,
            params(&[("bus_type", json!("meas"))]),
        );
        wire(&mut b, ("sel1", "out0"), ("bus2", "in0"), "signal");
        wire(&mut b, ("other", "out"), ("bus2", "in1"), "signal");
        selector(&mut b, "sel2", "meas", json!(["v"]));
        wire(&mut b, ("bus2", "out"), ("sel2", "in"), "signal-bus");
        wire(&mut b, ("sel2", "out0"), ("reader", "in"), "signal");
        let card = reader_card(&netlist(b).expect("the sheet compiles"));
        assert!(card.contains("in=i_src"), "{card}");
    }

    #[test]
    fn a_block_naming_a_type_the_document_does_not_declare_is_refused() {
        let mut b = sheet();
        creator(&mut b, "bus1", "currents");
        assert_eq!(
            netlist(b).unwrap_err(),
            CompileError::UnknownBusType {
                block: "bus1".to_string(),
                bus_type: "currents".to_string(),
                declared: vec!["meas".to_string()],
            }
        );
    }

    #[test]
    fn a_block_naming_no_type_at_all_is_refused_on_that_block() {
        let mut b = sheet();
        add(&mut b, "bus1", CREATOR_TYPE, Map::new());
        let err = netlist(b).unwrap_err();
        assert!(
            matches!(&err, CompileError::UnknownBusType { block, bus_type, .. }
                     if block == "bus1" && bus_type.is_empty()),
            "{err:?}"
        );
        assert!(err.to_string().contains("names no bus type"), "{err}");
    }

    #[test]
    fn a_selector_naming_a_member_the_type_does_not_declare_is_refused() {
        let mut b = sheet();
        creator(&mut b, "bus1", "meas");
        selector(&mut b, "sel1", "meas", json!(["v", "temperature"]));
        wire(&mut b, ("bus1", "out"), ("sel1", "in"), "signal-bus");
        let err = netlist(b).unwrap_err();
        match &err {
            CompileError::UnknownBusMember(m) => {
                assert_eq!((m.block.as_str(), m.param.as_str()), ("sel1", "select"));
                assert_eq!(m.member, "temperature");
                assert_eq!(m.declared, vec!["v".to_string(), "i".to_string()]);
            }
            other => panic!("{other:?}"),
        }
        assert!(err.to_string().contains("selects 'temperature'"), "{err}");
    }

    #[test]
    fn an_assignment_to_an_undeclared_member_is_refused() {
        let mut b = sheet();
        creator(&mut b, "bus1", "meas");
        add(
            &mut b,
            "asg1",
            ASSIGNMENT_TYPE,
            params(&[("bus_type", json!("meas")), ("assign", json!(["i_ref"]))]),
        );
        wire(&mut b, ("bus1", "out"), ("asg1", "in"), "signal-bus");
        let err = netlist(b).unwrap_err();
        match &err {
            CompileError::UnknownBusMember(m) => {
                assert_eq!((m.block.as_str(), m.param.as_str()), ("asg1", "assign"));
                assert_eq!(m.member, "i_ref");
            }
            other => panic!("{other:?}"),
        }
        // Assigning a name the type does not declare does not *add* it to the bundle.
        assert!(err.to_string().contains("assigns to 'i_ref'"), "{err}");
    }

    #[test]
    fn a_declaration_with_a_repeated_member_is_refused_rather_than_resolved_by_first_match() {
        let mut b = ModelBuilder::new("m", "Bus", 10);
        b.declare_bus_type("meas", ["i", "i"]).expect("declaring");
        add(
            &mut b,
            "bus1",
            CREATOR_TYPE,
            params(&[("bus_type", json!("meas"))]),
        );
        let err = netlist(b).unwrap_err();
        assert!(
            matches!(&err, CompileError::InvalidBusType { blocks, bus_type, .. }
                     if blocks == &["bus1"] && bus_type == "meas"),
            "{err:?}"
        );
        assert!(err.to_string().contains("declares 'i' twice"), "{err}");
    }

    #[test]
    fn a_declaration_with_no_members_is_refused() {
        let mut b = ModelBuilder::new("m", "Bus", 10);
        b.declare_bus_type("meas", Vec::<String>::new())
            .expect("declaring");
        add(
            &mut b,
            "bus1",
            CREATOR_TYPE,
            params(&[("bus_type", json!("meas"))]),
        );
        let err = netlist(b).unwrap_err();
        assert!(err.to_string().contains("declares no members"), "{err}");
    }

    #[test]
    fn a_bundle_built_against_another_type_is_refused() {
        let mut b = sheet();
        b.declare_bus_type("refs", ["v", "i"]).expect("declaring");
        creator(&mut b, "bus1", "refs");
        selector(&mut b, "sel1", "meas", json!(["i"]));
        wire(&mut b, ("bus1", "out"), ("sel1", "in"), "signal-bus");
        assert_eq!(
            netlist(b).unwrap_err(),
            CompileError::BusTypeMismatch {
                block: "sel1".to_string(),
                bus_type: "meas".to_string(),
                source_block: "bus1".to_string(),
                source_bus_type: "refs".to_string(),
            }
        );
    }

    #[test]
    fn a_bundle_port_driven_by_a_plain_signal_is_refused() {
        let mut b = sheet();
        selector(&mut b, "sel1", "meas", json!(["i"]));
        wire(&mut b, ("other", "out"), ("sel1", "in"), "signal");
        assert_eq!(
            netlist(b).unwrap_err(),
            CompileError::NotABusSource {
                block: "sel1".to_string(),
                port: "in".to_string(),
                source_block: "other".to_string(),
                source_type: "source.const".to_string(),
            }
        );
    }

    #[test]
    fn a_selector_reading_nothing_at_all_says_which_port_is_unwired() {
        let mut b = sheet();
        selector(&mut b, "sel1", "meas", json!(["i"]));
        assert_eq!(
            netlist(b).unwrap_err(),
            CompileError::UnconnectedRef {
                block: "sel1".to_string(),
                port: "in".to_string(),
            }
        );
    }

    #[test]
    fn an_unwired_creator_pin_is_reported_on_that_pin_when_something_reads_it() {
        let mut b = sheet();
        add(
            &mut b,
            "bus1",
            CREATOR_TYPE,
            params(&[("bus_type", json!("meas"))]),
        );
        wire(&mut b, ("v_src", "out"), ("bus1", "in0"), "signal");
        selector(&mut b, "sel1", "meas", json!(["i"]));
        wire(&mut b, ("bus1", "out"), ("sel1", "in"), "signal-bus");
        assert_eq!(
            netlist(b).unwrap_err(),
            CompileError::UnconnectedRef {
                block: "bus1".to_string(),
                port: "in1".to_string(),
            },
            "the member with no driver is named on the creator's own pin"
        );
    }

    #[test]
    fn a_bundle_assigned_from_itself_is_refused_rather_than_followed() {
        let mut b = sheet();
        add(
            &mut b,
            "asg1",
            ASSIGNMENT_TYPE,
            params(&[("bus_type", json!("meas")), ("assign", json!(["i"]))]),
        );
        wire(&mut b, ("other", "out"), ("asg1", "set0"), "signal");
        wire(&mut b, ("asg1", "out"), ("asg1", "in"), "signal-bus");
        selector(&mut b, "sel1", "meas", json!(["v"]));
        wire(&mut b, ("asg1", "out"), ("sel1", "in"), "signal-bus");
        assert_eq!(
            netlist(b).unwrap_err(),
            CompileError::CyclicBus {
                block: "sel1".to_string(),
                member: "v".to_string(),
            }
        );
    }
}
