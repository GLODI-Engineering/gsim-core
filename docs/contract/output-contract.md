# The output contract

A run produces five things: an **identity map**, a **status**, a **waveform**, an **event
stream**, and a **diagnostic** when it fails. This document specifies all five, field by field.
It says what any engine must produce, not what one engine produces today: each engine keeps a
conformance note in its own repository, where its own CI can prove the note wrong.
`general-simulator`'s is in its developer guide (`book/dev-guide/src/output-contract.md`).

It exists because the displayer is not the engine. A schematic editor has to show what a run
found, and it must be able to show a run that `ngspice` produced, or Xyce, or whatever is written
next. That only works if the engine's output is a contract rather than "whatever the CSV parser
happened to accept". Writing it down is also what lets the two sides be built independently: a
front end implements *this*, not one engine.

Why it lives here, in the compiler's repository, is
[decision 0013](../decisions/0013-the-output-contract-lives-with-the-compiler.md).

The contract is deliberately small. Everything in it is something a displayer cannot work without,
and nothing in it describes how a display should look.

## The five layers

| Layer | Answers | Produced by |
|---|---|---|
| **L0 — Identity** | which drawn object is `Rload`? | the **compiler**, not the engine |
| **L1 — Status** | did the run finish, and is its result usable? | the engine's exit code and stderr |
| **L2 — Waveform** | what were the values over time? | the engine's result file |
| **L3 — Events** | what did the engine *notice*? | the engine's event stream |
| **L4 — Diagnostics** | *why* did it refuse, in terms a tool can branch on? | every producer: the compiler and the engine |

L0 is listed first because the others are useless without it, and because it is the layer most
easily forgotten: each of L1–L4 names things — `Rload`, `V(n_Rload_p2)`, `target: "DSW"`,
`where.element` — and a name is not a document object.

---

## L0 — Identity

**The engine does not know what the user drew.** It receives a netlist, in which every device is a
name. The map from those names back to the schematic belongs to whoever *generated* the netlist,
which for this project is `gsim-core`'s compiler, and it must travel with the run.

This is not a convenience. The compiler's naming function is not injective: a block id is prefixed
with its device letter only when it does not already start with it, so blocks `load` and `Rload`
both compile to the element name `Rload`. A front end cannot recover the map by reimplementing
that function, however faithfully — the information is gone. Two consequences, both now settled:

- the compiler refuses a name claimed twice (`gsim-core` `CompileError::DuplicateName`), and
  `general-mna` refuses a duplicate element name whatever the device letter (0.5.1 — before that,
  only the letters whose name becomes an unknown were checked, so two resistors of one name
  compiled, solved, and produced the right voltages in silence);
- the compiler **emits** the map, as `CompileOutput.provenance`, through both of its bindings.

### Shape

```json
{
  "elements": [
    {"element": "Rload",    "blocks": ["load"],      "role": "element"},
    {"element": "DSW",      "blocks": ["SW"],        "role": "element_and_block"},
    {"element": "FT1_pri",  "blocks": ["T1"],        "role": "part", "suffix": "pri"},
    {"element": "X2.Rin",   "blocks": ["X2", "in"],  "role": "element", "def": "LEAF"},
    {"element": "scope",    "blocks": ["scope"],     "role": "block", "port": "out0"},
    {"element": "scope_vb", "blocks": ["scope"],     "role": "output", "port": "out1"}
  ],
  "nets": [
    {"net": "n_Rbot_p1", "ports": [{"blocks": ["Rload"], "port": "p2"},
                                   {"blocks": ["Rbot"],  "port": "p1"}]}
  ]
}
```

