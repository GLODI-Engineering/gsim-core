//! A validator for the copied `.gsim_sch` JSON Schema, shared by the tests that hold a document
//! to it (#262, #267). It implements only the keywords `gsim_sch.schema.json` uses and panics on
//! any other, so a schema that grows a keyword breaks the tests instead of being half-checked.
//! See `tests/fixtures/gsim-sch-schema/README.md` for where the schema comes from.

#![allow(dead_code)]

use std::collections::HashMap;

use regex::Regex;
use serde_json::Value;

pub const SCHEMA: &str = include_str!("../fixtures/gsim-sch-schema/gsim_sch.schema.json");

/// Keywords that carry no assertion.
const ANNOTATIONS: &[&str] = &["$schema", "$id", "$defs", "title", "description", "default"];

pub struct Validator {
    root: Value,
    patterns: HashMap<String, Regex>,
}

impl Validator {
    pub fn new() -> Validator {
        Validator {
            root: serde_json::from_str(SCHEMA).expect("the schema copy is JSON"),
            patterns: HashMap::new(),
        }
    }

    /// Every error, each as `instance path: what is wrong`. Empty means valid.
    pub fn errors(&mut self, instance: &Value) -> Vec<String> {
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
                "anyOf" => {
                    let any = value
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|sub| self.is_valid(sub, instance, path));
                    if !any {
                        out.push(format!("{path}: must match at least one schema in anyOf"));
                    }
                }
                "not" => {
                    if self.is_valid(value, instance, path) {
                        out.push(format!("{path}: must not match the schema in not"));
                    }
                }
                // Each property name, as a string instance, is held to the subschema.
                "propertyNames" => {
                    if let Value::Object(o) = instance {
                        for name in o.keys() {
                            let key = Value::String(name.clone());
                            if !self.is_valid(value, &key, path) {
                                out.push(format!("{path}: property name '{name}' is not allowed"));
                            }
                        }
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
