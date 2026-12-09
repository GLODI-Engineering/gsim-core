# 0012 — A PID in either form and any structure, compiled to one card

**Status:** accepted 2026-12-08 by the owner, on `GLODI-Engineering/gsim-core#127`; implemented
2026-12-09. It reverses the refusal that omni-schematics#283 put in place and that
`spec::RETIRED_PARAMS` carried.

## Context

The catalogue offered `control.pid` a `form` of `parallel` or `ideal`, and the engine's
`kind=pid` card builds one transfer function, the parallel sum:

$$C(s) = K_p + \frac{K_i}{s} + K_d s$$

So the choice was made by a user and dropped. #283 removed `form` from the catalogue and refused
any document that still asked for `ideal`, which ended the silent wrong answer. It also left the
feature missing. The ideal form is the one textbooks, datasheets and Ziegler–Nichols tables are
written in, so a user tuning from a table had to convert by hand.

## Decision

### 1. Both forms are offered, and both compile to the existing card

The ideal (standard, non-interacting) form is

$$C(s) = K_p \left(1 + \frac{1}{T_i s} + T_d s\right)$$

and expanding it gives the parallel form under a change of variables:

$$K_i = \frac{K_p}{T_i}, \qquad K_d = K_p T_d$$

The compiler applies that change at emission time and writes the same `kind=pid` card the parallel
form writes. Nothing changes in the engine. `parallel` is the default, so every existing sheet
keeps its meaning.

The two forms have different parameters, not differently spelled ones: $K_i$ is a gain and $T_i$
is a time in seconds. So the parallel form reads `kp`, `ki`, `kd` and the ideal form reads `kp`,
`ti`, `td`. A field labelled `Ki` never means $T_i$.

### 2. The structure is a separate, explicit choice

`structure` is one of `p`, `pi`, `pd`, `pid`, with `pid` as the default. It chooses which terms
exist, and a term that does not exist is a zero gain on the card. The two axes are orthogonal:

| axis | values | chooses |
|---|---|---|
| `structure` | `p`, `pi`, `pd`, `pid` | which terms exist |
| `form` | `parallel`, `ideal` | how the surviving gains are written |

A PD in ideal form is $K_p (1 + T_d s)$. It has no $T_i$, which is what makes point 3 unreachable
for it by construction rather than by validation.

### 3. $T_i = 0$ is refused, by name

In the parallel form, $K_i = 0$ is a legitimate value that means exactly what it looks like. In
the ideal form, $T_i = 0$ is $K_i = K_p / T_i \to \infty$, an infinite integrator. Some vendors
read it as "no integral action", which is the opposite of what the formula says. Picking either
reading silently is the failure #127 was opened about. So an ideal-form controller with an
integral term and $T_i = 0$ is the compile refusal `pid-integral-time-zero`, and its message
names the field, says why, and says to choose `p` or `pd` instead.

## What follows from it

- **The derivative filter keeps the engine's meaning in both forms.** The card filters the
  derivative as $\frac{K_d N s}{s + N}$, with $N$ in rad/s. In the ideal form that is
  $\frac{K_p T_d N s}{s + N}$, not the textbook $\frac{T_d s}{1 + T_d s / N}$ with $N$ a ratio.
  The field is documented as a pole so nobody brings the ratio over from a table.
- **The ideal form does arithmetic, so its gains must be numbers.** The parallel form passes a
  parameter's text through, so `"10u"` is the engine's to parse. The ideal form cannot, and this
  crate does not parse netlist suffixes, so a non-numeric ideal gain is refused as
  `pid-gain-not-a-number` rather than guessed.
- **The catalogue cannot yet hide the fields a combination does not read.** The owner asked that
  a structure offer only its own parameters. The editor's `block-metadata` schema has no way to
  make one parameter's visibility depend on another's value, so every PID shows all ten fields,
  and each field's description says which form and structure read it. Hiding them is an
  editor-side change (gsim-core#186).
- **`RETIRED_PARAMS` is empty.** Whether it, `CompileError::RetiredParam` and the L4 code
  `retired-param` are retired too is a contract decision of its own, gsim-core#185.

<!-- anchored: crates/gsim-core/src/compile/spec.rs :: PidGains, -->
<!-- anchored: crates/gsim-core/src/compile/general_simulator.rs :: fn emit_pid_gains -->
<!-- anchored: crates/gsim-core/src/compile/mod.rs :: CompileError::PidIntegralTimeZero { block } => write!( -->
