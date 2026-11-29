//! A sheet says how its code blocks are built **once** — #97's first and third conditions.
//!
//! > *A sheet with five `cscript` blocks sharing two sources says so once, not five times.*
//! > *A document written before this feature round-trips and compiles unchanged.*
//!
//! The first is the reason the build lives on the model rather than on a block: five blocks
//! sharing two libraries is an ordinary arrangement — a modulator and a controller, instantiated
//! several times — and a per-block description would carry the same sources, includes and
//! defines five times, where the five copies can disagree.
//!
//! The second is the one that decides whether this feature could ship at all. Every `.gsim_sch`
//! written before §20 existed has no `code_build`, and must compile exactly as it did.

use gsim_core::compile::compile;
use gsim_core::document::{GsimSchDocument, Model};
use serde_json::{json, Value};

/// Five C blocks over two steps: `ctrl` builds three of them, `mod` the other two. Textbook by
/// construction — nothing here is modelled on any real design.
fn sheet(code_build: Value) -> Model {
    let block = |id: &str, lib: &str, step: &str, x: i64| {
        json!({
          "id": id, "type": "extensibility.cscript", "paradigm": "signal-flow",
          "domain": "signal", "position": [x, 0],
          "params": { "lib": lib, "input_names": ["e"], "output_names": ["d"] },
          "source": "code/shared.c",
          "build": step
        })
    };
    let wire = |id: &str, to: &str| {
        json!({
          "id": id, "kind": "signal", "net": "",
          "from": { "block": "SRC", "port": "out" },
          "to": { "block": to, "port": "in0" }
        })
    };
    let mut blocks = vec![json!({
      "id": "SRC", "type": "source.const", "paradigm": "signal-flow",
      "domain": "signal", "position": [0, 0], "params": { "value": 1.0 }
    })];
    let mut wires = Vec::new();
    for (index, (id, step)) in [
        ("C1", "ctrl"),
        ("C2", "ctrl"),
        ("C3", "ctrl"),
        ("M1", "mod"),
        ("M2", "mod"),
    ]
    .into_iter()
    .enumerate()
    {
        let lib = if step == "ctrl" {
            "build/ctrl"
        } else {
            "build/mod"
        };
        blocks.push(block(id, lib, step, 100 * (index as i64 + 1)));
        wires.push(wire(&format!("w{index}"), id));
    }

    let doc = json!({
      "schema_version": 2,
      "model": {
        "id": "top", "name": "Top", "grid": 10,
        "params": [{ "name": "k_gain", "value": 2.0 }],
        "code_build": code_build,
        "blocks": blocks,
        "wires": wires
      }
    });
    GsimSchDocument::from_json(&doc.to_string())
        .expect("fixture parses")
        .model
}

fn two_steps() -> Value {
    json!({
      "includes": ["code"],
      "defines": [{ "name": "K_GAIN", "from": "k_gain" }],
      "libs": ["m"],
      "steps": [
        { "id": "ctrl", "kind": "shared-library", "lang": "c",
          "sources": ["code/cscript_ctrl.c", "code/shared.c"] },
        { "id": "mod", "kind": "shared-library", "lang": "c",
          "sources": ["code/cscript_mod.c", "code/shared.c"] }
      ]
    })
}

#[test]
fn five_blocks_over_two_steps_resolve_to_two_steps() {
    // Not five. The sheet declares the build once and the blocks point at it.
    let out = compile(&sheet(two_steps()), "general-simulator").expect("must compile");
    let build = out.code_build.expect("a sheet with a plan resolves one");
    assert_eq!(
        build.steps.len(),
        2,
        "five blocks produced {} steps -- the plan is being copied per block",
        build.steps.len()
    );
}

