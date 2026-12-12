//! gsim-core#262: one block of every catalogue type, written with the catalogue's own paradigm
//! and domain, is a block the `.gsim_sch` schema accepts.
//!
//! The catalogue gave `routing.ground` the paradigm `physical-network`, and `hierarchy.inport` /
//! `hierarchy.outport` the paradigm `signal-flow`. The schema requires `routing` for every
//! `routing.*` type and `hierarchy` for every `hierarchy.*` type, so a sheet built from the
//! catalogue was refused on open with `/model/blocks/N/paradigm: must be equal to constant`.
//!
//! The schema is `tests/fixtures/gsim-sch-schema/gsim_sch.schema.json`, copied byte for byte
//! from the repository that owns the format (see that directory's README). The validator below
//! implements only the keywords that file uses and panics on any other, so a schema that grows a
//! keyword breaks this test instead of being half-checked.

use std::collections::HashMap;

use gsim_core::document::GsimSchDocument;
use regex::Regex;
use serde_json::{json, Map, Value};

const SCHEMA: &str = include_str!("fixtures/gsim-sch-schema/gsim_sch.schema.json");
const CATALOGUE: &str = include_str!("../data/component-library.json");

/// Keywords that carry no assertion.
const ANNOTATIONS: &[&str] = &["$schema", "$id", "$defs", "title", "description", "default"];

struct Validator {
    root: Value,
    patterns: HashMap<String, Regex>,
}

impl Validator {
    fn new() -> Validator {
        Validator {
            root: serde_json::from_str(SCHEMA).expect("the schema copy is JSON"),
            patterns: HashMap::new(),
        }
    }

    /// Every error, each as `instance path: what is wrong`. Empty means valid.
    fn errors(&mut self, instance: &Value) -> Vec<String> {
        let root = self.root.clone();
        let mut out = Vec::new();
        self.check(&root, instance, "", &mut out);
        out
    }

    fn is_valid(&mut self, schema: &Value, instance: &Value, path: &str) -> bool {
        let mut scratch = Vec::new();
        self.check(schema, instance, path, &mut scratch);
        scratch.is_empty()
    }

