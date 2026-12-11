---
name: add-a-capability
description: Use for every change that adds or fixes a component, a parameter, an option, a CLI flag, a setting, a message or a user-visible behaviour, in any of the seven repositories. The same pull request updates every document that describes it, by rerunning generators or editing hand-written pages, and proves it with the gates listed here. Applies to fixes and renames as much as to additions.
---

# Add (or fix) a capability, with its documentation

This file is written once, in `gsim-core`, and copied byte for byte into every repository of the
project. Change it in `gsim-core` first.

Documentation stays current only if every change that moves behaviour moves its description in the
same pull request. Most wrong claims found by the 2026-12-11 documentation audit were a change that
skipped this step: a flag added without its table row, a block kind without its index row, a
setting without its README line, a count left behind.

The rule: **a change is not done until every document that describes the thing changed has been
answered**, by regeneration, by edit, or by a written decision that it needs none.

Paths are relative to the root of the repository each table row names. The checkouts sit side by
side, so from inside one repository another is `../<checkout folder>/` (`navigate-the-stack` lists
the folders).

## Step 1: name the capability and its path

Say in one line what changes: "new `kind=` block `foo`", "parameter `tr` gains a unit", "new code
`bar-baz`", "flag `--x` default changes", "setting renamed". Then use
[`navigate-the-stack`](../navigate-the-stack/SKILL.md) to list every step it touches: catalogue,
card, parse, solve, editor. Each step has its own documents, listed below.

## Step 2: update what is generated (rerun, never hand-edit)

Run each generator whose input you touched, and commit its output in the same PR.

| Repository | You touched | Rerun | Output |
|---|---|---|---|
| general-mna (read by general-simulator) | a `BlockKind` doc comment in `src/block_graph.rs` | general-simulator `python3 scripts/generate-component-reference.py` | general-simulator `book/user-guide/src/component-reference.md` |
| general-simulator | any user-guide page | `python3 scripts/generate-llms-txt.py` | `book/llms.txt`, `book/llms-full.txt` |
| general-simulator | a diagnostic code in `dae-runtime` or the CLI | `cargo run -q -p dae-runtime --example write-codes-json` (then `scripts/check-diagnostic-codes.sh`) | `docs/contract/solve-codes.json` |
| gsim-core | a `CompileError` or build diagnostic, or its hint | `GSIM_REGENERATE_CODES=1 cargo test -p gsim-core --test codes_json_is_generated_206` | `docs/contract/codes.json` |
| gsim-core | `crates/gsim-core/data/component-library.json` or `crates/gsim-core/src/compile/spec.rs` | omni-schematics `node scripts/gen-engine-catalog.mjs` (needs `gsim_py` built from that gsim-core) | omni-schematics `apps/frontend/src/library/engine-catalog.json`, `engine-capabilities.json` |
| gsim-core | an example under `examples/` | the example script | its committed netlist |
| gsim-core | a component, or a tier, in `crates/gsim-core/data/component-library.json` | `python3 scripts/gen-readme-numbers.py` | the tier-count paragraph in `README.md` |
| gsim-core | the crate version, or anything the gsim-py README sample compiles | `GSIM_REGENERATE_README=1 cargo test -p gsim-core --test the_gsim_py_readme_prints_what_compile_prints_248` | the sample output in `crates/gsim-py/README.md` |
| omni-schematics | a chord in the keymap | `node scripts/gen-keybindings.mjs` | `apps/vscode-extension/package.json` keybindings, `docs/keyboard-conflicts.md` |
| omni-schematics | an example builder `examples/build_*.py` | the builder | `examples/*.gsim_sch`, `examples/expected-netlists/` |
| omni-schematics | the gsim-core version it builds against | `node scripts/build-gsim-wasm.mjs` | `packages/gsim-wasm/` |

If no generator exists for a fact you are restating by hand, and it is a list the code already
holds (flags, kinds, settings, codes, counts, versions), write one with
[`generate-a-reference-page`](../generate-a-reference-page/SKILL.md) instead of editing the list.

## Step 3: update what is hand-written

Check each document for your capability's name, the old name if you renamed, and any count that
includes it.

