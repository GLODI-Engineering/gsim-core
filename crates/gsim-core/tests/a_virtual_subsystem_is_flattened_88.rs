//! gsim-core#88: a `hierarchy.subsystem.virtual` is flattened by the compiler.
//!
//! `docs/decisions/0008` decided that a virtual subsystem is a universal component — it means
//! "these blocks are drawn together" and resolves into exactly one thing, its contents inlined
//! with its inport/outport wires spliced through. So the property every test here leans on is:
//! **a grouped sheet compiles to the same netlist as the sheet with the grouping undone by
//! hand.** Not a similar netlist; the same bytes.
//!
//! The grouped sheets are produced by [`group`], a line-for-line port of the editor's own
//! `canvas/group-blocks.ts` (`omni-schematics` `main`), so what is compiled here is the shape
//! Ctrl+G actually writes rather than a shape this crate would find convenient.
//!
//! Refusals are matched by their L4 `code`, the API a consumer branches on.

use gsim_core::compile::{compile, spec, CompileError};
use gsim_core::diagnostic::Diagnostic;
use gsim_core::document::GsimSchDocument;
use serde_json::{json, Value};

fn block(id: &str, r#type: &str, paradigm: &str, domain: &str, params: Value) -> Value {
    json!({
        "id": id, "type": r#type, "paradigm": paradigm, "domain": domain, "fidelity": "ideal",
        "position": [0, 0], "rotation": 0, "mirror": "none", "params": params, "ic": {},
        "subsystem": null
    })
}

fn wire(id: &str, from: (&str, &str), to: (&str, &str), kind: &str) -> Value {
    json!({
        "id": id,
        "from": { "block": from.0, "port": from.1 },
        "to": { "block": to.0, "port": to.1 },
        "kind": kind, "waypoints": [], "pinned": false, "net": null
    })
}

const PE: &str = "physical-electrical";

/// An RC charged from a DC source, beside a signal chain whose result travels by tag to a
/// second gain. Both kinds of wire, so both kinds of splice, and a Goto/From pair whose
/// visibility the caller chooses.
fn flat_sheet(goto_visibility: &str) -> Value {
    let blocks = vec![
        block(
            "V1",
            "source.voltage.dc",
            "physical-network",
            PE,
            json!({ "V": 10.0 }),
        ),
        block(
            "R1",
            "passive.resistor",
            "physical-network",
            PE,
            json!({ "R": 1000.0 }),
        ),
        block(
            "C1",
            "passive.capacitor",
            "physical-network",
            PE,
            json!({ "C": 1e-6 }),
        ),
        block("gnd1", "routing.ground", "physical-network", PE, json!({})),
        block("gnd2", "routing.ground", "physical-network", PE, json!({})),
        block(
            "step1",
            "signal.step",
            "signal-flow",
            "signal",
            json!({ "t_step": 1e-3, "before": 0.0, "after": 1.0 }),
        ),
        block(
            "gain1",
            "control.gain",
            "signal-flow",
            "signal",
            json!({ "k": 2.0 }),
        ),
        block(
            "integ1",
            "control.integrator",
            "signal-flow",
            "signal",
            json!({}),
        ),
        block(
            "goto1",
            "routing.goto",
            "routing",
            "signal",
            json!({ "tag": "Y", "visibility": goto_visibility }),
        ),
        block(
            "from1",
            "routing.from",
            "routing",
            "signal",
            json!({ "tag": "Y" }),
        ),
        block(
            "gain2",
            "control.gain",
            "signal-flow",
            "signal",
            json!({ "k": 3.0 }),
        ),
    ];
    let wires = vec![
        wire("w1", ("V1", "p"), ("R1", "p"), PE),
        wire("w2", ("R1", "n"), ("C1", "p"), PE),
        wire("w3", ("C1", "n"), ("gnd2", "gnd"), PE),
        wire("w4", ("V1", "n"), ("gnd1", "gnd"), PE),
        wire("w5", ("step1", "out"), ("gain1", "in"), "signal"),
        wire("w6", ("gain1", "out"), ("integ1", "in"), "signal"),
        wire("w7", ("integ1", "out"), ("goto1", "in"), "signal"),
        wire("w8", ("from1", "out"), ("gain2", "in"), "signal"),
    ];
    json!({ "id": "top", "name": "Top", "grid": 10, "params": [], "blocks": blocks,
            "wires": wires, "lines": [], "nets": [], "simulation": {}, "metadata": {},
            "subckt_defs": [] })
}

