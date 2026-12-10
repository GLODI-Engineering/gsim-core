# The output contract

What a run produces, in layers, so that a consumer can be written against the contract rather than
against one engine's habits.

| Layer | Says |
|---|---|
| L0 Identity | which drawn object a netlist name refers to |
| L1 Status | whether the run finished, as an exit code |
| L2 Waveform | the samples |
| L3 Events | what the engine noticed about the circuit |
| [**L4 Diagnostics**](l4-diagnostics.md) | **where a failure is** |

L0–L3 currently live in `general-simulator/book/dev-guide/src/output-contract.md`, inside one of
their own implementations. gsim-core#157 moves them here, for the reason
`.agents/skills/write-documentation/SKILL.md` gives: a document belongs in the repository whose CI
can prove it wrong, and a contract kept inside one consumer becomes a description of that
consumer.

The L4 half is proven by `crates/gsim-core/tests/codes_json_is_generated_206.rs` (the published
codes are the ones raised) and `scripts/check-diagnostic-codes.sh` (the fixtures match the codes,
and no code is declared by two producers).
