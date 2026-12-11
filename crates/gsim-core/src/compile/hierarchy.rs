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
//! # What a body declares (gsim-core#189)
//!
//! A body is a whole model, so it may carry its own declarations. The owner's decision, recorded
//! in `docs/decisions/0008`'s amendment, settles each:
//!
//! - **`params` are local to the group.** Inside, a body parameter shadows a sheet parameter of
//!   the same name; outside, it does not exist; nested groups resolve level by level and the
//!   innermost wins. `params::scope` spends the scope here, at flatten time, by
//!   inlining each local's definition into the block values that read it, so no later pass
//!   sees a group-local name ([`CompileError::SubsystemBadParam`] when one does not resolve).
//! - **`parent_param_aliases` resolve first** (§11.5), before the body's `params` and before
//!   block expressions. An alias and a body parameter of one name in one group is
//!   [`CompileError::SubsystemParamClash`].
//! - **`subckt_defs` and `code_build` are hoisted to the sheet.** A definition joins
//!   `model.subckt_defs`; a build step joins `model.code_build.steps`, carrying the group's
//!   plan-level `includes`/`defines`/`flags`/`libs` with it so they still apply to exactly the
//!   steps they were written beside. An id already taken — by the sheet or by another group — is
//!   [`CompileError::SubsystemSubcktDefClash`] / [`CompileError::SubsystemCodeBuildClash`],
//!   naming both owners; nothing is renamed. A hoisted definition is a sheet definition: its
//!   body sees the sheet's parameters, not the group's. A hoisted define whose `from` names a
//!   parameter the group shadows is refused, because once hoisted it would read the sheet's.
//!
//!
//! # A body's bus types (gsim-core#197)
//!
//! **`bus_types` are hoisted to the sheet too**, by the owner's decision recorded in
//! `docs/decisions/0011`'s amendment: a bus type is one document-level namespace (0011 §4), so
//! a declaration inside a group joins `model.bus_types` and every bus block anywhere -- inside
//! the group, outside it, across its boundary, in a definition body -- reads it by name. A name
//! declared again with the same members in the same order is the same type and is kept once,
//! the first declaration's; with other members it is [`CompileError::SubsystemBusTypeClash`],
//! naming both owners. A `doc` that differs is not a different type: 0011 §1 defines the type
//! as a name and an ordered member list.
//!
//! [`CompileError::SubsystemUnsupportedContent`] is left for a body `subckt_defs`, `code_build`
//! or `bus_types` value that does not parse as one, which cannot be hoisted at all.
//!
//! Named nets need no rule of their own. A `wire.net` keeps its name through flattening, and
//! a name never joins two nets in [`super::nets`] — only wires do — so a name reused at two
//! levels for two separate nets is refused by the existing [`CompileError::DuplicateNet`]
//! rather than silently shorted.
//!
//! `hierarchy.subsystem.atomic`, `.enabled` and `.triggered` are not touched: they carry
//! execution semantics, and 0008 leaves them to an engine to implement or refuse. Today they
//! still fail as [`CompileError::UnknownType`], and nothing inside one is flattened.

