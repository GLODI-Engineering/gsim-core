//! gsim-core#168 — `save_document` writes the format's canonical form, and the contract says so.
//!
//! `.gsim_sch` has three writers: the editor, `examples/_builder.py` and this crate's
//! `save_document`. Until omni-schematics#272 they agreed about every number's *digits* and about
//! nothing else, and a user who opened a shipped example, changed nothing and saved got a diff of
//! 72 numbers and most of the keys.
//!
//! The owner settled it on 2026-12-09: schema-declared key order plus the ECMAScript
//! `Number::toString` rule, **shared test vectors**, in all three writers. This file is this
//! crate's reading of those vectors. They are `data/gsim-sch-canonical-form/`, copied byte for
//! byte from the repository that owns the format — see that directory's README — and the editor's
//! `one-canonical-form-272.test.ts` and `_builder.py` read the same bytes.
//!
//! The unit tests in `src/document/canonical_json.rs` cover the algorithm case by case. These are
//! the end-to-end assertions: every vector in the contract, and the key order of a whole document
//! through `GsimSchDocument::to_json_pretty`, which is what `save_document` is.

use gsim_core::document::{ecma_number_text, GsimSchDocument};
use serde_json::Value;

/// The two contract files, read from where the writer reads them.
const NUMBERS_JSON: &str = include_str!("../data/gsim-sch-canonical-form/numbers.json");
const KEY_ORDER_JSON: &str = include_str!("../data/gsim-sch-canonical-form/key-order.json");

fn vectors() -> Vec<Value> {
    let parsed: Value = serde_json::from_str(NUMBERS_JSON).expect("numbers.json is valid JSON");
    parsed["vectors"]
        .as_array()
        .expect("numbers.json has a vectors array")
        .clone()
}

/// The `.0` layer, which is `number_form`'s and not the presentation rule's — applied here the
/// way every writer applies it, so that the composition of the two is what gets asserted.
fn real_form(text: &str) -> String {
    if text.contains('.') || text.contains('e') {
        text.to_string()
    } else {
        format!("{text}.0")
    }
}

#[test]
fn the_contract_is_here_and_is_the_contract() {
    // Before any assertion below is believed: a vector list that moved or shrank would make this
    // whole file pass while testing nothing, which is the failure mode the editor's own
    // `check-examples` gate was once in.
    let vectors = vectors();
    assert!(
        vectors.len() >= 20,
        "only {} vectors in the copied contract",
        vectors.len()
    );
    for vector in &vectors {
        assert!(vector["json"].is_number(), "{vector} has no value");
        assert!(vector["text"].is_string(), "{vector} has no text");
        assert!(vector["real_text"].is_string(), "{vector} has no real_text");
        assert!(
            vector["why"].as_str().unwrap_or("").len() > 10,
            "{vector} does not say why it is here"
        );
    }
    let key_order: Value = serde_json::from_str(KEY_ORDER_JSON).expect("key-order.json is JSON");
    assert_eq!(key_order["rule"]["root"], "Document");
    assert_eq!(
        key_order["objects"]["Wire"]["keys"],
        serde_json::json!([
            "id",
            "from",
            "to",
            "waypoints",
            "pinned",
            "net",
            "kind",
            "label"
        ])
    );
}

