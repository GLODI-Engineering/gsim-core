# 0011 — The bus type: what is in a bundle, who declares it, and what a bus resolves into

**Status:** accepted 2026-12-09. `GLODI-Engineering/gsim-core#89`, raised by
[0008](0008-subsystems-and-buses.md) §3, which declined to make the three bus blocks universal
components *"until the type exists"*. It exists here. Builds on
[0006](0006-the-components-the-editor-owns.md) (what a universal component is) and
[0007](0007-the-library-is-what-the-engine-compiles.md) (the library is exactly what this engine
compiles). **Amended** 2026-12-10 by `GLODI-Engineering/gsim-core#197`: a virtual subsystem's
body may declare bus types, and they join the document's one table — see
[the amendment](#amendment--a-groups-body-may-declare-bus-types-197).

## Context

0008 refused to put `routing.bus_creator` / `bus_selector` / `bus_assignment` in the library on
the grounds that *"declaring them universal now would promise a resolution nobody has
designed"*. It left four questions, and #89 is them:

- what is in the bundle, and in what order;
- whether a bundle may contain a bundle, and what selecting from a nested one means;
- what a partially-assigned bus is — `bus_assignment` replaces one member of an existing
  bundle, so the unassigned members have to come from somewhere;
- whether a bus is a document-level declaration or inferred from whatever is wired into the
  creator.

A Goto needed no new type because *"the signal continues over there"* adds nothing to the
format. A bus adds a **type**, and a type nobody has written down is a resolution nobody can
implement — which is why #89 asked for this record before a line of the implementation.

**The owner answered all four on 2026-12-09, and set the scope.** What follows is those answers,
recorded so that the next reader inherits the reasoning rather than the conclusion.

## Decision

### 1. Members are an ordered list of names, and selection is by name — never by index

A bus type is a name and an ordered list of member names. The order is part of the declared
type: it fixes the document's canonical form, and it is what a creator's $N$ input pins are
drawn in. **No block ever selects positionally.** A selector names the members it breaks out, an
assignment names the members it replaces, and a name that is not a member is a refusal.

The consequence worth stating is the one a reader will otherwise test for themselves: renaming a
member is an edit to the declaration and to the blocks that name it, and never a silent
reshuffle of which signal a pin carries.

<!-- anchored: crates/gsim-core/src/document/model.rs :: pub struct BusType -->

### 2. Flat only — a bundle may not contain a bundle

A member is one plain signal. Nesting is not implemented and is not reserved for later by
leaving a hole: it is simply not in the type, so the second of 0008's four questions ("what does
selecting from a nested one mean?") has no case to answer.

**Revisit only if the community asks.** The owner's reasoning is that a nested bundle's cost is
not the container but every consumer of it — a selector that must say *which* level a name is
at, an assignment that must say what replacing an inner member does to the outer one, and an
editor that must draw both — and no sheet in this project has yet wanted one.

A **member** may of course be driven by another bundle's member, because that member is a plain
signal like any other driver. `a_member_driven_by_another_bundles_member_resolves_through_both`
is that case, and it is not nesting.

### 3. `bus_assignment` takes the whole bundle as an input and passes the rest through

An assignment has the bundle on its `in` port, one replacement pin per member it names, and the
bundle on its `out` port. Every member it does **not** name comes from that same input, and from
nowhere else: it never fabricates a member and never invents a default. Assigning a name the
declared type does not list is an error, not an addition — a bundle whose membership depended on
which blocks happened to sit on the sheet would be answer 4's inference, one level down.

So "what is a partially-assigned bus" has an answer with no store, no history and no default
value in it: it is the bundle it was handed, with the named members replaced.

<!-- anchored: crates/gsim-core/src/compile/bus.rs :: pub const ASSIGNMENT_MEMBER_PREFIX -->

### 4. The type is declared at document level and referenced by name

`model.bus_types` holds the declarations; each bus block carries a `bus_type` parameter naming
one. Nothing is inferred from what is wired into a creator.

The reason is the one #89 gives in a half-sentence and this record makes the rule: **inference
would make a sheet's meaning depend on wire order.** Two sheets with the same blocks and the
same wires drawn in a different sequence would carry different bundles, and a diff of the
document would not show it. A declaration also means a bundle means the same thing wherever it
is read — including inside a `.SUBCKT` body, which shares this one table — and that a front end
has something to offer in a dropdown instead of a free-text field.

<!-- anchored: crates/gsim-core/src/document/model.rs :: pub bus_types: Vec<BusType> -->

#### The document shape

```json
{
  "model": {
    "bus_types": [
      { "name": "meas", "members": ["v_out", "i_l"] }
    ],
    "blocks": [
      { "id": "bundle", "type": "routing.bus_creator",
        "params": { "bus_type": "meas" } },
      { "id": "trim",   "type": "routing.bus_assignment",
        "params": { "bus_type": "meas", "assign": ["i_l"] } },
      { "id": "taps",   "type": "routing.bus_selector",
        "params": { "bus_type": "meas", "select": ["i_l", "v_out"] } }
    ]
  }
}
```

| block | pins | what each pin is |
| --- | --- | --- |
| `routing.bus_creator` | `in0`..`in{n-1}`, `out` | input $i$ is member $i$ **of the declared type**; `out` is the bundle |
| `routing.bus_selector` | `in`, `out0`..`out{m-1}` | `in` is the bundle; output $j$ is `select[j]` |
| `routing.bus_assignment` | `in`, `set0`..`set{k-1}`, `out` | `in` is the bundle; `set` $j$ replaces `assign[j]`; `out` is the bundle |

A member list is read as a JSON array (`["a", "b"]`) or as a comma-separated string (`"a, b"`),
because both reach this crate — the first is what a list-typed parameter is, the second is what a
text field produces.

The creator is the one block whose pin count cannot be read from the block: it is the declared
type's member count, since answer 4 forbids the block from declaring the membership itself.

That has a cost on the **editor** side, and it is worth stating plainly rather than discovering.
The catalogue's variadic-port contract — `block-metadata.schema.json`'s `variadic_inputs`, which
this repository's CI validates every component against — requires a `count_from` naming a
*parameter of the block*. There is no honest value: `count_from: "bus_type"` would draw one pin
per character of the type's name. So the creator's library entry declares the bundle port and
no input group at all, and how a front end draws its member pins is part of the follow-up issue
below. `a_bus_components_pins_come_from_what_decision_0011_says` is the gate that keeps the
absence deliberate, because the obvious repair is the one thing that must not be done.

<!-- anchored: crates/gsim-core/data/component-library.json :: "routing.bus_creator" -->

### 5. All three blocks are `structural`, and the engine gains no bundle concept

A bus resolves in the compile layer into the $N$ plain signals it was built from, and reaches no
netlist — exactly as `routing.goto` / `routing.from` do. `compile::bus::resolve_scope` builds one
table, `(selector id, output pin) -> the endpoint that really drives that member`, chased through
every creator pin, assignment pass-through and Goto hop in between; `Scope::ref_name` consults
it, so a `field=` reference landing on a selector's pin renders the upstream driver's own output
name. `Scope::emittable` then never offers a bus block to a target.

**Nothing changes on the engine side, and nothing is asked of it.** `general-simulator`'s `kind=`
grammar takes one signal reference per field, and after this pass one signal reference is all it
is ever handed. A bundle may still *travel* by tag, because `signal-bus` is in
`routing::ROUTABLE_KINDS`, and the chase follows that hop rather than refusing it.

<!-- anchored: crates/gsim-core/src/compile/bus.rs :: pub fn resolve_scope -->
<!-- anchored: crates/gsim-core/src/compile/mod.rs :: pub bus_source: bus::BusSources -->
<!-- anchored: crates/gsim-core/src/compile/routing.rs :: const ROUTABLE_KINDS: &[&str] = &["signal", "signal-bus", "function-call", "physical-signal"]; -->

### 6. Only these three blocks

`routing.bus_creator`, `routing.bus_selector`, `routing.bus_assignment`. The owner decided on
2026-12-09 to discard the rest of the family #59 pruned — `mux`, `demux`, `selector`, `merge`,
`manual_switch`, `switch`, `multiport_switch` and the three `data_store_*` blocks:

> *"not necessary to complicate the software too much now; if the community asks one day we will
> do it."*

Each refusal is recorded **with its reason**, because the reasons are verified facts and a reader
who has only the conclusion will re-litigate them.

#### `mux` / `demux` — the bus with *positional* membership

They are this feature with the names taken out: a mux's membership is its input order. Adding
them would put **two membership models in one feature**, and the positional one is the thing
answer 4 rules out — index ordering makes a sheet's meaning depend on wire order. A document that
wants a mux writes a bus type whose members are named, which is the same drawing with a
declaration behind it.

#### `selector` — there is no subject for it to select from

A `selector` extracts elements of a **vector or matrix signal**. No such type exists. As read on
2026-12-09, the editor's port-kind vocabulary
(`packages/schemas/definitions/model/port-kind.schema.json` in
`general-simulator-gui-for-vscode`) is an object with exactly one property, `domain`, and twelve
permitted names — `signal`, `signal-bus`, `function-call`, five `physical-*`, `mixed` and three
`reserved.*`. No width, no element count, no member list; `signal-bus` is a bare label. There is
nothing in the format for a selector to index into, so implementing one would mean inventing a
signal type first — a different decision, on a different day, with a reason of its own.

The one thing with a width in this crate is a `vector_output` family, and that width is not
addressable either: `Scope::ref_name` refuses a reference to any output past the first, because
the netlist has no spelling for "element 2 of that vector".

<!-- anchored: crates/gsim-core/src/compile/mod.rs :: CompileError::VectorOutputPort -->

#### `merge` — its output would be undefined, not merely unspecified

A `merge` outputs whichever input was most recently written **by a conditionally-executed
subsystem**. Nothing in either engine executes conditionally: no enabled or triggered subsystem
exists — 0008 §2 ratified that `hierarchy.subsystem.enabled` / `.triggered` are simulator
features this project does not implement — and as checked on 2026-12-09 `function-call` appears
in this crate only in `routing::ROUTABLE_KINDS` and in `nets`' list of non-conserving kinds, with
no `TypeSpec` emitting one and nothing executing one. It is in exactly the empty state
`signal-bus` was in before this record.

So a merge's output would not be "unspecified pending a decision": with every input written every
step, *most recently written* names no input at all. A block whose value is undefined is worse
than a block that does not exist, which is the whole argument of #59's prune.

#### `manual_switch` / `switch` / `multiport_switch` / `data_store_*`

Discarded on the owner's judgement, with no engineering obstacle claimed. The two switch families
are a UI affordance over a selection the format can already express, and a data store is a named
mutable cell — a *state* concept, not a wire concept, and the one item in the family that would
need a decision about ordering and initialisation before it could mean anything. If the community
asks, each is its own issue with its own record.

## Diagnostics

A bad member name, an assignment to an undeclared member and a bundle whose type cannot be found
are **real diagnostics**, never panics. Six codes in the `compile` stage of the L4 contract
(`docs/contract/l4-diagnostics.md`), one per fix:

| code | what it refuses | the fix |
| --- | --- | --- |
| `unknown-bus-type` | a block naming a type `model.bus_types` does not declare, or naming none | declare it, or correct the name |
| `invalid-bus-type` | a declaration with no members, a blank name, or one name twice | fix the declaration |
| `unknown-bus-member` | a `select`/`assign` entry the type does not list | correct the name, or add the member |
| `bus-type-mismatch` | a bundle built against a different declared type | agree on one type, or build a second bundle |
| `not-a-bus-source` | a bundle port driven by something that produces no bundle | rewire it to a creator or an assignment |
| `cyclic-bus` | a bundle assigned, however indirectly, from itself | break the loop |

Each fills `where.blocks` with the offending block — two blocks where the refusal is about a
relationship — so an editor can outline what the user drew. `invalid-bus-type` is the exception
since the amendment below: it is about a declaration, so it lists the blocks that use the type,
which may be none.
`docs/contract/fixtures/compile-unknown-bus-member.json` records the undeclared-member case as
bytes, and `crates/gsim-core/tests/codes_json_is_generated_206.rs` is what proves the vocabulary
and what is raised are the same list (it generates `codes.json` from the mapping, gsim-core#206).

A member with **no driver** is not in that table on purpose: it is the existing
`unconnected-ref`, reported on the creator's own pin, and only when something selects that
member. That is the bound `routing::resolve_scope` already draws around a Goto nobody reads.

<!-- anchored: crates/gsim-core/src/compile/mod.rs :: UnknownBusMember(Box<UnknownMember>) -->
<!-- anchored: docs/contract/codes.json :: "unknown-bus-member" -->

## Consequences

- **0008 §3 is answered**, and its statement that the three blocks "stay out of the library until
  the type exists" is now history rather than policy. They have a `structural` `TypeSpec` each, a
  library entry each, and the resolution pass the record demanded.
- **The editor does not match this type and needs a follow-up issue in the repository that draws
  it.** As read on 2026-12-09, `BusInspector.tsx` edits one comma-separated `elements` parameter
  on all three types — which is the *inference* answer 4 rules out for the creator, and the wrong
  parameter name for the other two (`select` / `assign`) — and it offers no way to declare
  `model.bus_types` at all. Its `data_store_*` panels edit three blocks this record discards.
  The same issue carries the creator's pins: either the catalogue's variadic contract grows a
  way to say "one pin per member of the named type", or the canvas resolves those pins from
  `model.bus_types` itself.
- **The tier sweep carries three known-broken entries**, with the same reason `routing.from`
  already has: a bus block refers to a document-level declaration, and
  `tests/library_compiles_at_every_tier.rs` builds a one-block document from one tier's own
  ports and parameters, so it cannot author one. `tests/universal_components.rs` compiles all
  three on a sheet that does declare a type, including through the `NaiveTarget` that filters
  nothing.
- **No engine change, and no new issue filed against one.** This is the first universal component
  whose resolution needed a document-level declaration, and it needed no netlist feature at all.
- **If nesting is ever asked for, it is a new record**, not an amendment to this one: it changes
  what a member is, which is answer 1.

## Amendment — a group's body may declare bus types (#197)

**Status:** accepted 2026-12-10, the owner's decision on `GLODI-Engineering/gsim-core#197`.

### Context

A virtual subsystem's body is a whole nested model (`.gsim_sch` §11), so it may carry its own
`bus_types` table. Until #189 flattening dropped it with the body, and every bus block in the group
then failed with `unknown-bus-type` naming a type the document did declare. #189 hoisted a body's
`subckt_defs` and `code_build` to the sheet but left `bus_types` undecided, so it was refused with
`subsystem-unsupported-content`. The open question was whether a body bus type joins the
document's one namespace, as a definition does, or is local to the group, as a body parameter is.
§4 above — a bus type *"means the same thing wherever it is read"* — argued for the first; the
cost is that two groups declaring one name with different members become a clash rather than two
types. Ctrl+G writes no `bus_types` into a body, so as of 2026-12-10 only a hand-written or
generated sheet reaches this.

### Decision

**Hoisted.** A body's bus type joins `model.bus_types`, so every bus block in the document —
inside the group, outside it, on a bundle crossing its boundary, inside a definition body — reads
it by name exactly as it reads a sheet declaration. A group nested in a group, and a group inside a
`.SUBCKT` definition body, hoist into the same one table, because §4 already makes a definition
body share it.

**One name, one type.** The type is what §1 defines: a name and an ordered list of member names.

- The same name declared again with the **same members in the same order** — by the sheet and a
  group, by two groups, or twice in one group — is the same type. It is accepted, and the document
  carries it once: the first declaration's, which is the sheet's when the sheet has one.
- The same name with **other members, or the same members in another order**, is
  `subsystem-bus-type-clash`, a located L4 compile diagnostic naming both owners: the sheet as
  `<top level>`, or the group block's id. Its `where.blocks` holds the owners that are blocks, and
  its fields carry both member lists, so an editor can show the two declarations side by side.
- **Nothing is renamed.** A rename would make a bus block's `bus_type` mean a type nobody wrote.

Order counts because §1 makes it part of the type — it is the order a creator's pins are drawn
in, so two declarations differing only in order would wire one creator two ways. A `doc` string
does not count: it is said *about* a type and is not part of it, so two declarations differing
only there are one type, and the first one's text is kept.

<!-- anchored: crates/gsim-core/src/compile/hierarchy.rs :: Some((_, members)) if *members == bus.members => {} -->
<!-- anchored: crates/gsim-core/src/compile/mod.rs :: SubsystemBusTypeClash(Box<BusTypeClash>) -->
<!-- anchored: docs/contract/codes.json :: "subsystem-bus-type-clash" -->

### Consequences

- `subsystem-unsupported-content` no longer covers a body `bus_types` table. It still covers one
  that does not parse as a table of bus types, which cannot be hoisted at all, and a malformed
  body `subckt_defs` or `code_build` (0008's amendment).
- A hoisted type is checked like any sheet type: `invalid-bus-type` for no members or a
  repeated member (whether or not a block uses it, since the amendment below), and
  `unknown-bus-member` for a name it does not list. Hoisting adds only the clash.
- `schema_version` is unchanged: a code was added to the `compile` stage, none removed or
  respelled.
- `tests/a_grouped_subsystem_hoists_its_bus_types_197.rs` holds the rule to the property
  flattening exists for: declaring the type inside a group compiles to the same netlist as
  declaring it on the sheet.

## Amendment — every declaration is checked, used or not (#228, #230)

### Context

A declaration was checked only through a block that used it. A sheet could repeat a type name in
`model.bus_types` (#228), or carry a malformed type that nothing used (`members: ["a", "a"]`,
#230), and compile without a word. With two declarations of one name, which one a creator and a
selector resolved to depended on lookup order.

### Decision

The owner's decision (2026-12-11): **every bus type declaration is checked, whether or not a block
uses it**, right after flattening, so a grouped subsystem's identical copy has already been kept
once (the #197 amendment).

- A name declared twice is refused as `duplicate-bus-type`, the code the builder already raised
  for a second `declare_bus_type` (#163), now also at stage `compile`. This holds even when the
  member lists agree, because the next edit to one of them would make them disagree with nothing
  on screen to say so.
- A declaration with no members, a blank member or one member twice is refused as
  `invalid-bus-type`. The record names the type, and `where.blocks` lists the bus blocks that use
  it, which may be none.

<!-- anchored: crates/gsim-core/src/compile/bus.rs :: pub fn refuse_a_name_declared_twice -->
<!-- anchored: crates/gsim-core/src/compile/bus.rs :: pub fn refuse_a_malformed_declaration -->

### Consequences

- A malformed or repeated declaration is a property of the document, so it is reported before
  any wire is followed. A block that uses the type no longer meets the problem first.
- `CompileError::InvalidBusType` carries `blocks: Vec<String>` instead of `block: String`.
- `schema_version` is unchanged: `duplicate-bus-type` was added to the `compile` stage, and
  nothing was removed or respelled.
