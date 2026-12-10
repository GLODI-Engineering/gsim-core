# L4 — Diagnostics

A fifth layer for the output contract, beside L0 Identity, L1 Status, L2 Waveform and L3 Events.

## Why it exists

The four existing layers contain no failure. L1 is an exit code; L3 is what the engine noticed
about the *circuit*. The contract says so itself:

> "A solver failure is not an event. A Lemke `RayTermination` carries no time, no step and no
> switch state, so there is nothing to put a marker on and nothing to tell the user which switch
> configuration failed to solve. L1 reports the run died; L3 cannot say where."

Because the layer did not exist, every consumer invented one:

- the editor recovered which block a refusal was about with `/define '([^']+)'/` over the English
  message;
- `gsim-tools` carried seven regexes over stderr;
- and the engine's **own binary** recovered variant names with `format!("{error:?}")` and
  hand-parsing, which its own doc comment admits the `doc-verify` scripts depend on too.

So the spelling of Rust enum variants and the wording of English sentences became a public API
that nobody declared. Rewording a message to be kinder broke a classifier in another repository
and nothing went red.

**L4 is that API, declared.**

## The record

```json
{
  "record":   "diagnostic",
  "stage":    "compile" | "usage" | "io" | "parse" | "build" | "solve",
  "code":     "underivable-define",
  "severity": "error" | "warning",
  "where":    { "blocks": ["buck1","L_F"], "port": "p", "net": "n_sw",
                "element": "Rload", "netlist_line": 42 },
  "when":     { "time": 4.9992e-4, "step": 4999 },
  "fields":   { "define": "L_F", "param": "L_f" },
  "message":  "...",
  "hint":     "..."
}
```

`record`, `stage`, `code`, `severity` and `message` are always present. `where`, `when`, `fields`
and `hint` are present when the producer has something to put in them.

`message` says what happened and `hint` says what to do about it; the advice is not repeated
inside the message, so a consumer can show the two apart without splitting a sentence. Where a
binding has room for one string only, an exception's text, it carries the message, then the hint.

<!-- anchored: crates/gsim-core/tests/the_advice_is_the_hint_162.rs :: fn the_advice_is_in_the_hint_and_not_in_the_message -->

## The five rules

### 1. `code` is the API; `message` is for a person and is parsed by nobody

Rewording a message is **never** a breaking change. Changing a code **always** is. A consumer that
branches on message text is outside the contract and will break without warning.

The vocabulary is **derived, never invented**, and **each producer owns its part**:

- **Every producer publishes the codes it raises, and only those**, in a codes file generated from
  its own code. A committed file that differs from what the code generates fails that producer's
  CI.
  - `gsim-core`: [`codes.json`](codes.json), the `build` and `compile` stages. It is generated
    from the one mapping both bindings read, `crates/gsim-core/src/diagnostic.rs`, by
    `crates/gsim-core/tests/codes_json_is_generated_206.rs`, which `cargo test` runs. That
    mapping is one exhaustive `match` per error type with no `_` arm, so a new variant with no
    code is a compile error rather than a diagnostic reading `unknown`.
  - `general-simulator`: the codes file in its own `docs/contract/`, for the codes the engine
    raises; the owner's decision on general-simulator#195 (2026-12-10) puts its CLI's own
    failures there too, because the CLI and the engine are one program. It is gated in that
    repository.
- **The full vocabulary is the union of the producers' files, and no code is in two of them.**
  A producer never copies another's codes: a copy is a second place to update and the first
  thing to go stale. `scripts/check-diagnostic-codes.sh` fails here when a code is declared by
  two producers, reading `general-simulator`'s file from its default branch in CI.
- **A consumer reads every producer's file** and takes the union. Nothing tells it a code that is
  in none of them, which is what rule 4 is for.

<!-- anchored: crates/gsim-core/tests/codes_json_is_generated_206.rs :: fn the_committed_codes_json_is_the_generated_one -->
<!-- anchored: .github/workflows/ci.yml :: general-simulator/main/docs/contract/solve-codes.json -->

### 2. `where` is in document terms when the producer knows them, netlist terms otherwise

The compiler knows which block the user drew, so it fills `blocks` (and `port`). The engine cannot
and should not guess: it fills `element`, `net` and `netlist_line`, and **L0 lifts them** into
document terms downstream.

This is the division that makes the layer work across engines. An engine that knows nothing about
schematics still produces a valid diagnostic; it simply says less.

### 3. Absence means "this producer does not know"

Never zero, never `false`, never `null`, never an empty string. A field the producer cannot fill
is **omitted**. A consumer reading an absent field learns something true — that nobody knows —
rather than a fabricated default it cannot distinguish from a real one.

The gate enforces this: an explicit `null` inside `where` or `when` fails the build.

### 4. An unknown `code` must render, not crash

