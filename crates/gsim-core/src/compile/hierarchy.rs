//! Flattening a `hierarchy.subsystem.virtual` — `.gsim_sch` §11, as
//! `docs/decisions/0008` §2 assigned it to this crate (gsim-core#88).
//!
//! A virtual subsystem means "these blocks are drawn together" and nothing else. It resolves
//! into its contents, inlined where the subsystem block stood, with each of its ports spliced
//! through: the parent-side wires on a port and the body-side wires on that port's boundary
//! block (`hierarchy.inport` / `hierarchy.outport`) become wires joining their far ends
//! directly, and the subsystem block and its boundary blocks are gone. What reaches the rest of
//! the pipeline is the sheet a person would have drawn without grouping, which is the property
//! `tests/a_virtual_subsystem_is_flattened_88.rs` holds it to: a grouped sheet compiles to the
//! same netlist as its hand-flattened equivalent, nested two levels deep included.
//!
//! This runs first in [`super::compile_with`], before promotion, initial conditions and §5
//! substitution, so every later pass sees blocks it already knows how to read. Ids survive
//! unchanged — §11.4 makes them unique across the whole file, which is what lets a flattened
//! block keep its own id, its own card name and its own provenance — and the one thing
//! flattening must not lose is recorded beside the model rather than in it: which subsystem
//! each block was drawn inside ([`Parents`]), because §10.1's Goto visibilities are defined by
//! exactly that and [`super::routing`] reads it.
//!
//! # What is refused rather than resolved
//!
//! Each of these has a reading this module could pick, and none is decided by 0008 or by
//! §11, so a compile names it instead of choosing ([`CompileError::SubsystemUnsupportedContent`];
//! the open questions are gsim-core#189):
//!
//! - a non-empty body `params` table — what an inner parameter shadows;
//! - non-empty `parent_param_aliases` — 0008 §4 leaves aliases to whatever authored them;
//! - a body's own `subckt_defs` or `code_build` — which namespace a hoisted definition or build
//!   step would join.
//!
//! The editor's grouping writes none of them (`params: []`, `parent_param_aliases: []`, and no
//! `subckt_defs` or `code_build` key at all), so none of these refusals is reachable from Ctrl+G.
//!
//! Named nets need no rule of their own. A `wire.net` keeps its name through flattening, and
//! a name never joins two nets in [`super::nets`] — only wires do — so a name reused at two
//! levels for two separate nets is refused by the existing [`CompileError::DuplicateNet`]
//! rather than silently shorted.
//!
//! `hierarchy.subsystem.atomic`, `.enabled` and `.triggered` are not touched: they carry
//! execution semantics, and 0008 leaves them to an engine to implement or refuse. Today they
//! still fail as [`CompileError::UnknownType`], and nothing inside one is flattened.

use super::CompileError;
use crate::document::{Block, Endpoint, Model, SubsystemModel, Wire};
use serde_json::Value;
use std::collections::BTreeMap;

pub const VIRTUAL_SUBSYSTEM_TYPE: &str = "hierarchy.subsystem.virtual";
pub const INPORT_TYPE: &str = "hierarchy.inport";
pub const OUTPORT_TYPE: &str = "hierarchy.outport";

/// Block id → id of the virtual subsystem it was drawn directly inside.
///
/// A block at the top level of its scope has no entry. A nested subsystem's own id has one,
/// so following entries from any block walks up to the top — which is what §10.1's `scoped`
/// visibility asks about.
pub type Parents = BTreeMap<String, String>;

/// A model with every virtual subsystem flattened away, and where each block was drawn.
pub struct Flattened {
    pub model: Model,
    /// For the top-level sheet.
    pub top: Parents,
    /// Per `SubcktDef::id`: a definition's body is its own scope, and may be grouped too.
    pub defs: BTreeMap<String, Parents>,
}

pub fn is_virtual_subsystem(block: &Block) -> bool {
    block.r#type == VIRTUAL_SUBSYSTEM_TYPE
}

/// Flattens every virtual subsystem in `model`, in the top-level sheet and in every
/// definition body.
pub fn flatten(model: &Model) -> Result<Flattened, CompileError> {
    let mut out = model.clone();
    let mut top = Parents::new();
    let mut defs = BTreeMap::new();
    let mut nets = Vec::new();

    if model.blocks.iter().any(is_virtual_subsystem) {
        check_ids(&model.blocks, &model.wires)?;
        let (blocks, wires) = flatten_level(&model.blocks, &model.wires, &mut top, &mut nets)?;
        out.blocks = blocks;
        out.wires = wires;
    }
    for def in &mut out.subckt_defs {
        let mut parents = Parents::new();
        if def.blocks.iter().any(is_virtual_subsystem) {
            check_ids(&def.blocks, &def.wires)?;
            let (blocks, wires) = flatten_level(&def.blocks, &def.wires, &mut parents, &mut nets)?;
            def.blocks = blocks;
            def.wires = wires;
        }
        defs.insert(def.id.clone(), parents);
    }
    // A body's §9 declarations join the sheet's: the only thing this crate reads from the
    // table is `is_reference`, and a reference net declared inside a group is still one.
    out.nets.extend(nets);
    Ok(Flattened {
        model: out,
        top,
        defs,
    })
}

