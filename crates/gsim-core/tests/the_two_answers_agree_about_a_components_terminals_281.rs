//! This crate's two answers about a component's terminals agree with each other (#281, #282).
//!
//! `gsim_py.catalog()` and `gsim_py.capabilities()` are two independent descriptions of the
//! same components, both owned here: the first comes from `data/component-library.json`, a data
//! file, and the second from `compile/spec.rs`, Rust code. A netlist is **positional**, so
//! `p n cp cn` and `cp cn p n` are not two spellings of one circuit -- they are two circuits,
//! one of which exchanges a dependent source's control pair with its output pair.
//!
//! Nothing compared the two lists until omni-schematics' catalogue-agreement gate
//! (gsim-core#110) did, from the far side of a repository boundary and against a published
//! WASM bundle. That found the disagreement this file now prevents, but it finds it late: the
//! editor's gate goes red after this crate has been released, and the fix is always here. Both
//! answers live in this crate, so this crate is where they are compared.
//!
//! The card writer looks terminals up **by name**, so a disagreement does not necessarily
//! produce a wrong netlist today. It is still a defect, and the issue says why: the catalogue's
//! order is what an editor draws and what an inspector lists, so a user reading `cp cn p n`
//! top to bottom reads an order the netlist does not use -- and any consumer that takes a
//! positional component's terminal list as positional, which is the natural reading, builds a
//! circuit with its control and output pairs exchanged, with no error message.

use std::collections::BTreeSet;

use gsim_core::compile::compile;
use gsim_core::compile::library::catalog;
use gsim_core::compile::spec::{TypeSpec, REGISTRY};
use gsim_core::document::{ConnectOptions, Endpoint, ModelBuilder, NewBlockSpec, Paradigm};
use serde_json::{json, Map};

/// Components whose two answers are still allowed to disagree, and the issue that owns each.
///
/// **Empty, and it should stay that way.** It held `converter.sig2phys` — whose `out` is drawn
/// as a physical-electrical terminal and compiled as a signal the block drives — with the note
/// that fixing gsim-core#90 should make this list empty rather than make this test fail. #90
/// did that: `out` is declared in [`TypeSpec::unstamped_ports`], so it is drawn, is subtracted
/// from the positional comparison below, and the component is held to the rule for every
/// terminal it has instead of being skipped entirely.
///
/// An exemption stops checking a whole component, which is why emptying this was part of the
/// fix rather than a tidy-up after it. The converter itself is out of the catalogue since
/// 0.21.0 (#287).
const EXEMPT: &[(&str, &str)] = &[];

/// Whether a catalogue port carries an electrical domain, the same test the editor's gate makes
/// (`kind.domain` starting with `physical`).
fn is_physical(port: &serde_json::Value) -> bool {
    port.get("kind")
        .and_then(|k| k.get("domain"))
        .and_then(|d| d.as_str())
        .is_some_and(|domain| domain.starts_with("physical"))
}

/// A component's physical terminals, in the order the catalogue declares them: the `inputs`
/// group then the `outputs` group, which is how the data file addresses the two sides and how
/// every consumer of it flattens them.
fn catalogue_terminals(entry: &serde_json::Value) -> Vec<String> {
    ["inputs", "outputs"]
        .iter()
        .flat_map(|group| {
            entry
                .get("ports")
                .and_then(|p| p.get(group))
                .and_then(|g| g.as_array())
                .cloned()
                .unwrap_or_default()
        })
        .filter(is_physical)
        .filter_map(|port| port.get("id").and_then(|i| i.as_str()).map(str::to_string))
        .collect()
}

/// Every one of the parent block's own ports that a composite's expansion really wires.
///
/// `TypeSpec::composite_terminals` is the crate's own derivation of this, put there by
/// omni-schematics#282 so the capabilities manifest can carry it. This test calls it rather
/// than keeping a second copy, so what is asserted here is exactly what a consumer is told.
fn consumed_ports(spec: &TypeSpec) -> Vec<String> {
    spec.composite_terminals()
        .into_iter()
        .map(str::to_string)
        .collect()
}

