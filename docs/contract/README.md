# The output contract

What a run produces, in layers, so that a consumer can be written against the contract rather than
against one engine's habits.

| Layer | Says |
|---|---|
| [L0 Identity](output-contract.md#l0--identity) | which drawn object a netlist name refers to |
| [L1 Status](output-contract.md#l1--status) | whether the run finished, as an exit code |
| [L2 Waveform](output-contract.md#l2--waveform) | the samples |
| [L3 Events](output-contract.md#l3--events) | what the engine noticed about the circuit |
| [**L4 Diagnostics**](l4-diagnostics.md) | **where a failure is** |

L0–L3 are specified in [`output-contract.md`](output-contract.md); they moved here from
`general-simulator`'s developer guide for the reason
[decision 0013](../decisions/0013-the-output-contract-lives-with-the-compiler.md) gives. Each
engine keeps a conformance note in its own repository saying how it implements each layer.

The L0 half is proven by `crates/gsim-core/tests/the_l0_identity_map_is_the_fixture_157.rs`
against [`fixtures/l0/`](fixtures/l0/).

The L4 half is proven by `crates/gsim-core/tests/codes_json_is_generated_206.rs` (the published
codes are the ones raised) and `scripts/check-diagnostic-codes.sh` (the fixtures match the codes,
and no code is declared by two producers).