| Repository | Documents that describe capabilities |
|---|---|
| gsim-core | `README.md` (scope, tiers, module map); `crates/gsim-py/README.md`; the component's `doc` strings and `unit`s in `crates/gsim-core/data/component-library.json` (the editor and gsim-tools show these verbatim, so they are user text); `docs/contract/*.md` if a contract field changes; a decision record if scope changes |
| general-mna | `README.md` (letter table, block list, Python section); rustdoc on the item; the `<!-- component -->` section of the `BlockKind` variant; the `src/wave_file.rs` module doc for file sources |
| general-simulator | `book/user-guide/src/`: `block-library.md` (one row per `kind=`), `cli-reference.md` (one row per flag), the family chapter (`sources-and-math.md`, `dynamic-blocks.md`, `gate-bindings.md`, `rules-and-ratings.md`, `measurements.md`...), `netlist-grammar.md`; `doc-verify/<kind>/` (one test per `## Example`/`## Errors` claim); `README.md` status; the `help()` text in `crates/general-simulator-cli/src/main.rs` |
| omni-schematics | `README.md` (capabilities table, settings, install); `apps/vscode-extension/README.md` (the Marketplace page: commands, settings); `apps/frontend/src/library/display-catalog.json` (label, category, description, symbol) for a new component; `CHANGELOG.md` |
| gsim-tools | `README.md`; docstrings (they are the reference); the `GsimPyNotAvailable` message if the build recipe changes |
| spice-lsp | `docs/GRAMMAR.md` (§12 is this project's own extension: `kind=` lines); `README.md` status counts; the crate README |
| gs-ui-probe | `README.md` API tables (every export in `src/index.ts`); TSDoc on the export |

For each hit: rewrite, delete, or leave it if it is a dated record. Follow
[`write-documentation`](../write-documentation/SKILL.md) (record or statement, which repository can
prove it wrong, anchor it). A claim you add about another repository's code goes in that
repository, never in yours.

## Step 4: the cross-repository consequences

A capability usually crosses repositories. In order, and as separate pull requests, one per
repository:

1. **The engine** (general-mna and general-simulator) accepts it: parser arm, solver, Component
   Reference, `doc-verify` test.
2. **The catalogue** (gsim-core) offers it: component entry with `unit`s and `doc`, `TypeSpec` in
   `crates/gsim-core/src/compile/spec.rs`, fixture in
   `crates/gsim-core/tests/fixtures/general_simulator/`. Or, if it stays netlist-only, say so in an
   issue in gsim-core, with the reason, so the gap is a decision and not an accident.
3. **The editor** (omni-schematics) draws it: regenerate the catalogue, add the display entry,
   `CHANGELOG.md`. A gsim-core source change also makes omni-schematics' committed
   `packages/gsim-wasm/` stale until it is rebuilt.

Each PR description says which of the other repositories' documents now need answering. Nothing
else will tell them.

## Step 5: prove it, with the gates that catch drift

Run, before pushing:

| Repository | Gate | Catches |
|---|---|---|
| every repository | `./scripts/gates.sh` (includes `check-anchored-statements.sh`, `check-documented-gate-is-ci.sh`, `check-skill-copies.sh` where carried) | a deleted subject of an anchored claim; a documented gate that is not CI; a shared file that differs from gsim-core's |
| general-simulator | `python3 -m pytest doc-verify -q` (the Python half of `gates.sh`) | a Component Reference example or error that the CLI does not reproduce |
| general-simulator | `scripts/check-llms-current.sh`; `git diff --exit-code docs/contract/solve-codes.json` | stale digest; codes out of sync |
| general-simulator | `python3 scripts/generate-component-reference.py && git diff --exit-code book/user-guide/src/component-reference.md` (as of 2026-12-12 not in `gates.sh`: run it by hand until it is) | Component Reference behind the doc comments |
| gsim-core | `./scripts/gates.sh`, whose `cargo test` holds `library_compiles_at_every_tier`, `every_component_resolves_under_its_own_id`, `general_simulator_registry_coverage`, `codes_json_is_generated_206`, `the_gsim_py_readme_prints_what_compile_prints_248`, `the_catalogue_names_no_other_simulator`, `gen-readme-numbers.py --check` and `check-examples-documented.sh` | a component without its `TypeSpec`; a tier that stops compiling; codes drift; README counts or the gsim-py sample out of date; a catalogue string naming another simulator; an undocumented example |
| omni-schematics | `node scripts/gen-engine-catalog.mjs --check --require-engine`; `scripts/check-keymap.mjs`; `scripts/check-examples.mjs`; `scripts/check-gsim-wasm-fresh.mjs` | catalogue drift; keymap drift; examples or bundle stale |

Then grep your own diff's names across `*.md`, `docs/`, `book/`, READMEs and module headers of
**all seven** repositories (`navigate-the-stack` lists the checkouts; read each at its default
branch). A hit outside your PR's repository goes in the PR description.

## Done means

- Every generator touched has been rerun and its output committed.
- Every hand-written hit has been answered.
- The gates above are green locally.
- The PR description lists the documents in other repositories that still need answering, or says
  "none".
- For anything user-visible: you ran it and looked at the result (`write-documentation`, "What NOT
  to do").

## Documentation lab (only where it exists)

Some machines keep a local documentation lab beside the checkouts: a working folder, not a
repository on GitHub, where user pages are drafted before they move into a repository. Nothing in
a repository may depend on it. If your change is user-visible and the lab is present, also:

- rerun the generators in its `tools/` whose inputs you touched, then
  `git diff --exit-code generated/` in it;
- answer its component page for what you changed (its `document-a-component` skill);
- update its coverage table and messages page inputs if you added a kind or a code;
- record in its `notes/gaps.md` anything where the code and the wish still differ.