/// `groupBlocksIntoSubsystem` from the editor's `canvas/group-blocks.ts`, ported to JSON with
/// deterministic ids in place of `crypto.randomUUID()`.
///
/// One boundary port per `(direction, inner endpoint)`; a crossing wire keeps its own id and
/// `net` and has its in-group end moved onto the subsystem's port; the boundary block is the
/// one `createBlockFromMetadata` makes, with `params.id` and `params.kind` set.
fn group(model: &mut Value, ids: &[&str], subsystem_id: &str) {
    let in_group = |b: &str| ids.contains(&b);
    let blocks = model["blocks"].as_array().unwrap().clone();
    let wires = model["wires"].as_array().unwrap().clone();
    let mut inner_blocks: Vec<Value> = blocks
        .iter()
        .filter(|b| in_group(b["id"].as_str().unwrap()))
        .cloned()
        .collect();
    let ends = |w: &Value| {
        (
            w["from"]["block"].as_str().unwrap().to_string(),
            w["to"]["block"].as_str().unwrap().to_string(),
        )
    };
    let mut subsystem_wires: Vec<Value> = wires
        .iter()
        .filter(|w| {
            let (f, t) = ends(w);
            in_group(&f) && in_group(&t)
        })
        .cloned()
        .collect();
    let mut parent_wires: Vec<Value> = wires
        .iter()
        .filter(|w| {
            let (f, t) = ends(w);
            !in_group(&f) && !in_group(&t)
        })
        .cloned()
        .collect();

    let mut boundary_by_inner: Vec<(String, String)> = Vec::new();
    let (mut in_count, mut out_count) = (0, 0);
    let mut ports = Vec::new();
    for w in wires.iter().filter(|w| {
        let (f, t) = ends(w);
        in_group(&f) != in_group(&t)
    }) {
        let from_in_group = in_group(w["from"]["block"].as_str().unwrap());
        let inner = if from_in_group { &w["from"] } else { &w["to"] };
        let direction = if from_in_group { "out" } else { "in" };
        let key = format!("{direction}:{}:{}", inner["block"], inner["port"]);
        let kind = w["kind"].as_str().unwrap();
        let port_id = match boundary_by_inner.iter().find(|(k, _)| *k == key) {
            Some((_, id)) => id.clone(),
            None => {
                let (port_id, r#type, boundary_port) = if direction == "in" {
                    in_count += 1;
                    (format!("in{in_count}"), "hierarchy.inport", "out")
                } else {
                    out_count += 1;
                    (format!("out{out_count}"), "hierarchy.outport", "in")
                };
                let boundary_id = format!("{subsystem_id}-{port_id}");
                let mut boundary = block(
                    &boundary_id,
                    r#type,
                    "signal-flow",
                    "signal",
                    json!({ "id": port_id, "kind": kind }),
                );
                boundary["label"] = json!(port_id);
                inner_blocks.push(boundary);
                let inner_end = (
                    inner["block"].as_str().unwrap(),
                    inner["port"].as_str().unwrap(),
                );
                let wire_id = format!("{subsystem_id}-w-{port_id}");
                subsystem_wires.push(if direction == "in" {
                    wire(&wire_id, (&boundary_id, boundary_port), inner_end, kind)
                } else {
                    wire(&wire_id, inner_end, (&boundary_id, boundary_port), kind)
                });
                ports.push(json!({ "id": port_id, "direction": direction, "kind": kind,
                                   "boundary_block": boundary_id }));
                boundary_by_inner.push((key, port_id.clone()));
                port_id
            }
        };
        let mut rewired = w.clone();
        let end = if from_in_group { "from" } else { "to" };
        rewired[end] = json!({ "block": subsystem_id, "port": port_id });
        rewired["waypoints"] = json!([]);
        parent_wires.push(rewired);
    }

    let subsystem = json!({
        "id": format!("{subsystem_id}-inner"), "name": "Subsystem", "grid": 10, "params": [],
        "blocks": inner_blocks, "wires": subsystem_wires, "lines": [], "nets": [],
        "simulation": {}, "metadata": {}, "ports": ports, "parent_param_aliases": []
    });
    let mut subsystem_block = block(
        subsystem_id,
        "hierarchy.subsystem.virtual",
        "hierarchy",
        "signal",
        json!({}),
    );
    subsystem_block["fidelity"] = json!("n_a");
    subsystem_block["label"] = json!("Subsystem");
    subsystem_block["subsystem"] = subsystem;
    let mut new_blocks: Vec<Value> = blocks
        .into_iter()
        .filter(|b| !in_group(b["id"].as_str().unwrap()))
        .collect();
    new_blocks.push(subsystem_block);
    model["blocks"] = json!(new_blocks);
    model["wires"] = json!(parent_wires);
}

