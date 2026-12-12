//! A composite card declares the terminals it consumes, so a transformer's winding order is
//! checked by something (#282).
//!
//! The catalogue-agreement gate (#110) compares a component's drawn terminals against what its
//! card writes, in order, because a netlist is positional. For a component whose card is
//! **composite** -- it emits several cards rather than one -- the registry declared no terminals
//! at all:
//!
//! ```text
//! passive.transformer        emits {"card": "composite", "letters": ["E", "F"]}       node_ports []
//! passive.mutual_inductor    emits {"card": "composite", "letters": ["L", "L", "K"]}  node_ports []
//! passive.inductor.coupled   emits {"card": "composite", "letters": ["L", "L", "K"]}  node_ports []
//! ```
//!
//! So all three declared `p1 n1 p2 n2` in the catalogue and nothing checked it -- and these are
//! the three components where getting the order wrong exchanges a transformer's windings, which
//! is the one mistake whose simulation still runs and still looks plausible. The gate said so
//! out loud (`terminal-order-unchecked`) rather than passing quietly, which is why this is a
//! filed issue and not a discovery.
//!
//! # What is declared, and what a consumer may conclude from it
//!
//! `emits.cards` carries the terminals **each** emitted card writes, in that card's own
//! positional order, in the same order as `letters`. It is derived from the expansion the
//! emitter actually walks, never written beside it, because a hand-maintained list would be a
//! third answer free to drift from the two that matter.
//!
//! A consumer compares a composite's terminals as a **set**, not positionally, and this file
//! pins why: the ideal transformer's `E` card writes `p2 n2 p1 n1` -- the secondary pair first,
//! because that is what an `E` card means -- while the component's pins are, correctly,
//! primary-then-secondary. A composite has no single positional card, so it has no positional
//! terminal order to declare, and a gate that compared one would be comparing against a
//! statement nobody made. What the set catches is real and silent: a pin the catalogue draws
//! and no card wires is a terminal a user connects to nothing, and a port a card wires and no
//! catalogue draws is a node that appears in the netlist from nowhere.

use std::collections::BTreeSet;

use gsim_core::compile::capabilities::{capabilities, CAPABILITIES_SCHEMA_VERSION};
use gsim_core::compile::library::catalog;
use gsim_core::compile::spec::{ElementTail, SubElement, SubNode, SubTail, TypeSpec, REGISTRY};

/// The composites, as the manifest describes them: type name -> (letters, per-card terminals).
fn composites() -> Vec<(String, Vec<String>, Vec<Vec<String>>)> {
    let json: serde_json::Value =
        serde_json::from_str(&gsim_core::compile::capabilities::capabilities_json())
            .expect("the manifest is valid JSON");
    json["types"]
        .as_array()
        .expect("types is an array")
        .iter()
        .filter(|t| t["emits"]["card"] == "composite")
        .map(|t| {
            let letters = t["emits"]["letters"]
                .as_array()
                .expect("a composite declares its letters")
                .iter()
                .map(|l| l.as_str().unwrap_or_default().to_string())
                .collect();
            let cards = t["emits"]["cards"]
                .as_array()
                .unwrap_or_else(|| {
                    panic!(
                        "{} declares no 'cards' -- that is #282 itself",
                        t["type"].as_str().unwrap_or("?")
                    )
                })
                .iter()
                .map(|card| {
                    card.as_array()
                        .expect("each card's terminals are an array")
                        .iter()
                        .map(|p| p.as_str().unwrap_or_default().to_string())
                        .collect()
                })
                .collect();
            (
                t["type"].as_str().unwrap_or_default().to_string(),
                letters,
                cards,
            )
        })
        .collect()
}

#[test]
fn every_composite_declares_one_terminal_list_per_card_it_emits() {
    let composites = composites();
    assert_eq!(
        composites.len(),
        4,
        "the four composites are the transformer, the two coupled-inductor spellings and the \
         three-winding inductor (#258): {:?}",
        composites.iter().map(|(t, _, _)| t).collect::<Vec<_>>()
    );
    for (type_name, letters, cards) in composites {
        assert_eq!(
            cards.len(),
            letters.len(),
            "{type_name} emits {} card(s) and declares {} terminal list(s)",
            letters.len(),
            cards.len()
        );
    }
}