#[test]
fn each_step_names_the_blocks_it_builds_for() {
    // The link has to survive in the resolved build, or a caller cannot say which block a
    // failed compile belongs to -- which is what `omni-schematics#256` marks on the canvas.
    let out = compile(&sheet(two_steps()), "general-simulator").expect("must compile");
    let build = out.code_build.expect("a plan resolves");
    let ctrl = build
        .steps
        .iter()
        .find(|s| s.id == "ctrl")
        .expect("the ctrl step survives");
    let modulator = build
        .steps
        .iter()
        .find(|s| s.id == "mod")
        .expect("the mod step survives");
    assert_eq!(ctrl.blocks, vec!["C1", "C2", "C3"]);
    assert_eq!(modulator.blocks, vec!["M1", "M2"]);
}

#[test]
fn a_shared_source_is_named_once_per_step_and_not_once_per_block() {
    // `code/shared.c` is compiled into both libraries and is read by all five blocks. It
    // appears twice -- once per step -- and not five times.
    let out = compile(&sheet(two_steps()), "general-simulator").expect("must compile");
    let build = out.code_build.expect("a plan resolves");
    let mentions: usize = build
        .steps
        .iter()
        .map(|s| s.sources.iter().filter(|p| p.ends_with("shared.c")).count())
        .sum();
    assert_eq!(mentions, 2, "the shared source is named {mentions} times");
}

#[test]
fn the_sheet_wide_defines_reach_every_step_without_being_written_twice() {
    // One `defines` entry on the plan, resolved into both steps: the saving that makes a
    // single declaration worth having rather than merely tidier.
    let out = compile(&sheet(two_steps()), "general-simulator").expect("must compile");
    let build = out.code_build.expect("a plan resolves");
    for step in &build.steps {
        assert!(
            step.defines.iter().any(|d| d == "K_GAIN=2"),
            "step '{}' lost the sheet's define: {:?}",
            step.id,
            step.defines
        );
    }
}

/// The same sheet as it would have been written before §20: no plan, and no block naming one.
fn sheet_without_any_build() -> Model {
    let mut model = sheet(two_steps());
    model.code_build = None;
    for block in &mut model.blocks {
        block.build = None;
    }
    model
}

/// The engine refuses a half-removed one, which is worth its own test: a sheet that keeps
/// `build: "ctrl"` on a block while losing its plan is a document that names a step nothing
/// defines, and the first draft of the test below made exactly that mistake.
#[test]
fn a_block_naming_a_step_with_no_plan_refuses_and_names_the_block() {
    let mut model = sheet(two_steps());
    model.code_build = None;
    let err = compile(&model, "general-simulator").expect_err("must refuse");
    let said = err.to_string();
    assert!(
        said.contains("C1"),
        "the refusal does not name the block: {said}"
    );
    assert!(
        said.contains("ctrl"),
        "the refusal does not name the step: {said}"
    );
}

#[test]
fn a_document_written_before_this_feature_compiles_unchanged() {
    // The condition that decides whether the feature could ship. A sheet with no `code_build`
    // is every `.gsim_sch` written before §20 -- it must compile exactly as it did, and resolve
    // no build at all rather than an empty one.
    let out =
        compile(&sheet_without_any_build(), "general-simulator").expect("an old document compiles");
    assert!(
        out.code_build.is_none(),
        "a sheet with no plan resolved a build: {:?}",
        out.code_build
    );
    // And the netlist is the real test: the blocks are still emitted, cards and all.
    for id in ["C1", "C2", "C3", "M1", "M2"] {
        assert!(
            out.netlist.contains(id),
            "block {id} is missing from the netlist of a sheet with no build plan"
        );
    }
}

#[test]
fn the_netlist_is_the_same_whether_or_not_a_build_is_declared() {
    // A build description says how a library is produced, not what the circuit is. If
    // declaring one changed a single card, the two would not be separable and a user could not
    // add a plan to a working sheet without re-verifying its results.
    let with = compile(&sheet(two_steps()), "general-simulator").expect("compiles");
    let without = compile(&sheet_without_any_build(), "general-simulator").expect("compiles");
    assert_eq!(
        with.netlist, without.netlist,
        "declaring a build changed the netlist"
    );
}
