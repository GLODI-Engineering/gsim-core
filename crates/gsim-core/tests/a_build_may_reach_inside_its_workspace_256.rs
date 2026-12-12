//! A build plan may reach shared sources elsewhere in its workspace, never outside it (#256).
//!
//! A common layout keeps one control library in a repository and several experiment folders
//! compiling against it: `-I../../lib/src ... ../../lib/src/law.c`. A build path used to be
//! refused the moment it held `..`. The host now says which tree the project travels in, a
//! workspace or repository root, and where the sheet sits in it; a path may climb out of the
//! sheet's folder as long as it stays under that root. Outside the root it is still refused,
//! naming the root it was checked against; an absolute path is still refused; and with no root
//! from the host the rule is the one it always was.

use gsim_core::compile::code_build::BuildRoot;
use gsim_core::compile::{compile, compile_in, CompileOptions};
use gsim_core::document::{GsimSchDocument, Model};
use serde_json::{json, Value};

/// One C block built by one step from `sources`, with `includes`.
fn sheet(sources: Value, includes: Value) -> Model {
    let doc = json!({
      "schema_version": 2,
      "model": {
        "id": "top", "name": "Top", "grid": 10,
        "code_build": {
          "includes": includes,
          "steps": [{ "id": "ctrl", "kind": "shared-library", "lang": "c", "sources": sources }]
        },
        "blocks": [
          { "id": "SRC", "type": "source.const", "paradigm": "signal-flow", "domain": "signal",
            "position": [0, 0], "params": { "value": 1.0 } },
          { "id": "C1", "type": "extensibility.cscript", "paradigm": "signal-flow",
            "domain": "signal", "position": [100, 0],
            "params": { "lib": "build/ctrl", "input_names": ["e"], "output_names": ["d"] },
            "build": "ctrl" }
        ],
        "wires": [{ "id": "w1", "kind": "signal", "net": "",
                    "from": { "block": "SRC", "port": "out" },
                    "to": { "block": "C1", "port": "in0" } }]
      }
    });
    GsimSchDocument::from_json(&doc.to_string())
        .expect("fixture parses")
        .model
}

fn shared_library() -> Model {
    sheet(
        json!(["cscript_ctrl.c", "../../lib/src/law.c"]),
        json!(["../../lib/src"]),
    )
}

/// The sheet in `experiments/buck` of a repository called `converters`.
fn in_repository(sheet_dir: &str) -> CompileOptions {
    CompileOptions {
        build_root: Some(BuildRoot {
            root: "converters".to_string(),
            sheet_dir: sheet_dir.to_string(),
        }),
    }
}

#[test]
fn a_path_into_the_shared_library_is_accepted_under_a_root() {
    let out = compile_in(
        &shared_library(),
        "general-simulator",
        &in_repository("experiments/buck"),
    )
    .unwrap_or_else(|e| panic!("refused: {e}"));
    let step = &out.code_build.expect("a plan resolves").steps[0];
    // Carried as written: relative to the schematic, which is where the host runs the build.
    let carried = serde_json::to_value(step).unwrap();
    assert_eq!(
        carried["sources"],
        json!(["cscript_ctrl.c", "../../lib/src/law.c"])
    );
    assert_eq!(carried["includes"], json!(["../../lib/src"]));
}

#[test]
fn without_a_root_a_climbing_path_is_refused_as_before() {
    let e = compile(&shared_library(), "general-simulator").unwrap_err();
    assert!(
        e.to_string()
            .contains("climbs out of the schematic's own directory"),
        "{e}"
    );
}

#[test]
fn a_path_that_leaves_the_root_is_refused_naming_the_root() {
    // Two levels up from `experiments` is above the root.
    let e = compile_in(
        &shared_library(),
        "general-simulator",
        &in_repository("experiments"),
    )
    .unwrap_err();
    let text = e.to_string();
    assert!(text.contains("'../../lib/src/law.c'"), "{text}");
    assert!(
        text.contains("climbs out of the workspace root 'converters'"),
        "{text}"
    );
    assert!(text.contains("the schematic is at 'experiments'"), "{text}");
    // A sheet at the root itself.
    let e = compile_in(&shared_library(), "general-simulator", &in_repository("")).unwrap_err();
    assert!(e.to_string().contains("the schematic is at '.'"), "{e}");
}

#[test]
fn a_path_that_passes_above_the_root_on_its_way_is_refused() {
    let model = sheet(json!(["../../../converters/lib/src/law.c"]), json!([]));
    let e = compile_in(
        &model,
        "general-simulator",
        &in_repository("experiments/buck"),
    )
    .unwrap_err();
    assert!(e.to_string().contains("workspace root"), "{e}");
}

#[test]
fn an_absolute_path_is_refused_even_under_a_root() {
    let model = sheet(json!(["/home/user/lib/law.c"]), json!([]));
    let e = compile_in(
        &model,
        "general-simulator",
        &in_repository("experiments/buck"),
    )
    .unwrap_err();
    assert!(e.to_string().contains("absolute path"), "{e}");
}

#[test]
fn the_options_read_from_the_json_a_host_sends() {
    let options: CompileOptions = serde_json::from_value(json!({
        "build_root": {"root": "converters", "sheet_dir": "experiments/buck"}
    }))
    .unwrap();
    assert_eq!(options, in_repository("experiments/buck"));
    let none: CompileOptions = serde_json::from_value(json!({})).unwrap();
    assert_eq!(none, CompileOptions::default());
}