#[test]
fn every_components_two_answers_agree_about_its_terminals() {
    let mut disagreements: Vec<String> = Vec::new();
    let mut compared = 0usize;
    let mut composites = 0usize;

    for entry in &catalog().components {
        let Some(type_name) = entry.component.compiles_to.as_deref() else {
            continue;
        };
        let Some(spec) = REGISTRY.iter().find(|s| s.type_name == type_name) else {
            continue;
        };
        let id = entry.component.id.as_str();
        if EXEMPT.iter().any(|(exempt, _)| *exempt == id) {
            continue;
        }
        // A structural component resolves away before any target is called (decision 0006):
        // no card, so no terminal is positional and there is nothing to agree with.
        if spec.structural {
            continue;
        }

        let value = serde_json::to_value(&entry.component).expect("a component serialises");
        // A **sense port** is drawn as an electrical terminal and is not a position on the
        // card: `converter.phys2sig`'s `in` says which node it measures, and the card carries
        // that as `node=<net>` (#91). Subtracted here rather than exempted, because the
        // component stays held to the rule for every other terminal it has -- an exemption
        // stops checking the whole component, which is what #90 still costs below.
        let drawn: Vec<String> = catalogue_terminals(&value)
            .into_iter()
            .filter(|port| !spec.unstamped_ports.contains(&port.as_str()))
            .collect();

        if spec.expansion.is_some() {
            // A composite has no single positional card, so its terminals have no positional
            // order to compare -- the E card of an ideal transformer happens to list the
            // secondary pair first, and that is not a statement about the component's pins.
            // What *is* checkable, and what matters, is the **set**: a terminal the catalogue
            // draws and the expansion never wires is a pin a user connects to nothing, and a
            // port the expansion wires and the catalogue never draws is a node that appears in
            // the netlist from nowhere. Both are silent.
            composites += 1;
            let drawn_set: BTreeSet<&String> = drawn.iter().collect();
            let consumed = consumed_ports(spec);
            let consumed_set: BTreeSet<&String> = consumed.iter().collect();
            if drawn_set != consumed_set {
                disagreements.push(format!(
                    "{id}: the catalogue draws [{}] and the expansion wires [{}]",
                    drawn.join(" "),
                    consumed.join(" ")
                ));
            }
            continue;
        }

        let written: Vec<String> = spec.node_ports.iter().map(|p| (*p).to_string()).collect();
        if drawn.is_empty() && written.is_empty() {
            continue;
        }
        compared += 1;
        if drawn != written {
            disagreements.push(format!(
                "{id}: the catalogue draws [{}] and the card writes [{}]",
                drawn.join(" "),
                written.join(" ")
            ));
        }
    }

    assert!(
        disagreements.is_empty(),
        "the catalogue and the registry disagree about {} component(s):\n  {}",
        disagreements.len(),
        disagreements.join("\n  ")
    );
    // A rule that checks nothing reports success, and this repository has shipped gates that
    // were green because their loop never ran. These floors are what the counts were when the
    // rule was written; they may grow and must not collapse.
    assert!(
        compared >= 20,
        "only {compared} positional component(s) compared -- the loop is not running"
    );
    assert!(
        composites >= 3,
        "only {composites} composite(s) compared -- the composite branch is not running"
    );
}

#[test]
fn a_dependent_source_writes_its_output_pair_before_its_control_pair() {
    // The specific defect, pinned by name rather than only by the sweep above, because it is
    // the one a reader of #281 comes looking for. A SPICE `E`/`G` card is
    // `Exxx n+ n- nc+ nc-`: output pair, then controlling pair.
    for id in ["source.dependent.vcvs", "source.dependent.vccs"] {
        let entry = catalog()
            .components
            .into_iter()
            .find(|c| c.component.id == id)
            .unwrap_or_else(|| panic!("{id} is in the catalogue"));
        let value = serde_json::to_value(&entry.component).expect("a component serialises");
        assert_eq!(
            catalogue_terminals(&value),
            vec!["p", "n", "cp", "cn"],
            "{id} must declare its terminals in card order"
        );
    }
}

