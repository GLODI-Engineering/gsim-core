//! A refusal's hint is written for the person who drew the sheet (#221).
//!
//! The hint on an `unknown-type` refusal used to read "Add a TypeSpec for it in
//! compile::spec::REGISTRY." — advice for whoever builds this crate, shown to an editor or Python
//! user who cannot act on it. A hint now names what the author can change: a closer type name, or
//! that the component exists but does not compile yet.

use gsim_core::compile::{library, lookup, CompileError};
use gsim_core::diagnostic::Diagnostic;

fn hint_for_type(type_name: &str) -> String {
    Diagnostic::from_compile_error(&CompileError::UnknownType {
        block: "x1".to_string(),
        type_name: type_name.to_string(),
    })
    .hint
    .expect("an unknown type says what to do")
}

#[test]
fn a_misspelt_type_is_given_the_closest_compilable_ones() {
    let hint = hint_for_type("passive.resistance");
    assert!(
        hint.starts_with("Check the type name against the component library."),
        "{hint}"
    );
    assert!(hint.contains("'passive.resistor'"), "{hint}");
}

#[test]
fn a_dropped_letter_is_found() {
    let hint = hint_for_type("passive.capacitr");
    assert!(hint.contains("'passive.capacitor'"), "{hint}");
}

#[test]
fn a_name_close_to_nothing_says_so_rather_than_guessing() {
    let hint = hint_for_type("zzzz.qqqqqqqq");
    assert!(hint.contains("no compilable type is close"), "{hint}");
    assert!(
        !hint.contains("closest"),
        "named a suggestion out of nothing: {hint}"
    );
}

#[test]
fn a_listed_component_that_does_not_compile_says_so() {
    // Whatever the library lists that has no emitter today; skipped when there is none.
    let catalog = library::catalog();
    let Some(uncompilable) = catalog
        .components
        .iter()
        .find(|c| !c.compilable && lookup(&c.component.id).is_none())
    else {
        return;
    };
    let hint = hint_for_type(&uncompilable.component.id);
    assert!(hint.contains("cannot compile it yet"), "{hint}");
}

/// No hint any refusal can produce names this crate's insides. Checked on every hint reachable
/// from the variants with a fixed hint, and on the computed ones above.
#[test]
fn no_hint_names_an_internal_module_path() {
    let hints = [
        hint_for_type("passive.resistance"),
        hint_for_type("zzzz.qqqqqqqq"),
        Diagnostic::from_compile_error(&CompileError::InvalidBusType {
            blocks: vec!["b1".to_string()],
            bus_type: "meas".to_string(),
            reason: "has no members".to_string(),
        })
        .hint
        .unwrap(),
    ];
    for hint in hints {
        for internal in ["::", "REGISTRY", "TypeSpec", ".rs", "model.bus_types"] {
            assert!(
                !hint.contains(internal),
                "'{internal}' in a user's hint: {hint}"
            );
        }
    }
}
