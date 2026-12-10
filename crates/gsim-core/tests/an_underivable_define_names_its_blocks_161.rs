//! A define that cannot be derived names the blocks it is compiled into (#161).
//!
//! A define is resolved against the sheet's own `model.params`, so the refusal used to carry the
//! define and the parameter and no block: its L4 record had no `where`, and a front end had
//! nothing to put on the canvas. The define is still resolved from the sheet's table, but it is
//! *for* the code blocks that name the build step, and those are what the record now carries.
//!
//! Every refusal here has its control: the same sheet with the parameter declared, compiling.

use gsim_core::compile::{compile, CompileError};
use gsim_core::diagnostic::Diagnostic;
use gsim_core::document::{GsimSchDocument, Model};
use serde_json::json;

/// Two C blocks sharing one step, and a third on a step of its own: the refusal for a
/// step-level define names its step's blocks only, and a plan-level one names the blocks of the
/// first step it is resolved for. Textbook-generic (`AGENTS.md` invariant 8).
fn sheet(
    params: serde_json::Value,
    plan_defines: serde_json::Value,
    b_defines: serde_json::Value,
) -> Model {
    let cscript = |id: &str, x: i64, lib: &str, source: &str, step: &str| {
        json!({ "id": id, "type": "extensibility.cscript", "paradigm": "signal-flow",
                "domain": "signal", "position": [x, 0],
                "params": { "lib": lib, "input_names": ["e"], "output_names": ["d"] },
                "source": source, "build": step })
    };
    let doc = json!({
      "schema_version": 2,
      "model": {
        "id": "top", "name": "Top", "grid": 10,
        "params": params,
        "code_build": {
          "defines": plan_defines,
          "steps": [
            { "id": "a", "kind": "shared-library", "lang": "c", "sources": ["code/a.c"] },
            { "id": "b", "kind": "shared-library", "lang": "c", "sources": ["code/b.c"],
              "defines": b_defines }
          ]
        },
        "blocks": [
          { "id": "SRC", "type": "source.const", "paradigm": "signal-flow",
            "domain": "signal", "position": [0, 0], "params": { "value": 1.0 } },
          cscript("A1", 100, "runs/a", "code/a.c", "a"),
          cscript("A2", 200, "runs/a", "code/a.c", "a"),
          cscript("B1", 300, "runs/b", "code/b.c", "b")
        ],
        "wires": [
          { "id": "w1", "kind": "signal", "net": "",
            "from": { "block": "SRC", "port": "out" }, "to": { "block": "A1", "port": "in0" } },
          { "id": "w2", "kind": "signal", "net": "",
            "from": { "block": "SRC", "port": "out" }, "to": { "block": "A2", "port": "in0" } },
          { "id": "w3", "kind": "signal", "net": "",
            "from": { "block": "SRC", "port": "out" }, "to": { "block": "B1", "port": "in0" } }
        ]
      }
    });
    GsimSchDocument::from_json(&doc.to_string())
        .expect("fixture parses")
        .model
}

fn refused_blocks(model: &Model) -> Vec<String> {
    let err = compile(model, "general-simulator").expect_err("must refuse");
    let record = serde_json::to_value(Diagnostic::from_compile_error(&err)).unwrap();
    assert_eq!(record["code"], "underivable-define", "{record}");
    match err {
        CompileError::UnderivableDefine { blocks, .. } => {
            assert_eq!(record["where"]["blocks"], json!(blocks), "{record}");
            blocks
        }
        other => panic!("wrong refusal: {other:?}"),
    }
}

#[test]
fn a_step_level_define_names_the_blocks_of_its_step() {
    let model = sheet(json!([]), json!([]), json!([{ "name": "K", "from": "k" }]));
    assert_eq!(refused_blocks(&model), ["B1"]);
}

#[test]
fn a_step_shared_by_two_blocks_names_both() {
    let model = sheet(json!([]), json!([{ "name": "K", "from": "k" }]), json!([]));
    assert_eq!(refused_blocks(&model), ["A1", "A2"]);
}

#[test]
fn the_control_compiles() {
    let model = sheet(
        json!([{ "name": "k", "value": 2.0 }]),
        json!([{ "name": "K", "from": "k" }]),
        json!([{ "name": "K2", "from": "k" }]),
    );
    compile(&model, "general-simulator").expect("the parameter is declared");
}
