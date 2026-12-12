//! gsim-core#197: a virtual subsystem's own `bus_types` table is hoisted to the sheet.
//!
//! The owner's decision (the issue's last comment, recorded in `docs/decisions/0011`'s
//! amendment and `docs/decisions/0008`'s): a bus type is one document-level namespace, as 0011 §4
//! already says, so a body's declaration joins the sheet's. The same name declared again with
//! the same members, in the same order, is the same type and is accepted once. The same name
//! with different members is `subsystem-bus-type-clash`, naming both owners. Nothing is renamed.
//!
//! The property most tests hold a grouped sheet to is the one flattening exists for: declaring
//! the type inside the group compiles to exactly the netlist of declaring it on the sheet.

use gsim_core::compile::compile;
use gsim_core::diagnostic::Diagnostic;
use gsim_core::document::GsimSchDocument;
use serde_json::{json, Value};

fn block(id: &str, r#type: &str, params: Value) -> Value {
    json!({ "id": id, "type": r#type, "paradigm": "signal-flow", "domain": "signal",
            "position": [0, 0], "params": params })
}

fn wire(id: &str, from: (&str, &str), to: (&str, &str), kind: &str) -> Value {
    json!({ "id": id, "kind": kind, "net": null,
            "from": { "block": from.0, "port": from.1 },
            "to": { "block": to.0, "port": to.1 } })
}

fn creator(id: &str) -> Value {
    block(id, "routing.bus_creator", json!({ "bus_type": "B" }))
}

fn selector(id: &str) -> Value {
    block(
        id,
        "routing.bus_selector",
        json!({ "bus_type": "B", "select": ["y"] }),
    )
}

fn bus_type(members: &[&str]) -> Value {
    json!([{ "name": "B", "members": members }])
}

/// A one-in, one-out virtual subsystem: `inner` plus its two boundary blocks, the inport
/// wired to `first` and `last` wired to the outport. `kind_in` is the kind of the in-port.
fn group(
    id: &str,
    kind_in: &str,
    mut inner: Vec<Value>,
    mut wires: Vec<Value>,
    first: (&str, &str),
    last: (&str, &str),
) -> Value {
    let (inp, outp) = (format!("{id}-in1"), format!("{id}-out1"));
    inner.push(block(
        &inp,
        "hierarchy.inport",
        json!({ "id": "in1", "kind": kind_in }),
    ));
    inner.push(block(
        &outp,
        "hierarchy.outport",
        json!({ "id": "out1", "kind": "signal" }),
    ));
    wires.push(wire(&format!("{id}-w-in1"), (&inp, "out"), first, kind_in));
    wires.push(wire(&format!("{id}-w-out1"), last, (&outp, "in"), "signal"));
    json!({
        "id": id, "type": "hierarchy.subsystem.virtual", "paradigm": "hierarchy",
        "domain": "signal", "fidelity": "n_a", "position": [0, 0], "params": {},
        "subsystem": {
            "id": format!("{id}-inner"), "name": "Subsystem", "grid": 10, "params": [],
            "blocks": inner, "wires": wires, "lines": [], "nets": [], "simulation": {},
            "metadata": {}, "parent_param_aliases": [],
            "ports": [
                { "id": "in1", "direction": "in", "kind": kind_in, "boundary_block": inp },
                { "id": "out1", "direction": "out", "kind": "signal", "boundary_block": outp }
            ]
        }
    })
}

/// A group with no ports and no blocks: it holds nothing but what its body declares.
fn empty_group(id: &str) -> Value {
    json!({
        "id": id, "type": "hierarchy.subsystem.virtual", "paradigm": "hierarchy",
        "domain": "signal", "fidelity": "n_a", "position": [0, 0], "params": {},
        "subsystem": { "id": format!("{id}-inner"), "name": "Empty", "grid": 10,
                       "params": [], "blocks": [], "wires": [], "ports": [] }
    })
}

/// `step1 -> [grp: mk(B) -> pick(y)] -> integ1`: the whole bundle lives inside the group.
fn bus_inside() -> Value {
    let grp = group(
        "grp",
        "signal",
        vec![creator("mk"), selector("pick")],
        vec![
            wire("b0", ("grp-in1", "out"), ("mk", "in1"), "signal"),
            wire("b1", ("mk", "out"), ("pick", "in"), "signal-bus"),
        ],
        ("mk", "in0"),
        ("pick", "out0"),
    );
    sheet(vec![grp], "grp", "signal")
}

