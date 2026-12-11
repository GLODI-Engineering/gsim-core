//! A refusal's advice is its `hint`, and its message says what happened (#162).
//!
//! The L4 record has a field for "what to do about it", and neither binding filled it: the advice
//! was the last sentence of the `Display` message, the half nobody may parse. These pin the split
//! on a sample of the refusals that carried advice, and that a person reading only an
//! exception's text is still told what to do.

use gsim_core::compile::CompileError;
use gsim_core::diagnostic::Diagnostic;
use gsim_core::document::{BuilderError, Paradigm};

fn samples() -> Vec<(Diagnostic, &'static str)> {
    vec![
        (
            Diagnostic::from_builder_error(&BuilderError::CrossParadigm {
                from: Paradigm::PhysicalNetwork,
                to: Paradigm::SignalFlow,
            }),
            "Route through a converter",
        ),
        (
            Diagnostic::from_compile_error(&CompileError::MeasuresANetNothingStampsInto {
                block: "vm1".to_string(),
                port: "p".to_string(),
                net: "n_out".to_string(),
            }),
            "Wire it to a node",
        ),
        (
            Diagnostic::from_compile_error(&CompileError::PidIntegralTimeZero {
                block: "pid1".to_string(),
            }),
            "Give 'ti' a non-zero value",
        ),
        (
            Diagnostic::from_compile_error(&CompileError::UnknownType {
                block: "r1".to_string(),
                type_name: "passive.resistance".to_string(),
            }),
            "Check the type name against the component library",
        ),
    ]
}

#[test]
fn the_advice_is_in_the_hint_and_not_in_the_message() {
    for (d, advice) in samples() {
        let hint = d
            .hint
            .as_deref()
            .unwrap_or_else(|| panic!("no hint: {d:?}"));
        assert!(hint.starts_with(advice), "{hint}");
        assert!(
            !d.message.contains(advice) && !d.message.contains(&advice.to_lowercase()),
            "the advice is still inside the message: {}",
            d.message
        );
    }
}

#[test]
fn an_exception_text_still_carries_both() {
    for (d, advice) in samples() {
        let text = d.text();
        assert!(text.starts_with(&d.message), "{text}");
        assert!(text.ends_with(d.hint.as_deref().unwrap()), "{text}");
        assert!(text.contains(advice), "{text}");
    }
}

/// Until #249 a refusal with nothing to add carried no hint, and its text was its message. Now
/// every code has a hint template, so even a caller's typo says what to do, and the text is
/// still the message first.
#[test]
fn even_a_refusal_once_without_advice_now_has_a_hint_after_its_message() {
    let d = Diagnostic::from_compile_error(&CompileError::UnknownTarget("other".to_string()));
    let hint = d.hint.as_deref().expect("every code has a hint since #249");
    assert!(hint.contains("general-simulator"), "{hint}");
    assert_eq!(d.text(), format!("{}. {hint}", d.message));
}
