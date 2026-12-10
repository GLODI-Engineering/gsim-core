//! A front end asks the engine what a port signature says, instead of parsing it again (#203).
//!
//! #202 made `compile::port_sig` the one parser of the signature vocabulary, but the editor's
//! signal-dimension overlay kept its own copy (`dim-propagate.ts`) and had to be taught each new
//! form by hand -- `rows(` for #96 among them. These are the calls that let it stop: one
//! signature, or every signature a component declares, each parsed into its form and the names
//! it refers to, with the width the block's own parameters give where they give one.
//!
//! The wiring-dependent forms (`inherit`, `from`, `sum`, `partition`, `bus`) come back parsed
//! and unresolved: the graph walk that resolves them needs the sheet, which stays the caller's.

use gsim_core::compile::port_sig::{block_port_sigs, resolve, ResolvedPortSig};
use serde_json::{json, Map, Value};

fn params(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

fn one(sig: &str, p: Value) -> ResolvedPortSig {
    resolve(sig, &params(p))
}

#[test]
fn each_form_comes_back_parsed_with_the_names_it_refers_to() {
    let r = one("[2,3]", json!({}));
    assert_eq!((r.form, r.width), (Some("literal"), Some(vec![2, 3])));

    let r = one("inherit", json!({}));
    assert_eq!((r.form, r.width), (Some("inherit"), None));

    let r = one("from(in)", json!({}));
    assert_eq!(r.form, Some("from"));
    assert_eq!(r.port.as_deref(), Some("in"));

    let r = one("sum(in*)", json!({}));
    assert_eq!(r.form, Some("sum"));
    assert_eq!(r.port.as_deref(), Some("in*"));

    let r = one("partition(in, outputs)", json!({"outputs": [1, 2]}));
    assert_eq!(r.form, Some("partition"));
    assert_eq!(r.port.as_deref(), Some("in"));
    assert_eq!(r.param.as_deref(), Some("outputs"));
    assert_eq!(
        r.width, None,
        "which slice a port gets depends on which port it is"
    );

    let r = one("bus", json!({}));
    assert_eq!((r.form, r.width), (Some("bus"), None));
}

#[test]
fn a_parameter_form_resolves_from_the_blocks_own_values() {
    let r = one("shape(value)", json!({"value": [[1, 2, 3], [4, 5, 6]]}));
    assert_eq!(r.form, Some("shape"));
    assert_eq!(r.param.as_deref(), Some("value"));
    assert_eq!(r.width, Some(vec![2, 3]));

    assert_eq!(
        one("shape(value)", json!({"value": 5})).width,
        Some(vec![1])
    );

    // `rows(c)` is the form the editor had to be taught by hand for #96.
    let r = one("rows(c)", json!({"c": [[1, 0], [0, 1], [1, 1]]}));
    assert_eq!((r.form, r.width), (Some("rows"), Some(vec![3])));
    assert_eq!(one("rows(c)", json!({"c": [1, 0]})).width, Some(vec![1]));
    assert_eq!(one("rows(c)", json!({})).width, None, "nothing to count");
}

#[test]
fn a_string_the_vocabulary_does_not_have_is_said_to_be_one() {
    let r = one("cols(c)", json!({"c": [[1]]}));
    assert_eq!(r.form, None);
    assert_eq!(r.width, None);
    assert_eq!(r.sig, "cols(c)");
}

#[test]
fn a_component_s_signatures_come_back_keyed_as_it_declares_them() {
    let sigs = block_port_sigs(
        "control.state_space",
        &params(json!({"a": [[0, 0], [0, 0]], "b": [[1], [0]], "c": [[1, 0], [0, 1]]})),
    )
    .expect("the library describes control.state_space");
    assert_eq!(sigs["in*"].form, Some("literal"));
    assert_eq!(sigs["in*"].width, Some(vec![1]));
    assert_eq!(sigs["out0"].form, Some("rows"));
    assert_eq!(sigs["out0"].width, Some(vec![2]));
}

#[test]
fn an_alias_resolves_and_an_unknown_type_is_none() {
    assert!(block_port_sigs("sum", &Map::new()).is_some());
    assert!(block_port_sigs("no.such.type", &Map::new()).is_none());
}

#[test]
fn the_record_serialises_without_absent_names() {
    let json = serde_json::to_value(one("from(in)", json!({}))).unwrap();
    assert_eq!(
        json,
        json!({"sig": "from(in)", "form": "from", "port": "in", "width": null})
    );
}