/// `step1 -> mk(B) => [grp: pick(y)] -> integ1`: the bundle crosses the group's boundary, and
/// the sheet's creator uses the type only the group declares.
fn bus_crossing() -> Value {
    let grp = group(
        "grp",
        "signal-bus",
        vec![selector("pick")],
        vec![],
        ("pick", "in"),
        ("pick", "out0"),
    );
    let mut model = sheet(vec![creator("mk"), grp], "mk", "signal");
    let wires = model["wires"].as_array_mut().unwrap();
    // `sheet` wired step1 -> mk.in0 and mk.out1 -> integ1; mk has no `out1`, so rewire.
    wires.retain(|w| w["to"]["block"] != "integ1");
    wires.push(wire("t1", ("step1", "out"), ("mk", "in1"), "signal"));
    wires.push(wire("t2", ("mk", "out"), ("grp", "in1"), "signal-bus"));
    wires.push(wire("t3", ("grp", "out1"), ("integ1", "in"), "signal"));
    model
}

/// `step1 -> [first] ... -> integ1`, where `first` is the id of the first of `middle` and the
/// one wired to the integrator.
fn sheet(middle: Vec<Value>, first: &str, kind: &str) -> Value {
    let mut blocks = vec![block(
        "step1",
        "signal.step",
        json!({ "t_step": 1e-3, "before": 0.0, "after": 1.0 }),
    )];
    blocks.extend(middle);
    blocks.push(block("integ1", "control.integrator", json!({})));
    let to_first = if first == "mk" { "in0" } else { "in1" };
    json!({
        "id": "top", "name": "Top", "grid": 10,
        "blocks": blocks,
        "wires": [
            wire("w1", ("step1", "out"), (first, to_first), kind),
            wire("w2", (first, "out1"), ("integ1", "in"), "signal")
        ]
    })
}

/// `grp` wrapped in a second group, `outer`, so it sits two levels down.
fn nested(mut model: Value) -> Value {
    let blocks = model["blocks"].as_array_mut().unwrap();
    let at = blocks.iter().position(|b| b["id"] == "grp").unwrap();
    let grp = blocks.remove(at);
    let outer = group(
        "outer",
        "signal",
        vec![grp],
        vec![],
        ("grp", "in1"),
        ("grp", "out1"),
    );
    blocks.insert(at, outer);
    for w in model["wires"].as_array_mut().unwrap() {
        for end in ["from", "to"] {
            if w[end]["block"] == "grp" {
                w[end]["block"] = json!("outer");
            }
        }
    }
    model
}

/// The body of the group with id `id`, at any depth.
fn body<'a>(model: &'a mut Value, id: &str) -> &'a mut Value {
    fn find<'a>(blocks: &'a mut Value, id: &str) -> Option<&'a mut Value> {
        for b in blocks.as_array_mut()? {
            if b["id"] == id {
                return Some(&mut b["subsystem"]);
            }
            if b["subsystem"].is_object() {
                if let Some(found) = find(&mut b["subsystem"]["blocks"], id) {
                    return Some(found);
                }
            }
        }
        None
    }
    find(&mut model["blocks"], id).expect("no such group")
}

fn compiled(model: &Value) -> Result<String, Box<Diagnostic>> {
    let text = json!({ "schema_version": 2, "model": model }).to_string();
    let doc = GsimSchDocument::from_json(&text).unwrap_or_else(|e| panic!("did not load: {e}"));
    compile(&doc.model, "general-simulator")
        .map(|out| out.netlist)
        .map_err(|e| Box::new(Diagnostic::from_compile_error(&e)))
}

fn netlist(model: &Value) -> String {
    compiled(model).unwrap_or_else(|d| panic!("refused with {}: {}", d.code, d.message))
}

fn refusal(model: &Value) -> Box<Diagnostic> {
    match compiled(model) {
        Ok(netlist) => panic!("compiled, expected a refusal:\n{netlist}"),
        Err(d) => d,
    }
}

/// `model` with `B` declared on the sheet and nowhere else: what hoisting must be equal to.
fn declared_on_the_sheet(model: &Value) -> Value {
    let mut model = model.clone();
    model["bus_types"] = bus_type(&["x", "y"]);
    model
}

// --- A body's bus type is a sheet bus type --------------------------------------------------------

#[test]
fn a_bus_inside_a_group_using_the_groups_own_type_compiles() {
    let mut model = bus_inside();
    body(&mut model, "grp")["bus_types"] = bus_type(&["x", "y"]);
    assert_eq!(
        netlist(&model),
        netlist(&declared_on_the_sheet(&bus_inside()))
    );
}

