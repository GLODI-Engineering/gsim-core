# Changelog

Changes that need action from someone who uses `gsim-core`, `gsim-py` or `gsim-wasm`. The full
history is in `docs/journal/`, and each release's notes are on its GitHub release.

## 0.23.0 (2026-12-21)

### The capture a file source reads is typed `path`, not `string` (#313)

`source.file`'s `path` parameter now emits `"type": "path"`, in both places this catalogue
declares it: the component's own `params`, keyed by `name`, and its `ideal` tier, keyed by `id`.
A front end that asks the tier first and falls back to `params` reads the same answer either way,
which `a_parameter_is_declared_one_type_everywhere_it_appears` enforces.

The point is that an editor can offer to *find* a capture rather than ask for it to be spelled
out, and can do so without knowing one component by name: the type says the value is a file.
omni-schematics does this from its 0.24.0, which is why the type is here.

Four other components declare a `path` and keep `string` on purpose --
`extensibility.octblock`, `octfunc`, `pyblock` and `pyfunc`. Those are script files, not captures,
and typing them is a decision for whoever wires a picker for them rather than a side effect of
this.

**Why minor and not patch.** Nothing a tool can see: no public item moved, and
`cargo semver-checks` would call this a patch. The reason is the same one a new enum variant
carries. A consumer that switches on a parameter's declared type now meets a value it has never
met, and the typed unions generated from this catalogue -- omni-schematics generates its own from
`block-metadata.schema.json` -- gain a member. A consumer that enumerated the old set stops
matching.

**Migration.** Regenerate any capability catalogue or type union derived from this crate. A
consumer that treats an unknown type as text needs no change: a `path` is still a string in the
document, and the netlist it emits is byte-for-byte what 0.22.0 emitted.

## 0.22.0 (2026-12-19)

### Breaking: a voltage sensor pin on a net nothing stamps into is refused (#299)

`sensor.voltage` writes its two cards from its sensor shape rather than from a `kind=` field, and
the refusal that catches a measurement of a net no device stamps into (#144) only ever looked at
`kind=` fields. So one of the two shapes it was written for went straight through. A sheet with a
sensor pin on an island **stops compiling**:

```text
block 'VR' measures net 'n_VR_p' through its 'p' port, but no device stamps into that net --
there is no node there for the solver to report, so the measurement would quietly read the
reference rail instead
```

This is a refusal where there was none, so it is listed as breaking -- but what it replaces is
worse than a failure. Compiled on 0.21.0, that sheet runs, exits 0, warns about nothing, and
reports the pin as 0 at every step, so the sensor reads the negation of its other pin: a smooth,
plausible, wrong waveform.

**Migration.** Wire the pin to the reference rail, or to a net a device stamps into. A sensor
measuring against the rail compiles exactly as before.

### `err1`, `err2` and `error` take a window (#301)

The three comparison measures now accept `from=`, `to=` and `td=`, like every other measure kind.
`general-simulator` has honoured those fields since its 0.20.1 (#303); only the catalogue was
missing them, so a sheet could not ask for a windowed comparison through the editor. The lower
bound is `max(from, td)` and both ends are inclusive, which is the engine's own rule.

Additive: an existing card is unchanged. A consumer that generates its own capability catalogue
from this crate needs to regenerate it -- omni-schematics did so in its #615.

### The `.gsim_sch` key order declares a block's `label_pin` (#306)

`data/gsim-sch-canonical-form/key-order.json` is re-copied from the contract and now carries
`label_pin`. A consumer that copies that file should re-copy it.

## 0.21.0 (2026-12-17)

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