#[test]
fn every_vector_in_the_contract_is_what_this_crate_writes() {
    let mut wrong = Vec::new();
    for vector in vectors() {
        // Parsed with `float_roundtrip`, so the double is the one the contract wrote, and every
        // vector's literal carries a `.` or an `e` so that it is a double in all three languages.
        let value = vector["json"]
            .as_f64()
            .unwrap_or_else(|| panic!("{vector} is not a double"));
        let want_text = vector["text"].as_str().unwrap();
        let want_real = vector["real_text"].as_str().unwrap();

        let got_text = ecma_number_text(value).unwrap_or_else(|| panic!("{vector} has no text"));
        if got_text != want_text {
            wrong.push(format!(
                "{value:e}: wrote {got_text}, contract says {want_text}"
            ));
        }
        let got_real = real_form(&got_text);
        if got_real != want_real {
            wrong.push(format!(
                "{value:e} as a real: wrote {got_real}, contract says {want_real}"
            ));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn a_real_valued_number_still_reaches_the_file_as_a_real() {
    // The neighbour this change must not break (#107 / omni-schematics#268): the presentation
    // rule decides how a number is laid out and must never decide whether it is one. A document
    // written with a Python `5` for a parameter the library declares real is loaded as `5.0` and
    // has to be *written* `5.0`, or every Python reader of the file is told the author meant an
    // integer.
    let text = r#"{"schema_version":2,"model":{"id":"m","name":"M","grid":10,
        "params":[],"blocks":[{"id":"load","type":"passive.resistor","paradigm":"physical-network",
        "domain":"physical-electrical","fidelity":"ideal","position":[0,0],"rotation":0,
        "mirror":"none","params":{"R":5,"IC":1e-9},"ic":{}}],"wires":[],
        "lines":[],"nets":[],"simulation":{},"metadata":{}}}"#;
    let saved = GsimSchDocument::from_json(text)
        .expect("it loads")
        .to_json_pretty()
        .expect("it saves");
    assert!(saved.contains("\"R\": 5.0"), "{saved}");
    // And the exponent is the format's, not `ryu`'s -- `1e-9` is what every writer now emits.
    assert!(saved.contains("\"IC\": 1e-9"), "{saved}");
}

/// A document carrying one of everything this crate models, plus a key it does not.
///
/// Built by parsing text, because that is the path `save_document` takes: a parse, then a
/// serialize. Every object in it is written with its keys **out of** canonical order, so a writer
/// that merely preserved what it was handed would fail every assertion below.
fn document_with_one_of_everything() -> GsimSchDocument {
    GsimSchDocument::from_json(
        r#"{
          "model": {
            "metadata": {},
            "simulation": {
              "analyses": [
                {"t_step": 1e-7, "type": "TRAN", "t_end": 0.005, "id": "tran", "t_start": 0.0}
              ],
              "default_analysis": "tran"
            },
            "nets": [],
            "lines": [],
            "subckt_defs": [],
            "wires": [
              {
                "kind": "physical-electrical",
                "net": null,
                "pinned": false,
                "waypoints": [[10, 10]],
                "to": {"port": "gnd", "block": "gnd"},
                "from": {"port": "n", "block": "load"},
                "id": "w1"
              }
            ],
            "blocks": [
              {
                "ic": {},
                "params": {"R": 1000, "IC": 1e-9},
                "mirror": "none",
                "rotation": 0,
                "position": [0, 0],
                "fidelity": "ideal",
                "domain": "physical-electrical",
                "paradigm": "physical-network",
                "type": "passive.resistor",
                "id": "load"
              },
              {
                "ic": {},
                "params": {},
                "mirror": "none",
                "rotation": 0,
                "position": [0, 60],
                "fidelity": "ideal",
                "domain": "physical-electrical",
                "paradigm": "routing",
                "type": "routing.ground",
                "id": "gnd"
              }
            ],
            "params": [{"unit": "ohm", "value": 1000.0, "name": "Rload"}],
            "grid": 20,
            "name": "M",
            "id": "m",
            "a_field_from_a_later_format_version": 42
          },
          "schema_version": 2
        }"#,
    )
    .expect("it loads")
}

/// Every object key of `text`, in the order the *text* spells them, at one nesting level.
///
/// Read off the text rather than off a re-parsed `Value`: `serde_json::Map` is a `BTreeMap`, so
/// re-parsing would answer "lexicographic" for every object and prove nothing about the writer.
fn keys_at_depth(text: &str, spaces: usize) -> Vec<String> {
    let prefix = " ".repeat(spaces);
    text.lines()
        .filter_map(|line| line.strip_prefix(&prefix))
        .filter(|rest| !rest.starts_with(' '))
        .filter_map(|rest| rest.strip_prefix('"'))
        .filter_map(|rest| rest.split_once("\":"))
        .map(|(key, _)| key.to_string())
        .collect()
}

#[test]
fn a_saved_document_carries_the_schemas_declared_key_order() {
    let saved = document_with_one_of_everything()
        .to_json_pretty()
        .expect("it saves");

    // The root. `schema_version` first, which is what the format wants of something that may
    // version, and the first byte difference between the three writers before #272.
    assert!(
        saved.starts_with("{\n  \"schema_version\": 2,\n  \"model\": {\n    \"id\": \"m\","),
        "{saved}"
    );

    // The model, which `serde` used to order with `subckt_defs` between `wires` and `lines`.
    assert_eq!(
        keys_at_depth(&saved, 4),
        vec![
            "id",
            "name",
            "grid",
            "params",
            "blocks",
            "wires",
            "lines",
            "nets",
            "simulation",
            "metadata",
            "subckt_defs",
            // Not in the schema, so after every key that is, lexicographically among its kind.
            "a_field_from_a_later_format_version",
        ]
    );

    // The wire, which `serde` used to order with `kind` between `to` and `waypoints`.
    let wire = &saved[saved.find("\"wires\"").expect("a wires key")..];
    assert_eq!(
        keys_at_depth(wire, 8),
        vec!["id", "from", "to", "waypoints", "pinned", "net", "kind"]
    );

    // The analysis entry, which no field order could have reached: `simulation` is opaque, so a
    // `BTreeMap` wrote `id, t_end, t_start, t_step, type`.
    let simulation = &saved[saved.find("\"simulation\"").expect("a simulation key")..];
    assert_eq!(
        keys_at_depth(simulation, 6),
        vec!["default_analysis", "analyses"]
    );
    assert_eq!(
        keys_at_depth(simulation, 10),
        vec!["id", "type", "t_start", "t_end", "t_step"]
    );
}

