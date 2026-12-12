//! gsim-core#189: what a virtual subsystem's body declares, and how flattening resolves it.
//!
//! The owner's decision, three rules (the issue's last comment, and `docs/decisions/0008`'s
//! amendment):
//!
//! 1. **Body `params` are local to the group.** Inside, an inner parameter shadows a sheet
//!    parameter of the same name; outside, it does not exist. Nested groups resolve level by
//!    level, and the innermost wins.
//! 2. **`parent_param_aliases` resolve first**, before the body's `params` and before block
//!    expressions. An alias and a body parameter of one name in one group is an error.
//! 3. **Body `subckt_defs` and `code_build` are hoisted to the sheet.** An id that clashes with
//!    one already there — the sheet's, or another group's — is an error naming both owners.
//!
//! Values are read from `CompileOutput::block_params`, the resolved number each block's card
//! was emitted from; refusals are matched by their L4 `code`.

use gsim_core::compile::{compile, CompileOutput};
use gsim_core::diagnostic::Diagnostic;
use gsim_core::document::GsimSchDocument;
use serde_json::{json, Value};

fn gain(id: &str, k: Value) -> Value {
    json!({ "id": id, "type": "control.gain", "paradigm": "signal-flow", "domain": "signal",
            "position": [0, 0], "params": { "k": k } })
}

fn wire(id: &str, from: (&str, &str), to: (&str, &str)) -> Value {
    json!({ "id": id, "kind": "signal", "net": null,
            "from": { "block": from.0, "port": from.1 },
            "to": { "block": to.0, "port": to.1 } })
}

fn boundary(id: &str, r#type: &str, port: &str) -> Value {
    json!({ "id": id, "type": r#type, "paradigm": "signal-flow", "domain": "signal",
            "position": [0, 0], "params": { "id": port, "kind": "signal" } })
}

/// A one-in, one-out virtual subsystem around `inner` (a chain whose ends are `first`/`last`),
/// in the shape the editor's Ctrl+G writes: `params: []`, `parent_param_aliases: []`.
fn group(id: &str, mut inner: Vec<Value>, mut wires: Vec<Value>, first: &str, last: &str) -> Value {
    let (inp, outp) = (format!("{id}-in1"), format!("{id}-out1"));
    inner.push(boundary(&inp, "hierarchy.inport", "in1"));
    inner.push(boundary(&outp, "hierarchy.outport", "out1"));
    wires.push(wire(&format!("{id}-w-in1"), (&inp, "out"), (first, "in")));
    wires.push(wire(&format!("{id}-w-out1"), (last, "out"), (&outp, "in")));
    json!({
        "id": id, "type": "hierarchy.subsystem.virtual", "paradigm": "hierarchy",
        "domain": "signal", "fidelity": "n_a", "position": [0, 0], "params": {},
        "subsystem": {
            "id": format!("{id}-inner"), "name": "Subsystem", "grid": 10, "params": [],
            "blocks": inner, "wires": wires, "lines": [], "nets": [], "simulation": {},
            "metadata": {}, "parent_param_aliases": [],
            "ports": [
                { "id": "in1", "direction": "in", "kind": "signal", "boundary_block": inp },
                { "id": "out1", "direction": "out", "kind": "signal", "boundary_block": outp }
            ]
        }
    })
}