/// `model`'s blocks reordered to `order` — the hand-flattened sheet, whose blocks sit where
/// the flattening pass puts them: a subsystem's contents in its place, in body order.
fn reordered(model: &Value, order: &[&str]) -> Value {
    let mut out = model.clone();
    let blocks = model["blocks"].as_array().unwrap();
    assert_eq!(blocks.len(), order.len(), "the order must name every block");
    out["blocks"] = json!(order
        .iter()
        .map(|id| blocks.iter().find(|b| b["id"] == *id).unwrap().clone())
        .collect::<Vec<_>>());
    out
}

/// Loaded through the document loader, as a `.gsim_sch` on disk would be.
fn compiled(model: &Value) -> Result<String, String> {
    let text = json!({ "schema_version": 2, "model": model }).to_string();
    let doc = GsimSchDocument::from_json(&text).unwrap_or_else(|e| panic!("did not load: {e}"));
    compile(&doc.model, "general-simulator")
        .map(|out| out.netlist)
        .map_err(|e| Diagnostic::from_compile_error(&e).code)
}

fn netlist(model: &Value) -> String {
    compiled(model).unwrap_or_else(|code| panic!("refused with {code}"))
}

fn refusal(model: &Value) -> String {
    match compiled(model) {
        Ok(netlist) => panic!("compiled, expected a refusal:\n{netlist}"),
        Err(code) => code,
    }
}

#[test]
fn a_grouped_sheet_compiles_to_the_netlist_of_its_hand_flattened_equivalent() {
    let flat = flat_sheet("global");
    let mut grouped = flat.clone();
    group(&mut grouped, &["R1", "C1", "gain1", "integ1"], "sub1");

    let by_hand = reordered(
        &flat,
        &[
            "V1", "gnd1", "gnd2", "step1", "goto1", "from1", "gain2", "R1", "C1", "gain1", "integ1",
        ],
    );
    assert_eq!(netlist(&grouped), netlist(&by_hand));
}

