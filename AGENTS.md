# Agent Guidelines

`gsim-core` is the one implementation of what a valid schematic is and what it compiles to,
shared by the schematic editor, the Python automation library and the engine's catalogue. See
`README.md` for scope and `docs/decisions/` for why it exists and what was ruled
out before writing code. This file lists only what mechanical checks cannot enforce.

## Authority order

1. **Mechanical gates** — `./scripts/gates.sh`, the one file CI's Rust job also runs. If a gate
   fails, fix the cause; never bypass.
2. **This file** — invariants that cannot be mechanized.
3. **[`.agents/skills/`](.agents/skills/README.md)** — a step-by-step procedure for a given job,
   written so any model follows it the same way. Before starting a task, look for its skill.
   Documentation of any kind, and **every deletion or rename**, is governed by
   [`write-documentation`](.agents/skills/write-documentation/SKILL.md); every gate, check and
   copied file by [`write-a-gate`](.agents/skills/write-a-gate/SKILL.md).
   **Every change that touches behaviour, an option, a message or a component** - an addition, a
   fix or a rename - follows [`add-a-capability`](.agents/skills/add-a-capability/SKILL.md):
   the same pull request answers every document that describes it. This is mandatory, not
   advice. Where a capability lives across the repositories is
   [`navigate-the-stack`](.agents/skills/navigate-the-stack/SKILL.md).
4. **`docs/decisions/`** — lasting design rationale; read before revisiting a settled question.

## Project layout

```
crates/gsim-core/   schema types, expression-DSL interpreter, .gsim_sch document model, autolayout
crates/gsim-py/      PyO3 bindings (Python automation library)
crates/gsim-wasm/    wasm-bindgen bindings (the editor's front end)
docs/decisions/      why, not what -- read before changing settled scope
docs/journal/        chronological continuity log, one file per month
```

## Architectural invariants

1. **No `eval`, ever, in any binding.** The `${{ }}` expression DSL is a closed-grammar,
   pure-data interpreter. Component contracts are expected to be loaded from third-party
   libraries; arbitrary code execution in a loaded definition is not an acceptable risk. See
   `docs/decisions/0001-scope-and-naming.md`.
2. **Netlist compilation is now in scope (Phase 2, `crates/gsim-core/src/compile/`)** —
   `general-simulator` is the one `NetlistTarget` that exists: `compile::compile()` matches that
   name and returns `UnknownTarget` for everything else.
   <!-- anchored: crates/gsim-core/src/compile/mod.rs :: CompileError::UnknownTarget(other.to_string()) --> ngspice and Xyce targets are **deferred,
   not in progress** — the owner's stated direction (2026-11-19) is that the schematic editor will
   support other engines in time, so a second target is expected eventually, but nothing is
   started and it needs its own decision record when it is (see
   `docs/decisions/0003-editor-pipeline-parity.md`, superseded). Don't assume
   `general-simulator`'s dual grammar (SPICE-element syntax for `physical-network` blocks,
   `kind=` block-graph syntax for `signal-flow`/`converter` blocks) would generalize to any
   other backend, should one ever be decided on.
3. **Stable port ids.** A generated port's id is index-based and never reassigned when other
   ports are added/removed. Removing a connected port leaves its wire dangling with an error
   marker in the consuming frontend — it must never silently reattach to a different port.
4. **One implementation, thin bindings.** `gsim-py`/`gsim-wasm` must not reimplement schema,
   validation, or layout logic. If a binding needs to duplicate logic to be ergonomic, that
   logic belongs in `gsim-core`, exposed through a cleaner API — not copied.
5. **No half-finished implementations.** This repo starts from an explicit audit of what
   already existed — the editor's own TypeScript and Python implementations — so do not
   re-guess scope that audit already settled; read `docs/decisions/` first.
6. **A fidelity tier owns its parameter list.** A component declares `ports` and `params` once
   per tier under `fidelities`, a block records which tier it is at (`Block::fidelity`, default
   `"ideal"`), and switching tier **removes** the parameters the new tier does not list — a
   capacitor moved off `ideal` loses `IC` from the document. The compiler never branches on the
   tier, so a tier that omits a parameter the registry requires is a component that compiles
   until the user touches the dropdown. `tests/library_compiles_at_every_tier.rs` is what keeps
   that honest; a change to any tier's `params` has to stay green across it. See the README's
   "Fidelity tiers" for the vocabulary and the counts.

7. **One netlist name per drawn object, and the map back is output, not a guess.** `element_name`
   prefixes the device letter onto a block id only when the id does not already start with it,
   so `load` and `Rload` both compile to `Rload`. Two objects claiming one name is refused
   (`CompileError::DuplicateName`) because a name is the only handle a rating, a `kind=rule`
   card, a `kind=measure`, a controlling branch and a front end's highlight have on a device.
   The reverse map — block id to netlist name, block port to net — is emitted in
   `CompileOutput.provenance` and crosses both bindings. **Do not re-derive it downstream**: it
   cannot be re-derived, which is the whole point. See `crates/gsim-core/src/compile/provenance.rs`.