/// `step1 -> g_out -> [sub1: g_a -> [sub2: g_b]] -> integ1`, every gain reading `k_*`.
///
/// `g_out` is outside every group, `g_a` is in `sub1`, `g_b` is in `sub2` inside `sub1`.
fn sheet(k_out: Value, k_a: Value, k_b: Value) -> Value {
    let sub2 = group("sub2", vec![gain("g_b", k_b)], vec![], "g_b", "g_b");
    let sub1 = group(
        "sub1",
        vec![gain("g_a", k_a), sub2],
        vec![wire("w_a", ("g_a", "out"), ("sub2", "in1"))],
        "g_a",
        "sub2",
    );
    // `sub1`'s outport is fed by `sub2`'s port, not a block's `out`: fix that one wire.
    let mut sub1 = sub1;
    for w in sub1["subsystem"]["wires"].as_array_mut().unwrap() {
        if w["id"] == "sub1-w-out1" {
            w["from"] = json!({ "block": "sub2", "port": "out1" });
        }
    }
    json!({
        "id": "top", "name": "Top", "grid": 10,
        "params": [{ "name": "Kp", "value": 2.0 }],
        "blocks": [
            { "id": "step1", "type": "signal.step", "paradigm": "signal-flow", "domain": "signal",
              "position": [0, 0], "params": { "t_step": 1e-3, "before": 0.0, "after": 1.0 } },
            gain("g_out", k_out),
            sub1,
            { "id": "integ1", "type": "control.integrator", "paradigm": "signal-flow",
              "domain": "signal", "position": [0, 0], "params": {} }
        ],
        "wires": [
            wire("w1", ("step1", "out"), ("g_out", "in")),
            wire("w2", ("g_out", "out"), ("sub1", "in1")),
            wire("w3", ("sub1", "out1"), ("integ1", "in"))
        ]
    })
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

fn compiled(model: &Value) -> Result<CompileOutput, Box<Diagnostic>> {
    let text = json!({ "schema_version": 2, "model": model }).to_string();
    let doc = GsimSchDocument::from_json(&text).unwrap_or_else(|e| panic!("did not load: {e}"));
    compile(&doc.model, "general-simulator")
        .map_err(|e| Box::new(Diagnostic::from_compile_error(&e)))
}

fn out(model: &Value) -> CompileOutput {
    compiled(model).unwrap_or_else(|d| panic!("refused with {}: {}", d.code, d.message))
}

fn refusal(model: &Value) -> Box<Diagnostic> {
    match compiled(model) {
        Ok(out) => panic!("compiled, expected a refusal:\n{}", out.netlist),
        Err(d) => d,
    }
}

fn k(out: &CompileOutput, block: &str) -> f64 {
    out.block_params[block]["k"].as_f64().unwrap()
}

// --- Rule 1: body params are local ------------------------------------------------------------

#[test]
fn a_body_param_shadows_the_sheet_param_inside_its_group() {
    let mut model = sheet(json!("Kp"), json!("Kp"), json!("{Kp * 10}"));
    body(&mut model, "sub1")["params"] = json!([{ "name": "Kp", "value": 5.0 }]);
    let out = out(&model);
    assert_eq!(k(&out, "g_a"), 5.0, "inside sub1, sub1's Kp");
    assert_eq!(
        k(&out, "g_b"),
        50.0,
        "inside sub2, which declares none, sub1's Kp still"
    );
    assert_eq!(k(&out, "g_out"), 2.0, "outside, the sheet's Kp");
    // The sheet's own table is untouched by a group's declaration.
    assert_eq!(out.params["Kp"], json!(2));
}

#[test]
fn a_body_param_is_invisible_outside_its_group() {
    let mut model = sheet(json!("{Kloc}"), json!("Kloc"), json!(1.0));
    body(&mut model, "sub1")["params"] = json!([{ "name": "Kloc", "value": 5.0 }]);
    let d = refusal(&model);
    assert_eq!(d.code, "bad-params", "{}", d.message);
    assert!(d.message.contains("g_out"), "{}", d.message);
}

#[test]
fn a_body_param_may_read_the_sheet_and_its_own_table() {
    let mut model = sheet(json!(1.0), json!("Kd"), json!(1.0));
    body(&mut model, "sub1")["params"] = json!([
        { "name": "Kd", "value": "{Kc + Kp}" },
        { "name": "Kc", "value": "{Kp * 3}" }
    ]);
    // Kc = 2*3 = 6, Kd = 6 + 2 = 8 -- declared out of order on purpose.
    assert_eq!(k(&out(&model), "g_a"), 8.0);
}

#[test]
fn nested_groups_resolve_level_by_level_and_the_innermost_wins() {
    let mut model = sheet(json!("Kp"), json!("Kp"), json!("{Kp + Kq}"));
    body(&mut model, "sub1")["params"] = json!([
        { "name": "Kp", "value": 5.0 },
        { "name": "Kq", "value": "{Kp * 100}" }
    ]);
    body(&mut model, "sub2")["params"] = json!([{ "name": "Kp", "value": 7.0 }]);
    let out = out(&model);
    assert_eq!(k(&out, "g_out"), 2.0);
    assert_eq!(k(&out, "g_a"), 5.0);
    // sub2's Kp (7) plus sub1's Kq, which was resolved in sub1's scope: 5 * 100.
    assert_eq!(k(&out, "g_b"), 507.0);
}

#[test]
fn an_inner_param_reads_the_enclosing_groups_value_not_the_sheets() {
    let mut model = sheet(json!(1.0), json!(1.0), json!("Kr"));
    body(&mut model, "sub1")["params"] = json!([{ "name": "Kp", "value": 5.0 }]);
    body(&mut model, "sub2")["params"] = json!([{ "name": "Kr", "value": "{Kp + 1}" }]);
    assert_eq!(k(&out(&model), "g_b"), 6.0);
}

#[test]
fn a_body_param_naming_nothing_is_refused_at_its_group() {
    let mut model = sheet(json!(1.0), json!("Kx"), json!(1.0));
    body(&mut model, "sub1")["params"] = json!([{ "name": "Kx", "value": "{nowhere * 2}" }]);
    let d = refusal(&model);
    assert_eq!(d.code, "subsystem-bad-param", "{}", d.message);
    assert_eq!(d.at.as_ref().unwrap().blocks, vec!["sub1".to_string()]);
}

#[test]
fn a_cycle_among_body_params_is_refused_at_its_group() {
    let mut model = sheet(json!(1.0), json!("A"), json!(1.0));
    body(&mut model, "sub1")["params"] = json!([
        { "name": "A", "value": "{B + 1}" },
        { "name": "B", "value": "{A + 1}" }
    ]);
    let d = refusal(&model);
    assert_eq!(d.code, "subsystem-bad-param", "{}", d.message);
}

// --- Rule 2: aliases resolve first, and clash with a body param --------------------------------

#[test]
fn an_alias_brings_the_parents_value_in_under_the_childs_name() {
    let mut model = sheet(json!(1.0), json!("K"), json!("K"));
    model["params"] = json!([{ "name": "Kp", "value": 2.0 }, { "name": "Kp_outer", "value": 3.0 }]);
    body(&mut model, "sub1")["parent_param_aliases"] =
        json!([{ "child": "K", "parent": "Kp_outer" }]);
    let out = out(&model);
    assert_eq!(k(&out, "g_a"), 3.0);
    assert_eq!(
        k(&out, "g_b"),
        3.0,
        "an alias is visible to nested groups too"
    );
}

#[test]
fn an_alias_resolves_before_the_body_params_that_read_it() {
    let mut model = sheet(json!(1.0), json!("Kd"), json!(1.0));
    body(&mut model, "sub1")["parent_param_aliases"] = json!([{ "child": "K", "parent": "Kp" }]);
    body(&mut model, "sub1")["params"] = json!([{ "name": "Kd", "value": "{K * 4}" }]);
    assert_eq!(k(&out(&model), "g_a"), 8.0);
}

#[test]
fn a_nested_alias_reads_the_enclosing_groups_param() {
    let mut model = sheet(json!(1.0), json!(1.0), json!("Kin"));
    body(&mut model, "sub1")["params"] = json!([{ "name": "Kp", "value": 5.0 }]);
    body(&mut model, "sub2")["parent_param_aliases"] = json!([{ "child": "Kin", "parent": "Kp" }]);
    assert_eq!(k(&out(&model), "g_b"), 5.0);
}

#[test]
fn an_alias_and_a_body_param_of_one_name_are_refused() {
    let mut model = sheet(json!(1.0), json!("K"), json!(1.0));
    body(&mut model, "sub1")["parent_param_aliases"] = json!([{ "child": "K", "parent": "Kp" }]);
    body(&mut model, "sub1")["params"] = json!([{ "name": "K", "value": 9.0 }]);
    let d = refusal(&model);
    assert_eq!(d.code, "subsystem-param-clash", "{}", d.message);
    assert_eq!(d.at.as_ref().unwrap().blocks, vec!["sub1".to_string()]);
    assert_eq!(d.fields["name"], json!("K"));
}

#[test]
fn an_alias_to_a_parameter_nothing_declares_is_refused() {
    let mut model = sheet(json!(1.0), json!("K"), json!(1.0));
    body(&mut model, "sub1")["parent_param_aliases"] =
        json!([{ "child": "K", "parent": "Missing" }]);
    let d = refusal(&model);
    assert_eq!(d.code, "subsystem-bad-param", "{}", d.message);
}

// --- Rule 3: subckt_defs and code_build are hoisted ---------------------------------------------

fn def(id: &str, r: f64) -> Value {
    json!({
        "id": id, "name": id.to_uppercase(),
        "ports": [{ "id": "a", "kind": "physical-electrical" },
                  { "id": "b", "kind": "physical-electrical" }],
        "blocks": [
            { "id": format!("{id}_bd"), "type": "spice-subckt.boundary",
              "paradigm": "spice-subckt", "domain": "physical-electrical", "position": [0, 0] },
            { "id": format!("{id}_R"), "type": "passive.resistor", "paradigm": "physical-network",
              "domain": "physical-electrical", "position": [0, 0], "params": { "R": r } }
        ],
        "wires": [
            { "id": format!("{id}_w1"), "kind": "physical-electrical", "net": null,
              "from": { "block": format!("{id}_bd"), "port": "a" },
              "to": { "block": format!("{id}_R"), "port": "p" } },
            { "id": format!("{id}_w2"), "kind": "physical-electrical", "net": null,
              "from": { "block": format!("{id}_R"), "port": "n" },
              "to": { "block": format!("{id}_bd"), "port": "b" } }
        ]
    })
}

fn step(id: &str) -> Value {
    json!({ "id": id, "kind": "shared-library", "lang": "c", "sources": [format!("code/{id}.c")] })
}

#[test]
fn a_body_subckt_def_is_hoisted_and_can_be_instantiated() {
    let mut model = sheet(json!(1.0), json!(1.0), json!(1.0));
    body(&mut model, "sub1")["subckt_defs"] = json!([def("rpart", 1234.0)]);
    let blocks = body(&mut model, "sub1")["blocks"].as_array_mut().unwrap();
    for b in [
        json!({ "id": "vin", "type": "source.voltage.dc", "paradigm": "physical-network",
                "domain": "physical-electrical", "position": [0, 0], "params": { "V": 5 } }),
        json!({ "id": "gnd", "type": "routing.ground", "paradigm": "physical-network",
                "domain": "physical-electrical", "position": [0, 0] }),
        json!({ "id": "X1", "type": "spice-subckt.instance", "paradigm": "spice-subckt",
                "domain": "physical-electrical", "position": [0, 0], "subckt_ref": "rpart" }),
    ] {
        blocks.push(b);
    }
    let wires = body(&mut model, "sub1")["wires"].as_array_mut().unwrap();
    for (id, from, to) in [
        ("e1", ("vin", "p"), ("X1", "a")),
        ("e2", ("X1", "b"), ("gnd", "gnd")),
        ("e3", ("vin", "n"), ("gnd", "gnd")),
    ] {
        let mut w = wire(id, from, to);
        w["kind"] = json!("physical-electrical");
        wires.push(w);
    }
    let netlist = out(&model).netlist;
    assert!(netlist.contains(".subckt RPART"), "{netlist}");
    assert!(netlist.contains("1234"), "{netlist}");
}

#[test]
fn a_body_subckt_def_clashing_with_the_sheets_is_refused_naming_both_owners() {
    let mut model = sheet(json!(1.0), json!(1.0), json!(1.0));
    model["subckt_defs"] = json!([def("rpart", 1.0)]);
    body(&mut model, "sub2")["subckt_defs"] = json!([def("rpart", 2.0)]);
    let d = refusal(&model);
    assert_eq!(d.code, "subsystem-subckt-def-clash", "{}", d.message);
    assert_eq!(d.fields["id"], json!("rpart"));
    assert_eq!(d.fields["first"], json!("<top level>"));
    assert_eq!(d.fields["second"], json!("sub2"));
}

#[test]
fn two_groups_hoisting_one_subckt_def_id_are_refused_naming_both() {
    let mut model = sheet(json!(1.0), json!(1.0), json!(1.0));
    body(&mut model, "sub1")["subckt_defs"] = json!([def("rpart", 1.0)]);
    body(&mut model, "sub2")["subckt_defs"] = json!([def("rpart", 2.0)]);
    let d = refusal(&model);
    assert_eq!(d.code, "subsystem-subckt-def-clash", "{}", d.message);
    assert_eq!(
        d.at.as_ref().unwrap().blocks,
        vec!["sub1".to_string(), "sub2".to_string()]
    );
}

/// `g_a` replaced by a C block built by `step_id`.
fn with_cscript(model: &mut Value, step_id: &str) {
    for b in body(model, "sub1")["blocks"].as_array_mut().unwrap() {
        if b["id"] == "g_a" {
            *b = json!({
                "id": "g_a", "type": "extensibility.cscript", "paradigm": "signal-flow",
                "domain": "signal", "position": [0, 0],
                "params": { "lib": format!("build/{step_id}"), "input_names": ["e"],
                            "output_names": ["d"] },
                "build": step_id
            });
        }
    }
    for w in body(model, "sub1")["wires"].as_array_mut().unwrap() {
        if w["to"]["block"] == "g_a" {
            w["to"]["port"] = json!("in0");
        }
        if w["from"]["block"] == "g_a" {
            w["from"]["port"] = json!("out0");
        }
    }
}

#[test]
fn a_body_code_build_is_hoisted_and_builds_its_block() {
    let mut model = sheet(json!(1.0), json!(1.0), json!(1.0));
    with_cscript(&mut model, "ctrl");
    body(&mut model, "sub1")["code_build"] = json!({
        "includes": ["code/ctrl"],
        "defines": [{ "name": "K_LOOP", "from": "Kp" }],
        "steps": [step("ctrl")]
    });
    let build = out(&model).code_build.expect("the hoisted plan resolves");
    let ctrl = build.steps.iter().find(|s| s.id == "ctrl").unwrap();
    assert_eq!(ctrl.blocks, vec!["g_a"]);
    let text = serde_json::to_string(ctrl).unwrap();
    assert!(
        text.contains("code/ctrl"),
        "the group's includes travel with its step: {text}"
    );
    assert!(
        text.contains("K_LOOP"),
        "the group's defines travel with its step: {text}"
    );
}

#[test]
fn a_body_code_build_step_clashing_with_the_sheets_is_refused_naming_both_owners() {
    let mut model = sheet(json!(1.0), json!(1.0), json!(1.0));
    with_cscript(&mut model, "ctrl");
    model["code_build"] = json!({ "steps": [step("ctrl")] });
    body(&mut model, "sub1")["code_build"] = json!({ "steps": [step("ctrl")] });
    let d = refusal(&model);
    assert_eq!(d.code, "subsystem-code-build-clash", "{}", d.message);
    assert_eq!(d.fields["id"], json!("ctrl"));
    assert_eq!(d.fields["first"], json!("<top level>"));
    assert_eq!(d.fields["second"], json!("sub1"));
}

#[test]
fn two_groups_hoisting_one_build_step_id_are_refused_naming_both() {
    let mut model = sheet(json!(1.0), json!(1.0), json!(1.0));
    with_cscript(&mut model, "ctrl");
    body(&mut model, "sub1")["code_build"] = json!({ "steps": [step("ctrl")] });
    body(&mut model, "sub2")["code_build"] = json!({ "steps": [step("ctrl")] });
    let d = refusal(&model);
    assert_eq!(d.code, "subsystem-code-build-clash", "{}", d.message);
    assert_eq!(
        d.at.as_ref().unwrap().blocks,
        vec!["sub1".to_string(), "sub2".to_string()]
    );
}

#[test]
fn a_build_define_reading_a_group_local_param_is_refused_rather_than_given_the_sheets() {
    // The define is hoisted with its step, so it would read the *sheet's* Kp. Inside the group
    // Kp means the group's: refusing beats silently building the other value.
    let mut model = sheet(json!(1.0), json!(1.0), json!(1.0));
    with_cscript(&mut model, "ctrl");
    body(&mut model, "sub1")["params"] = json!([{ "name": "Kp", "value": 5.0 }]);
    body(&mut model, "sub1")["code_build"] = json!({
        "defines": [{ "name": "K_LOOP", "from": "Kp" }],
        "steps": [step("ctrl")]
    });
    let d = refusal(&model);
    assert_eq!(d.code, "subsystem-bad-param", "{}", d.message);
}

/// Was refused here until gsim-core#197 decided that a body's bus types are hoisted too; the
/// rules are tested in `a_grouped_subsystem_hoists_its_bus_types_197.rs`. What stays here is
/// that the table is neither refused nor dropped: it reaches the sheet's one table.
#[test]
fn a_body_bus_type_table_is_hoisted_not_refused_or_dropped() {
    let mut model = sheet(json!(1.0), json!(1.0), json!(1.0));
    body(&mut model, "sub1")["bus_types"] = json!([{ "name": "B", "members": ["x"] }]);
    out(&model);
    // Declared again on the sheet with other members, it is now a clash, not a silent pick.
    model["bus_types"] = json!([{ "name": "B", "members": ["y"] }]);
    let d = refusal(&model);
    assert_eq!(d.code, "subsystem-bus-type-clash", "{}", d.message);
}

// --- End to end ---------------------------------------------------------------------------------

/// Every rule at once, against the sheet a person would have drawn without grouping: values
/// written out, the definition and the build at the top. The netlist must be the same bytes.
#[test]
fn a_sheet_using_every_rule_compiles_to_its_hand_flattened_equivalent() {
    let mut grouped = sheet(json!("Kp"), json!("{Kp + Kin}"), json!("{Kp * Kq}"));
    model_params(&mut grouped);
    with_cscript(&mut grouped, "ctrl");
    body(&mut grouped, "sub1")["params"] = json!([
        { "name": "Kp", "value": 5.0 },
        { "name": "Kq", "value": "{Kp + Kg}" }
    ]);
    body(&mut grouped, "sub1")["parent_param_aliases"] =
        json!([{ "child": "Kg", "parent": "Kglobal" }]);
    body(&mut grouped, "sub2")["parent_param_aliases"] =
        json!([{ "child": "Kin", "parent": "Kq" }]);
    body(&mut grouped, "sub2")["params"] = json!([{ "name": "Kp", "value": 7.0 }]);
    body(&mut grouped, "sub1")["code_build"] = json!({ "steps": [step("ctrl")] });
    body(&mut grouped, "sub2")["subckt_defs"] = json!([def("rpart", 330.0)]);

    // g_b: sub2's Kp (7) times sub1's Kq (5 + 11 = 16) = 112.
    let grouped_out = out(&grouped);
    assert_eq!(k(&grouped_out, "g_b"), 112.0);
    assert_eq!(k(&grouped_out, "g_out"), 2.0);

    let mut by_hand = sheet(json!(2.0), json!(1.0), json!(112.0));
    model_params(&mut by_hand);
    with_cscript(&mut by_hand, "ctrl");
    by_hand["code_build"] = json!({ "steps": [step("ctrl")] });
    by_hand["subckt_defs"] = json!([def("rpart", 330.0)]);
    let by_hand = unwrap_groups(&by_hand);

    assert_eq!(grouped_out.netlist, out(&by_hand).netlist);
    assert_eq!(
        serde_json::to_value(&grouped_out.code_build).unwrap(),
        serde_json::to_value(out(&by_hand).code_build).unwrap()
    );
}

fn model_params(model: &mut Value) {
    model["params"] = json!([{ "name": "Kp", "value": 2.0 }, { "name": "Kglobal", "value": 11.0 }]);
}

/// The sheet with `sub1` and `sub2` undone by hand: contents in place of each group, in body
/// order, and the port wires joined -- the shape flattening produces.
fn unwrap_groups(model: &Value) -> Value {
    let mut out = model.clone();
    let sub1 = model["blocks"][2]["subsystem"].clone();
    let sub2 = sub1["blocks"][1]["subsystem"].clone();
    let g_a = sub1["blocks"][0].clone();
    let g_b = sub2["blocks"][0].clone();
    out["blocks"] = json!([
        model["blocks"][0].clone(),
        model["blocks"][1].clone(),
        g_a,
        g_b,
        model["blocks"][3].clone()
    ]);
    out["wires"] = json!([
        wire("w1", ("step1", "out"), ("g_out", "in")),
        wire("w2", ("g_out", "out"), ("g_a", "in0")),
        wire("w3", ("g_b", "out"), ("integ1", "in")),
        wire("w_a", ("g_a", "out0"), ("g_b", "in"))
    ]);
    out
}