A consumer that meets a code it has never heard of shows the message, shows the fields it does not
understand, and carries on. This is what lets an engine add a diagnostic without a lockstep
release of every consumer — and it is the rule that decides whether this contract is an asset or
a coupling.

[`fixtures/unknown-code-from-a-newer-producer.json`](fixtures/unknown-code-from-a-newer-producer.json)
exists so every consumer can be tested against it.

### 5. A diagnostic never fails the run that produced it

Emitting, serialising or writing a diagnostic cannot turn a successful run into a failed one, and
a malformed diagnostic cannot take down a reader — the discipline the editor's `event-log.ts`
already applies to a malformed event line. A diagnostic is a report *about* a run; a report that
can kill its subject is not a report.

## What this contract deliberately does not say

- **It does not rank severities beyond `error` and `warning`.** No `info`, no `debug`, no numeric
  levels. A third level would be used inconsistently by the first two producers and would then
  mean nothing.
- **It does not define `fields` per code.** `fields` is a free map, deliberately: pinning its
  shape per code would make every new field a contract change, and the result would be either a
  frozen vocabulary or a contract nobody updates. Consumers display what they recognise.
- **It does not say where diagnostics are written** — stream, file, exit path. That is each
  producer's business, and `gsim-core`'s bindings and the CLI will reasonably differ.
- **It does not promise ordering or deduplication.** A producer may emit the same diagnostic
  twice; a consumer that cares must decide for itself.
- **It does not replace L1.** A run that failed still exits non-zero. L4 says *where*, not
  *whether*.

## `schema_version`

Each producer's codes file carries `schema_version`. It changes when, and only when, an existing
consumer would be wrong to keep reading as before:

| Change | Version |
|---|---|
| A new code is added to a stage | unchanged — rule 4 covers it |
| A new optional field appears in `where`, `when` or at top level | unchanged |
| A code is **removed** or **respelled** | **bump** |
| A code moves to another producer's file, or a file stops listing a producer's codes | **bump** |
| A field stops being optional, or changes meaning | **bump** |
| A severity or stage value is added | **bump** — consumers switch exhaustively on these |

A consumer reads `schema_version` and refuses a major it does not know, rather than guessing.

[`codes.json`](codes.json) is at **2** since gsim-core#206 (2026-12-10). Version 1 called it the
whole vocabulary and carried a hand copy of `general-simulator`'s `solve`, `parse` and `io`
codes; version 2 lists only the codes `gsim-core` raises. No code left the vocabulary, but a
consumer that kept reading this one file as all of it would now treat every engine code as
unknown, which is the table's test for a bump.

## The fixtures are the contract

[`fixtures/`](fixtures/) holds recorded diagnostics covering each stage, both severities, the
document-terms and netlist-terms halves of rule 2, a minimal record that exercises rule 3, and the
unknown code of rule 4.

Both producers and both consumers test against **the same bytes**. A contract whose examples are
prose is a contract two readers implement two ways — which is how this project got here.

**A fixture records what a producer can emit today, not what it should emit eventually.** Two of
these were written aspirationally and corrected once the engine was implemented against them:
`solve-lcp-ray-termination.json` carried a `when`, a `where.element` and switch counts, and
`solve-wave-capture-too-short.json` carried `severity: warning` with invented field names. Neither
was producible — `LcpError` is a fieldless enum, and `WaveCaptureTooShort` is only ever raised as a
refusal, because `after=` offers `hold`, `zero`, `repeat` and `error` and no `warn`. A consumer
tested against a shape nothing produces is not tested.