use super::{BusTypeClash, CompileError};
use crate::document::{
    Block, BusType, CodeBuild, CodeBuildStep, CodeDefine, Endpoint, Model, SubcktDef,
    SubsystemModel, Wire,
};
use crate::params::scope::{Scope, ScopeError};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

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
/// definition body — including the definitions a group hoists.
pub fn flatten(model: &Model) -> Result<Flattened, CompileError> {
    let mut out = model.clone();
    let mut top = Parents::new();
    let mut defs = BTreeMap::new();
    let mut nets = Vec::new();
    let mut hoist = Hoist::new(model);

    if model.blocks.iter().any(is_virtual_subsystem) {
        check_ids(&model.blocks, &model.wires)?;
        let sheet: BTreeSet<&str> = model.params.iter().map(|p| p.name.as_str()).collect();
        let mut level = Level {
            parents: &mut top,
            nets: &mut nets,
            hoist: &mut hoist,
            visible: &|name| sheet.contains(name),
        };
        let (blocks, wires) =
            flatten_level(&model.blocks, &model.wires, &Scope::default(), &mut level)?;
        out.blocks = blocks;
        out.wires = wires;
    }
    out.subckt_defs.append(&mut hoist.defs);

    // A worklist rather than a loop over a fixed list: a group inside a definition body may
    // hoist a definition of its own, which is then flattened in turn.
    let mut index = 0;
    while index < out.subckt_defs.len() {
        let def = &mut out.subckt_defs[index];
        let mut parents = Parents::new();
        if def.blocks.iter().any(is_virtual_subsystem) {
            check_ids(&def.blocks, &def.wires)?;
            // Inside a definition, a name the groups do not declare may be the definition's own
            // formal as well as a sheet parameter; either is left for the passes after this.
            let visible: BTreeSet<&str> = model
                .params
                .iter()
                .chain(def.params.iter())
                .map(|p| p.name.as_str())
                .collect();
            let mut level = Level {
                parents: &mut parents,
                nets: &mut nets,
                hoist: &mut hoist,
                visible: &|name| visible.contains(name),
            };
            let (blocks, wires) =
                flatten_level(&def.blocks, &def.wires, &Scope::default(), &mut level)?;
            def.blocks = blocks;
            def.wires = wires;
        }
        defs.insert(def.id.clone(), parents);
        out.subckt_defs.append(&mut hoist.defs);
        index += 1;
    }

    out.bus_types.append(&mut hoist.buses);
    if !hoist.steps.is_empty() {
        out.code_build
            .get_or_insert_with(|| CodeBuild {
                includes: Vec::new(),
                defines: Vec::new(),
                flags: Vec::new(),
                libs: Vec::new(),
                steps: Vec::new(),
                extra: Map::new(),
            })
            .steps
            .append(&mut hoist.steps);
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

/// What groups hoist to the sheet, and who already owns each id there (rule 3 of #189, and
/// gsim-core#197 for bus types).
struct Hoist {
    def_owner: BTreeMap<String, String>,
    step_owner: BTreeMap<String, String>,
    /// Bus type name -> its first owner and the members that owner declared.
    bus_owner: BTreeMap<String, (String, Vec<String>)>,
    defs: Vec<SubcktDef>,
    steps: Vec<CodeBuildStep>,
    buses: Vec<BusType>,
}

impl Hoist {
    fn new(model: &Model) -> Hoist {
        let top = || TOP.to_string();
        Hoist {
            def_owner: model
                .subckt_defs
                .iter()
                .map(|d| (d.id.clone(), top()))
                .collect(),
            step_owner: model
                .code_build
                .iter()
                .flat_map(|plan| plan.steps.iter())
                .map(|s| (s.id.clone(), top()))
                .collect(),
            // A sheet that repeats a name itself is refused once flattening is done
            // (`bus::refuse_a_name_declared_twice`, #228); until then the first sheet
            // declaration is the one a group is compared with.
            bus_owner: model
                .bus_types
                .iter()
                .rev()
                .fold(BTreeMap::new(), |mut m, b| {
                    m.insert(b.name.clone(), (top(), b.members.clone()));
                    m
                }),
            defs: Vec::new(),
            steps: Vec::new(),
            buses: Vec::new(),
        }
    }

    /// Hoists `body`'s own `subckt_defs`, `code_build` and `bus_types`, owned by `group`.
    /// `scope` is the group's own, for the one check a hoisted define needs.
    fn take(
        &mut self,
        group: &str,
        body: &SubsystemModel,
        scope: &Scope,
    ) -> Result<(), CompileError> {
        if let Some(raw) = body.extra.get("subckt_defs").filter(|v| !v.is_null()) {
            let defs: Vec<SubcktDef> = serde_json::from_value(raw.clone())
                .map_err(|_| unsupported(group, "subckt_defs"))?;
            for def in defs {
                if let Some(first) = self.def_owner.insert(def.id.clone(), group.to_string()) {
                    return Err(CompileError::SubsystemSubcktDefClash {
                        id: def.id,
                        first,
                        second: group.to_string(),
                    });
                }
                self.defs.push(def);
            }
        }
        if let Some(raw) = body.extra.get("code_build").filter(|v| !v.is_null()) {
            let plan: CodeBuild = serde_json::from_value(raw.clone())
                .map_err(|_| unsupported(group, "code_build"))?;
            for define in plan
                .defines
                .iter()
                .chain(plan.steps.iter().flat_map(|s| s.defines.iter()))
            {
                if let Some(from) = define.from.as_deref().filter(|f| scope.declares(f)) {
                    return Err(CompileError::SubsystemBadParam {
                        block: group.to_string(),
                        name: from.to_string(),
                        reason: format!(
                            "build define '{}' reads it, but a group's build is hoisted to the sheet, where '{from}' means the sheet's value rather than the group's -- give the value a sheet parameter, or write it as a literal",
                            define.name
                        ),
                    });
                }
            }
            for step in plan.steps.iter() {
                if let Some(first) = self.step_owner.insert(step.id.clone(), group.to_string()) {
                    return Err(CompileError::SubsystemCodeBuildClash {
                        id: step.id.clone(),
                        first,
                        second: group.to_string(),
                    });
                }
                self.steps.push(with_plan_level(&plan, step));
            }
        }
        if let Some(raw) = body.extra.get("bus_types").filter(|v| !v.is_null()) {
            let buses: Vec<BusType> =
                serde_json::from_value(raw.clone()).map_err(|_| unsupported(group, "bus_types"))?;
            for bus in buses {
                match self.bus_owner.get(&bus.name) {
                    // 0011 §1: the type is its name and its ordered members, nothing else.
                    Some((_, members)) if *members == bus.members => {}
                    Some((first, members)) => {
                        return Err(CompileError::SubsystemBusTypeClash(Box::new(
                            BusTypeClash {
                                name: bus.name,
                                first: first.clone(),
                                first_members: members.clone(),
                                second: group.to_string(),
                                second_members: bus.members,
                            },
                        )));
                    }
                    None => {
                        self.bus_owner
                            .insert(bus.name.clone(), (group.to_string(), bus.members.clone()));
                        self.buses.push(bus);
                    }
                }
            }
        }
        Ok(())
    }
}

/// `step` carrying its plan's plan-level settings, so that hoisted into the sheet's plan they
/// still apply to it and to nothing else. A plan-level define the step redefines is replaced
/// in place, as 0009 §7 does when the plan is resolved.
fn with_plan_level(plan: &CodeBuild, step: &CodeBuildStep) -> CodeBuildStep {
    let mut defines: Vec<CodeDefine> = plan.defines.clone();
    for define in &step.defines {
        match defines.iter_mut().find(|d| d.name == define.name) {
            Some(slot) => *slot = define.clone(),
            None => defines.push(define.clone()),
        }
    }
    let joined = |a: &[String], b: &[String]| a.iter().chain(b).cloned().collect();
    CodeBuildStep {
        includes: joined(&plan.includes, &step.includes),
        defines,
        flags: joined(&plan.flags, &step.flags),
        libs: joined(&plan.libs, &step.libs),
        ..step.clone()
    }
}

fn unsupported(block: &str, key: &str) -> CompileError {
    CompileError::SubsystemUnsupportedContent {
        block: block.to_string(),
        key: key.to_string(),
    }
}

fn scope_error(block: &str, e: ScopeError) -> CompileError {
    match e {
        ScopeError::Clash {
            name,
            first,
            second,
        } => CompileError::SubsystemParamClash {
            block: block.to_string(),
            name,
            first: first.to_string(),
            second: second.to_string(),
        },
        ScopeError::Bad { name, reason } => CompileError::SubsystemBadParam {
            block: block.to_string(),
            name,
            reason,
        },
    }
}

/// What every level of one flattening shares.
struct Level<'a> {
    parents: &'a mut Parents,
    nets: &'a mut Vec<Value>,
    hoist: &'a mut Hoist,
    /// Whether a name no group declares exists where the outermost group sits.
    visible: &'a dyn Fn(&str) -> bool,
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

/// How an owner that is not a subsystem block — the sheet itself — is named in a refusal.
pub const TOP: &str = "<top level>";

/// One level: every virtual subsystem among `blocks` replaced by its (already flattened)
/// contents, in its place, with its ports spliced. `scope` is the parameter scope `blocks` were
/// drawn in.
fn flatten_level(
    blocks: &[Block],
    wires: &[Wire],
    scope: &Scope,
    level: &mut Level,
) -> Result<(Vec<Block>, Vec<Wire>), CompileError> {
    let mut out_blocks = Vec::with_capacity(blocks.len());
    let mut out_wires = wires.to_vec();
    for block in blocks {
        if !is_virtual_subsystem(block) {
            out_blocks.push(scoped(block, scope)?);
            continue;
        }
        let empty = SubsystemModel::default();
        let body = block.subsystem_model().unwrap_or(&empty);
        let inner_scope = scope
            .enter(
                body.parent_param_aliases.as_deref().unwrap_or(&[]),
                body.params.as_deref().unwrap_or(&[]),
                level.visible,
            )
            .map_err(|e| scope_error(&block.id, e))?;
        level.hoist.take(&block.id, body, &inner_scope)?;
        for child in body.blocks() {
            level.parents.insert(child.id.clone(), block.id.clone());
        }
        if let Some(declared) = &body.nets {
            level.nets.extend(declared.iter().cloned());
        }
        let (inner_blocks, inner_wires) =
            flatten_level(body.blocks(), body.wires(), &inner_scope, level)?;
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

/// `block` with every §5.3 value it carries — `params` and `ic`, what `params::substitute`
/// reads — rewritten out of the group scope it was drawn in. A value that cannot be is
/// refused at this block, the one whose value is at fault.
fn scoped(block: &Block, scope: &Scope) -> Result<Block, CompileError> {
    let mut out = block.clone();
    if scope.is_empty() {
        return Ok(out);
    }
    for (field, map) in [
        ("parameter", &mut out.params),
        ("initial condition", &mut out.ic),
    ] {
        for (key, value) in map.iter_mut() {
            let site = format!("block '{}' {field} '{key}'", block.id);
            scope
                .rewrite(value, &site)
                .map_err(|e| scope_error(&block.id, e))?;
        }
    }
    Ok(out)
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
