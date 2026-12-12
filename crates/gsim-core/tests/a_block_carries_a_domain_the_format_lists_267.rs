//! gsim-core#267: a block is made with a domain the `.gsim_sch` schema's `PortKind` lists, or
//! not at all.
//!
//! `add_block` used to keep any string. Thirteen examples wrote `"electrical"`, and
//! `instantiate_subckt` shortened `physical-electrical` to `electrical` on its own, so the
//! documents they saved were refused when the editor opened them. A block being made is now
//! refused with the listed domain closest to the one given. A document read from disk is not
//! checked: a sheet saved before #267 still opens and compiles.

mod gsim_sch_schema;

use gsim_core::compile::compile;
use gsim_core::diagnostic::Diagnostic;
use gsim_core::document::{
    BuilderError, GsimSchDocument, ModelBuilder, NewBlockSpec, Paradigm, BLOCK_DOMAINS,
};
use gsim_sch_schema::Validator;
use serde_json::{json, Value};

fn add(domain: &str) -> Result<String, BuilderError> {
    ModelBuilder::new("m", "M", 10).add_block(NewBlockSpec {
        r#type: "passive.resistor".to_string(),
        paradigm: Paradigm::PhysicalNetwork,
        domain: domain.to_string(),
        id: Some("R1".to_string()),
        ..Default::default()
    })
}

#[test]
fn the_domains_are_the_schemas() {
    let schema: Value = serde_json::from_str(gsim_sch_schema::SCHEMA).unwrap();
    let listed: Vec<&str> = schema["$defs"]["PortKind"]["enum"]
        .as_array()
        .expect("the schema has a PortKind enum")
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(listed, BLOCK_DOMAINS);
}

#[test]
fn every_listed_domain_is_accepted() {
    for domain in BLOCK_DOMAINS {
        add(domain).unwrap_or_else(|e| panic!("{domain}: {e}"));
    }
}

#[test]
fn an_unlisted_domain_is_refused_naming_the_closest_listed_one() {
    for (given, closest) in [
        ("electrical", "physical-electrical"),
        ("thermal", "physical-thermal"),
        ("rotational", "physical-rotational"),
        ("Physical-Electrical", "physical-electrical"),
        ("bus", "signal-bus"),
        ("signl", "signal"),
    ] {
        let e = add(given).expect_err(given);
        let d = Diagnostic::from_builder_error(&e);
        assert_eq!(d.code, "invalid-block", "{given}");
        assert_eq!(d.fields["domain"], json!(given));
        assert_eq!(d.fields["closest"], json!(closest), "{given}");
        assert_eq!(
            d.hint.as_deref(),
            Some(
                format!("Set the domain to '{closest}', the closest one the format lists.")
                    .as_str()
            ),
        );
    }
}

#[test]
fn a_subckt_instance_takes_its_ports_kind_as_its_domain() {
    let mut b = ModelBuilder::new("m", "M", 10);
    b.add_subckt_def(
        serde_json::from_value(json!({
            "id": "leaf", "name": "leaf",
            "ports": [{"id": "a", "kind": "physical-electrical"},
                      {"id": "b", "kind": "physical-electrical"}],
        }))
        .unwrap(),
    )
    .unwrap();
    let id = b
        .instantiate_subckt(
            gsim_core::document::NewSubcktInstanceSpec::new("leaf", (0, 0)).with_id("x1"),
        )
        .unwrap();
    assert_eq!(b.get_block(&id).unwrap().domain, "physical-electrical");
}

#[test]
fn a_document_saved_before_this_still_opens_and_compiles() {
    let text = r#"{"schema_version":2,"model":{"id":"m","name":"M","grid":10,"params":[],
        "blocks":[
          {"id":"V1","type":"source.voltage.dc","paradigm":"physical-network","domain":"electrical",
           "fidelity":"ideal","position":[0,0],"rotation":0,"mirror":"none","params":{"V":5},"ic":{}},
          {"id":"R1","type":"passive.resistor","paradigm":"physical-network","domain":"electrical",
           "fidelity":"ideal","position":[60,0],"rotation":0,"mirror":"none","params":{"R":1000},"ic":{}},
          {"id":"gnd","type":"routing.ground","paradigm":"routing","domain":"electrical",
           "fidelity":"ideal","position":[0,60],"rotation":0,"mirror":"none","params":{},"ic":{}}],
        "wires":[
          {"id":"w1","from":{"block":"V1","port":"p"},"to":{"block":"R1","port":"p"},"waypoints":[],
           "pinned":false,"net":null,"kind":"physical-electrical"},
          {"id":"w2","from":{"block":"R1","port":"n"},"to":{"block":"gnd","port":"gnd"},"waypoints":[],
           "pinned":false,"net":null,"kind":"physical-electrical"},
          {"id":"w3","from":{"block":"V1","port":"n"},"to":{"block":"gnd","port":"gnd"},"waypoints":[],
           "pinned":false,"net":null,"kind":"physical-electrical"}],
        "lines":[],"nets":[],"simulation":{},"metadata":{}}}"#;
    let doc = GsimSchDocument::from_json(text).expect("an old document opens");
    let out = compile(&doc.model, "general-simulator").expect("and compiles");
    assert!(out.netlist.contains("R1 "), "{}", out.netlist);
}

#[test]
fn the_saved_example_document_is_valid() {
    // `examples/h_bridge_3phase.py` is the one example that saves a document; CI reruns it and
    // fails if the saved file changes, so the committed copy is what it writes. Every other
    // example builds through `add_block`, which now refuses an unlisted domain, and CI runs
    // every example.
    let text = include_str!("../../../examples/h_bridge_3phase.gsim_sch");
    let doc: Value = serde_json::from_str(text).unwrap();
    assert_eq!(Validator::new().errors(&doc), Vec::<String>::new());
}
