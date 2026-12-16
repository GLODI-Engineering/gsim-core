# Changelog

Changes that need action from someone who uses `gsim-core`, `gsim-py` or `gsim-wasm`. The full
history is in `docs/journal/`, and each release's notes are on its GitHub release.

## 0.21.0 (unreleased)

### Breaking: `converter.sig2phys` is refused wherever it is drawn (#287)

`converter.sig2phys` is no longer in the component library or the compiler's registry. A sheet
that draws one **stops compiling**, with the new code `sig2phys-retired`:

```text
block 'GATE' is a converter.sig2phys, which is no longer compiled: a signal enters the circuit
only through a source.voltage.signal or a source.current.signal, and a switch gate is driven by
a source.voltage.signal with its p on the gate and its n on the switch's source terminal
```

0.20.0 still compiled the converter on a switch gate, with a deprecation note (#244). That grace
is over.

**Migration.** For each `converter.sig2phys` on a sheet:

- **On a switch gate:** delete the converter and draw a `source.voltage.signal`. Wire the signal
  the converter read to the source's `u` input, its `p` to the switch's `g`, and its `n` to the
  switch's `s` (to ground when `s` is grounded). The netlist then reads `ctrl=<source>_u`, and
  the run is the same: #288 compared the two drives sample for sample.
- **Anywhere else:** a converter on a real node has been refused since #90, and one wired to
  nothing drove nothing. Draw a `source.voltage.signal` or a `source.current.signal` between the
  two nets you meant to drive, with the signal on `u`.

### Removed from the public API

- `CompileError::Sig2PhysDrivesANode` and its code `sig2phys-drives-a-node`. The converter was
  the only component that could raise it. `CompileError::Sig2PhysRetired` (`sig2phys-retired`)
  takes its place.
- `crates/gsim-core/tests/fixtures/general_simulator/converter.sig2phys.json`, the converter's
  contract fixture.

### Added

- `compile::spec::RETIRED_SIG2PHYS`, the type refused as `sig2phys-retired`.