#[test]
fn a_bundle_crossing_the_group_boundary_on_the_groups_type_compiles() {
    let mut model = bus_crossing();
    body(&mut model, "grp")["bus_types"] = bus_type(&["x", "y"]);
    assert_eq!(
        netlist(&model),
        netlist(&declared_on_the_sheet(&bus_crossing()))
    );
}

#[test]
fn a_type_declared_two_levels_down_is_seen_by_the_bundle_that_uses_it() {
    let mut model = nested(bus_inside());
    body(&mut model, "grp")["bus_types"] = bus_type(&["x", "y"]);
    assert_eq!(
        netlist(&model),
        netlist(&declared_on_the_sheet(&nested(bus_inside())))
    );

    let mut model = nested(bus_crossing());
    body(&mut model, "grp")["bus_types"] = bus_type(&["x", "y"]);
    assert_eq!(
        netlist(&model),
        netlist(&declared_on_the_sheet(&nested(bus_crossing())))
    );
}

// --- The same declaration twice is one type -----------------------------------------------------

#[test]
fn the_sheet_and_a_group_declaring_identical_members_are_one_type() {
    let mut model = declared_on_the_sheet(&bus_inside());
    body(&mut model, "grp")["bus_types"] = bus_type(&["x", "y"]);
    assert_eq!(
        netlist(&model),
        netlist(&declared_on_the_sheet(&bus_inside()))
    );
}

#[test]
fn two_sibling_groups_declaring_identical_members_are_one_type() {
    let mut model = bus_crossing();
    model["blocks"]
        .as_array_mut()
        .unwrap()
        .insert(1, empty_group("other"));
    body(&mut model, "other")["bus_types"] = bus_type(&["x", "y"]);
    body(&mut model, "grp")["bus_types"] = bus_type(&["x", "y"]);
    assert_eq!(
        netlist(&model),
        netlist(&declared_on_the_sheet(&bus_crossing()))
    );
}

#[test]
fn a_group_and_the_group_inside_it_declaring_identical_members_are_one_type() {
    let mut model = nested(bus_inside());
    body(&mut model, "outer")["bus_types"] = bus_type(&["x", "y"]);
    body(&mut model, "grp")["bus_types"] = bus_type(&["x", "y"]);
    assert_eq!(
        netlist(&model),
        netlist(&declared_on_the_sheet(&nested(bus_inside())))
    );
}

/// Identity is the type 0011 §1 defines -- a name and an ordered member list. A `doc` string
/// says something *about* the type and is not part of it, so two that differ only there are
/// the same type, and the first declaration's text is the one kept.
#[test]
fn a_differing_doc_string_does_not_make_a_different_type() {
    let mut model = declared_on_the_sheet(&bus_inside());
    model["bus_types"][0]["doc"] = json!("the sheet's words");
    body(&mut model, "grp")["bus_types"] =
        json!([{ "name": "B", "members": ["x", "y"], "doc": "the group's words" }]);
    let mut expected = declared_on_the_sheet(&bus_inside());
    expected["bus_types"][0]["doc"] = json!("the sheet's words");
    assert_eq!(netlist(&model), netlist(&expected));
}

// --- The same name with other members is refused --------------------------------------------

#[test]
fn the_sheet_and_a_group_declaring_other_members_clash_naming_both_owners() {
    let mut model = declared_on_the_sheet(&bus_inside());
    body(&mut model, "grp")["bus_types"] = bus_type(&["x", "y", "z"]);
    let d = refusal(&model);
    assert_eq!(d.code, "subsystem-bus-type-clash", "{}", d.message);
    assert_eq!(d.fields["name"], json!("B"));
    assert_eq!(d.fields["first"], json!("<top level>"));
    assert_eq!(d.fields["second"], json!("grp"));
    assert_eq!(d.fields["first_members"], json!(["x", "y"]));
    assert_eq!(d.fields["second_members"], json!(["x", "y", "z"]));
    assert_eq!(d.at.as_ref().unwrap().blocks, vec!["grp".to_string()]);
    assert!(
        d.message.contains("<top level>") && d.message.contains("'grp'"),
        "{}",
        d.message
    );
}

/// 0011 §1: the order is part of the declared type -- it is the order a creator's pins are
/// drawn in -- so the same members reordered are another type, not the same one.
#[test]
fn the_same_members_in_another_order_clash() {
    let mut model = declared_on_the_sheet(&bus_inside());
    body(&mut model, "grp")["bus_types"] = bus_type(&["y", "x"]);
    let d = refusal(&model);
    assert_eq!(d.code, "subsystem-bus-type-clash", "{}", d.message);
}