#[test]
fn a_composites_declared_terminals_are_the_ones_its_catalogue_entry_draws() {
    // The check the gate could not make. Set equality, in both directions, and the message says
    // which direction failed because the two are different defects.
    let mut checked = 0;
    for (type_name, _, cards) in composites() {
        let entry = catalog()
            .components
            .into_iter()
            .find(|c| c.component.compiles_to.as_deref() == Some(type_name.as_str()))
            .unwrap_or_else(|| panic!("no catalogue component compiles to {type_name}"));
        let value = serde_json::to_value(&entry.component).expect("a component serialises");
        let drawn: BTreeSet<String> = ["inputs", "outputs"]
            .iter()
            .flat_map(|group| {
                value["ports"][group]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            })
            .filter(|port| {
                port["kind"]["domain"]
                    .as_str()
                    .is_some_and(|d| d.starts_with("physical"))
            })
            .map(|port| port["id"].as_str().unwrap_or_default().to_string())
            .collect();
        let wired: BTreeSet<String> = cards.iter().flatten().cloned().collect();

        let drawn_not_wired: Vec<&String> = drawn.difference(&wired).collect();
        let wired_not_drawn: Vec<&String> = wired.difference(&drawn).collect();
        assert!(
            drawn_not_wired.is_empty(),
            "{type_name} draws {drawn_not_wired:?}, which no card wires -- a pin a user \
             connects to nothing"
        );
        assert!(
            wired_not_drawn.is_empty(),
            "{type_name} wires {wired_not_drawn:?}, which the catalogue never draws -- a node \
             appearing in the netlist from nowhere"
        );
        let terminals = if type_name == "passive.three_winding_inductor" {
            6
        } else {
            4
        };
        assert_eq!(
            drawn.len(),
            terminals,
            "{type_name} is a {terminals}-terminal component"
        );
        checked += 1;
    }
    assert_eq!(checked, 4, "a rule that checks nothing reports success");
}

#[test]
fn the_ideal_transformers_e_card_really_does_write_its_secondary_pair_first() {
    // Pinned on purpose: this is the fact that makes a positional comparison wrong for a
    // composite, and a reader who does not believe it will reach for `==` on the flattened
    // list. The `E` card forces the secondary voltage to `n` times the primary, so the
    // secondary is its output pair and the primary its controlling pair -- `Exxx n+ n- nc+ nc-`.
    //
    // The `F` card's `n1 p1` is load-bearing in its own right, and its own comment in `spec.rs`
    // says why: reversed, the element delivers power instead of transferring it and the
    // complementarity solve fails to converge rather than giving a visibly wrong answer.
    let (_, letters, cards) = composites()
        .into_iter()
        .find(|(t, _, _)| t == "passive.transformer")
        .expect("the ideal transformer is a composite");
    assert_eq!(letters, vec!["E", "F"]);
    assert_eq!(
        cards,
        vec![vec!["p2", "n2", "p1", "n1"], vec!["n1", "p1"],],
        "the E/F pair's node order is the emitter's, and it is not the component's pin order"
    );
}

#[test]
fn a_card_that_writes_no_terminals_still_gets_a_list() {
    // The `K` coupling card names two sibling elements and no nodes. Its empty list has to be
    // there, or `cards` and `letters` fall out of step and every consumer that pairs them reads
    // the wrong card's terminals.
    for type_name in ["passive.mutual_inductor", "passive.inductor.coupled"] {
        let (_, letters, cards) = composites()
            .into_iter()
            .find(|(t, _, _)| t == type_name)
            .unwrap_or_else(|| panic!("{type_name} is a composite"));
        assert_eq!(letters, vec!["L", "L", "K"]);
        assert_eq!(
            cards,
            vec![vec!["p1", "n1"], vec!["p2", "n2"], vec![]],
            "{type_name}: the K card writes no nodes and still occupies its place"
        );
    }
    let (_, letters, cards) = composites()
        .into_iter()
        .find(|(t, _, _)| t == "passive.three_winding_inductor")
        .expect("the three-winding inductor is a composite");
    assert_eq!(letters, vec!["L", "L", "L", "K", "K", "K"]);
    assert_eq!(
        cards,
        vec![
            vec!["p1", "n1"],
            vec!["p2", "n2"],
            vec!["p3", "n3"],
            vec![],
            vec![],
            vec![]
        ],
        "each of the three K cards writes no nodes and still occupies its place"
    );
}

