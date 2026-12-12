//! `gsim-core` — Phase 1 of the shared Rust implementation behind the schematic editor
//! ([Omni Schematics](https://github.com/GLODI-Engineering/omni-schematics)) and the Python
//! automation library. See `README.md` and `docs/decisions/0001-scope-and-naming.md` for full
//! scope and rationale. Two of Phase 1's three deliverables are implemented:
//!
//! - [`expr`] — the closed-grammar `${{ ... }}` expression language (lexer/parser/AST/eval).
//! - [`template`] — `${{ }}` string interpolation on top of `expr`.
//! - [`resolve`] — the `for_each`/`when`/`emit` mechanism that expands a dynamic `ports:`/
//!   `primitives:` list into its concrete, static form for a given set of parameter values.
//! - [`port`] / [`primitive`] — the resolved, static shapes, matching the frontend's existing
//!   port-geometry convention and its `Primitive` union exactly.
//! - [`contract`] — `ComponentContract`, `Parameter` validation, and the top-level
//!   [`contract::evaluate_component`] pipeline tying all of the above together (GSF v2, done).
//! - [`document`] — the `.gsim_sch` document/builder model, superseding
//!   `packages/gsim-model`'s Python-only equivalent (done).
//! - [`params`] — `.gsim_sch` §5: resolving a sheet's parameter table and substituting the
//!   result at every §5.3 use site. **Not** [`expr`]: §5.2 is a different, numeric-only
//!   grammar, and the two disagree about what a number is — see that module's doc.
//! - [`promotion`] — a subcircuit definition declaring that an inner device's value is a
//!   parameter of the outer component, under a name of its own: the compiler's half of the
//!   composite component (#112).
//! - [`diagnostic`] — a refusal as the L4 record of `docs/contract/l4-diagnostics.md`, so a
//!   binding hands a caller the variant's code and fields instead of a sentence to regex.
//! - [`layout`] — real autolayout (auto-spacing/collision avoidance), which existed nowhere in
//!   the codebase before this crate (done — all three Phase 1 deliverables now complete).
//!
//! No `eval`/dynamic code execution of any kind belongs in this crate — see the module doc on
//! [`expr`].

pub mod compile;
pub mod contract;
pub mod diagnostic;
pub mod document;
pub mod expr;
mod fmt;
pub mod initial_conditions;
pub mod layout;
pub mod measurements;
pub mod params;
pub mod port;
pub mod primitive;
pub mod promotion;
pub mod resolve;
pub mod rules;
pub mod template;

/// Crate version, exposed for FFI smoke tests in `gsim-py`/`gsim-wasm`.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_not_empty() {
        assert!(!version().is_empty());
    }
}