#[test]
fn a_two_level_nested_sheet_compiles_to_the_netlist_of_its_hand_flattened_equivalent() {
    let flat = flat_sheet("global");
    let mut nested = flat.clone();
    // Group once, then group that subsystem together with two of its neighbours: the outer
    // subsystem's boundary now wires to the inner one's ports, which is the case a one-level
    // splice could get right by accident.
    group(&mut nested, &["R1", "C1", "gain1", "integ1"], "sub1");
    group(&mut nested, &["sub1", "gnd2", "goto1"], "sub2");
    assert_eq!(
        nested["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|b| b["type"] == "hierarchy.subsystem.virtual")
            .count(),
        1,
        "the outer level holds one subsystem, and the inner one is inside it"
    );

    let by_hand = reordered(
        &flat,
        &[
            "V1", "gnd1", "step1", "from1", "gain2", "gnd2", "goto1", "R1", "C1", "gain1", "integ1",
        ],
    );
    assert_eq!(netlist(&nested), netlist(&by_hand));
}

#[test]
fn the_flattened_netlist_has_the_same_cards_as_the_sheet_before_grouping() {
    // Order aside, grouping changes nothing at all: same cards, same node names.
    let flat = flat_sheet("global");
    let mut nested = flat.clone();
    group(&mut nested, &["R1", "C1", "gain1", "integ1"], "sub1");
    group(&mut nested, &["sub1", "gnd2", "goto1"], "sub2");
    let sorted = |text: String| {
        let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
        lines.sort();
        lines
    };
    assert_eq!(sorted(netlist(&nested)), sorted(netlist(&flat)));
}

#[test]
fn the_virtual_subsystem_is_a_universal_component_the_library_describes() {
    assert!(
        spec::universal_types().any(|t| t == "hierarchy.subsystem.virtual"),
        "universal_types() is what tells the editor it may draw one without asking"
    );
    assert!(gsim_core::compile::library::catalog()
        .components
        .iter()
        .any(|c| c.component.id == "hierarchy.subsystem.virtual" && c.compilable));
}

#[test]
fn an_empty_virtual_subsystem_compiles_to_nothing() {
    let mut model = flat_sheet("global");
    let mut empty = block(
        "sub0",
        "hierarchy.subsystem.virtual",
        "hierarchy",
        "signal",
        json!({}),
    );
    empty["subsystem"] = Value::Null;
    model["blocks"].as_array_mut().unwrap().push(empty);
    assert_eq!(netlist(&model), netlist(&flat_sheet("global")));
}

// --- §10.1: three visibilities, three different things -------------------------------------

/// The flat sheet with `goto1` grouped into `sub1` together with the integrator that drives
/// it, and `from1` left at the top level.
fn goto_inside_from_outside(visibility: &str) -> Value {
    let mut model = flat_sheet(visibility);
    group(&mut model, &["integ1", "goto1"], "sub1");
    model
}

#[test]
fn a_local_goto_is_not_seen_from_outside_its_subsystem() {
    assert_eq!(
        refusal(&goto_inside_from_outside("local")),
        "unresolved-from-tag"
    );
}

#[test]
fn a_scoped_goto_is_not_seen_from_its_subsystems_parent() {
    assert_eq!(
        refusal(&goto_inside_from_outside("scoped")),
        "unresolved-from-tag"
    );
}

#[test]
fn a_global_goto_is_seen_from_anywhere() {
    netlist(&goto_inside_from_outside("global"));
}

#[test]
fn a_local_goto_is_seen_by_a_from_in_the_same_subsystem_and_not_by_one_nested_below_it() {
    let mut model = flat_sheet("local");
    group(&mut model, &["integ1", "goto1", "from1", "gain2"], "sub1");
    netlist(&model);

    let mut model = flat_sheet("local");
    group(&mut model, &["from1", "gain2"], "sub2");
    group(&mut model, &["integ1", "goto1", "sub2"], "sub1");
    assert_eq!(refusal(&model), "unresolved-from-tag");
}

#[test]
fn a_scoped_goto_is_seen_by_a_from_nested_below_it() {
    let mut model = flat_sheet("scoped");
    group(&mut model, &["from1", "gain2"], "sub2");
    group(&mut model, &["integ1", "goto1", "sub2"], "sub1");
    netlist(&model);
}

#[test]
fn a_top_level_goto_is_seen_by_a_from_inside_a_subsystem_unless_it_is_local() {
    for (visibility, resolves) in [("local", false), ("scoped", true), ("global", true)] {
        let mut model = flat_sheet(visibility);
        group(&mut model, &["from1", "gain2"], "sub1");
        assert_eq!(compiled(&model).is_ok(), resolves, "{visibility}");
    }
}

#[test]
fn a_goto_with_no_visibility_is_local_as_the_library_declares() {
    let mut model = flat_sheet("local");
    model["blocks"][8]["params"]
        .as_object_mut()
        .unwrap()
        .remove("visibility");
    // Flat, every pair shares the one top level, so local resolves exactly as it always has.
    netlist(&model);
    group(&mut model, &["from1", "gain2"], "sub1");
    assert_eq!(refusal(&model), "unresolved-from-tag");
}

// --- gsim-core#188: two candidates are refused, not tie-broken -----------------------------

/// `model` with a second chain sending on tag `"Y"`: `step2` into `goto2` (at `visibility`),
/// and `from2` into `gain3`. Its gain is 4 and its driver is `step2`, so a netlist says which
/// Goto each `From` bound to: `gain2 ... in=integ1` is the first pair, `gain3 ... in=step2`
/// the second.
fn with_second_pair(mut model: Value, visibility: &str) -> Value {
    let blocks = model["blocks"].as_array_mut().unwrap();
    blocks.push(block(
        "step2",
        "signal.step",
        "signal-flow",
        "signal",
        json!({ "t_step": 2e-3, "before": 0.0, "after": 1.0 }),
    ));
    blocks.push(block(
        "goto2",
        "routing.goto",
        "routing",
        "signal",
        json!({ "tag": "Y", "visibility": visibility }),
    ));
    blocks.push(block(
        "from2",
        "routing.from",
        "routing",
        "signal",
        json!({ "tag": "Y" }),
    ));
    blocks.push(block(
        "gain3",
        "control.gain",
        "signal-flow",
        "signal",
        json!({ "k": 4.0 }),
    ));
    let wires = model["wires"].as_array_mut().unwrap();
    wires.push(wire("w9", ("step2", "out"), ("goto2", "in"), "signal"));
    wires.push(wire("w10", ("from2", "out"), ("gain3", "in"), "signal"));
    model
}

#[test]
fn local_pairs_on_one_tag_at_two_levels_each_bind_their_own_goto() {
    // Flat, the two pairs share the one top level, so each From sees both Gotos.
    let flat = with_second_pair(flat_sheet("local"), "local");
    assert_eq!(refusal(&flat), "ambiguous-from-tag");

    // Grouped, each level resolves its own `local` tag and neither sees the other's.
    let mut model = flat;
    group(&mut model, &["step2", "goto2", "from2", "gain3"], "sub1");
    let netlist = netlist(&model);
    assert!(
        netlist.contains("gain2 kind=gain k=3 in=integ1\n"),
        "{netlist}"
    );
    assert!(
        netlist.contains("gain3 kind=gain k=4 in=step2\n"),
        "{netlist}"
    );
}

#[test]
fn a_from_that_sees_a_global_and_a_scoped_goto_on_its_tag_is_refused_not_tie_broken() {
    // The #188 example: a `global` "Y" at the top level and a `scoped` "Y" in `sub1`, with a
    // From inside `sub1`. §10.1's old "nearest enclosing" prose would bind it to the scoped
    // one; the owner's decision is that two visible candidates are an error.
    let mut model = with_second_pair(flat_sheet("global"), "scoped");
    group(&mut model, &["step2", "goto2", "from2", "gain3"], "sub1");
    let text = json!({ "schema_version": 2, "model": model }).to_string();
    let doc = GsimSchDocument::from_json(&text).unwrap();
    match compile(&doc.model, "general-simulator") {
        Err(CompileError::AmbiguousFromTag {
            block,
            tag,
            candidates,
        }) => {
            assert_eq!(block, "from2");
            assert_eq!(tag, "Y");
            assert_eq!(candidates, ["goto1", "goto2"]);
        }
        other => panic!("expected ambiguous-from-tag on from2, got {other:?}"),
    }
    assert_eq!(refusal(&model), "ambiguous-from-tag");
}

// --- What flattening refuses, by name ------------------------------------------------------

fn grouped_rc() -> Value {
    let mut model = flat_sheet("global");
    group(&mut model, &["R1", "C1"], "sub1");
    model
}

fn body(model: &mut Value) -> &mut Value {
    let blocks = model["blocks"].as_array_mut().unwrap();
    &mut blocks.iter_mut().find(|b| b["id"] == "sub1").unwrap()["subsystem"]
}

#[test]
fn an_id_used_at_two_levels_is_refused() {
    let mut model = grouped_rc();
    // A second `V1` inside the body: once flattened, every wire naming `V1` would be ambiguous.
    let dup = block(
        "V1",
        "passive.resistor",
        "physical-network",
        PE,
        json!({ "R": 1.0 }),
    );
    body(&mut model)["blocks"].as_array_mut().unwrap().push(dup);
    assert_eq!(refusal(&model), "subsystem-duplicate-id");
}

#[test]
fn a_wire_to_a_port_the_subsystem_does_not_declare_is_refused() {
    let mut model = grouped_rc();
    model["wires"]
        .as_array_mut()
        .unwrap()
        .push(wire("wx", ("gnd1", "gnd"), ("sub1", "nope"), PE));
    assert_eq!(refusal(&model), "subsystem-unknown-port");
}

/// gsim-core#190: a body wire may only name blocks of its own body. Flattening puts every
/// level in one list, so a body wire naming a parent's block would otherwise connect to it as
/// if a wire had crossed the boundary without a port.
#[test]
fn a_body_wire_naming_a_block_outside_its_body_is_refused() {
    let mut model = grouped_rc();
    body(&mut model)["wires"].as_array_mut().unwrap().push(wire(
        "wx",
        ("C1", "n"),
        ("gnd1", "gnd"),
        PE,
    ));
    assert_eq!(refusal(&model), "subsystem-wire-crosses-boundary");
}

/// The same rule from the other side: a parent wire reaching into a body past its ports.
#[test]
fn a_parent_wire_naming_a_block_inside_a_body_is_refused() {
    let mut model = grouped_rc();
    model["wires"]
        .as_array_mut()
        .unwrap()
        .push(wire("wx", ("gnd1", "gnd"), ("C1", "n"), PE));
    assert_eq!(refusal(&model), "subsystem-wire-crosses-boundary");
}

/// And between two nested levels, where neither end is at the top.
#[test]
fn a_wire_skipping_a_nesting_level_is_refused() {
    let mut model = flat_sheet("global");
    group(&mut model, &["R1", "C1"], "sub1");
    group(&mut model, &["sub1", "gnd2"], "sub2");
    // In sub2's body, naming R1, which lives one level further down in sub1.
    let blocks = model["blocks"].as_array_mut().unwrap();
    let outer = blocks.iter_mut().find(|b| b["id"] == "sub2").unwrap();
    outer["subsystem"]["wires"]
        .as_array_mut()
        .unwrap()
        .push(wire("wx", ("R1", "n"), ("gnd2", "gnd"), PE));
    assert_eq!(refusal(&model), "subsystem-wire-crosses-boundary");
}

#[test]
fn a_port_whose_boundary_block_is_missing_is_refused() {
    let mut model = grouped_rc();
    body(&mut model)["ports"][0]["boundary_block"] = json!("not-there");
    assert_eq!(refusal(&model), "subsystem-boundary-missing");
}

/// Was refused until gsim-core#189 decided what a body's own declarations mean; the rules
/// themselves are tested in `a_grouped_subsystem_scopes_its_params_189.rs`. What stays here is
/// the property this file is about: resolving them changes nothing the hand-flattened sheet
/// would not have.
#[test]
fn parameter_aliases_and_a_body_parameter_table_resolve_like_the_flat_sheet() {
    let mut model = grouped_rc();
    model["params"] = json!([{ "name": "Rload", "value": 1000.0 }]);
    body(&mut model)["parent_param_aliases"] = json!([{ "child": "Rx", "parent": "Rload" }]);
    body(&mut model)["params"] = json!([{ "name": "Cx", "value": "{Rx / 1e9}" }]);
    let blocks = body(&mut model)["blocks"].as_array_mut().unwrap();
    for b in blocks.iter_mut() {
        if b["id"] == "R1" {
            b["params"]["R"] = json!("Rx");
        }
        if b["id"] == "C1" {
            b["params"]["C"] = json!("Cx");
        }
    }
    assert_eq!(netlist(&model), netlist(&grouped_rc()));
}

#[test]
fn an_atomic_subsystem_is_still_refused_as_an_unknown_type() {
    // 0008 §2: atomic/enabled/triggered carry execution semantics and stay an engine's to refuse.
    let mut model = grouped_rc();
    let blocks = model["blocks"].as_array_mut().unwrap();
    blocks.iter_mut().find(|b| b["id"] == "sub1").unwrap()["type"] =
        json!("hierarchy.subsystem.atomic");
    assert_eq!(refusal(&model), "unknown-type");
}

// --- The document still keeps what it does not model ---------------------------------------

#[test]
fn a_grouped_sheet_survives_a_load_and_save_unchanged() {
    let mut nested = flat_sheet("global");
    group(&mut nested, &["R1", "C1", "gain1", "integ1"], "sub1");
    group(&mut nested, &["sub1", "gnd2", "goto1"], "sub2");
    // A key from a writer newer than this crate, at the deepest level.
    let blocks = nested["blocks"].as_array_mut().unwrap();
    let outer = blocks.iter_mut().find(|b| b["id"] == "sub2").unwrap();
    let inner = outer["subsystem"]["blocks"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|b| b["id"] == "sub1")
        .unwrap();
    inner["subsystem"]["from_the_future"] = json!({ "kept": true });

    let document = json!({ "schema_version": 2, "model": nested });
    let doc = GsimSchDocument::from_json(&document.to_string()).unwrap();
    let saved: Value = serde_json::from_str(&doc.to_json_pretty().unwrap()).unwrap();
    assert_eq!(saved, document);
}
