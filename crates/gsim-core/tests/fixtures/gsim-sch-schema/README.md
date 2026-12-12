# The `.gsim_sch` JSON Schema, copied

One file from the repository that owns the `.gsim_sch` format, copied here **byte for byte**.

| | |
|---|---|
| Source | `GLODI-Engineering/omni-schematics`, `packages/schemas/definitions/model/gsim_sch.schema.json` |
| Commit | `c4912a15188cb3917d9433f3240061057186f2ea` (omni-schematics#511), the last commit to touch the file, omni-schematics main on 2026-12-12. It and #508 added `simulation.rules` and `simulation.measurements`, with the `Rule` and `Measurement` definitions. First copied at `bcd1b60` (omni-schematics#375) |
| SHA-256 | `e14a2038c994ab7ad408b2718429f5efead3a9ee441aa63d0b8cb70f25a286cd` |
| Issue here | gsim-core#262 (first copy), gsim-core#282 (re-copy) |

## Why it is here

`component-library.json` says which `paradigm` and `domain` each type's block carries, and the
schema says which values a document may hold. The two drifted apart: until gsim-core#262 the
catalogue gave `routing.ground` the paradigm `physical-network`, and `hierarchy.inport` /
`hierarchy.outport` the paradigm `signal-flow`, while the schema requires `routing` for every
`routing.*` type and `hierarchy` for every `hierarchy.*` type. A sheet built from the catalogue's
own values was refused when it was opened.

`tests/every_catalogue_type_is_a_valid_block_262.rs` writes one block of every catalogue type,
with the catalogue's paradigm, domain, first tier and parameter defaults, saves the document
through `GsimSchDocument::to_json_pretty`, and validates the saved text against this file.
`tests/a_sheet_with_measurements_and_rules_is_a_valid_document_282.rs` does the same for a
sheet that carries both sheet lists.

## Why it is copied and not fetched

The same arrangement as `data/gsim-sch-canonical-form/`, for the same reason: the two
repositories are not checked out in each other's CI. **A copy is data, never edited.** If the
schema changes upstream, copy it again and update the commit and the hash above. If this crate
needs the schema to change, change it upstream.

The test validates with a small validator of its own that implements only the keywords this
file uses, and it fails on any keyword it does not implement. A new keyword upstream therefore
breaks the test loudly rather than being skipped.
