# 0014 — A gate is an electrical terminal

**Status:** accepted 2026-12-12, decided by the owner on `GLODI-Engineering/gsim-core#244`.
Part of #242, after #243.

## Context

Before #244 a signal reached the circuit in two ways. A `source.voltage.signal` or
`source.current.signal` owns the crossing: a signal drives its `u` input and its two terminals
stamp into the circuit. A raw `converter.sig2phys` did not own one. It stamps nothing, and is read
by name. Wired onto a real node, it left that node undriven, and the compiler has refused that
since #90 (`sig2phys-drives-a-node`). One place still took the raw converter: a switch gate.
`ideal.switch.g` was a `signal` port, so the wire into it made no net and the switch read
`ctrl=<converter>`. Every switching example in this repository and in the editor drew a converter
for each gate.

That left the rule with an exception, and a palette entry whose only legal use was that
exception.

## Decision

**One rule everywhere: a signal enters the physical side only through a component that owns the
crossing.** A switch gate is no exception.

- `ideal.switch.g` is a `physical-electrical` port, referenced to the switch's `s`. It stamps
  nothing, because the ideal switch has no gate model. It is listed in the switch's
  `unstamped_ports`, and its `ctrl=` comes from `FieldSpec::GateDrive`.
- A gate whose net holds a `source.voltage.signal` with `p` on the gate and `n` on the switch's
  `s` (or on ground, when `s` is) compiles to `ctrl=<source>_u`, the source's own companion
  card. The engine's gate rule, that `ctrl=` names a voltage-domain sig2phys, is met with no
  extra block and no one-step lag.
- Anything else on the gate net is refused as `gate-drive`, with what to draw instead:
  - a gate resistor, or any other component, because the ideal switch has no gate capacitance
    or resistance for it to act on;
  - a current source, because with no gate capacitance its gate voltage is undefined;
  - two drivers;
  - a source turned round, or one referenced to a net other than `s`;
  - a gate tied to the reference;
  - a signal wired straight to the gate.
- A `converter.sig2phys` wired to a gate keeps compiling for **one release**, by either kind of
  wire, with a deprecation note naming the new pattern. After that release it is refused, with a
  minor version bump and a migration note.

The compiler code is `compile::resolve_gate_drives`.
<!-- anchored: crates/gsim-core/src/compile/mod.rs :: fn resolve_gate_drives( -->

## Consequences

- The editor's switch symbol gets an electrical gate pin. Its examples and fixtures move from
  "PWM → converter → gate" to "PWM → signal-controlled voltage source → gate", and
  `converter.sig2phys` leaves the palette. That is omni-schematics' half of #244.
- A gate driven through a resistor, or by a current, needs a gate model with a capacitance. No
  such model exists, so both are refused until one does.
- Gates wired gate to gate now share one drive, because they share a net. Before, that wire was
  a reference to an input, and the compiler refused it as `ref-not-an-output`.

## Amendment, 2026-12-17: the converter is refused (#287)

The release after this decision, 0.21.0, ends the one-release grace. `converter.sig2phys` is out
of the component library and the compiler's registry, and a sheet that draws it is refused as
`sig2phys-retired`, wherever it is drawn. The
message names the gate pattern above and both signal-controlled sources. The deprecated branches
of `resolve_gate_drives` and their note are deleted.

Dropping it from the catalogue, rather than keeping a catalogue entry the compiler always
refuses, follows `docs/decisions/0007`: the library holds what the engine compiles, and there is
no shown-but-unsupported state. The refusal by name is what keeps an old sheet from getting a
bare `unknown-type`.
<!-- anchored: crates/gsim-core/src/compile/spec.rs :: pub const RETIRED_SIG2PHYS -->

`sig2phys-drives-a-node` (#90) is gone with it. It refused a driver that stamps nothing wired
onto a real node, and the converter was the only such driver. `spec::tests` holds that no type
declares an unstamped output again.