/// gsim-core#180: the four fields omni-schematics#375 declared are written where the schema
/// declares them, not after every declared key as an unknown would be.
///
/// Before #375 the schema did not declare `model.bus_types` or a block's `ratings`,
/// `comment_before` and `comment_after`. This writer put all four after the declared keys,
/// lexicographically, so a sheet using one saved one way here and another way in the editor. Every
/// object below is written out of order, and so is each of the four fields.
#[test]
fn the_four_fields_omni_375_declared_save_in_their_declared_position_180() {
    let saved = GsimSchDocument::from_json(
        r#"{
          "model": {
            "bus_types": [{"doc": "two signals", "members": ["a", "b"], "name": "pair"}],
            "metadata": {},
            "simulation": {},
            "nets": [],
            "lines": [],
            "subckt_defs": [],
            "wires": [],
            "blocks": [
              {
                "comment_after": ["after"],
                "comment_before": ["before"],
                "label": "Rload",
                "ratings": {"p_max": 2.0},
                "ic": {},
                "params": {"R": 1000.0},
                "mirror": "none",
                "rotation": 0,
                "position": [0, 0],
                "fidelity": "ideal",
                "domain": "physical-electrical",
                "paradigm": "physical-network",
                "type": "passive.resistor",
                "id": "load"
              }
            ],
            "params": [],
            "grid": 20,
            "name": "M",
            "id": "m"
          },
          "schema_version": 2
        }"#,
    )
    .expect("it loads")
    .to_json_pretty()
    .expect("it saves");

    // `bus_types` straight after `subckt_defs`, where the schema declares it. This one held under
    // the old copy too, by coincidence: as the model's only unknown key it sorted to the same
    // place. The block's three fields and the bus type's own keys are what the old copy got wrong.
    assert_eq!(
        keys_at_depth(&saved, 4),
        vec![
            "id",
            "name",
            "grid",
            "params",
            "blocks",
            "wires",
            "lines",
            "nets",
            "simulation",
            "metadata",
            "subckt_defs",
            "bus_types",
        ],
        "{saved}"
    );

    // `ratings` after `ic`; `comment_before`, `comment_after` after `label`.
    let blocks_at = saved.find("\"blocks\"").expect("a blocks key");
    let wires_at = saved.find("\"wires\"").expect("a wires key");
    let block = &saved[blocks_at..wires_at];
    assert_eq!(
        keys_at_depth(block, 8),
        vec![
            "id",
            "type",
            "paradigm",
            "domain",
            "fidelity",
            "position",
            "rotation",
            "mirror",
            "params",
            "ic",
            "ratings",
            "label",
            "comment_before",
            "comment_after",
        ],
        "{saved}"
    );

    // A bus type is an object type of its own now, with its own declared order.
    let bus_type = &saved[saved.find("\"bus_types\"").expect("a bus_types key")..];
    assert_eq!(
        keys_at_depth(bus_type, 8),
        vec!["name", "members", "doc"],
        "{saved}"
    );
}

#[test]
fn a_save_is_lossless_and_stable() {
    // The order moved and nothing else did. Compared as data, then as bytes on a second pass: a
    // writer that reordered a little each time would walk a user's file somewhere else one save
    // at a time, and the first comparison alone would not notice.
    let document = document_with_one_of_everything();
    let once = document.to_json_pretty().expect("it saves");
    let reparsed: Value = serde_json::from_str(&once).expect("it is JSON");
    assert_eq!(
        reparsed,
        serde_json::to_value(&document).expect("a value tree"),
        "the canonical writer changed the document, not just its order"
    );

    let twice = GsimSchDocument::from_json(&once)
        .expect("it loads")
        .to_json_pretty()
        .expect("it saves again");
    assert_eq!(twice, once);
}
