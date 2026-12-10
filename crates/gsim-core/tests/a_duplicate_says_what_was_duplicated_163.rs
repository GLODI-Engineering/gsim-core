//! A duplicate id says which kind of object it duplicated (#163).
//!
//! `BuilderError::DuplicateId` used to be raised for five different refusals -- a block id, a
//! subcircuit definition id, a sheet parameter name, a bus type name and a wire id -- and carried
//! only the id. Its L4 record put that id in `where.blocks` whatever it named, so a front end
//! told "duplicate" for a definition went looking for a block that did not exist. Renaming a
//! block and renaming a definition are different fixes in different parts of the UI, which is
//! the reason the four `port-compat` reasons each have their own code.
//!
//! A block id (including a subcircuit instance's, which is a block) keeps the code `duplicate`
//! and its place in `where.blocks`. Each other kind has its own code and carries the name in
//! `fields`, with no `where.blocks`, because it is not a block.

use gsim_core::diagnostic::{Diagnostic, Stage};
use gsim_core::document::{
    BuilderError, ConnectOptions, Endpoint, ModelBuilder, NewBlockSpec, Paradigm, SubcktDef,
    SubcktPort,
};
use serde_json::json;

fn record(e: BuilderError) -> Diagnostic {
    let d = Diagnostic::from_builder_error(&e);
    assert_eq!(d.stage, Stage::Build);
    d
}

fn add(b: &mut ModelBuilder, id: &str) -> Result<String, BuilderError> {
    b.add_block(NewBlockSpec {
        r#type: "passive.resistor".to_string(),
        paradigm: Paradigm::PhysicalNetwork,
        domain: "physical-electrical".to_string(),
        id: Some(id.to_string()),
        params: json!({"R": 1.0}).as_object().cloned().unwrap(),
        ..Default::default()
    })
}

fn def(id: &str) -> SubcktDef {
    SubcktDef::new(id, id.to_uppercase())
        .unwrap()
        .with_ports([SubcktPort::new("a", "physical-electrical").unwrap()])
}

#[test]
fn a_duplicate_block_id_is_still_duplicate_on_that_block() {
    let mut b = ModelBuilder::new("m", "M", 10);
    add(&mut b, "R1").unwrap();
    let d = record(add(&mut b, "R1").unwrap_err());
    assert_eq!(d.code, "duplicate");
    assert_eq!(d.at.as_ref().unwrap().blocks, ["R1"]);
    assert_eq!(d.fields.get("id"), Some(&json!("R1")));
}

#[test]
fn a_duplicate_definition_id_says_it_was_a_definition() {
    let mut b = ModelBuilder::new("m", "M", 10);
    b.add_subckt_def(def("leaf")).unwrap();
    let d = record(b.add_subckt_def(def("leaf")).unwrap_err());
    assert_eq!(d.code, "duplicate-subckt-def");
    assert!(
        d.at.as_ref().is_none_or(|w| w.blocks.is_empty()),
        "a definition is not a block: {d:?}"
    );
    assert_eq!(d.fields.get("id"), Some(&json!("leaf")));
    assert!(d.message.contains("leaf"), "{}", d.message);
}

#[test]
fn a_duplicate_sheet_parameter_says_it_was_a_parameter() {
    let mut b = ModelBuilder::new("m", "M", 10);
    b.add_model_param("Rload", json!(10.0)).unwrap();
    let d = record(b.add_model_param("Rload", json!(20.0)).unwrap_err());
    assert_eq!(d.code, "duplicate-param");
    assert!(d.at.as_ref().is_none_or(|w| w.blocks.is_empty()), "{d:?}");
    assert_eq!(d.fields.get("name"), Some(&json!("Rload")));
}

#[test]
fn a_duplicate_bus_type_says_it_was_a_bus_type() {
    let mut b = ModelBuilder::new("m", "M", 10);
    b.declare_bus_type("Meas", ["v", "i"]).unwrap();
    let d = record(b.declare_bus_type("Meas", ["v"]).unwrap_err());
    assert_eq!(d.code, "duplicate-bus-type");
    assert!(d.at.as_ref().is_none_or(|w| w.blocks.is_empty()), "{d:?}");
    assert_eq!(d.fields.get("name"), Some(&json!("Meas")));
}

#[test]
fn a_duplicate_wire_id_says_it_was_a_wire() {
    let mut b = ModelBuilder::new("m", "M", 10);
    add(&mut b, "R1").unwrap();
    add(&mut b, "R2").unwrap();
    let opts = || ConnectOptions {
        id: Some("w1".to_string()),
        ..Default::default()
    };
    b.connect(
        Endpoint::new("R1", "n"),
        Endpoint::new("R2", "p"),
        "physical-electrical",
        opts(),
    )
    .unwrap();
    let d = record(
        b.connect(
            Endpoint::new("R1", "p"),
            Endpoint::new("R2", "n"),
            "physical-electrical",
            opts(),
        )
        .unwrap_err(),
    );
    assert_eq!(d.code, "duplicate-wire");
    assert!(d.at.as_ref().is_none_or(|w| w.blocks.is_empty()), "{d:?}");
    assert_eq!(d.fields.get("id"), Some(&json!("w1")));
}