    fn check(&mut self, schema: &Value, instance: &Value, path: &str, out: &mut Vec<String>) {
        let schema = match schema {
            Value::Bool(true) => return,
            Value::Bool(false) => {
                out.push(format!("{path}: no value is allowed here"));
                return;
            }
            Value::Object(s) => s,
            other => panic!("not a schema: {other}"),
        };
        for (keyword, value) in schema {
            match keyword.as_str() {
                k if ANNOTATIONS.contains(&k) => {}
                "$ref" => {
                    let target = self.resolve(value.as_str().expect("$ref is a string"));
                    self.check(&target, instance, path, out);
                }
                "type" => {
                    let allowed: Vec<&str> = match value {
                        Value::String(t) => vec![t.as_str()],
                        Value::Array(ts) => ts.iter().map(|t| t.as_str().unwrap()).collect(),
                        other => panic!("type is {other}"),
                    };
                    if !allowed.iter().any(|t| has_type(instance, t)) {
                        out.push(format!("{path}: must be of type {value}, is {instance}"));
                    }
                }
                "enum" => {
                    if !value.as_array().unwrap().contains(instance) {
                        out.push(format!("{path}: must be one of {value}, is {instance}"));
                    }
                }
                "const" => {
                    if instance != value {
                        out.push(format!(
                            "{path}: must be equal to constant {value}, is {instance}"
                        ));
                    }
                }
                "required" => {
                    if let Value::Object(o) = instance {
                        for name in value.as_array().unwrap() {
                            let name = name.as_str().unwrap();
                            if !o.contains_key(name) {
                                out.push(format!("{path}: must have required property '{name}'"));
                            }
                        }
                    }
                }
                "properties" => {
                    if let Value::Object(o) = instance {
                        for (name, sub) in value.as_object().unwrap() {
                            if let Some(v) = o.get(name) {
                                self.check(sub, v, &format!("{path}/{name}"), out);
                            }
                        }
                    }
                }
                "additionalProperties" => {
                    if let Value::Object(o) = instance {
                        let declared = schema.get("properties").and_then(Value::as_object);
                        for (name, v) in o {
                            if declared.is_some_and(|d| d.contains_key(name)) {
                                continue;
                            }
                            match value {
                                Value::Bool(false) => out.push(format!(
                                    "{path}: must not have additional property '{name}'"
                                )),
                                sub => self.check(sub, v, &format!("{path}/{name}"), out),
                            }
                        }
                    }
                }
                "items" => {
                    if let Value::Array(a) = instance {
                        for (i, v) in a.iter().enumerate() {
                            self.check(value, v, &format!("{path}/{i}"), out);
                        }
                    }
                }
                "minItems" | "maxItems" => {
                    if let Value::Array(a) = instance {
                        let bound = value.as_u64().unwrap() as usize;
                        let ok = if keyword == "minItems" {
                            a.len() >= bound
                        } else {
                            a.len() <= bound
                        };
                        if !ok {
                            out.push(format!("{path}: {keyword} {bound}, has {}", a.len()));
                        }
                    }
                }
                "uniqueItems" => {
                    if let (Value::Array(a), Value::Bool(true)) = (instance, value) {
                        for (i, x) in a.iter().enumerate() {
                            if a[..i].contains(x) {
                                out.push(format!("{path}: items must be unique, {x} repeats"));
                            }
                        }
                    }
                }
                "minLength" => {
                    if let Value::String(s) = instance {
                        if (s.chars().count() as u64) < value.as_u64().unwrap() {
                            out.push(format!("{path}: shorter than {value}"));
                        }
                    }
                }
                "minimum" => {
                    if let Some(x) = instance.as_f64() {
                        if x < value.as_f64().unwrap() {
                            out.push(format!("{path}: must be >= {value}, is {x}"));
                        }
                    }
                }
                "pattern" => {
                    if let Value::String(s) = instance {
                        let source = value.as_str().unwrap().to_string();
                        let re = self
                            .patterns
                            .entry(source.clone())
                            .or_insert_with(|| {
                                Regex::new(&source)
                                    .unwrap_or_else(|e| panic!("pattern {source}: {e}"))
                            })
                            .clone();
                        if !re.is_match(s) {
                            out.push(format!("{path}: must match \"{source}\", is {s:?}"));
                        }
                    }
                }
                "allOf" => {
                    for sub in value.as_array().unwrap() {
                        self.check(sub, instance, path, out);
                    }
                }
                "oneOf" => {
                    let matched = value
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|sub| self.is_valid(sub, instance, path))
                        .count();
                    if matched != 1 {
                        out.push(format!(
                            "{path}: must match exactly one schema in oneOf, matches {matched}"
                        ));
                    }
                }
                "if" => {
                    let branch = if self.is_valid(value, instance, path) {
                        "then"
                    } else {
                        "else"
                    };
                    if let Some(sub) = schema.get(branch) {
                        self.check(sub, instance, path, out);
                    }
                }
                // Read by `if`.
                "then" | "else" => {}
                other => panic!(
                    "the schema uses `{other}`, which this validator does not implement; \
                     implement it before trusting this test"
                ),
            }
        }
    }

    fn resolve(&self, reference: &str) -> Value {
        let pointer = reference
            .strip_prefix('#')
            .unwrap_or_else(|| panic!("only local references are implemented, got {reference}"));
        self.root
            .pointer(pointer)
            .unwrap_or_else(|| panic!("{reference} resolves to nothing"))
            .clone()
    }
}

fn has_type(v: &Value, t: &str) -> bool {
    match t {
        "object" => v.is_object(),
        "array" => v.is_array(),
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        "number" => v.is_number(),
        // JSON Schema: 2.0 is an integer.
        "integer" => v.is_i64() || v.is_u64() || v.as_f64().is_some_and(|x| x.fract() == 0.0),
        other => panic!("unknown type {other}"),
    }
}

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
