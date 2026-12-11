//! gsim-core#236: every name a card declares in `outputs=` is in the identity map.
//!
//! A `source.file` with `output_names: ["va", "vb"]` compiles to
//! `scope kind=filewave ... outputs=scope,scope_vb`, and the engine registers both names as
//! signals. The map had one entry, `scope`, so a front end could not tie `scope_vb` to its block:
//! not marked measured, not cut at the end of its capture, and a probe on that port found no
//! trace (omni-schematics#466). Each output name now has an entry naming the block and the port.

use gsim_core::compile::{compile, CardRole, CompileError};
use gsim_core::document::Model;
use serde_json::{json, Value};

fn sheet(blocks: Vec<Value>) -> Model {
    serde_json::from_value(json!({
        "id": "m", "name": "m", "grid": 10, "params": [],
        "blocks": blocks, "wires": [], "lines": [], "nets": [],
        "simulation": {}, "metadata": {}
    }))
    .expect("the sheet is a model")
}

fn file_source(id: &str, names: &[&str]) -> Value {
    json!({
        "id": id, "type": "source.file", "paradigm": "signal-flow", "domain": "control",
        "fidelity": "ideal", "position": [0, 0], "rotation": 0, "mirror": "none",
        "params": {"path": "capture.csv", "output_names": names}, "ic": {}
    })
}

/// The names the card for `block` declares in `outputs=`.
fn declared_outputs(netlist: &str, block: &str) -> Vec<String> {
    let card = netlist
        .lines()
        .find(|l| l.split_whitespace().next() == Some(block))
        .unwrap_or_else(|| panic!("no card for {block}:\n{netlist}"));
    let list = card
        .split_whitespace()
        .find_map(|t| t.strip_prefix("outputs="))
        .unwrap_or_else(|| panic!("no outputs= on {card}"));
    list.split(',').map(str::to_string).collect()
}

#[test]
fn a_two_output_file_source_maps_both_names_to_its_block_and_port() {
    let out = compile(
        &sheet(vec![file_source("scope", &["va", "vb"])]),
        "general-simulator",
    )
    .unwrap_or_else(|e| panic!("refused: {e}"));
    let names = declared_outputs(&out.netlist, "scope");
    assert_eq!(names, ["scope", "scope_vb"]);

    let entry = |name: &str| {
        out.provenance
            .elements
            .iter()
            .find(|e| e.element == name)
            .unwrap_or_else(|| panic!("'{name}' is not in {:?}", out.provenance.elements))
    };
    let first = entry("scope");
    assert_eq!(first.blocks, ["scope"]);
    assert_eq!(first.role, CardRole::Block);
    assert_eq!(first.port.as_deref(), Some("out0"));
    let second = entry("scope_vb");
    assert_eq!(second.blocks, ["scope"]);
    assert_eq!(second.role, CardRole::Output);
    assert_eq!(second.port.as_deref(), Some("out1"));

    // As JSON, the shape a front end reads.
    let json = serde_json::to_value(second).unwrap();
    assert_eq!(
        json,
        json!({"element": "scope_vb", "blocks": ["scope"], "role": "output", "port": "out1"})
    );
}

#[test]
fn every_declared_output_name_on_every_card_resolves_to_its_block() {
    let out = compile(
        &sheet(vec![
            file_source("cap", &["a", "b", "c"]),
            file_source("one", &["only"]),
        ]),
        "general-simulator",
    )
    .unwrap_or_else(|e| panic!("refused: {e}"));
    for line in out.netlist.lines() {
        let Some(list) = line
            .split_whitespace()
            .find_map(|t| t.strip_prefix("outputs="))
        else {
            continue;
        };
        let block = line.split_whitespace().next().unwrap();
        for name in list.split(',') {
            assert_eq!(
                out.provenance.blocks_of(name),
                Some([block.to_string()].as_slice()),
                "'{name}' on {line}"
            );
        }
    }
    // A single-output block declares no list and gets no port: its name is the card's.
    let one = out
        .provenance
        .elements
        .iter()
        .find(|e| e.element == "one")
        .unwrap();
    assert_eq!(one.port, None);
}

#[test]
fn an_output_name_another_block_already_uses_is_refused() {
    // `scope`'s second output is named `scope_vb`; a second block of that id would make the
    // name mean two things, which the identity map cannot record.
    let err = compile(
        &sheet(vec![
            file_source("scope", &["va", "vb"]),
            file_source("scope_vb", &["x"]),
        ]),
        "general-simulator",
    )
    .expect_err("one name, two blocks");
    assert!(matches!(err, CompileError::DuplicateName { .. }), "{err}");
}
