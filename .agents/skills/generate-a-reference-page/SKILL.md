---
name: generate-a-reference-page
description: Turn a hand-kept list in documentation (CLI flags, block kinds, settings, commands, diagnostic codes, components, counts, versions) into a page section generated from the code's own source of truth, with a drift gate that fails the build when the two disagree. Use whenever a document restates something the code already holds as a list, and whenever a generator exists without a gate.
---

# Generate a reference page

This file is written once, in `gsim-core`, and copied byte for byte into every repository of the
project. Change it in `gsim-core` first.

A list written by hand beside the code that defines it goes wrong the first time either changes.
The 2026-12-11 documentation audit found this in every repository: a flag table two flags behind
`--help`, a block index two kinds behind the parser, a settings table five settings behind
`package.json`, and counts and versions behind their manifests. Where a generator and a gate
existed, nothing had drifted.

## Step 1: find the source of truth

It must be **code or data the build already uses**, not another document:
- a `match` of names (general-mna `build_kind`, `block_kind_name`);
- a help printer (general-simulator `crates/general-simulator-cli/src/main.rs` `help()`);
- a manifest (`package.json` `contributes`, `Cargo.toml` `version`);
- a registry already exported as JSON (`solve-codes.json`, `codes.json`, `component-library.json`,
  `engine-catalog.json`).

If the list exists only as prose, or as a scattered set of strings, the first job is to make it one
data structure in the code. Then generate from that.

Prefer a structured export (JSON written by the code) to scraping source text. If you must parse
source, parse the narrowest stable construct and test the parser.

Sometimes the honest fix is not a generator: a count or a version that no reader acts on can simply
be deleted (`write-documentation`: say less). Generate what a reader needs; delete what they do not.

## Step 2: write the generator, in the repository that owns the source

- Put it in that repository's `scripts/` (or, in a Rust crate, a test that is the generator, as
  gsim-core's `codes_json_is_generated_206.rs` is), in the language its gates already use (Python
  or shell for the Rust repositories, Node for omni-schematics). If the inputs come from several
  repositories, the generator lives with the consumer and its CI checks the siblings out.
- Make it **deterministic**: sorted, no timestamps, no absolute paths. Rerunning it on an unchanged
  tree changes no byte.
- Make it write **only between markers** in a hand-written page, so the explanation around the
  table stays hand-written:

      <!-- generated:cli-flags (scripts/gen-cli-reference.py) - do not edit by hand -->
      ...
      <!-- /generated:cli-flags -->

  Or have it write a whole file whose first line says it is generated, as general-simulator's
  `component-reference.md` does.
- Give it a `--check` mode that exits non-zero and prints the diff when the committed output
  differs. Make a missing input fail under `--check`. A gate that cannot read its source must not
  pass ("I could not ask" is not "it agrees"; see omni-schematics' `gen-engine-catalog.mjs
  --require-engine`).

## Step 3: wire the gate

- Add the `--check` call to the repository's `scripts/gates.sh`, the one file CI runs. Name the
  step for what it proves ("the CLI reference is the help text").
- Make the gate fail once on purpose. Edit the committed output by hand, run the gate, see it fail,
  then revert. A gate never seen failing proves nothing
  ([`write-a-gate`](../write-a-gate/SKILL.md)).
- If the source is in another repository (general-simulator's Component Reference reads
  general-mna), make sure CI checks out that sibling at the matching branch.

## Step 4: delete the hand-kept copy

Remove the old hand-written list, and every other copy of it you can find (grep for a distinctive
entry). Point any other page that listed the same things at the generated section instead of
repeating it.

## Step 5: record it

- Add the generator to [`add-a-capability`](../add-a-capability/SKILL.md)'s step 2 table, with
  what to touch, what to rerun, and the output.
- Add the gate to `add-a-capability`'s step 5 table.
- In the PR, list which claims the generator replaced.

Both are edits to shared skills, so they are made in gsim-core and then copied.

## Candidates found on 2026-12-11

A record, not a statement: what the audit found that day. Check the page before starting on one.

| Repository | Page | Source | Status on 2026-12-11 |
|---|---|---|---|
| general-simulator | `component-reference.md` | general-mna `block_graph.rs` doc comments | generator exists, **no gate** |
| general-simulator | `cli-reference.md` flag table | `main.rs` `help()` | hand-kept |
| general-simulator | `block-library.md` table | `block_kind_name()` + `rules.rs`/`measure.rs` | hand-kept |
| gsim-core + general-simulator | messages page | `codes.json`, `solve-codes.json` | not written |
| omni-schematics | README settings, extension README commands | `apps/vscode-extension/package.json` | hand-kept |
| general-mna | README letter table | `src/builder.rs` `PositionalGrammar` arms | hand-kept |
| gsim-tools | API reference | docstrings (Sphinx roles already used) | not built |
| gs-ui-probe | README API tables | `src/index.ts`, `dist/*.d.ts` | hand-kept |
| cross-repository | engine / catalogue / editor coverage | general-mna arms, `component-library.json`, `engine-catalog.json` | not written |

## Documentation lab (only where it exists)

Some machines keep a local documentation lab beside the checkouts: a working folder, not a
repository on GitHub. A page whose inputs span several repositories may be drafted there first:
its generator goes in the lab's `tools/` and its output in the lab's `generated/`, checked with
`git diff --exit-code generated/` after a rerun. Such a page is a draft. It becomes documentation
when its generator and gate move into a repository whose CI can run them.