/// §11.4: block ids, and wire ids, are unique across every level. Flattening puts all levels
/// in one list, so a repeated block id would make every wire naming it ambiguous — refused
/// before anything is spliced, naming both places it appears. Blocks and wires are checked as
/// two namespaces: nothing ever looks a wire up by a block's id.
fn check_ids(blocks: &[Block], wires: &[Wire]) -> Result<(), CompileError> {
    fn walk(
        blocks: &[Block],
        wires: &[Wire],
        here: &str,
        seen: &mut [BTreeMap<String, String>; 2],
    ) -> Result<(), CompileError> {
        let ids = blocks
            .iter()
            .map(|b| (0, &b.id))
            .chain(wires.iter().map(|w| (1, &w.id)));
        for (namespace, id) in ids {
            if let Some(first) = seen[namespace].insert(id.clone(), here.to_string()) {
                // Two blocks repeating an id at the top level are not this pass's to judge:
                // the sheet meant the same before grouping existed.
                if first != TOP || here != TOP {
                    return Err(CompileError::SubsystemDuplicateId {
                        id: id.clone(),
                        first,
                        second: here.to_string(),
                    });
                }
            }
        }
        for block in blocks.iter().filter(|b| is_virtual_subsystem(b)) {
            if let Some(body) = block.subsystem_model() {
                walk(body.blocks(), body.wires(), &block.id, seen)?;
            }
        }
        Ok(())
    }
    let mut seen = [BTreeMap::new(), BTreeMap::new()];
    walk(blocks, wires, TOP, &mut seen)?;
    let [block_level, _] = seen;
    check_wire_levels(blocks, wires, TOP, &block_level)
}

/// §11.3: a level's wires connect that level's blocks, and only a subsystem's ports cross its
/// boundary (gsim-core#190). Ids being unique across the file is what would let a wire name a
/// block at another level at all, and flattening, which puts every level in one list, is what
/// would then connect it -- silently, as if a wire had been drawn through the boundary with no
/// port. So a wire whose endpoint names a block that exists at a *different* level is refused,
/// in either direction and across any number of levels.
///
/// An endpoint naming a block that exists nowhere is not this pass's question: it behaves
/// exactly as it does on a sheet with no subsystem at all.
fn check_wire_levels(
    blocks: &[Block],
    wires: &[Wire],
    here: &str,
    block_level: &BTreeMap<String, String>,
) -> Result<(), CompileError> {
    for w in wires {
        for end in [&w.from, &w.to] {
            if let Some(level) = block_level.get(&end.block) {
                if level != here {
                    return Err(CompileError::SubsystemWireCrossesBoundary {
                        wire: w.id.clone(),
                        block: end.block.clone(),
                        wire_in: here.to_string(),
                        block_in: level.clone(),
                    });
                }
            }
        }
    }
    for block in blocks.iter().filter(|b| is_virtual_subsystem(b)) {
        if let Some(body) = block.subsystem_model() {
            check_wire_levels(body.blocks(), body.wires(), &block.id, block_level)?;
        }
    }
    Ok(())
}

const TOP: &str = "<top level>";

/// One level: every virtual subsystem among `blocks` replaced by its (already flattened)
/// contents, in its place, with its ports spliced.
fn flatten_level(
    blocks: &[Block],
    wires: &[Wire],
    parents: &mut Parents,
    nets: &mut Vec<Value>,
) -> Result<(Vec<Block>, Vec<Wire>), CompileError> {
    let mut out_blocks = Vec::with_capacity(blocks.len());
    let mut out_wires = wires.to_vec();
    for block in blocks {
        if !is_virtual_subsystem(block) {
            out_blocks.push(block.clone());
            continue;
        }
        let empty = SubsystemModel::default();
        let body = block.subsystem_model().unwrap_or(&empty);
        refuse_unsupported_content(block, body)?;
        for child in body.blocks() {
            parents.insert(child.id.clone(), block.id.clone());
        }
        if let Some(declared) = &body.nets {
            nets.extend(declared.iter().cloned());
        }
        let (inner_blocks, inner_wires) =
            flatten_level(body.blocks(), body.wires(), parents, nets)?;
        out_wires.extend(inner_wires);
        let boundaries = splice(block, body, &inner_blocks, &mut out_wires)?;
        out_blocks.extend(
            inner_blocks
                .into_iter()
                .filter(|b| !boundaries.contains(&b.id)),
        );
    }
    Ok((out_blocks, out_wires))
}

