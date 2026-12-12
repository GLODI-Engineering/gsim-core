//! gsim-core#262: one block of every catalogue type, written with the catalogue's own paradigm
//! and domain, is a block the `.gsim_sch` schema accepts.
//!
//! The catalogue gave `routing.ground` the paradigm `physical-network`, and `hierarchy.inport` /
//! `hierarchy.outport` the paradigm `signal-flow`. The schema requires `routing` for every
//! `routing.*` type and `hierarchy` for every `hierarchy.*` type, so a sheet built from the
//! catalogue was refused on open with `/model/blocks/N/paradigm: must be equal to constant`.
//!
//! The schema is `tests/fixtures/gsim-sch-schema/gsim_sch.schema.json`, copied byte for byte
//! from the repository that owns the format (see that directory's README). The validator in
//! `tests/gsim_sch_schema/` implements only the keywords that file uses and panics on any other,
//! so a schema that grows a keyword breaks this test instead of being half-checked.

mod gsim_sch_schema;

use gsim_core::document::GsimSchDocument;
use gsim_sch_schema::Validator;
use serde_json::{json, Map, Value};

const CATALOGUE: &str = include_str!("../data/component-library.json");

fn catalogue() -> Vec<Value> {
    let parsed: Value = serde_json::from_str(CATALOGUE).expect("the catalogue is JSON");
    parsed["components"].as_array().expect("components").clone()
}

/// One block of `component`, as the catalogue describes it.
fn block_of(index: usize, component: &Value) -> Value {
    let mut params = Map::new();
    for p in component["params"].as_array().expect("params") {
        if !p["default"].is_null() {
            params.insert(
                p["name"].as_str().unwrap().to_string(),
                p["default"].clone(),
            );
        }
    }
    json!({
        "id": format!("B{index}"),
        "type": component["id"],
        "paradigm": component["paradigm"],
        "domain": component["domain"],
        "fidelity": component["fidelities"][0]["tier"],
        "position": [0, 40 * index],
        "rotation": 0,
        "mirror": "none",
        "params": params,
        "ic": {},
    })
}

fn document(blocks: Vec<Value>) -> Value {
    json!({
        "schema_version": 2,
        "model": {
            "id": "m", "name": "Every catalogue type", "grid": 10, "params": [],
            "blocks": blocks, "wires": [], "lines": [], "nets": [],
            "simulation": {}, "metadata": {},
        }
    })
}

/// The document as this crate saves it: a load, then `to_json_pretty`.
fn saved(doc: &Value) -> Value {
    let text = GsimSchDocument::from_json(&doc.to_string())
        .expect("the document loads")
        .to_json_pretty()
        .expect("the document saves");
    serde_json::from_str(&text).expect("the saved text is JSON")
}

#[test]
fn every_catalogue_type_with_its_own_paradigm_and_domain_is_a_valid_block() {
    let components = catalogue();
    // A catalogue that shrank or moved would make this pass while checking nothing.
    assert!(components.len() >= 80, "only {} types", components.len());

    let blocks: Vec<Value> = components
        .iter()
        .enumerate()
        .map(|(i, c)| block_of(i, c))
        .collect();
    let doc = saved(&document(blocks));
    assert_eq!(
        doc["model"]["blocks"].as_array().unwrap().len(),
        components.len()
    );

    let errors = Validator::new().errors(&doc);
    let named: Vec<String> = errors
        .iter()
        .map(|e| {
            let index = e
                .strip_prefix("/model/blocks/")
                .and_then(|rest| rest.split(['/', ':']).next())
                .and_then(|i| i.parse::<usize>().ok());
            match index {
                Some(i) => format!("{} -> {e}", components[i]["id"]),
                None => e.clone(),
            }
        })
        .collect();
    assert_eq!(named, Vec::<String>::new());
}

#[test]
fn the_old_ground_paradigm_is_what_the_schema_refused() {
    // The check above has teeth: the value the catalogue used to carry is refused, with the
    // message the issue reported.
    let ground = catalogue()
        .into_iter()
        .find(|c| c["id"] == "routing.ground")
        .expect("the catalogue has a ground");
    let mut block = block_of(0, &ground);
    assert_eq!(block["paradigm"], "routing");
    block["paradigm"] = json!("physical-network");

    let errors = Validator::new().errors(&saved(&document(vec![block])));
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("/model/blocks/0/paradigm: must be equal to constant")),
        "{errors:?}"
    );
}

#[test]
fn the_validator_refuses_what_the_schema_refuses() {
    // Each case is one keyword the validator implements, on a document that is otherwise valid.
    let mut v = Validator::new();
    let good = document(vec![]);
    assert_eq!(v.errors(&good), Vec::<String>::new());

    let mut wrong_version = good.clone();
    wrong_version["schema_version"] = json!(3);
    let mut missing = good.clone();
    missing["model"].as_object_mut().unwrap().remove("grid");
    let mut extra = good.clone();
    extra["unknown"] = json!(1);
    let mut bad_block = good.clone();
    bad_block["model"]["blocks"] = json!([{
        "id": "1bad", "type": "passive.resistor", "paradigm": "nonsense",
        "domain": "physical-electrical", "fidelity": "ideal", "position": [0],
        "rotation": 45, "mirror": "none", "params": {}, "ic": {}
    }]);

    for (doc, want) in [
        (&wrong_version, "/schema_version: must be equal to constant"),
        (&missing, "/model: must have required property 'grid'"),
        (&extra, ": must not have additional property 'unknown'"),
        (&bad_block, "/model/blocks/0/id: must match"),
        (&bad_block, "/model/blocks/0/paradigm: must be one of"),
        (&bad_block, "/model/blocks/0/position: minItems 2"),
        (&bad_block, "/model/blocks/0/rotation: must be one of"),
    ] {
        let errors = v.errors(doc);
        assert!(
            errors.iter().any(|e| e.starts_with(want)),
            "wanted {want:?} in {errors:?}"
        );
    }
}
