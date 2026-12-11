# 0013 — The output contract lives with the compiler

**Status:** accepted 2026-12-11, as specified in `GLODI-Engineering/gsim-core#157`. Moves L0–L3
of the output contract here from `general-simulator`'s developer guide; L4 was already here
(#155).

## Context

The output contract says what any consumer of a run may rely on: an identity map (L0), a status
(L1), a waveform (L2), an event stream (L3) and a diagnostic (L4). Its whole premise is that the
engine is replaceable. Until 2026-12-11 its first four layers lived in
`general-simulator/book/dev-guide/src/output-contract.md`, inside one of its own implementations.

Its closing section measured what the editor's adapter of 2026-11-18 lost. By the time #157 was
filed, two of the three findings had been fixed and the adapter deleted, and the document still
reported all three. Nobody was careless: the document was in one repository and the adapter in
another, and no change in either could turn the other red. A contract stored inside one of its
implementations drifts from the others by construction.

## Decision

The contract lives in `docs/contract/` in this repository: `output-contract.md` for L0–L3,
step numbering, versioning and joining, beside `l4-diagnostics.md`, `codes.json` and
`fixtures/`.

Four places could own it: the engine, the compiler, the editor, or a repository of its own. The
question that decides it is which component is present in every configuration the contract has to
survive.

- The **editor** is absent from a Python run.
- The **engine** is replaceable by assumption; that is the contract's premise.
- A **repository of its own** is a fifth thing to keep in step, with no code of its own for CI to
  check the prose against.
- The **compiler** is in every path there is, already produces L0, already owns L4, and is what
  both bindings go through.

So the compiler. What each engine does about the contract is a statement about that engine's
code, so it stays with that engine as a **conformance note**: `general-simulator` keeps a short
chapter saying how it implements each layer (its flags, its file names, its writers and its own
gaps), where its CI can prove that note wrong. The skill
[`write-documentation`](../../.agents/skills/write-documentation/SKILL.md) states the general rule:
a document belongs in the repository whose CI can prove it wrong.

The measurement of the old adapter is a record of 2026-11-18, not a statement about today. It
moves unchanged into `docs/journal/2026-12.md` with its date, rather than being re-measured or
quietly corrected.

L0 is the layer this repository can prove, and it does:
`docs/contract/fixtures/l0/divider.provenance.json` is generated from a real compile and compared
whole by `crates/gsim-core/tests/the_l0_identity_map_is_the_fixture_157.rs`.

## What this costs

L1–L3 are produced by an engine, and this repository's CI runs none. Their record shapes here are
proven only where an engine's own CI checks its output against them; a change to one is a change
to this document first and to each engine's conformance note second.

## What would make it move again

- A second compiler, so that the compiler is no longer in every path. The contract would then
  move to whichever component every path still shares, or to a repository of its own if none is.
- An engine-neutral fixture set for L1–L3 that some repository's CI can produce. The contract
  belongs with whatever can generate and check those bytes.