| Field | Meaning |
|---|---|
| `element` | the name as the **flattened** deck spells it, which is what L2 and L3 carry: `X1.Rin`, not the body-local `Rin` |
| `blocks` | block ids from the top sheet inward; the last is the block that produced the card, the ones before it are the instances it sits inside |
| `role` | `element`, `block`, `element_and_block`, `part`, `instance` — what kind of card claimed the name; or `output`, a name no card is called but a multi-output block's card declares for one of its outputs (`outputs=scope,scope_vb`) |
| `suffix` | on a `part` only: which half of a composite (a transformer's `pri`/`sec`) |
| `def` | the `.SUBCKT` whose body it came from, absent at the top level |
| `port` | the block's output port this name is the signal of, when its card declares a list of output names: on every `output` entry, and on the card's own entry for the first output, which takes the card's name. Absent otherwise |
| `nets[].ports` | every drawn port on that node, including a ground symbol's and a subsheet connector's |

### Rules

1. A name appears **at most once** in `elements`. A displayer may index by it.
2. `blocks` is never empty, and every id in it exists in the document the run came from.
3. Matching is **case-insensitive**: `general-mna` upper-cases element names internally, so a
   displayer comparing an event's `target` with an `element` must do the same.
4. An engine that is handed a netlist written by hand has no L0 at all. That is a legitimate run;
   a displayer must then show names and not pretend to know components.

**This compiler's half.** `compile()` emits the map as `CompileOutput.provenance`, and both
bindings hand it back (`gsim_py.compile`, the wasm `compile`).
<!-- anchored: crates/gsim-core/src/compile/mod.rs :: pub provenance: Provenance, -->
The shape above is the one
[`fixtures/l0/divider.provenance.json`](fixtures/l0/divider.provenance.json) and
[`fixtures/l0/two-output-file-source.provenance.json`](fixtures/l0/two-output-file-source.provenance.json)
record from real compiles, and `crates/gsim-core/tests/the_l0_identity_map_is_the_fixture_157.rs`
fails when either differs from what this compiler emits. Whether a run carries the map through to its result document is a property of the
engine and the front end that ran it, and is stated in their conformance notes.

---

## L1 — Status

An exit code, and stderr for the human-readable part.

| Code | Meaning | Is there a result? |
|---|---|---|
| `0` | finished; nothing to report, or warnings only | yes |
| `1` | the run failed — bad arguments, an unreadable netlist, a solver error | no |
| `2` | finished, and a rule of severity `error` or `fatal` fired | **yes** |
| `3` | a rule ended the run early, cleanly: the current step finished, every file was flushed | **yes, up to the stop** |
| `4` | the solved state, or the circuit matrix it is solved from, went non-finite and the run was abandoned | no |

The three distinctions that matter to a consumer:

- **2 and 3 are not failures.** They are completed runs whose results are exactly what the user
  needs to see, because something was found in them. A consumer that treats a non-zero code as a
  crash throws away the run that matters most.
- **3 is not 4.** A rule stopping a run is the deck behaving as written; a non-finite state is a
  run with no result at all. Reporting them the same way tells the user nothing.
- **1 keeps its old meaning.** It has always meant "this run failed" to every script and to the
  GUI's own solver discovery, so warnings did not take it.

### Rules

1. A displayer must classify on the code, not on the presence of output.
2. For `2` and `3` it must show the waveform **and** the events, with the run marked as having
   found something, not as broken.
3. For `3` it must say the run was stopped and by which rule — the event stream names it.
4. stderr is for a person. A displayer may show it verbatim; it must not parse it.

L1 says *whether*; [L4](#l4--diagnostics) says *why*, with a code a consumer can branch on. The
two are halves of one contract and a consumer reads both: a non-zero exit with no diagnostic
record is still a complete answer (it means the run failed and the producer declared no code for
this failure), and a diagnostic of severity `warning` beside exit code `3` is a run whose results
are there to be read.

---

## L2 — Waveform

One named signal per column, all sharing one sweep axis.

| Field | Meaning | Required |
|---|---|---|
| `name` | the signal's name: `V(<node>)`, `I(<branch>)`, or a block's own output name | yes |
| `samples` | one value per point of the sweep axis, in axis order | yes |
| `unit` | the SI unit `samples` are in (`V`, `A`, `W`, `s`, ``) | yes |
| `quantity` | what kind of thing it is (`voltage`, `current`, `signal`) | no |
| `block` / `port` | the document object, resolved through L0 | no |

and one axis: `name` (`t`), `unit` (`s`), `samples`.

### Rules

1. **Values are exact.** CSV renders each `f64` with its own `Display`, which is the shortest
   decimal that round-trips, so a reader gets the solver's bits back. A displayer may narrow for
   rendering; it must not narrow before computing anything.
2. **Decimation is a count, not a resample.** An engine that decimates emits every Nth resolved
   point.
   Points are dropped, never averaged or interpolated, so a decimated waveform is a subset of the
   full one and a peak may be missing from it. A displayer that measures must say which it
   measured.
3. **Row order is axis order**, and the axis is monotonic.
4. A name is unique within one run.
5. The first column is the axis (`t` in CSV, `time` in a rawfile — SPICE's own name for it).

### Rules for the identity link

A signal's `block`/`port` is **derived**, never guessed:

- `V(<net>)` resolves through `nets` to every port on that node.
- `I(<element>)` and a block output resolve through `elements` to one block path.
- Anything that resolves to nothing stays a bare name. A placeholder is worse than a blank: it
  looks like an answer.

---

## L3 — Events

What the engine noticed, as a stream. One record shape feeds the JSONL log, the console line, the
summary table and (eventually) the viewer's markers, so those four can never disagree about what
happened.

### The event record

```json
{"record": "event", "time": 4.9992e-4, "step": 4999, "step_time": 5.0e-4, "rule": "deadtime",
 "target": "lega",
 "kind": "instant", "severity": "warning", "action": "console", "value": 0.0, "limit": 1.0e-7,
 "unit": "s", "detail": "lega_high, lega_low"}
```

| Field | Meaning | Required |
|---|---|---|
| `time` | simulation time, **interpolated** to where the quantity crossed the limit inside the step | yes |
| `step` | the solver step the crossing was noticed in, numbered from the start of the original run (see [Step numbering](#step-numbering)) | yes |
| `step_time` | the solver's own time at the end of that step, before interpolation | yes |
| `rule` | the rule's name, as the deck spells it | yes |
| `target` | the component, switch or signal watched — an **L0 name** | yes |
| `record` | `event` — what shape this line is, so a reader never discriminates on a missing field | yes |
| `kind` | `enter`, `leave`, `instant`, `report` | yes |
| `severity` | `info`, `warning`, `error`, `fatal` | yes |
| `action` | what was actually **done**, which is not always what the rule asked for | yes |
| `value`, `limit` | what the rule compared | yes |
| `unit` | the unit `value` and `limit` are in | no (empty = dimensionless) |
| `duration`, `peak`, `peak_time` | the interval that just ended — on a `leave` only | no |
| `truncated` | set when the run ended with the condition still true, so `duration` is a lower bound | no |
| `detail` | which components are responsible, when the rule spans several | no |

### Rules

1. **`time` is not `step_time`.** The interpolated time is the answer; the step time is there so a
   reader can tell a crossing placed inside a step from one that landed on a boundary, and so the
   record can be lined up against a waveform whose rows sit on those boundaries. A displayer
   puts the marker at `time` and seeks to `step`.
2. **A violation is two records**, `enter` then `leave`, and the second carries the measurement.
   An `enter` has no duration because it is not known yet; that is the honest encoding, which is
   why a leave is a separate record rather than a mutation.
3. **`severity` and `action` are independent.** The same over-current is a `warning` someone reads
   afterwards and a `fatal` that stops a regression run; the rule should not have to be rewritten
   between the two. A displayer colours on `severity` and explains on `action`.
4. **`action` is what happened.** A `pause` in a batch run is recorded as the `console` it became.
   A displayer must not infer the configured action from the record.
5. `unit` travels on the record, not with whoever prints it: one rule can report in two units — a
   leg rule's violation is a count of switches and its dead-time finding is a time. Printing the
   second in the first's unit produced `0.0000 conducting`, which is how the field came to exist.
6. **Every rule reports, including the quiet ones.** A rule that saw nothing, a rule whose
   quantity was missing from the sample, and a rule whose findings a budget suppressed are three
   different states and none of them is "passed".

### The per-rule summary

One record per rule at the end of the run, tagged `"record": "summary"`: `entries`, `filtered` (excursions a hold time
discarded), `suppressed` (records a `max_events` budget kept out of the log), `total_time`,
`worst_value`, `worst_time`, `missing_samples`, `instants`, `shortest_deadtime`.

`missing_samples` above zero means the rule was partly or wholly **blind**, which a displayer must
not render as a pass. `filtered` above zero means the hold time is hiding something.

Every count in a summary covers **this invocation only**: a run resumed from a checkpoint counts
the steps and findings of the resumed part, not of the run before the checkpoint.

### The loaded-library record

One record per shared library the run loaded, tagged `"record": "library"`:

```json
{"record": "library", "declared": "./gain", "resolved": "/w/libgain.so",
 "build_record": "{\"artifact\":\"libgain.so\",\"defines\":[\"K_GAIN=3\"]}"}
```

| Field | Meaning | Required |
|---|---|---|
| `record` | `library` | yes |
| `declared` | the `lib=` as the netlist wrote it | yes |
| `resolved` | the candidate that actually loaded — not the same thing for a bare stem | yes |
| `build_record` | the `<artifact>.gsim-build.json` found beside it, **verbatim text** | no (absent = none was there) |

1. **It is not an event**, which is why it is a third shape rather than a `kind`. An event has a
   time, a severity and an action; a library that loaded has none of the three, and writing
   `time 0.0` with a severity nobody chose would be a claim the engine cannot make. It therefore
   never fails a run and never changes an exit code.
2. **The engine reports; it does not judge.** Whether the artifact and the netlist agree is not
   a question it can answer — it knows only half the netlist's own parameters — and a false
   refusal on a correct deck would be worse than the silence it replaced. What this buys is that
   a mismatch leaves a trace for every caller at once, including one that performed no check.
3. **`build_record` is text, not an object.** It is reproduced exactly as it was found, parsed by
   nobody, because a record the engine could not parse is still evidence worth putting in front
   of a human — and refusing a run over a malformed diagnostic would turn a diagnostic into an
   outage.
4. **One record per artifact, not per block.** Two blocks sharing a library produce one line: the
   question is about the file.
5. A run that loaded nothing writes no such record, and its log is unchanged.

Where the stream is written, and under which name, is the engine's and is in its conformance
note. All shapes are tagged: every line carries `record` — `"event"`, `"summary"`, `"library"`,
`"diagnostic"` or `"progress"` — as its first field.

A failed run appends another shape to the same stream, `"record": "diagnostic"` — and so does a
completed run the engine has a warning about, such as a block sampled faster than the step — see
[L4](#l4--diagnostics). It is tagged like the others precisely so that a reader of the stream
never has to discriminate on a missing field.

### The progress record

A run that asks for progress also writes `"record": "progress"`, every 0.5 s of wall-clock time
and once more when the run ends, whether it finished, stopped or failed
([general-simulator#114](https://github.com/GLODI-Engineering/general-simulator/issues/114)):

```json
{"record":"progress","time":0.25980,"t_final":1.0,"step":25979}
```

`time` is the simulated time the run has reached, `t_final` is the run's end time, and `step` is the
number of the last accepted step, absolute as every step number in the stream is
([Step numbering](#step-numbering)). `time` and `step` are the keys a diagnostic's `when` uses.
A caller divides `time` by `t_final` for a progress bar. A record is not a finding: it reaches no
rule, no summary and no exit code.

1. **Opt-in.** A run that does not ask writes nothing and times nothing, so its output is what
   it would otherwise be.
2. **Wall-clock spacing, not step spacing**, so a stiff run with slow steps is not silent and a
   fast run is not chatty. The next record is due 0.5 s after the last one was written, so a run
   held in one long step owes one record afterwards, not a burst.
3. **Into the run's stream**, flushed as it is written, so a reader tailing the file sees it at
   once. A run with no stream to write into, or with no simulated time (a DC operating point),
   refuses the request before it starts rather than ignoring it.
4. **The final record comes before** the run's summary, its warnings and a failure's own
   record, so a reader learns where the run ended before why.
5. **Best effort.** A record that cannot be written is dropped, as a diagnostic's is (rule 5):
   losing one must not end a run that would otherwise finish.

---

## L4 — Diagnostics

Why a run refused, as a record rather than a sentence. Specified in
[`l4-diagnostics.md`](l4-diagnostics.md), with the vocabulary in [`codes.json`](codes.json) and
recorded examples in [`fixtures/`](fixtures/).

---

## Step numbering

A step **number** is absolute
([general-simulator#209](https://github.com/GLODI-Engineering/general-simulator/issues/209)). Every record that names a step — an L3 event's `step`, an
L4 diagnostic's `when.step`, and the stderr sentence beside it — counts from the first accepted
step of the original run, as `time` does. Step $k$ is the $(k+1)$-th accepted step: under a fixed
$\Delta t$ it ends at $t = (k + 1)\,\Delta t$.

A run resumed from a checkpoint continues that numbering from the checkpoint's step rather
than starting again at 0, so a resumed run names the same step a straight-through run names for
the same instant.

A step **count** is the opposite: it is what this process did, and says so (see
[The per-rule summary](#the-per-rule-summary)).

## Versioning

1. The result document carries `schema_version`. A displayer refuses a version it does not know,
   by number, rather than guessing from the fields present.
2. **Adding an optional field is not a version change.** A consumer ignores fields it does not
   know, and therefore an older displayer keeps working against a newer engine.
3. Removing a field, renaming one, or changing a unit **is** a version change.
4. A field's absence has one meaning: *the engine that wrote it does not produce it*. It never means zero, and
   never means false.

## What an engine must provide to join

This section describes what **any** engine would have to provide to join the contract, in the
order it would have to provide it. It is not a roadmap: no second engine is in progress here, and
the engine side of this project has one implementation. `ngspice` is used as the example because
it is the most likely first candidate from the editor's side, where multiple engines are the
stated direction.

A new engine — `ngspice` as the example — needs, in this order:

1. **L1**: a documented mapping from its own exit status onto the five codes above. Anything else
   makes "it worked" unanswerable.
2. **L2**: names, samples, one monotonic axis, and units. For `ngspice` these are its native
   rawfile, whose own variable types give the units.
3. **L0**: whatever its netlist generator knows. For a deck this project compiled, the compiler's
   provenance map applies unchanged, because it describes the *document*, not the engine.
4. **L3**: optional. An engine with no event stream is a usable engine with an empty event list —
   not a broken one. A displayer must render that case without a placeholder that looks like a
   pass.
5. **L4**: optional, and the first thing worth adding after L2. An engine that emits no diagnostic
   is an engine whose failures a consumer can only show verbatim, which is the state this contract
   was written out of. An engine joining L4 declares its own codes in its own repository and gates
   them there, the way `general-simulator` does; rule 4 of
   [L4](l4-diagnostics.md) is what makes a code a consumer has never heard of render rather than
   crash.

6. **A conformance note**, in its own repository, saying how it implements each layer: where
   its stream is written, which flags ask for what, which fields it fills. The note is a
   statement about that engine's code, so it lives where that engine's CI can prove it wrong.