#[test]
fn a_nodeless_composite_declares_no_terminals_rather_than_an_empty_name() {
    // Internal and ground nodes are not terminals of the component: one is private to the
    // expansion and the other is the global reference, and neither is a pin a sheet wires.
    // No composite in the registry uses either today, so the filter that drops them is
    // asserted against a synthetic spec rather than left to be believed.
    let spec = TypeSpec {
        expansion: Some(&[SubElement {
            suffix: "a",
            device_letter: 'R',
            nodes: &[
                SubNode::Port("p"),
                SubNode::Internal("mid"),
                SubNode::Ground,
                SubNode::Port("p"),
            ],
            tail: SubTail::Value("R"),
        }]),
        ..TypeSpec::empty("synthetic.composite")
    };
    assert_eq!(spec.composite_node_ports(), vec![vec!["p", "p"]]);
    assert_eq!(
        spec.composite_terminals(),
        vec!["p"],
        "a port wired twice is one terminal"
    );
}

#[test]
fn a_type_that_is_not_a_composite_declares_no_cards() {
    // `cards` lives on the composite variant alone. A plain element card's terminals are
    // `node_ports`, and a second copy of them under another name would be exactly the kind of
    // duplicated answer this manifest exists to avoid.
    let json: serde_json::Value =
        serde_json::from_str(&gsim_core::compile::capabilities::capabilities_json()).unwrap();
    let resistor = json["types"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["type"] == "passive.resistor")
        .expect("the resistor is in the manifest");
    assert_eq!(resistor["emits"]["card"], "element");
    assert!(
        resistor["emits"]["cards"].is_null(),
        "a non-composite must not carry 'cards': {}",
        resistor["emits"]
    );
    assert_eq!(resistor["node_ports"], serde_json::json!(["p", "n"]));
}

#[test]
fn the_manifest_says_it_is_new_enough_to_have_been_asked_about_composites() {
    // A consumer that checks a composite's terminals cannot do it against a version 3 manifest:
    // there, the registry declared nothing about them. The version is what lets it say so
    // instead of silently passing a component it never examined.
    let json: serde_json::Value =
        serde_json::from_str(&gsim_core::compile::capabilities::capabilities_json()).unwrap();
    let version = json["schema_version"]
        .as_u64()
        .expect("the manifest states its own version");
    assert!(
        version >= 4,
        "the composite terminals landed in schema 4, and this manifest says {version}"
    );
    assert_eq!(version, u64::from(CAPABILITIES_SCHEMA_VERSION));
    assert_eq!(capabilities().schema_version, CAPABILITIES_SCHEMA_VERSION);
}

#[test]
fn a_composites_node_ports_stays_empty_so_nothing_compares_it_positionally() {
    // The deliberate half of the design: `node_ports` is "the terminals *the* card writes in
    // order", and a composite has no *the* card. Filling it with a flattened list would make
    // every existing positional consumer compare a transformer's pins against `p2 n2 p1 n1` and
    // report a disagreement that is not one.
    for spec in REGISTRY.iter().filter(|s| s.expansion.is_some()) {
        assert!(
            spec.node_ports.is_empty(),
            "{}: a composite must not also declare positional node_ports",
            spec.type_name
        );
        assert!(
            matches!(spec.tail, ElementTail::None),
            "{}: a composite has no tail of its own",
            spec.type_name
        );
        assert!(
            spec.device_letter.is_none(),
            "{}: a composite has no single device letter",
            spec.type_name
        );
        assert!(
            !spec.composite_terminals().is_empty(),
            "{}: a composite that wires no terminal is not a device",
            spec.type_name
        );
    }
}