**One stated exception: `retired-param`** (decided by the owner in gsim-core#185). The code has no
producer today. Its one cause, `control.pid`'s `form`, stopped being a retired value when both
forms began to compile (gsim-core#127), so `spec::RETIRED_PARAMS` is empty and no sheet can provoke
`CompileError::RetiredParam`. The table, the variant and the code are kept deliberately, as the
place the next retired parameter goes: retiring one is then a table entry that consumers already
handling `retired-param` render correctly, and removing the code instead would be a
`schema_version` bump (see the table under `schema_version`). `compile-retired-param.json`
therefore **illustrates the shape** of that refusal; it does not record something a producer emits
today. It is pinned by building the variant directly
(`the_retired_parameter_record_still_maps_to_its_recorded_shape`), which proves the mapping and
nothing more. Since `codes.json` is generated (gsim-core#206), the code stays in it because the
mapping arm for `CompileError::RetiredParam` stays, and
`the_deliberately_kept_retired_param_is_still_declared` fails if it goes. The exception is this
code's alone; another producer-less code would need its own decision.

<!-- anchored: crates/gsim-core/tests/codes_json_is_generated_206.rs :: fn the_deliberately_kept_retired_param_is_still_declared -->

<!-- anchored: crates/gsim-core/src/compile/spec.rs :: pub const RETIRED_PARAMS -->
<!-- anchored: crates/gsim-core/src/compile/mod.rs :: RetiredParam(Box<RetiredValue>) -->
<!-- anchored: crates/gsim-core/tests/the_bindings_emit_the_l4_record_156.rs :: fn the_retired_parameter_record_still_maps_to_its_recorded_shape -->

The richer LCP record is what **general-simulator#187** delivers; the fixture grows when the engine
does, in the same change.

`solve-sample-period-below-step.json` is the one `warning`, and the first solve record from a run
that **completed**: the engine writes it beside exit code `0`. It was recorded on 2026-12-09 from
general-simulator's own binary running the deck of its `sample_period_below_step_cli.rs` test
(general-simulator#183), byte-identical as JSON to what that run wrote to its event stream.

`solve-non-finite-block-output.json` is a located solve `error` that is not a `DaeError`: the
engine's CLI abandons the run with exit code `4` when a block output stops being a finite number,
and `where.element` names the block while `fields.output` keeps the column. It was recorded the
same way on 2026-12-09, from the `LATE_NAN_OUTPUT` deck of general-simulator's
`diagnostics_cli.rs` (general-simulator#212).

`solve-duty-out-of-range.json` and `solve-table-input-out-of-range.json` are two more `warning`s
on a run that exits `0`, each reported once per block at the first accepted step it happens on.
`fields.bound` is the end of the range the value went past: $[0, 1]$ for a duty, the table's first
or last `x` for a table. They were recorded on 2026-12-09 from a general-simulator binary built at
`cc87cc4` (general-simulator#213), running the decks of two tests in its `range_warnings_cli.rs`:
the duty above one and the table read past its last point.

**The `build` and `compile` fixtures are generated, not written.** Each is this crate's own record,
produced by a real refusal (or, for `retired-param`, by its variant built directly) and compared
whole, `message` and `hint` included, by `the_bindings_emit_the_l4_record_156.rs` and by both
bindings. A change that rewords one fails that test until the fixture is regenerated with
`GSIM_REGENERATE_FIXTURES=1 cargo test -p gsim-core --test the_bindings_emit_the_l4_record_156`,
and the consumers re-copy it. Rewording stays non-breaking for a consumer (rule 1); it is the
fixture's bytes that move.

<!-- anchored: crates/gsim-core/tests/the_bindings_emit_the_l4_record_156.rs :: fn produces_the_fixture -->

`compile-pid-integral-time-zero.json` is this crate's refusal of an ideal-form PID whose integral
time is $T_i = 0$, which would be an infinite integral gain $K_i = K_p / T_i$ (gsim-core#127).
`compile-underivable-define.json` is a C block whose build plan derives a define from a sheet
parameter the sheet does not declare. On the same date
`compile-retired-param.json` stopped being producible: its one cause, a PID asking for the ideal
form, now compiles. It is kept deliberately, as the stated exception above (gsim-core#185).

## Status

This document is the contract. `gsim-core`'s two bindings emit the record (gsim-core#156): a
`Diagnostic` built from the variant's own data, carried to Python on the exception as `e.diagnostic`
and to JavaScript on the thrown `Error` as its `diagnostic` property. Since gsim-core#162 the advice
that used to end a message is the record's `hint`. The rest of the implementation is in the other
repositories of the same milestone: general-simulator#187 and #188 (the engine), omni-schematics#356
and gsim-tools#27 (the consumers stop guessing).

The `solve`, `parse` and `io` vocabularies are **settled and gated, in `general-simulator`**,
which owns `DaeError`. It declares them in the codes file in its own `docs/contract/` and holds
itself to them in its own CI. Until gsim-core#206 (2026-12-10) `codes.json` here carried a copy
of them; it no longer does (see rule 1).

Three corrections came out of that work, and they are the argument for deriving a vocabulary from
code rather than reading it off a list:

- `sig2-phys-used-as-circuit-node` is respelled **`sig2phys-used-as-circuit-node`**. `sig2phys` is
  the netlist's own token — `kind=sig2phys` — and `sig2phys-drives-a-node` already spells it
  unsplit. Kebab-casing the Rust identifier `Sig2PhysUsedAsCircuitNode` was the only reason the
  other one came out split.
- `parse`, `io` and `checkpoint-io` moved to the `parse` and `io` **stages**. Deriving a code from
  a variant cannot know which stage it belongs to.
- `build` deliberately stays a **`solve`** code. The `build` *stage* names this repository's
  document builder; reusing the word for "the MNA system could not be assembled from this netlist"
  would give one stage two meanings across two producers.
<!-- The mapping this contract's vocabulary is extracted from, and the two bindings that carry
     the record out of it. -->
<!-- anchored: crates/gsim-core/src/diagnostic.rs :: pub fn from_compile_error -->
<!-- anchored: crates/gsim-core/src/diagnostic.rs :: pub fn from_builder_error -->
<!-- anchored: crates/gsim-py/src/lib.rs :: fn diagnostic_to_py -->
<!-- anchored: crates/gsim-wasm/src/lib.rs :: fn js_refusal -->
