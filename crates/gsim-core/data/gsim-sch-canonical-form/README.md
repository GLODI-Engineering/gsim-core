# The canonical form of a `.gsim_sch`, copied

Two files from the repository that owns the `.gsim_sch` format, copied here **byte for byte**.

| | |
|---|---|
| Source | `GLODI-Engineering/omni-schematics`, `docs/contract/gsim-sch-canonical-form/` |
| Spec | `docs/specs/gsim-sch-format.md` §17.4 (key order) and §17.5 (number text) |
| Commit | `ee9a3ed3a39d53b1884a4f4976833fa3b36408ae` (omni-schematics#600); before that `c4912a1` (omni-schematics#511) and `bcd1b60` (omni-schematics#375); first copied at `cc34e8b879e9eeb8be4595d16f747160703a386a` (omni-schematics#370) |
| Issue here | gsim-core#168 (first copy), gsim-core#180 and #282 (re-copies); upstream omni-schematics#272 and #368 |
| `key-order.json` | 40 object types, each with its declared key order and what its object-valued keys hold. **Generated** upstream from `gsim_sch.schema.json`. Re-copied at `bcd1b60` because omni-schematics#375 declared four fields this crate already wrote: `model.bus_types` (a new `BusType` object: `name`, `members`, `doc`) and a block's `ratings`, `comment_before` and `comment_after`. Before that, they were undeclared, so they were written after the declared keys, lexicographically, which was not where the editor writes them. Re-copied at `c4912a1` because omni-schematics#508 and #511 added `measurements` and `rules` to `SimulationDirective`, after `output` in that order, and the `Measurement` and `Rule` objects, which declare `name` and `type` only. Re-copied at `ee9a3ed` because omni-schematics#600 added a block's `label_pin`, declared immediately after `label`, and the `LabelPin` object it holds (`side`, `offset`) -- the fortieth type. This crate does not model the field: it is layout only and reaches no compile step. Without the re-copy it would still be written, as an undeclared key, lexicographically after the declared ones instead of after `label` -- a document this crate rewrote would no longer be in canonical form, which is the same silent disagreement #180 and #282 were about. |
| `numbers.json` | 22 `(value, text, real_text)` vectors. **Hand-written** upstream. Byte-identical at `c4912a1`, `bcd1b60` and `cc34e8b8`, so no re-copy has touched it. |

## Why they are copied and not fetched, and why this is the same arrangement in reverse

`omni-schematics` owns the format and its JSON Schema; this crate is one of its three writers.
The two repositories are not checked out in each other's CI, so the bytes are committed on both
sides and this table says which upstream state these are.

That is exactly the arrangement `omni-schematics` already uses for *this* repository's L4
diagnostics contract (`docs/contract/fixtures/` there becomes
`tests/fixtures/l4-diagnostics/` here-as-upstream), and the reasoning in
`.agents/skills/write-documentation/SKILL.md` step 5 is the same either way: *"a contract whose
examples are prose is a contract two readers implement two ways."* Before these files existed,
§17.4 listed a canonical key order in prose for six of the format's 36 object types, and the three
writers read it three ways.

**A copy is data, never edited.** A fixture that disagrees with the contract is worse than no
fixture, so a change upstream is re-copied rather than patched here, and the commit above is what
says which upstream state this is. If one of these files needs to change, change it upstream.

## Unlike the L4 fixtures, these are not only test data

`key-order.json` is read by [`crate::document::canonical_json`] at **run time**, through
`include_str!`, and is what decides the order `to_json_pretty` emits. That is deliberate: this
crate's struct field order and `serde_json::Map`'s `BTreeMap` ordering were the two things that
disagreed with the format, and a writer whose order comes from the contract cannot drift from it
when someone adds a field in the wrong place. `numbers.json` is test data only — the number rule
is an algorithm, not a table, and the vectors are what hold the algorithm to it.

## What each one pins

- `key-order.json` — `rule.root` names the root object (`Document`); `objects[name].keys` is its
  declared key order and `objects[name].children` maps an object-valued key to the definition of
  the object it holds (an array is transparent: the child named is the *element's* definition).
  Every key the schema does not declare is written after the declared ones, lexicographically.
- `numbers.json` — `vectors[].json` is the value, `vectors[].text` its text when nothing requires
  it to look real, `vectors[].real_text` its text when something does (the `.0` rule of #107 /
  omni-schematics#268). The four cases omni-schematics#272 was opened over, the four boundaries
  the rule turns on, negative zero, integral-valued reals, the largest finite double and the
  smallest subnormal.

## Who reads them here

- `crates/gsim-core/src/document/canonical_json.rs` — the writer, and its own unit tests.
- `crates/gsim-core/tests/the_canonical_form_of_a_gsim_sch_168.rs` — every vector, and the key
  order of a document carrying one of every object type.