8. **Nothing derived from private/internal sources may ever land in this repo — not in a
   commit, not transiently, not as an "example."** This repo is meant for eventual public
   release. Never reproduce, adapt, or validate against a real-world, vendor, or proprietary
   design, or anything sourced from a private, non-public project — even when the reproduction
   is meant as an acceptance test for something in this crate. Work like that belongs in
   whatever private project it came from, using this crate as an external dependency, not the
   other way around. Examples/tests/fixtures in this repo must be fully original or
   textbook-generic (e.g. a standard H-bridge, a synthetic RC/RLC circuit built to exercise one
   specific engine behavior) — never modeled on, adapted from, or validated against a specific
   real-world/proprietary design. If a commit violates this, it must be purged from git history
   (`git filter-repo`), not just deleted in a follow-up commit — see
   `docs/decisions/0002-no-private-content.md`.
9. **The library holds exactly what this engine compiles.** `data/component-library.json` is not
   a catalogue of things that might one day be drawable; being in it *is* the claim that
   `general-simulator` can emit it, and `compile::spec::REGISTRY` is the proof. There is no
   "shown but unsupported" state and no `planned` flag — roadmap belongs in an issue, where it
   carries a reason and can be closed. The one exception is a universal component (invariant in
   `docs/decisions/0006`): the ten a front end has to be told **how to draw** have library
   entries — the seven of `docs/decisions/0007`'s amendment plus the three bus blocks of
   `docs/decisions/0011`, which resolve into N plain signals in the compile layer and reach no
   netlist — while `routing.junction` (drawn as a dot by the editor's own wire renderer) and
   `spice-subckt.boundary` (a pseudo-block no front end ever receives) deliberately do not. The
   line is the data, not the gesture: nobody *places* a boundary port either, but grouping
   blocks builds one from its catalogue entry, and drawing that line at the gesture is what
   broke Ctrl+G — see the amendment in `docs/decisions/0007`. Three guards in `compile::library` hold this, and the one that matters
   is `every_component_resolves_under_its_own_id`, which checks `spec::lookup` — the resolver a
   document actually goes through — rather than the `compiles_to` field that merely promises it.
   Adding a component without its `TypeSpec`, or a `TypeSpec` without its component, fails. See
   `docs/decisions/0007-the-library-is-what-the-engine-compiles.md`.

## Development cycle

The mechanical gates say how code is written. This says how the work is recorded, which matters for
the same reason: someone reads it later, and what they can reconstruct is what was written down.

1. **A large instruction becomes a milestone**, named for the outcome rather than the task
   ("Rules and diagnostics", not "implement the rules spec").
2. **One issue per deliverable phase or decision**, each stating the problem rather than the
   patch. The instruction as a whole — its reasoning, what it leaves open — is an issue in that
   milestone too, and the rest reference it with `Part of #N`.
3. **A branch and a pull request per issue**, the description ending `Closes #N`, assigned to the
   milestone. Nothing lands on the default branch directly.
4. **The merge closes the issue.** Closing it by hand loses the link between the issue and the
   commit that answered it, which is the whole point of the exercise.
5. **Anything found but not done becomes its own issue**, not a sentence in a pull request body.
   A merged pull request's prose is invisible; an open issue is not. A deliberate omission with
   a reason is worth more than a half-finished corner of a change.
6. **Gates run before pushing**, never after. A red branch spends someone's CI and tells the
   reader the author did not look.

Finish a repository's open pull request before starting new work in it, so review has one thing
to hold at a time.

The mechanical gates in **Authority order** above run before pushing, never after.

## Relationship to sibling repos

Read-only path deps, same convention `general-simulator`/`general-mna` already use — see
`README.md`'s diagram. `gsim-core` has no dependencies on any sibling repo; it is a leaf.

## What NOT to do

- Don't bypass gates with `--no-verify`/`SKIP=`.
- Don't add abstractions without an existing call site.
- Don't duplicate content across `AGENTS.md`, `CLAUDE.md`, and `docs/decisions/`. One source of
  truth per rule.
- Don't write prose that asserts something about current code without an anchor or a date. See
  `.agents/skills/write-documentation/SKILL.md`; `scripts/check-anchored-statements.sh` enforces
  the anchors that exist.
- Don't claim a task complete if CI/gates are red.
- Don't reproduce, adapt, or validate against any private/real-world/proprietary design in
  this repo — see invariant 6 above.

## Tool-specific notes

- **Claude Code** reads this file plus `CLAUDE.md` (a thin pointer).
- **Other tools**: read this file directly.