#[test]
fn two_sibling_groups_declaring_other_members_clash_naming_both() {
    let mut model = bus_crossing();
    model["blocks"]
        .as_array_mut()
        .unwrap()
        .insert(1, empty_group("other"));
    body(&mut model, "other")["bus_types"] = bus_type(&["x"]);
    body(&mut model, "grp")["bus_types"] = bus_type(&["x", "y"]);
    let d = refusal(&model);
    assert_eq!(d.code, "subsystem-bus-type-clash", "{}", d.message);
    assert_eq!(d.fields["first"], json!("other"));
    assert_eq!(d.fields["second"], json!("grp"));
    assert_eq!(
        d.at.as_ref().unwrap().blocks,
        vec!["other".to_string(), "grp".to_string()]
    );
}

#[test]
fn a_group_and_the_group_inside_it_declaring_other_members_clash() {
    let mut model = nested(bus_inside());
    body(&mut model, "outer")["bus_types"] = bus_type(&["x", "y"]);
    body(&mut model, "grp")["bus_types"] = bus_type(&["y"]);
    let d = refusal(&model);
    assert_eq!(d.code, "subsystem-bus-type-clash", "{}", d.message);
    assert_eq!(d.fields["first"], json!("outer"));
    assert_eq!(d.fields["second"], json!("grp"));
}

#[test]
fn one_group_declaring_one_name_twice_with_other_members_clashes_with_itself() {
    let mut model = bus_inside();
    body(&mut model, "grp")["bus_types"] = json!([
        { "name": "B", "members": ["x", "y"] },
        { "name": "B", "members": ["x"] }
    ]);
    let d = refusal(&model);
    assert_eq!(d.code, "subsystem-bus-type-clash", "{}", d.message);
    assert_eq!(d.fields["first"], json!("grp"));
    assert_eq!(d.fields["second"], json!("grp"));
}

// --- A group inside a definition body hoists to the same one table -----------------------------

/// A `.SUBCKT` definition whose body holds an empty group declaring `members`. 0011 §4: a
/// definition body shares the document's one table, so a group inside one hoists into it too.
fn def_holding_a_group(members: &[&str]) -> Value {
    let mut group = empty_group("dgrp");
    group["subsystem"]["bus_types"] = bus_type(members);
    json!({
        "id": "rpart", "name": "RPART",
        "ports": [{ "id": "a", "kind": "physical-electrical" },
                  { "id": "b", "kind": "physical-electrical" }],
        "blocks": [
            { "id": "rpart_bd", "type": "spice-subckt.boundary",
              "paradigm": "spice-subckt", "domain": "physical-electrical", "position": [0, 0] },
            { "id": "rpart_R", "type": "passive.resistor", "paradigm": "physical-network",
              "domain": "physical-electrical", "position": [0, 0], "params": { "R": 100.0 } },
            group
        ],
        "wires": [
            { "id": "rpart_w1", "kind": "physical-electrical", "net": null,
              "from": { "block": "rpart_bd", "port": "a" },
              "to": { "block": "rpart_R", "port": "p" } },
            { "id": "rpart_w2", "kind": "physical-electrical", "net": null,
              "from": { "block": "rpart_R", "port": "n" },
              "to": { "block": "rpart_bd", "port": "b" } }
        ]
    })
}

#[test]
fn a_group_inside_a_definition_body_hoists_its_bus_type_to_the_sheet() {
    let mut model = bus_inside();
    model["subckt_defs"] = json!([def_holding_a_group(&["x", "y"])]);
    let mut expected = declared_on_the_sheet(&bus_inside());
    expected["subckt_defs"] = json!([def_holding_a_group(&["x", "y"])]);
    assert_eq!(netlist(&model), netlist(&expected));
}

#[test]
fn a_group_inside_a_definition_body_clashes_with_the_sheets_type() {
    let mut model = declared_on_the_sheet(&bus_inside());
    model["subckt_defs"] = json!([def_holding_a_group(&["x"])]);
    let d = refusal(&model);
    assert_eq!(d.code, "subsystem-bus-type-clash", "{}", d.message);
    assert_eq!(d.fields["first"], json!("<top level>"));
    assert_eq!(d.fields["second"], json!("dgrp"));
}

// --- What `subsystem-unsupported-content` still covers ----------------------------------------

#[test]
fn a_body_bus_types_value_that_is_not_a_table_is_still_refused() {
    let mut model = bus_inside();
    body(&mut model, "grp")["bus_types"] = json!("B");
    let d = refusal(&model);
    assert_eq!(d.code, "subsystem-unsupported-content", "{}", d.message);
    assert_eq!(d.fields["key"], json!("bus_types"));
}