fn refuse_unsupported_content(block: &Block, body: &SubsystemModel) -> Result<(), CompileError> {
    let non_empty = |value: Option<&Value>| match value {
        None | Some(Value::Null) => false,
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(map)) => !map.is_empty(),
        Some(_) => true,
    };
    let refused = if body.params.as_ref().is_some_and(|p| !p.is_empty()) {
        Some("params")
    } else if body
        .parent_param_aliases
        .as_ref()
        .is_some_and(|a| !a.is_empty())
    {
        Some("parent_param_aliases")
    } else if non_empty(body.extra.get("subckt_defs")) {
        Some("subckt_defs")
    } else if non_empty(body.extra.get("code_build")) {
        Some("code_build")
    } else {
        None
    };
    match refused {
        Some(key) => Err(CompileError::SubsystemUnsupportedContent {
            block: block.id.clone(),
            key: key.to_string(),
        }),
        None => Ok(()),
    }
}

/// Splices every port of `subsystem` through, in `wires` (which holds both levels), and
/// returns the ids of the boundary blocks it consumed.
///
/// Per port: the wires landing on `(subsystem, port)` from outside are paired with the wires
/// landing on the boundary block from inside, and each pair becomes one wire joining their far
/// ends. One wire on each side — what the editor's grouping writes for a wire it cut — gives
/// back exactly the wire that was cut. A port is spliced against the combined list, so a body
/// that wires an inport straight to an outport, or a parent that wires the subsystem to itself,
/// is chained through by whichever port is spliced second.
fn splice(
    subsystem: &Block,
    body: &SubsystemModel,
    inner_blocks: &[Block],
    wires: &mut Vec<Wire>,
) -> Result<Vec<String>, CompileError> {
    let ports: Vec<(&str, &str)> = body
        .ports()
        .iter()
        .map(|port| {
            let id = port.id.as_deref().unwrap_or("");
            let boundary = port.boundary_block.as_deref().unwrap_or("");
            let is_boundary = inner_blocks
                .iter()
                .any(|b| b.id == boundary && (b.r#type == INPORT_TYPE || b.r#type == OUTPORT_TYPE));
            if id.is_empty() || !is_boundary {
                return Err(CompileError::SubsystemBoundaryMissing {
                    block: subsystem.id.clone(),
                    port: id.to_string(),
                    boundary_block: boundary.to_string(),
                });
            }
            Ok((id, boundary))
        })
        .collect::<Result<_, _>>()?;

    // Every parent wire on the subsystem has to name a port it declares; one that does not
    // would otherwise be left dangling on a block that no longer exists.
    for w in wires.iter() {
        for end in [&w.from, &w.to] {
            if end.block == subsystem.id && !ports.iter().any(|(id, _)| *id == end.port) {
                return Err(CompileError::SubsystemUnknownPort {
                    block: subsystem.id.clone(),
                    port: end.port.clone(),
                });
            }
        }
    }

    for (port, boundary) in &ports {
        let on_port = Endpoint::new(&subsystem.id, *port);
        let (outer, rest): (Vec<Wire>, Vec<Wire>) = std::mem::take(wires)
            .into_iter()
            .partition(|w| w.from == on_port || w.to == on_port);
        let (inner, rest): (Vec<Wire>, Vec<Wire>) = rest
            .into_iter()
            .partition(|w| w.from.block == *boundary || w.to.block == *boundary);
        *wires = rest;
        for o in &outer {
            for i in &inner {
                wires.push(joined(o, &on_port, i, boundary, outer.len(), inner.len()));
            }
        }
    }
    Ok(ports.into_iter().map(|(_, b)| b.to_string()).collect())
}

/// The wire that replaces the parent-side wire `o` (on `port`) and the body-side wire `i` (on
/// `boundary`).
///
/// Direction is kept the way it was drawn: if either wire *arrives* at the boundary, its far
/// end is the source. An acausal wire's direction means nothing and is kept anyway, so the
/// result reads the way the cut wire did.
///
/// It keeps the parent-side wire's `kind` and `net` (falling back to the body side's `net`),
/// because those are what the editor's grouping leaves on the wire it cut. The id is the
/// parent side's when the port has one body-side wire, the body side's when it has one
/// parent-side wire, and both joined otherwise; ids reach no netlist, they only have to be
/// distinct.
fn joined(
    o: &Wire,
    port: &Endpoint,
    i: &Wire,
    boundary: &str,
    outer_count: usize,
    inner_count: usize,
) -> Wire {
    let (o_far, o_arrives) = if o.to == *port {
        (&o.from, true)
    } else {
        (&o.to, false)
    };
    let (i_far, i_arrives) = if i.to.block == boundary {
        (&i.from, true)
    } else {
        (&i.to, false)
    };
    let (from, to) = if o_arrives || !i_arrives {
        (o_far.clone(), i_far.clone())
    } else {
        (i_far.clone(), o_far.clone())
    };
    let id = if inner_count == 1 {
        o.id.clone()
    } else if outer_count == 1 {
        i.id.clone()
    } else {
        format!("{}+{}", o.id, i.id)
    };
    Wire {
        id,
        from,
        to,
        kind: o.kind.clone(),
        waypoints: Vec::new(),
        pinned: false,
        net: o.net.clone().or_else(|| i.net.clone()),
        label: None,
        extra: serde_json::Map::new(),
    }
}