#[test]
fn the_exemption_list_names_only_components_that_still_disagree() {
    // A ratchet needs both halves: an exemption that has been repaired and left here turns
    // this list into a record of things that used to be wrong, and nobody can then tell which
    // of them still are. omni-schematics' own gate fails the same way for the same reason.
    for (id, why) in EXEMPT {
        let entry = catalog()
            .components
            .into_iter()
            .find(|c| c.component.id == *id)
            .unwrap_or_else(|| panic!("exempt component {id} is not in the catalogue ({why})"));
        let type_name = entry
            .component
            .compiles_to
            .as_deref()
            .unwrap_or_else(|| panic!("exempt component {id} compiles to nothing ({why})"));
        let spec = REGISTRY
            .iter()
            .find(|s| s.type_name == type_name)
            .unwrap_or_else(|| panic!("exempt component {id} has no registry entry ({why})"));
        let value = serde_json::to_value(&entry.component).expect("a component serialises");
        let drawn = catalogue_terminals(&value);
        let written: Vec<String> = spec.node_ports.iter().map(|p| (*p).to_string()).collect();
        assert_ne!(
            drawn, written,
            "{id} no longer disagrees ({why}) -- strike it from EXEMPT in the same change"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// And the netlist did not move
// ---------------------------------------------------------------------------------------------

/// A VCVS with **four distinct nets**, so the order the card writes them in is visible.
///
/// Nothing in this crate emitted an `E` or a `G` card before this test: the registry declared
/// `p n cp cn` and no fixture exercised it, so "whichever side moves, the netlist must not" was
/// a claim with nothing holding it. Four separate nets are what make the assertion meaningful —
/// with the control pair shorted to the output pair, as every plausible little fixture would
/// have it, the two orders emit the same card and the test proves nothing.
fn vcvs_netlist() -> String {
    let mut b = ModelBuilder::new("m", "A dependent source writes its output pair first", 10);
    let add = |b: &mut ModelBuilder, id: &str, ty: &str, params: Map<String, serde_json::Value>| {
        b.add_block(NewBlockSpec {
            r#type: ty.to_string(),
            paradigm: Paradigm::PhysicalNetwork,
            domain: "physical-electrical".to_string(),
            id: Some(id.to_string()),
            params,
            ..Default::default()
        })
        .unwrap_or_else(|e| panic!("adding {id}: {e}"));
    };
    let one = |k: &str, v: serde_json::Value| -> Map<String, serde_json::Value> {
        [(k.to_string(), v)].into_iter().collect()
    };

    // The controlling side: a 2 V source across its own resistor, nowhere near the output.
    add(&mut b, "Vctrl", "source.voltage.dc", one("V", json!(2)));
    add(&mut b, "Rctrl", "passive.resistor", one("R", json!(1000)));
    // The driven side: the dependent source feeding its own load.
    add(&mut b, "E1", "source.dependent.vcvs", one("gain", json!(3)));
    add(&mut b, "Rload", "passive.resistor", one("R", json!(220)));
    add(&mut b, "gnd", "routing.ground", Map::new());

    let mut wire = |a: (&str, &str), z: (&str, &str)| {
        b.connect(
            Endpoint::new(a.0, a.1),
            Endpoint::new(z.0, z.1),
            "physical-electrical",
            ConnectOptions::default(),
        )
        .unwrap_or_else(|e| panic!("wiring {}.{} to {}.{}: {e}", a.0, a.1, z.0, z.1));
    };
    wire(("Vctrl", "p"), ("Rctrl", "p"));
    wire(("E1", "cp"), ("Rctrl", "p"));
    wire(("Vctrl", "n"), ("gnd", "gnd"));
    wire(("Rctrl", "n"), ("gnd", "gnd"));
    wire(("E1", "cn"), ("gnd", "gnd"));
    wire(("E1", "p"), ("Rload", "p"));
    wire(("Rload", "n"), ("gnd", "gnd"));
    wire(("E1", "n"), ("gnd", "gnd"));

    compile(&b.into_model(), "general-simulator")
        .expect("the sheet compiles")
        .netlist
}

#[test]
fn the_e_card_writes_its_output_pair_before_its_control_pair() {
    let netlist = vcvs_netlist();
    let card = netlist
        .lines()
        .find(|line| line.starts_with("E1 "))
        .unwrap_or_else(|| panic!("no E card in:\n{netlist}"));
    let tokens: Vec<&str> = card.split_whitespace().collect();

    // SPICE's own grammar: `Exxx n+ n- nc+ nc- gain`. The output pair is the net the load
    // hangs on and ground; the controlling pair is the net the control resistor hangs on and
    // ground. So token 1 must be the load's net and token 3 the control net -- exchanged, the
    // source would read its own output and drive the control divider, which simulates.
    assert_eq!(tokens.len(), 6, "unexpected E card shape: {card}");
    assert_eq!(tokens[5], "3", "the gain is the last token: {card}");

    let load_net = netlist
        .lines()
        .find(|line| line.starts_with("Rload "))
        .map(|line| line.split_whitespace().nth(1).unwrap().to_string())
        .expect("the load resistor is emitted");
    let control_net = netlist
        .lines()
        .find(|line| line.starts_with("Rctrl "))
        .map(|line| line.split_whitespace().nth(1).unwrap().to_string())
        .expect("the control resistor is emitted");
    assert_ne!(
        load_net, control_net,
        "the fixture must keep the two sides on different nets or it proves nothing"
    );

    assert_eq!(
        tokens[1], load_net,
        "the first node must be the driven output's net: {card}"
    );
    assert_eq!(
        tokens[3], control_net,
        "the third node must be the controlling net: {card}"
    );
}
