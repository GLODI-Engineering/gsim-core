//! Netlist compilation — Phase 2 (`docs/decisions/0001-scope-and-naming.md` deferred this
//! explicitly; this module opens it).
//!
//! Turns a [`crate::document::Model`] into netlist text for a [`NetlistTarget`]. The first (and
//! so far only) real target is [`GeneralSimulatorTarget`], emitting `general-simulator`'s own
//! dual-grammar format — see [`spec`] for what those two grammars are and why one registry
//! covers both.
//!
//! # Pipeline
//!
//! 1. [`nets::resolve_scope`] union-finds physical-network wires into named nets, once per
//!    scope: the top-level model, plus one independent scope per [`crate::document::SubcktDef`]
//!    body (real `.SUBCKT` scoping — a def's internal nets are invisible to its parent).
//! 2. [`Outputs`] records what every block's output(s) are *called* in emitted text, since a
//!    `field=value` reference names a block output, not a net.
//! 3. The target renders `.SUBCKT`/`.ENDS` blocks, then top-level element and `kind=` cards.
//!
//! Netlist emission logic lives here, in `gsim-core`, not in a binding — `AGENTS.md`'s "one
//! implementation, thin bindings" rule.

pub mod bus;
pub mod capabilities;
pub mod code_build;
pub mod hierarchy;
pub mod library;
pub mod nets;
pub mod port_sig;
pub mod provenance;
pub mod routing;
pub mod spec;

mod general_simulator;

pub use code_build::{ResolvedCodeBuild, ResolvedHeader, ResolvedStep};
pub use general_simulator::GeneralSimulatorTarget;
pub use nets::{NetScope, ScopeOptions};
pub use provenance::{CardRole, ElementOrigin, NetOrigin, PortOrigin, Provenance};
pub use spec::{lookup, TypeSpec};

use crate::document::{Block, Endpoint, Model, SubcktDef, Wire};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum CompileError {
    /// No [`spec::TypeSpec`] for a block's `type`. Deliberately fatal rather than skipped: a
    /// silently-dropped component is a wrong circuit that still simulates.
    UnknownType {
        block: String,
        type_name: String,
    },
    UnknownTarget(String),
    /// A port the type's spec needs a node for is not on any physical wire.
    FloatingPort {
        block: String,
        port: String,
    },
    /// A `field=` needing a block reference has nothing wired to that port.
    UnconnectedRef {
        block: String,
        port: String,
    },
    MissingParam {
        block: String,
        param: String,
    },
    /// A measurement's sense port is on a net **no device stamps into**, so there is no node
    /// in the MNA system for it to read.
    ///
    /// The mirror of [`Self::Sig2PhysDrivesANode`]. That one is a driver whose output is absent
    /// from the circuit; this is a measurement whose *subject* is. Both compile to numbers that
    /// mean nothing: §9 picks a reference heuristically, so such a net is simply named `0` and
    /// the probe reports the reference rail however it was drawn (#144).
    ///
    /// A probe wired to the reference net of a **real** circuit is not this: that net carries
    /// the terminals of whatever is tied to ground, so it is a node the solver has, and reading
    /// it is a reasonable thing to draw.
    MeasuresANetNothingStampsInto {
        block: String,
        port: String,
        net: String,
    },
    /// A named driver's output shares a net with a real terminal, so the solver has a node
    /// nothing drives.
    ///
    /// `converter.sig2phys` is referenced *by name* — a source's value field, a switch's
    /// `gate=`/`ctrl=` — and stamps nothing into the MNA system. A wire from its output to
    /// something that *is* a card position therefore invents a net with no driver, which KCL
    /// solves to a silently wrong `0` rather than refusing: the drawn gate drive is simply
    /// absent from the circuit and the run reports numbers anyway (#90).
    ///
    /// Wiring it to a port that is itself unstamped is not this: a switch's `g` stamps nothing
    /// either, and a converter on a gate is the deprecated gate drive that
    /// `resolve_gate_drives` still reads, with a note, for one release (#244).
    ///
    /// What the user meant by such a wire is a source, and a source is what the hint offers:
    /// `source.voltage.signal` / `source.current.signal` compile to the engine's block-driven
    /// `V`/`I` form, the converter included (gsim-core#243).
    Sig2PhysDrivesANode {
        converter: String,
        net: String,
        block: String,
        port: String,
    },
    /// A gated device's gate net holds something the ideal switch cannot read as a gate drive
    /// (gsim-core#244).
    ///
    /// The gate is a physical-electrical port referenced to the device's low terminal, and the
    /// one drive the ideal switch can represent is a `source.voltage.signal` with `p` on the gate
    /// and `n` on that terminal: its companion is what `ctrl=` names. The ideal switch has no gate
    /// capacitance and no gate resistance, so a resistor, a current source, a second driver or a
    /// gate tied to the reference would each compile to a gate the engine does not have.
    /// [`GateProblem`] says which, and the hint says what to draw instead.
    GateDrive {
        /// The gated device.
        switch: String,
        /// The net its gate sits on, as this crate named it; empty when the gate is on no net.
        net: String,
        /// Boxed: its largest case would otherwise make every `CompileError` larger.
        problem: Box<GateProblem>,
    },
    /// A measurement block says where to measure **twice**, and the two statements are not
    /// guaranteed to agree: its sense port is wired to a net, and its parameter names one too.
    ///
    /// Refused rather than resolved by precedence. Dropping one of a user's two statements
    /// without saying so is the silent-wrongness class this converter was already in (#91):
    /// before it had a port at all, the measurement point was a net name typed by hand while
    /// the compiler was the thing that invented net names.
    ConflictingMeasurementPoint {
        block: String,
        port: String,
        param: String,
        wired_net: String,
        param_value: String,
    },
    /// A `-D` the sheet's build plan asks for, whose value cannot be derived from
    /// `model.params`. **The refusal `docs/decisions/0009` §9 makes normative**, and its own
    /// variant rather than a message so a front end can route it where a user will see it.
    ///
    /// Fatal, like every other arm here, and for a sharper reason: a build that omitted this
    /// define would compile a block whose constants disagree with the circuit it is wired into,
    /// and the run would then report a confident wrong answer. A failed compile costs a minute;
    /// a wrong constant survives a study. So there is no deck, not merely no build.
    UnderivableDefine {
        define: String,
        param: String,
        reason: String,
        /// The code blocks the refused define would have been compiled into: the blocks that
        /// name the build step being resolved, in sheet order (gsim-core#161). A define is
        /// resolved against the sheet's own parameter table, but it is *for* those blocks, and
        /// they are what a front end can put on the canvas. Empty only for a caller that
        /// resolves a define outside any step.
        blocks: Vec<String>,
    },
    /// A `model.params` table that does not resolve, or a §5.3 use site whose expression does
    /// not — `.gsim_sch` §5.2 and `GLODI-Engineering/gsim-core#94`.
    ///
    /// Fatal, and the bound this replaces is worth recording: before #94 these reached the deck
    /// as text, and the *solver* refused them — `unexpected extra parameter '*'` for
    /// `{3 + 4}`, `MissingSymbol("Rload")` for a bare reference. So the user was already
    /// protected from a wrong number; what they were not protected from was being told that `*`
    /// is an unexpected extra parameter about an expression the inspector had just shown them
    /// the value of.
    BadParams(crate::params::ParamError),
    /// A definition promotes an inner value in a way that cannot be honoured — see
    /// [`crate::promotion::PromotionError`].
    ///
    /// Fatal rather than dropped: a promotion that silently does nothing is a field a user sets
    /// on the outside of a component that changes nothing on the inside, and the simulation
    /// still runs. That is the composite's own version of the defect #283 was about.
    /// Boxed: this enum is returned by every function in the compile pipeline, and
    /// `PromotionError`'s largest variant (a name, a block, a parameter and the list of what
    /// the block does have) is big enough to grow every one of those `Result`s. Clippy's
    /// `result_large_err` catches it, and it is right to.
    BadPromotion(Box<crate::promotion::PromotionError>),
    /// A sheet's `simulation.initial_conditions` could not be compiled (#133).
    ///
    /// Refused rather than dropped. An initial condition that is accepted, saved, shown back to
    /// the user and then not applied leaves the run starting from rest with nothing to say so —
    /// which is the one outcome an initial condition must never have.
    BadInitialCondition(Box<crate::initial_conditions::InitialConditionError>),
    /// An entry of `simulation.measurements` the engine could not evaluate as written (#254):
    /// not an object, no usable name, an unknown type, a field the type does not take, a
    /// missing or malformed value. `name` is absent when the entry has no usable one.
    BadMeasurement {
        index: usize,
        name: Option<String>,
        reason: String,
    },
    /// An entry of `simulation.rules` that cannot be one `kind=rule` card (#261): not an
    /// object, no usable name, a name used twice, an unknown type, a key or value that is not
    /// one token, or a bound rule whose `target` the netlist does not produce.
    BadRule {
        index: usize,
        name: Option<String>,
        reason: String,
    },
    /// A measurement names a signal the netlist does not produce, so the engine would find no
    /// column of that name (#254). `closest` is the produced names nearest it, possibly none.
    UnknownMeasuredSignal {
        measurement: String,
        field: String,
        signal: String,
        closest: Vec<String>,
    },
    /// A build plan this crate cannot make sense of — see `compile::code_build` for the list.
    /// `at` names the step, block or define at fault, in the words the document uses for it.
    BadCodeBuild {
        at: String,
        reason: String,
    },
    /// A block instantiates a `SubcktDef` that isn't in the model.
    UnknownSubcktDef {
        block: String,
        def_ref: String,
    },
    /// An `X` card needs one connection per def port; a port had no wire.
    UnconnectedSubcktPort {
        block: String,
        port: String,
    },
    /// A document sets a parameter this engine once offered and no card reads, with a value
    /// whose behaviour the engine does not implement.
    ///
    /// `control.pid`'s `form` was the case it was written for, and is no longer one: since
    /// gsim-core#127 both forms compile, so nothing raises this today. The variant, its code
    /// and its fixture are kept deliberately as the place the next retired parameter goes
    /// (gsim-core#185); the fixture illustrates the refusal's shape rather than recording
    /// something emitted today, the stated exception in `docs/contract/l4-diagnostics.md`.
    ///
    /// See [`spec::RETIRED_PARAMS`], and
    /// GLODI-Engineering/omni-schematics#283 for the family: *"a symbol offering a field the
    /// compiler will not read is a field a user fills in for nothing."*
    ///
    /// Boxed for the reason [`Self::DuplicateName`] gives: it carries five pieces of context,
    /// `CompileError` is returned by every function in this module, and the common path should
    /// not pay for the rare one (`clippy::result_large_err`).
    RetiredParam(Box<RetiredValue>),
    /// An instance sets a parameter its definition does not declare.
    ///
    /// Fatal rather than dropped, and the reason is the same one `general-mna#63` gives for
    /// refusing it on the solver side: an override that is ignored solves a different circuit
    /// than the document describes, and a mistyped parameter name is exactly how that happens.
    /// Refusing here rather than there also means the message can name the block as the
    /// document names it, before any `X` card exists to point at.
    UndeclaredSubcktParam {
        block: String,
        def: String,
        param: String,
        declared: Vec<String>,
    },
    /// An ideal-form `control.pid` with an integral term whose integral time `ti` is zero.
    ///
    /// The ideal form is $K_p (1 + \frac{1}{T_i s} + T_d s)$, compiled through
    /// $K_i = K_p / T_i$, so $T_i = 0$ is an infinite integral gain -- not "no integral
    /// action", which is how some vendors read it and the opposite of what the formula says.
    /// Refused by name rather than given either reading (the owner's decision on gsim-core#127).
    /// "No integral action" has its own spelling, a structure without one (`p` or `pd`), on
    /// which `ti` is not read at all.
    PidIntegralTimeZero {
        block: String,
    },
    /// An ideal-form `control.pid` gain that is not a number, so the translation to the
    /// parallel gains the card takes cannot be computed.
    ///
    /// The parallel form passes a parameter's text to the engine untouched, so a value such as
    /// `"10u"` is the engine's to parse. The ideal form has to do arithmetic on it first, and this
    /// crate does not parse netlist number suffixes, so the value is refused rather than guessed.
    PidGainNotANumber {
        block: String,
        param: String,
        value: String,
    },
    /// A sample offset `to` the engine would refuse (#259): on a block whose `ts` is
    /// `variable`, on a block with no period, or outside $0 \le t_o < T$. `rule` says which,
    /// as `variable`, `no-period` or `out-of-range`; `period` is the period's text when the
    /// block has one. The message is the engine's own (`parse_sample_time`).
    BadSampleOffset {
        block: String,
        rule: &'static str,
        offset: String,
        period: Option<String>,
    },
    /// A `kind=` variant parameter whose value has no mapped `kind=` string.
    UnknownVariant {
        block: String,
        param: String,
        value: String,
    },
    /// A wire reads an output past the first on a family that emits **one vector-valued
    /// signal** under the block's own name (`kind=statespace`/`discretestatespace`). There is
    /// no netlist spelling for "element 2 of that vector", so emitting the block name would
    /// silently hand the consumer the whole vector instead.
    VectorOutputPort {
        block: String,
        port: String,
        type_name: String,
    },
    /// An `inputs=` list whose length comes from a parameter had a hole, or that parameter is
    /// missing/not an array so the length is unknowable.
    IndexedRefArity {
        block: String,
        field: String,
        expected: usize,
        connected: usize,
    },
    /// A `routing.from` whose tag matches no `routing.goto` in its scope
    /// (`docs/specs/gsim-sch-format.md` §10.3 — a hard error, never a silently dangling input).
    UnresolvedFromTag {
        block: String,
        tag: String,
    },
    /// A `routing.from` whose tag matches more than one `routing.goto` it can see — §10.3's
    /// second hard error. Visibility (§10.1) narrows the candidates first; among those still
    /// visible there is no "nearest wins" tiebreak, exactly as in the editor's own resolver.
    /// See [`routing`]'s module doc.
    AmbiguousFromTag {
        block: String,
        tag: String,
        candidates: Vec<String>,
    },
    /// A `routing.from` whose matched `routing.goto` is itself (transitively) driven by that
    /// same `From` — an implicit connection that closes a loop with no block in it.
    CyclicFromTag {
        block: String,
        tag: String,
    },
    /// An id used at two levels of a sheet that has virtual subsystems (gsim-core#88).
    ///
    /// §11.4 makes block and wire ids unique across the whole file, and flattening is where
    /// that stops being a convention: once every level is one list, a wire naming a repeated
    /// block id could mean either block. `first` and `second` say where each was found — a
    /// subsystem block's id, or `<top level>`.
    SubsystemDuplicateId {
        id: String,
        first: String,
        second: String,
    },
    /// A wire on a port its block does not have (gsim-core#201, #205).
    ///
    /// First raised for a ground block, whose every endpoint used to be taken as node 0, so
    /// `gnd.p` compiled while the editor's port check refused the same wire. Since #205 it is
    /// raised for any block whose ports [`library::block_ports`] can decide: `R1.zz` used to
    /// join a net silently, or fail as `floating-port` on the declared port it left empty.
    /// `declared` is every port the block has as configured, so the fix can be read off the
    /// record.
    UnknownPort {
        block: String,
        r#type: String,
        port: String,
        declared: Vec<String>,
    },
    /// [`Self::UnknownPort`] on a subcircuit instance (gsim-core#209): a wire on a port the
    /// instance's definition does not declare. `declared` is that definition's `ports`.
    ///
    /// Its own variant rather than a field on `UnknownPort` because the record names a
    /// definition, not a type, and a `CompileError` variant is held under 128 bytes. The L4
    /// code is the same, `unknown-port`, so a consumer branches on one code for both.
    ///
    /// Before it, `X1.zz` wired beside both of an instance's real ports compiled -- the `X`
    /// card reads only the declared ones, so the stray end joined a net and nothing said so --
    /// and `X1.zz` wired instead of `X1.n` failed as [`Self::UnconnectedSubcktPort`] on `n`.
    SubcktInstanceUnknownPort {
        block: String,
        definition: String,
        port: String,
        declared: Vec<String>,
    },
    /// A wire on a virtual subsystem's port that its `subsystem.ports` does not declare
    /// (§11.3). Flattened, the wire would land on a block that no longer exists.
    SubsystemUnknownPort {
        block: String,
        port: String,
    },
    /// A wire at one level of a sheet naming a block that sits at another (gsim-core#190).
    ///
    /// Only a subsystem's ports cross its boundary (§11.3). Ids are unique across the file, so
    /// such a wire *could* be resolved, and once flattened it would connect as if drawn through
    /// the boundary with no port -- which is why it is refused rather than followed. `wire_in`
    /// and `block_in` say where each was found: a subsystem block's id, or `<top level>`.
    SubsystemWireCrossesBoundary {
        wire: String,
        block: String,
        wire_in: String,
        block_in: String,
    },
    /// A declared port of a virtual subsystem whose `boundary_block` is absent, or names no
    /// `hierarchy.inport` / `hierarchy.outport` inside the body (§11.3) — so there is nothing
    /// to splice the parent's wires to.
    SubsystemBoundaryMissing {
        block: String,
        port: String,
        boundary_block: String,
    },
    /// A virtual subsystem whose body holds something flattening cannot carry into the sheet:
    /// a `subckt_defs`, `code_build` or `bus_types` value that does not parse as one, and so
    /// cannot be hoisted. `key` names which. See [`hierarchy`]'s module doc.
    SubsystemUnsupportedContent {
        block: String,
        key: String,
    },
    /// One name declared twice in one virtual subsystem's body (gsim-core#189): an alias and a
    /// body parameter of that name, or either list repeating it. `first` and `second` say
    /// which list each came from (`parent_param_aliases` or `params`). An error rather than a
    /// precedence rule, by the owner's decision.
    SubsystemParamClash {
        block: String,
        name: String,
        first: String,
        second: String,
    },
    /// A virtual subsystem's own parameter, alias, or a value inside it that reads one, which
    /// does not resolve in the group's scope (gsim-core#189): a name nothing in scope
    /// declares, a cycle, an alias to nothing, or a hoisted build define that would read the
    /// sheet's value of a name the group shadows. `name` is the parameter at fault; `block` is
    /// the subsystem that declares it, or, for a block value that cannot use it (a structured
    /// constant inside an expression), that block.
    SubsystemBadParam {
        block: String,
        name: String,
        reason: String,
    },
    /// A `subckt_defs` id a virtual subsystem's body hoists to the sheet that is already taken
    /// there (gsim-core#189). `first` and `second` are the two owners: a subsystem block's id,
    /// or `<top level>`. Nothing is renamed.
    SubsystemSubcktDefClash {
        id: String,
        first: String,
        second: String,
    },
    /// The same for a `code_build` step id (gsim-core#189).
    SubsystemCodeBuildClash {
        id: String,
        first: String,
        second: String,
    },
    /// A bus type name a virtual subsystem's body hoists to the sheet that is already declared
    /// there with other members, or the same members in another order (gsim-core#197). The
    /// same members in the same order are the same type and are not an error. Boxed because it
    /// carries both member lists.
    SubsystemBusTypeClash(Box<BusTypeClash>),
    /// A `routing.goto`/`routing.from` on a port-kind §10.2 forbids — the acausal conserving
    /// kinds, which must use named nets (§9) instead.
    RoutingKindUnsupported {
        block: String,
        type_name: String,
        kind: String,
    },
    /// A `field=` reference landed on an endpoint that drives nothing — typically a peer
    /// block's *input* port, reached by chaining one consumer to another instead of fanning
    /// out from the driver's output.
    ///
    /// Fatal on purpose. This used to fall back to the peer block's own name, which almost
    /// always names a block that really exists, so the netlist loaded and the engine
    /// simulated a different circuit than the one drawn, with no diagnostic anywhere.
    RefNotAnOutput {
        block: String,
        port: String,
        peer_block: String,
        peer_port: String,
    },
    /// Two document objects compile to one netlist name.
    ///
    /// Possible because [`spec::element_name`] prefixes the device letter only onto an id that
    /// does not already start with it, so blocks `load` and `Rload` both become element `Rload`
    /// — and because a name is the *only* handle everything downstream has on a device: a
    /// rating on the device line, a `kind=rule` card's `target=`, a `kind=measure`, a
    /// controlling branch, a front end mapping an event back to the symbol the user drew. A
    /// name that means two devices means none of those can be resolved. See [`provenance`].
    ///
    /// Boxed because it carries five names and `CompileError` is returned by every function in
    /// this module — clippy's `result_large_err` is right that the common path should not pay
    /// for the rare one.
    DuplicateName(Box<NameCollision>),
    /// Two distinct nets would be emitted under one node name, merging them.
    ///
    /// Worse than [`Self::DuplicateName`]: two separate nodes become one node, which is a short
    /// circuit nobody drew, and the solved numbers are then wrong rather than merely
    /// unattributable. Reachable because three sources share one net namespace — a `.SUBCKT`
    /// boundary port, a user's `wire.net`, and the generated `n_<block>_<port>` — and because
    /// [`nets`]'s own sanitisation is lossy: every non-alphanumeric character becomes `_`, so
    /// `V-OUT` and `V_OUT` are one name.
    DuplicateNet(Box<NetCollision>),
    /// A `routing.bus_*` block naming a bus type the document does not declare at model level
    /// — `docs/decisions/0011-the-bus-type.md`'s answer 4, enforced.
    ///
    /// Fatal, and reported on the block rather than on whatever reads the bundle: a bus type is
    /// *declared*, never inferred from what is wired into a creator, so a name with no
    /// declaration behind it is a mistake with one place to fix it. `declared` carries the
    /// names the document does declare, which is the list a front end offers in its place.
    UnknownBusType {
        block: String,
        bus_type: String,
        declared: Vec<String>,
    },
    /// A declared bus type a bundle cannot be resolved against: no members, a blank member
    /// name, or one member name twice.
    ///
    /// The duplicate is the case worth naming. Selection is by name (answer 1), so two members
    /// called `i_a` would make the first win and the second unreachable — a member a user wired
    /// a driver into and that nothing can read, with nothing on screen to say so.
    ///
    /// Every declaration is checked, whether or not a block uses it (owner's decision,
    /// gsim-core#230), right after flattening and beside [`Self::BusTypeDeclaredTwice`]. The
    /// error names the type. `blocks` are the bus blocks that refer to it, in sheet order, so an
    /// editor has something to outline (a declaration has no position of its own); empty when
    /// nothing uses it.
    InvalidBusType {
        blocks: Vec<String>,
        bus_type: String,
        reason: String,
    },
    /// One bus type name declared twice in `model.bus_types` (gsim-core#228).
    ///
    /// A bus type is a name and an ordered member list (decision 0011 §1), and a bus block
    /// reads it by name, so two declarations of one name are two answers to one question:
    /// which one a creator and a selector resolve to would depend on lookup order. Refused
    /// even when the member lists agree, because the next edit to one of them makes them
    /// disagree with nothing on screen to say so.
    ///
    /// `ModelBuilder::declare_bus_type` already refuses a second declaration
    /// (`BuilderError::DuplicateBusType`, #163); a document written by hand or by another tool
    /// never passes through the builder, which is how this compiled silently. The same code,
    /// `duplicate-bus-type`, at stage `compile`. A grouped subsystem repeating a sheet's type
    /// with the same members is not this: hoisting keeps one declaration (#197), and other
    /// members are [`Self::SubsystemBusTypeClash`].
    BusTypeDeclaredTwice {
        name: String,
        first_members: Vec<String>,
        second_members: Vec<String>,
    },
    /// A selector naming a member the declared type does not list, or an assignment assigning
    /// to one.
    ///
    /// Refused rather than created. An assignment "never fabricates a member and never invents
    /// a default" (0011's answer 3): if assigning an undeclared name added it to the bundle,
    /// the bundle's membership would depend on which blocks happened to be on the sheet, which
    /// is the inference answer 4 rules out — one level down.
    ///
    /// Boxed for the reason [`Self::DuplicateName`] is: it carries four names and the declared
    /// list, and every `Result` in this module would otherwise pay for the rarest variant
    /// (`clippy::result_large_err`).
    UnknownBusMember(Box<UnknownMember>),
    /// The bundle reaching a bus block was built against a different declared type.
    ///
    /// Two sheets' worth of members under one wire is not a conversion this crate can perform:
    /// the two types may share no member at all, and a member that happens to be in both is
    /// still a different author's statement. Refused where the mismatch is, naming both blocks.
    BusTypeMismatch {
        block: String,
        bus_type: String,
        source_block: String,
        source_bus_type: String,
    },
    /// A bundle port driven by something that produces no bundle — a plain signal source, a
    /// selector's own member output, any ordinary block.
    ///
    /// Fatal rather than resolved as a one-member bundle. A bundle is the declared type's whole
    /// member list; taking whatever happened to be wired in as its contents is exactly the
    /// inference 0011's answer 4 rules out.
    NotABusSource {
        block: String,
        port: String,
        source_block: String,
        source_type: String,
    },
    /// A bundle that is (transitively) assigned from itself — a `routing.bus_assignment` whose
    /// own output reaches its bundle input, so the member it passes through has no origin.
    ///
    /// [`Self::CyclicFromTag`]'s sibling, and refused for the same reason: a connection that
    /// closes a loop with nothing in it has no value to carry, and following it is how a
    /// compiler hangs instead of reporting.
    CyclicBus {
        block: String,
        member: String,
    },
    /// A rating on a block the engine would refuse it on, or one that is not a limit at all.
    ///
    /// Caught here rather than left to the engine on purpose: a rating is written in the
    /// editor's inspector, and the moment to say "a coupling has no current of its own to limit"
    /// is while that inspector is open, not after a run the user started and waited for. The
    /// checks and their wording follow the engine's own (`general-simulator-cli/src/rules.rs`
    /// `ratings_of`), because disagreeing with it would be worse than not checking: a document
    /// this crate accepted and the engine then rejected is a drift the user pays for.
    BadRating {
        block: String,
        field: String,
        reason: String,
    },
}

/// A document asking for a value of a parameter this engine retired — see
/// [`CompileError::RetiredParam`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetiredValue {
    /// The block that sets it, as the document names it.
    pub block: String,
    /// The block's own `type`, which is what the retirement is declared against — and which
    /// `docs/contract/fixtures/compile-retired-param.json` records as part of the diagnostic,
    /// so it is carried here rather than recovered from the message.
    pub type_name: String,
    /// The retired parameter's name.
    pub param: String,
    /// The value the document asks for, rendered.
    pub value: String,
    /// The values this engine does implement.
    pub supported: Vec<String>,
}

/// One bus type name declared by two owners with different members — see
/// [`CompileError::SubsystemBusTypeClash`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusTypeClash {
    /// The bus type name both declare.
    pub name: String,
    /// The owner whose declaration was seen first: a subsystem block's id, or `<top level>`.
    pub first: String,
    /// The members `first` declares, in declared order.
    pub first_members: Vec<String>,
    /// The subsystem block whose body declares it again.
    pub second: String,
    /// The members `second` declares, in declared order.
    pub second_members: Vec<String>,
}

/// A bus member a declared type does not list — see [`CompileError::UnknownBusMember`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownMember {
    /// The block that names it, as the document names the block.
    pub block: String,
    /// Which list it was written in: `select` on a selector, `assign` on an assignment.
    pub param: String,
    /// The name that is not a member.
    pub member: String,
    /// The declared type it was looked for in.
    pub bus_type: String,
    /// What that type does declare, in declared order — the list a front end offers instead.
    pub declared: Vec<String>,
}

/// What is wrong with a gate drive — see [`CompileError::GateDrive`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateProblem {
    /// Nothing on the gate net drives it.
    NoDriver,
    /// Two drivers on one gate net, each as `block.port`.
    TwoDrivers { first: String, second: String },
    /// A component the ideal switch has no gate model for sits on the gate net: a gate
    /// resistor, a capacitor, a subcircuit terminal.
    Unrepresentable {
        block: String,
        port: String,
        type_name: String,
    },
    /// A current source drives the gate. With no gate capacitance its voltage is undefined.
    CurrentSource { block: String },
    /// A `source.voltage.signal` has its `n` on the gate, so it would drive the gate negative.
    Reversed { source: String },
    /// The driving source's `n` is not on the device's reference terminal, so the voltage it
    /// sets is not the gate-to-source voltage the switch compares with `v_gs_th`.
    WrongReference {
        source: String,
        source_net: String,
        reference_net: String,
    },
    /// The gate is wired to the reference net, so it can never turn on.
    TiedToReference,
    /// A signal output is wired straight to the gate, as `block.port`.
    SignalWired { peer: String },
}

/// Which two nets claimed one node name — see [`CompileError::DuplicateNet`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetCollision {
    /// The node name both would be emitted as.
    pub name: String,
    /// `block.port` of every drawn port on the first net. A net has no id of its own, so its
    /// ports are the only thing a reader can look for on the sheet.
    pub first: Vec<String>,
    pub second: Vec<String>,
}

/// Which two document objects claimed one netlist name — see [`CompileError::DuplicateName`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameCollision {
    /// The netlist name both produced.
    pub name: String,
    /// Dotted block path of the object that claimed it first.
    pub first: String,
    /// What that object is, in words: `an element card`, `a kind= card`, `an X card`, ...
    pub first_role: String,
    /// Dotted block path of the object that collided with it.
    pub second: String,
    pub second_role: String,
    /// The `.SUBCKT` name whose body both sit in, or `None` at the top level.
    pub def: Option<String>,
}

impl std::fmt::Display for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CompileError::MeasuresANetNothingStampsInto { block, port, net } => write!(
                f,
                "block '{block}' measures net '{net}' through its '{port}' port, but no device stamps into that net -- there is no node there for the solver to report, so the measurement would quietly read the reference rail instead"
            ),
            CompileError::Sig2PhysDrivesANode {
                converter,
                net,
                block,
                port,
            } => write!(
                f,
                "converter '{converter}' is wired into net '{net}', which '{block}.{port}' stamps into -- but a sig2phys drives nothing it is wired to, it is read by name, so that net would have no driver and the solver would quietly report it as 0 V"
            ),
            CompileError::GateDrive {
                switch,
                net,
                problem,
            } => match problem.as_ref() {
                GateProblem::NoDriver => write!(
                    f,
                    "the gate of '{switch}' is on net '{net}', and nothing on that net drives it"
                ),
                GateProblem::TwoDrivers { first, second } => write!(
                    f,
                    "the gate of '{switch}' is driven twice, by '{first}' and by '{second}', on net '{net}' -- an ideal switch reads one gate voltage"
                ),
                GateProblem::Unrepresentable {
                    block,
                    port,
                    type_name,
                } => write!(
                    f,
                    "'{block}.{port}' ({type_name}) is on the gate net '{net}' of '{switch}', but the ideal switch has no gate model -- no gate capacitance, no gate resistance -- so it reads only a voltage source wired straight across its gate and source, and anything else on the gate would be simulated as absent"
                ),
                GateProblem::CurrentSource { block } => write!(
                    f,
                    "current source '{block}' drives the gate of '{switch}', but the ideal switch has no gate capacitance, so a current into its gate sets no gate voltage"
                ),
                GateProblem::Reversed { source } => write!(
                    f,
                    "'{source}' has its n terminal on the gate of '{switch}', so it would drive the gate below the source terminal"
                ),
                GateProblem::WrongReference {
                    source,
                    source_net,
                    reference_net,
                } => write!(
                    f,
                    "'{source}' drives the gate of '{switch}' against net '{source_net}', but the switch compares its gate with its own source terminal, on net '{reference_net}', so the voltage it reads would not be the one drawn"
                ),
                GateProblem::TiedToReference => write!(
                    f,
                    "the gate of '{switch}' is wired to the reference net, so it can never turn on"
                ),
                GateProblem::SignalWired { peer } => write!(
                    f,
                    "signal '{peer}' is wired straight to the gate of '{switch}', but a gate is an electrical terminal: a signal enters the circuit only through a source"
                ),
            },
            CompileError::ConflictingMeasurementPoint {
                block,
                port,
                param,
                wired_net,
                param_value,
            } => write!(
                f,
                "block '{block}' says where to measure twice: its '{port}' port is wired to net '{wired_net}' and its '{param}' parameter says '{param_value}'"
            ),
            CompileError::UnknownType { block, type_name } => write!(
                f,
                "block '{block}' has type '{type_name}', which no netlist emitter knows"
            ),
            CompileError::UnderivableDefine {
                define,
                param,
                reason,
                ..
            } => write!(
                f,
                "define '{define}' is built from model parameter '{param}', and that parameter is {reason}. Refusing to build rather than guess: a block compiled without this define would disagree with the circuit it is wired into, and the run would report a confident wrong answer"
            ),
            CompileError::BadCodeBuild { at, reason } => {
                write!(f, "this sheet's build plan: {at} {reason}")
            }
            CompileError::BadParams(e) => write!(f, "{e}"),
            CompileError::BadPromotion(e) => write!(f, "{e}"),
            CompileError::BadInitialCondition(e) => write!(f, "{e}"),
            CompileError::BadMeasurement {
                index,
                name,
                reason,
            } => match name {
                Some(name) => write!(f, "measurement '{name}' {reason}"),
                None => write!(f, "simulation.measurements[{index}] {reason}"),
            },
            CompileError::BadRule {
                index,
                name,
                reason,
            } => match name {
                Some(name) => write!(f, "rule '{name}' {reason}"),
                None if reason.starts_with("simulation.rules") => write!(f, "{reason}"),
                None => write!(f, "simulation.rules[{index}] {reason}"),
            },
            CompileError::UnknownMeasuredSignal {
                measurement,
                field,
                signal,
                ..
            } => write!(
                f,
                "measurement '{measurement}' reads '{signal}' in its '{field}', which this netlist \
                 does not produce, so the engine would find nothing to measure"
            ),
            CompileError::BadRating {
                block,
                field,
                reason,
            } => write!(f, "block '{block}': rating '{field}': {reason}"),
            CompileError::UnknownTarget(t) => {
                write!(f, "unknown netlist target '{t}' (known: general-simulator)")
            }
            CompileError::FloatingPort { block, port } => write!(
                f,
                "port '{block}.{port}' needs a node but no physical-network wire reaches it"
            ),
            CompileError::UnconnectedRef { block, port } => write!(
                f,
                "port '{block}.{port}' must reference another block's output, but nothing is wired to it"
            ),
            CompileError::MissingParam { block, param } => {
                write!(f, "block '{block}' is missing required parameter '{param}'")
            }
            CompileError::UnknownSubcktDef { block, def_ref } => write!(
                f,
                "block '{block}' instantiates SubcktDef '{def_ref}', which is not in this model"
            ),
            CompileError::UnconnectedSubcktPort { block, port } => write!(
                f,
                "subckt instance '{block}' has nothing wired to its port '{port}' -- an X card's connections are positional and cannot have a hole"
            ),
            CompileError::PidIntegralTimeZero { block } => write!(
                f,
                "block '{block}' is an ideal-form PID with integral time 'ti' = 0, which is an infinite integral gain (ki = kp/ti), not \"no integral action\""
            ),
            CompileError::BadSampleOffset {
                block,
                rule,
                offset,
                period,
            } => match (*rule, period) {
                ("variable", _) => write!(
                    f,
                    "block '{block}': ts=variable is exclusive with 'freq'/'to' (the block computes its own schedule; there's no fixed period/offset to combine it with)"
                ),
                // The numbers as the engine prints them: parsed, then `f64`'s own `Display`.
                ("out-of-range", Some(period)) => {
                    let engine = |text: &str| {
                        crate::measurements::text::parse_number(text)
                            .map_or_else(|| text.to_string(), |v| v.to_string())
                    };
                    write!(
                        f,
                        "block '{block}': 'to' ({}) must satisfy 0 <= to < ts ({})",
                        engine(offset),
                        engine(period)
                    )
                }
                _ => write!(
                    f,
                    "block '{block}': 'to' requires 'ts' or 'freq' (a phase offset has nothing to offset without a period)"
                ),
            },
            CompileError::PidGainNotANumber {
                block,
                param,
                value,
            } => write!(
                f,
                "block '{block}' is an ideal-form PID whose '{param}' is '{value}', which is not a number -- the ideal form is translated to the parallel gains (ki = kp/ti, kd = kp*td) when the netlist is written, so its gains must be plain numbers"
            ),
            CompileError::RetiredParam(r) => write!(
                f,
                "block '{}' sets '{}' to '{}', which this engine does not implement -- it supports {} ({} is no longer offered, and a value it cannot honour is refused rather than compiled into the other one)",
                r.block,
                r.param,
                r.value,
                r.supported
                    .iter()
                    .map(|s| format!("'{s}'"))
                    .collect::<Vec<_>>()
                    .join(" or "),
                r.param
            ),
            CompileError::UndeclaredSubcktParam {
                block,
                def,
                param,
                declared,
            } => write!(
                f,
                "subckt instance '{block}' sets parameter '{param}', which '{def}' does not declare ({})",
                if declared.is_empty() {
                    "it declares no parameters".to_string()
                } else {
                    format!("it declares {}", declared.join(", "))
                }
            ),
            CompileError::UnknownVariant {
                block,
                param,
                value,
            } => write!(
                f,
                "block '{block}' parameter '{param}' value '{value}' maps to no netlist kind= string"
            ),
            CompileError::VectorOutputPort {
                block,
                port,
                type_name,
            } => write!(
                f,
                "port '{block}.{port}' cannot be referenced: '{type_name}' emits one vector-valued signal under the block's own name, so only its first output port is addressable in netlist text"
            ),
            CompileError::IndexedRefArity {
                block,
                field,
                expected,
                connected,
            } => write!(
                f,
                "block '{block}' needs {expected} driver(s) for its '{field}=' list but only {connected} of its indexed ports are wired -- a positional list cannot have a hole"
            ),
            CompileError::UnresolvedFromTag { block, tag } => write!(
                f,
                "Unresolved From tag \"{tag}\" on block '{block}': no routing.goto in this scope broadcasts it on the same port-kind"
            ),
            CompileError::AmbiguousFromTag {
                block,
                tag,
                candidates,
            } => write!(
                f,
                "Ambiguous From tag \"{tag}\" on block '{block}': {} routing.goto blocks broadcast it ({})",
                candidates.len(),
                candidates.join(", ")
            ),
            CompileError::CyclicFromTag { block, tag } => write!(
                f,
                "From tag \"{tag}\" on block '{block}' resolves to a routing.goto that this same From drives -- an implicit connection cannot close a loop with no block in it"
            ),
            CompileError::SubsystemDuplicateId { id, first, second } => write!(
                f,
                "id '{id}' is used both in {first} and in {second} -- ids must be unique across every level of a sheet (§11.4), because flattening a virtual subsystem puts all levels in one list and a wire naming '{id}' would be ambiguous"
            ),
            CompileError::SubsystemWireCrossesBoundary {
                wire,
                block,
                wire_in,
                block_in,
            } => write!(
                f,
                "wire '{wire}' in {wire_in} connects to block '{block}', which is in {block_in} -- a wire may only connect blocks at its own level, and only a subsystem's ports cross its boundary (§11.3)"
            ),
            CompileError::UnknownPort {
                block,
                r#type,
                port,
                declared,
            } => write!(
                f,
                "a wire lands on port '{port}' of block '{block}', which its type '{type}' does not declare (declared: {})",
                declared.join(", ")
            ),
            CompileError::SubcktInstanceUnknownPort {
                block,
                definition,
                port,
                declared,
            } => write!(
                f,
                "a wire lands on port '{port}' of subcircuit instance '{block}', which its definition '{definition}' does not declare (declared: {})",
                declared.join(", ")
            ),
            CompileError::SubsystemUnknownPort { block, port } => write!(
                f,
                "a wire lands on port '{port}' of virtual subsystem '{block}', which its subsystem.ports does not declare"
            ),
            CompileError::SubsystemBoundaryMissing {
                block,
                port,
                boundary_block,
            } => write!(
                f,
                "port '{port}' of virtual subsystem '{block}' names boundary block '{boundary_block}', which is not a hierarchy.inport or hierarchy.outport inside its body -- there is nothing to connect the parent's wires to"
            ),
            CompileError::SubsystemUnsupportedContent { block, key } => write!(
                f,
                "virtual subsystem '{block}' has a '{key}' in its body that is not a valid '{key}', so it cannot be hoisted to the sheet"
            ),
            CompileError::SubsystemParamClash {
                block,
                name,
                first,
                second,
            } => write!(
                f,
                "virtual subsystem '{block}' declares '{name}' twice, in its '{first}' and in its '{second}' -- a name has one declaration per group"
            ),
            CompileError::SubsystemBadParam {
                block,
                name,
                reason,
            } => write!(
                f,
                "virtual subsystem '{block}' parameter '{name}': {reason}"
            ),
            CompileError::SubsystemSubcktDefClash { id, first, second } => write!(
                f,
                "subcircuit definition '{id}' is declared both in {first} and in {second} -- a group's definitions join the sheet's, and nothing is renamed"
            ),
            CompileError::SubsystemCodeBuildClash { id, first, second } => write!(
                f,
                "build step '{id}' is declared both in {first} and in {second} -- a group's build steps join the sheet's, and nothing is renamed"
            ),
            CompileError::SubsystemBusTypeClash(c) => {
                let owner = |o: &str| {
                    if o == hierarchy::TOP {
                        o.to_string()
                    } else {
                        format!("'{o}'")
                    }
                };
                write!(
                    f,
                    "bus type '{}' is declared with members [{}] in {} and with members [{}] in {} -- a group's bus types join the sheet's, one name is one type, and nothing is renamed",
                    c.name,
                    c.first_members.join(", "),
                    owner(&c.first),
                    c.second_members.join(", "),
                    owner(&c.second)
                )
            }
            CompileError::RoutingKindUnsupported {
                block,
                type_name,
                kind,
            } => write!(
                f,
                "block '{block}' is a '{type_name}' on port-kind '{kind}', which cannot be routed by tag: an acausal kind is connected through a named net (docs/specs/gsim-sch-format.md §10.2)"
            ),
            CompileError::RefNotAnOutput {
                block,
                port,
                peer_block,
                peer_port,
            } => write!(
                f,
                "port '{block}.{port}' must reference a block output, but the wire on it lands on '{peer_block}.{peer_port}', which drives nothing"
            ),
            CompileError::UnknownBusType {
                block,
                bus_type,
                declared,
            } => write!(
                f,
                "block '{block}' {} -- a bus type is declared once at document level (model.bus_types) and referred to by name, never inferred from what is wired into the creator. This document declares {}",
                if bus_type.is_empty() {
                    "names no bus type".to_string()
                } else {
                    format!("names bus type '{bus_type}', which this document does not declare")
                },
                if declared.is_empty() {
                    "none".to_string()
                } else {
                    declared
                        .iter()
                        .map(|name| format!("'{name}'"))
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            ),
            CompileError::BusTypeDeclaredTwice {
                name,
                first_members,
                second_members,
            } => write!(
                f,
                "bus type '{name}' is declared twice in this sheet, with members [{}] and [{}] -- a bus block reads its type by name, so one name has one declaration",
                first_members.join(", "),
                second_members.join(", ")
            ),
            CompileError::InvalidBusType {
                blocks,
                bus_type,
                reason,
            } => match blocks.as_slice() {
                [] => write!(f, "bus type '{bus_type}' {reason}, and no block uses it"),
                [one] => write!(f, "bus type '{bus_type}', used by block '{one}', {reason}"),
                many => write!(
                    f,
                    "bus type '{bus_type}', used by blocks '{}', {reason}",
                    many.join("', '")
                ),
            },
            CompileError::UnknownBusMember(m) => write!(
                f,
                "block '{}' {} '{}' in its '{}' list, which bus type '{}' does not declare (it declares {}) -- a bus block names members, so a name with no member behind it is refused rather than added to the bundle",
                m.block,
                if m.param == "assign" {
                    "assigns to"
                } else {
                    "selects"
                },
                m.member,
                m.param,
                m.bus_type,
                m.declared
                    .iter()
                    .map(|name| format!("'{name}'"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            CompileError::BusTypeMismatch {
                block,
                bus_type,
                source_block,
                source_bus_type,
            } => write!(
                f,
                "block '{block}' reads bus type '{bus_type}', but the bundle wired into it comes from '{source_block}', which carries bus type '{source_bus_type}' -- two declared types are two different member lists"
            ),
            CompileError::NotABusSource {
                block,
                port,
                source_block,
                source_type,
            } => write!(
                f,
                "port '{block}.{port}' needs a bundle, but it is driven by '{source_block}', a '{source_type}', which drives a plain signal -- a bundle comes from a routing.bus_creator or a routing.bus_assignment and from nothing else"
            ),
            CompileError::CyclicBus { block, member } => write!(
                f,
                "block '{block}' reads member '{member}' of a bundle that is assigned from itself -- a routing.bus_assignment passes a member through from the bundle wired into it, so a loop leaves that member with no origin at all"
            ),
            CompileError::DuplicateName(collision) => {
                let NameCollision {
                    name,
                    first,
                    first_role,
                    second,
                    second_role,
                    def,
                } = collision.as_ref();
                let where_ = match def {
                    Some(def) => format!(" inside .subckt '{def}'"),
                    None => String::new(),
                };
                write!(
                    f,
                    "netlist name '{name}'{where_} is claimed twice: by '{first}' as {first_role}, and by '{second}' as {second_role} -- a netlist name identifies exactly one device, so a rating, a rule, a measurement or a schematic highlight on '{name}' would be ambiguous (note that a block id is prefixed with its device letter only when it does not already start with it, so 'load' and 'Rload' both compile to 'Rload')"
                )
            }
            CompileError::DuplicateNet(collision) => {
                let NetCollision {
                    name,
                    first,
                    second,
                } = collision.as_ref();
                write!(
                    f,
                    "node name '{name}' is claimed by two separate nets -- one reaching {}, the other reaching {} -- so they would be emitted as one node and shorted together",
                    first.join(", "),
                    second.join(", ")
                )
            }
        }
    }
}

impl CompileError {
    /// What to do about it, when there is one thing to say (gsim-core#162). The L4 record's
    /// `hint`; [`Display`](std::fmt::Display) is what happened and nothing else, so a front end
    /// can show the two apart without splitting a sentence.
    ///
    /// Since #249 every code has one: the hint is the code's template in
    /// [`crate::diagnostic::HINTS`], rendered from the record's fields, so this is the record's
    /// `hint` and nothing else.
    pub fn hint(&self) -> Option<String> {
        crate::diagnostic::Diagnostic::from_compile_error(self).hint
    }
}

impl std::error::Error for CompileError {}

/// A compiled netlist plus anything the compiler decided heuristically.
#[derive(Debug, Clone, Default)]
pub struct CompileOutput {
    pub netlist: String,
    /// Info-level decisions worth surfacing — notably `docs/specs/gsim-sch-format.md` §9's
    /// "if no `is_reference` net is declared ... the compiler selects one heuristically and
    /// emits an info-level note".
    pub notes: Vec<String>,
    /// Which drawn object every emitted name came from — see [`provenance`]. The compiler chose
    /// these names, so the compiler is the only honest source of the map back; a consumer that
    /// re-derives it from the block ids gets the wrong answer whenever two ids differ only by a
    /// device-letter prefix.
    pub provenance: Provenance,
    /// How this sheet's code blocks are built, resolved against the same `model.params` this
    /// netlist was generated from — see [`code_build`] and `docs/decisions/0009`. `None` when
    /// the document carries no plan, which is every document written before that record.
    ///
    /// A field of this struct rather than a separate call on purpose: it is what makes "the
    /// `-D` and the element card carry the same number" true by construction instead of by
    /// review.
    pub code_build: Option<ResolvedCodeBuild>,
    /// `model.params`, resolved — `.gsim_sch` §5.2 evaluated, references followed, in a form a
    /// consumer can read numbers out of.
    ///
    /// Emitted for the same reason [`Provenance`] is: a front end that wants to show a
    /// parameter's resolved value must not compute it, because a second implementation of §5.2
    /// is how the inspector came to show a confident `14` beside a field that could not compile
    /// (`omni-schematics#199`).
    pub params: BTreeMap<String, serde_json::Value>,
    /// What every **block** parameter resolved to, keyed by block id and then by parameter
    /// name (#106).
    ///
    /// [`Self::params`] is the model table, which is a different question. A sheet whose
    /// `rload.R` is written `"{3 + 4}"` emits `rload n_cout_p 0 7`, and until this field
    /// existed that `7` was in the deck and nowhere a front end could read it — so the
    /// inspector's resolved-value readout had to evaluate §5.2 itself, which is exactly the
    /// second implementation `omni-schematics#199` was caused by and `#94` set out to remove.
    ///
    /// Taken from the same substituted model the netlist is emitted from, so a value here and
    /// the number on the card cannot disagree; that is the point of reporting it rather than
    /// offering a way to compute it.
    ///
    /// **Only the top-level sheet's blocks.** A `.subckt` definition's body is deliberately
    /// absent: a reference to one of the definition's own declared parameters is bound by the
    /// instance at expansion (`general-mna#63`), so a body parameter has one resolved value
    /// *per instance* and no single value this map could honestly carry.
    pub block_params: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
}

/// A netlist backend. One implementation per simulator dialect; the pipeline above
/// (net resolution, output naming) is shared by all of them.
pub trait NetlistTarget {
    fn name(&self) -> &'static str;
    fn emit(&self, ctx: &CompileContext<'_>) -> Result<CompileOutput, CompileError>;
}

/// What every block's output(s) are called in emitted netlist text.
///
/// Rule (a), confirmed against `general-mna/src/block_graph.rs`'s own `output_names`
/// documentation: **a bare block-name reference means that block's *first* declared output**,
/// so `output_names[0]` aliases the block's own name. Outputs beyond the first need their own
/// name, taken from the block's own `outputs=` parameter where its type declares one
/// (`cscript`/`octfunc`/`pyfunc`/`pspwm`/...), else from that family's documented default —
/// for `pspwm` that default is `[name, "{name}_comp"]`, read straight out of `system_builder.rs`.
///
/// **Index 0 is not nameable.** The rule above is not a convention this compiler could choose
/// to break: the engine registers a multi-output block's first output under the block's own
/// card name and reads only `outputs[1..]` from the emitted list. Honouring a user-declared
/// `outputs[0]` put a name in the netlist that the engine never registers, so the run died
/// with `UnknownBlockInput(<that name>)` — verified by running one. `Outputs::record`
/// therefore pins index 0 to the card name and records a note saying so.
#[derive(Debug, Default, Clone)]
pub struct Outputs {
    by_port: BTreeMap<(String, String), String>,
}

impl Outputs {
    fn record(&mut self, block: &Block, spec: &TypeSpec, notes: &mut Vec<String>) {
        let declared: Option<Vec<String>> = block.params.get("outputs").and_then(|v| match v {
            serde_json::Value::Array(items) => {
                Some(items.iter().map(spec::render_value).collect::<Vec<_>>())
            }
            serde_json::Value::String(s) => {
                Some(s.split(',').map(|p| p.trim().to_string()).collect())
            }
            _ => None,
        });
        let card = spec::card_name(&block.id, spec);
        // Index 0 is not the user's to name. The engine registers a multi-output block's
        // first output under the block's own card name and only reads `outputs[1..]` from the
        // list, so honouring a declared `outputs[0]` emitted a name nothing ever registers and
        // every consumer of it died with `UnknownBlockInput`. Say so rather than dropping it
        // in silence -- the user wrote that name expecting to use it.
        if let Some(names) = &declared {
            if let Some(first) = names.first() {
                if !first.is_empty() && *first != card && spec.output_port_ids(block).len() > 1 {
                    notes.push(format!(
                        "block '{}': output 0 is always named after the block itself ('{card}'), \
                         so the declared outputs[0] = '{first}' is not emitted -- refer to that \
                         output as '{card}'",
                        block.id
                    ));
                }
            }
        }
        // A sensor's one output is a card of its own, named apart from the block's card: a
        // current sensor's card is its 0 V source (#266).
        if spec.sensor.is_some() {
            for port in spec.output_port_ids(block) {
                let name = spec::sensor_output_name(&block.id, &port);
                self.by_port.insert((block.id.clone(), port), name);
            }
            return;
        }
        for (i, port) in spec.output_port_ids(block).into_iter().enumerate() {
            let name = match &declared {
                // The first output always aliases the block's own (card) name, whatever the
                // block declared.
                _ if i == 0 => card.clone(),
                Some(names) if i < names.len() => names[i].clone(),
                // Family default for a second output, matching general-mna's own. The suffix
                // is the port id, or -- for a family carrying its outputs' declared names in a
                // parameter (`cscript`'s `output_names`) -- that name, so a generated
                // `outputs=` list stays readable. Prefixing the card name keeps every emitted
                // symbol unique even when two blocks declare the same output name.
                _ => format!("{card}_{}", spec.output_suffix(block, i, &port)),
            };
            self.by_port.insert((block.id.clone(), port), name);
        }
    }

    pub fn name_of(&self, block: &str, port: &str) -> Option<&str> {
        self.by_port
            .get(&(block.to_string(), port.to_string()))
            .map(String::as_str)
    }
}

/// One namespace being compiled: the top-level model, or one `SubcktDef` body.
pub struct Scope<'a> {
    pub blocks: &'a [Block],
    pub wires: &'a [Wire],
    pub nets: NetScope,
    pub outputs: Outputs,
    /// The def whose body this is, if any.
    pub def: Option<&'a SubcktDef>,
    /// Goto/From lowering, already resolved: `routing.from` block id -> the endpoint that
    /// *really* drives it (the far end of its matched `routing.goto`'s own `in` wire, chased
    /// through any further `From` hops). Consulted by [`Scope::ref_name`] so a reference landing
    /// on a `From` is rewritten to the real upstream source, leaving neither routing block with
    /// any netlist footprint. See [`routing`].
    pub from_source: BTreeMap<String, Endpoint>,
    /// Bus lowering, already resolved: `(routing.bus_selector id, output port id)` -> the
    /// endpoint that really drives that member of the bundle, chased through every creator,
    /// assignment pass-through and Goto hop in between. Consulted by [`Scope::ref_name`] so a
    /// reference landing on a selector's pin renders the upstream driver's own name, leaving
    /// none of the three bus blocks with any netlist footprint. See [`bus`].
    pub bus_source: bus::BusSources,
    /// Gate lowering, already resolved: gated block id -> the sig2phys name its `ctrl=` takes.
    /// See `resolve_gate_drives`.
    pub gate_drive: BTreeMap<String, String>,
}

impl Scope<'_> {
    pub fn block(&self, id: &str) -> Option<&Block> {
        self.blocks.iter().find(|b| b.id == id)
    }

    /// The blocks a target may emit: every block except the **universal components**, which the
    /// editor owns and this pipeline has already resolved.
    ///
    /// A [`NetlistTarget`] iterates this, not [`Self::blocks`]. The difference is the contract
    /// in [`spec::is_universal`]: a Goto, a ground, a junction, a scope, a `.SUBCKT` boundary
    /// and a bus block are the schematic's own vocabulary rather than any library's devices, so
    /// every target has to support them — and the way this crate guarantees that is by resolving
    /// them into something target-independent first (the [`Self::from_source`] redirect table,
    /// the [`Self::bus_source`] one, the reference net, the merged conductors at a junction) and
    /// then not offering them for emission at all.
    ///
    /// Use [`Self::blocks`] for connectivity work, where a universal component is exactly what
    /// you are looking for. Use this for anything that writes a card.
    ///
    /// An **unknown** type is not filtered out: it is not universal, so it still reaches the
    /// caller and still raises [`CompileError::UnknownType`]. A type this crate has never heard
    /// of must fail loudly, which is the one thing worse than emitting a Goto.
    pub fn emittable(&self) -> impl Iterator<Item = &Block> {
        self.blocks
            .iter()
            .filter(|block| !spec::is_universal(&block.r#type))
    }

    /// The other end of whatever wire lands on `(block, port)`, preferring a wire whose far end
    /// is a *known output* — a `field=` reference names a driver, and a port can legally carry
    /// more than one wire (the chained fan-out convention `examples/h_bridge_3phase.py`
    /// established).
    pub fn peer_of(&self, block: &str, port: &str) -> Option<&Endpoint> {
        let me = Endpoint::new(block, port);
        let mut fallback = None;
        for w in self.wires {
            let peer = if w.from == me {
                &w.to
            } else if w.to == me {
                &w.from
            } else {
                continue;
            };
            if self.outputs.name_of(&peer.block, &peer.port).is_some() {
                return Some(peer);
            }
            fallback.get_or_insert(peer);
        }
        fallback
    }

    /// The endpoint that really drives `(block, port)`: the wire's far end, with Goto/From and
    /// bus lowering already applied.
    pub fn resolved_peer(&self, block: &str, port: &str) -> Result<&Endpoint, CompileError> {
        let peer = self
            .peer_of(block, port)
            .ok_or_else(|| CompileError::UnconnectedRef {
                block: block.to_string(),
                port: port.to_string(),
            })?;
        // Goto/From lowering (§10): a reference that lands on a `routing.from` means the real
        // driver behind that From's matched `routing.goto`. `from_source` is already fully
        // chased, so one substitution is enough and every case after this -- def boundary,
        // vector-output rejection, output naming -- then sees the real source endpoint.
        let peer = self.from_source.get(&peer.block).unwrap_or(peer);
        // Bus lowering ([`bus`]), the same substitution one level more specific: a reference
        // that lands on a `routing.bus_selector`'s pin means the driver of that *member*, so
        // the table is keyed by the pin -- one selector's pins carry different members. Already
        // fully chased too, so one substitution is enough here as well.
        Ok(self
            .bus_source
            .get(&(peer.block.clone(), peer.port.clone()))
            .unwrap_or(peer))
    }

    /// What a `field=` reference on `(block, port)` renders to: the driving block's output
    /// name, or — when the driver is this def's own boundary — the boundary *port* name, which
    /// is what an `X` card substitutes into positionally.
    pub fn ref_name(&self, block: &str, port: &str) -> Result<String, CompileError> {
        let peer = self.resolved_peer(block, port)?;
        if let Some(def) = self.def {
            if peer.block == def.id {
                return Ok(peer.port.clone());
            }
        }
        // A vector-output family has exactly one addressable name; reading any later port
        // would silently mean "the whole vector" instead of "that element".
        if let Some(peer_spec) = self
            .block(&peer.block)
            .and_then(|b| spec::lookup(&b.r#type))
        {
            if peer_spec.vector_output
                && peer_spec.output_ports.first() != Some(&peer.port.as_str())
            {
                return Err(CompileError::VectorOutputPort {
                    block: peer.block.clone(),
                    port: peer.port.clone(),
                    type_name: peer_spec.type_name.to_string(),
                });
            }
        }
        // No silent fallback to the peer block's own name here. That name nearly always
        // exists, so the netlist would load and the engine would simulate a circuit that was
        // never drawn -- see the `RefNotAnOutput` doc comment.
        self.outputs
            .name_of(&peer.block, &peer.port)
            .map(str::to_string)
            .ok_or_else(|| CompileError::RefNotAnOutput {
                block: block.to_string(),
                port: port.to_string(),
                peer_block: peer.block.clone(),
                peer_port: peer.port.clone(),
            })
    }
}

/// Everything a [`NetlistTarget`] needs: the model, and every scope already resolved.
pub struct CompileContext<'a> {
    pub model: &'a Model,
    pub top: Scope<'a>,
    /// Keyed by `SubcktDef::id`.
    pub defs: BTreeMap<String, Scope<'a>>,
    pub notes: Vec<String>,
}

/// Block types that only *name* the reference net rather than emitting anything.
const GROUND_TYPES: &[&str] = &["routing.ground", "physical_electrical.ground"];

/// A block, its ports when they can be decided, and the definition they come from when it is
/// a subcircuit instance.
type Declared<'a> = (&'a Block, Option<Vec<String>>, Option<&'a str>);

/// Refuses the first wire end that names a port its block does not have
/// ([`CompileError::UnknownPort`], gsim-core#201 for ground, #205 for every block;
/// [`CompileError::SubcktInstanceUnknownPort`] on a subcircuit instance, #209).
///
/// "Does not have" is [`library::block_ports`]: the block as configured -- its fidelity tier,
/// its variadic counts, and every port the compiler itself reads. A subcircuit instance has its
/// definition's `ports` instead (#209). A block neither can decide for (a type the library does
/// not describe, a count that is still an expression, an instance of a definition the document
/// does not hold) is not checked. Runs first in [`build_scope`], so an undeclared port is reported
/// before anything that follows from it: `R1.zz` wired in place of `R1.n` is `unknown-port` on
/// `zz`, not `floating-port` on the `n` it left empty.
fn check_ports(blocks: &[Block], wires: &[Wire], model: &Model) -> Result<(), CompileError> {
    let declared: BTreeMap<&str, Declared> = blocks
        .iter()
        .map(|b| {
            let (ports, definition) = match b.subckt_ref.as_deref() {
                // An instance's ports are its definition's, which the library cannot see
                // (#209). A reference to no definition is refused elsewhere, by the emitter.
                Some(def_id) => (
                    model
                        .subckt_defs
                        .iter()
                        .find(|d| d.id == def_id)
                        .map(|d| d.ports.iter().map(|p| p.id.clone()).collect()),
                    Some(def_id),
                ),
                None => (library::block_ports_in(b, model), None),
            };
            (b.id.as_str(), (b, ports, definition))
        })
        .collect();
    for w in wires {
        for ep in [&w.from, &w.to] {
            let Some((block, Some(ports), definition)) = declared.get(ep.block.as_str()) else {
                continue;
            };
            if ports.contains(&ep.port) || vector_element(block, &ep.port) {
                continue;
            }
            return Err(match definition {
                Some(definition) => CompileError::SubcktInstanceUnknownPort {
                    block: block.id.clone(),
                    definition: definition.to_string(),
                    port: ep.port.clone(),
                    declared: ports.clone(),
                },
                None => CompileError::UnknownPort {
                    block: block.id.clone(),
                    r#type: block.r#type.clone(),
                    port: ep.port.clone(),
                    declared: ports.clone(),
                },
            });
        }
    }
    Ok(())
}

/// Whether `port` names a later element of a vector-output block's one output (`out1` on a
/// `control.state_space`).
///
/// Not a port, but not [`CompileError::UnknownPort`] either: the reader's reference to it is
/// refused as [`CompileError::VectorOutputPort`], which says what the port would have meant and
/// why it cannot be addressed. [`check_ports`] leaves it to that refusal.
fn vector_element(block: &Block, port: &str) -> bool {
    let Some(spec) = spec::lookup(&block.r#type).filter(|s| s.vector_output) else {
        return false;
    };
    let Some(first) = spec.output_ports.first() else {
        return false;
    };
    let prefix = first.trim_end_matches(|c: char| c.is_ascii_digit());
    port.strip_prefix(prefix)
        .is_some_and(|i| !i.is_empty() && i.chars().all(|c| c.is_ascii_digit()))
}

/// Every endpoint that is node 0: each wire end on a ground block, and each wire assigned to a
/// `nets[]` entry marked `is_reference`.
///
/// Every wire end on a ground block is at a port it declares by the time this runs, because
/// [`check_ports`] ran first: before gsim-core#201 any port name on a ground was taken as node
/// 0, so `gnd.p` compiled while the editor's port check refused it.
fn reference_endpoints(blocks: &[Block], wires: &[Wire], model: &Model) -> Vec<Endpoint> {
    let mut eps: Vec<Endpoint> = Vec::new();
    for b in blocks {
        if GROUND_TYPES.contains(&b.r#type.as_str()) {
            for w in wires {
                for ep in [&w.from, &w.to] {
                    if ep.block == b.id {
                        eps.push(ep.clone());
                    }
                }
            }
        }
    }
    // A `nets[]` entry marked is_reference, reached through any wire assigned to that net.
    let reference_names: Vec<String> = model
        .nets
        .iter()
        .filter(|n| n.get("is_reference").and_then(|v| v.as_bool()) == Some(true))
        .filter_map(|n| n.get("name").and_then(|v| v.as_str()).map(str::to_string))
        .collect();
    for w in wires {
        if let Some(net) = &w.net {
            if reference_names.iter().any(|n| n == net) {
                eps.push(w.from.clone());
            }
        }
    }
    eps
}

fn build_scope<'a>(
    blocks: &'a [Block],
    wires: &'a [Wire],
    def: Option<&'a SubcktDef>,
    model: &Model,
    parents: &hierarchy::Parents,
    notes: &mut Vec<String>,
) -> Result<Scope<'a>, CompileError> {
    check_ports(blocks, wires, model)?;
    let refs = reference_endpoints(blocks, wires, model);
    let scope_label = def.map(|d| d.id.as_str()).unwrap_or("<top level>");
    if refs.is_empty() && def.is_none() && !wires.is_empty() {
        notes.push(format!(
            "{scope_label}: no reference net declared (no ground block, no nets[] entry with is_reference) -- \
             the largest net was selected as node 0, per docs/specs/gsim-sch-format.md §9"
        ));
    }
    // What the *library* says each endpoint's port carries, for the endpoints where it says
    // something causal. `wire.kind` is §8.4's duplicate of that and can disagree with it; a net
    // invented for a causal connection is a node the target grammar cannot express, and the
    // solver then reports it as a voltage (#80, #77). See `nets::ScopeOptions::causal_endpoints`.
    let causal = causal_endpoints(blocks, wires);
    let mut nets = nets::resolve_scope(
        wires,
        &ScopeOptions {
            reference_endpoints: &refs,
            boundary_block: def.map(|d| d.id.as_str()),
            causal_endpoints: &causal,
        },
    )?;
    if refs.is_empty() && def.is_none() {
        nets = heuristic_reference(wires, &nets, &causal)?;
    }

    let mut outputs = Outputs::default();
    for b in blocks {
        if let Some(spec) = spec::lookup(&b.r#type) {
            outputs.record(b, spec, notes);
        } else if b.subckt_ref.is_none() {
            return Err(CompileError::UnknownType {
                block: b.id.clone(),
                type_name: b.r#type.clone(),
            });
        }
    }
    let mut scope = Scope {
        blocks,
        wires,
        nets,
        outputs,
        def,
        from_source: BTreeMap::new(),
        bus_source: bus::BusSources::new(),
        gate_drive: BTreeMap::new(),
    };
    // Goto/From lowering runs here — after `outputs` (the chase uses `peer_of`, whose
    // driver-preference consults it) and before any target ever calls `ref_name`. Doing it as
    // part of scope construction, rather than inside the emitter, means every `field=` shape
    // (`in=`, `inputs=`, `ctrl=`, `gate=`, an `X` card's positional connections) picks up the
    // substitution for free, and an unresolved tag fails compilation even if nothing reads it.
    scope.from_source = resolve_from_sources(&scope, parents)?;
    // Bus lowering runs *after* Goto/From, because a bundle may legally travel by tag
    // (`signal-bus` is in `routing::ROUTABLE_KINDS`) and the chase follows that hop through
    // `from_source`. Like Goto/From it happens here rather than in an emitter, so every
    // `field=` shape picks the substitution up for free and a bundle nothing can resolve fails
    // compilation whether or not a target would have read it.
    scope.bus_source = bus::resolve_scope(&scope, model)?;
    // Gate lowering reads the nets and the two tables above, and runs before the unstamped-port
    // check so that a converter and a source on one gate are reported as two drivers rather
    // than as a converter on a stamped node.
    scope.gate_drive = resolve_gate_drives(&scope, notes)?;
    refuse_unstamped_ports_that_mean_nothing(&scope, &refs)?;
    Ok(scope)
}

/// The type whose `p` terminal drives a gate (gsim-core#244).
const GATE_SOURCE: &str = "source.voltage.signal";
/// The raw converter a gate still accepts for one release, with a deprecation note.
const DEPRECATED_GATE_DRIVER: &str = "converter.sig2phys";

/// Resolves every gated device's `ctrl=` in a scope (gsim-core#244).
///
/// A gate is a physical-electrical port referenced to the device's low terminal. The one drive
/// the ideal switch can represent is a `source.voltage.signal` with `p` on the gate and `n` on
/// that terminal (on ground when the terminal is), and `ctrl=` then names the source's own
/// companion `<Vs>_u`, so the engine's gate rule is met with no extra block and no lag. Two
/// shapes from before the rule still compile for one release, each with a note: a
/// `converter.sig2phys` wired to the gate, by either kind of wire. A gate wired to its
/// subcircuit's boundary keeps the boundary port's name, as every other reference does.
/// Everything else is a [`CompileError::GateDrive`] saying what to draw instead.
fn resolve_gate_drives(
    scope: &Scope<'_>,
    notes: &mut Vec<String>,
) -> Result<BTreeMap<String, String>, CompileError> {
    let mut drives = BTreeMap::new();
    for block in scope.blocks {
        let Some((port, reference)) = spec::lookup(&block.r#type).and_then(spec::gate_drive) else {
            continue;
        };
        let here = Endpoint::new(&block.id, port);
        let name = match scope.nets.net_of(&here) {
            Some(net) => gate_on_a_net(scope, block, port, reference, net, notes)?,
            None => gate_by_reference(scope, block, port, notes)?,
        };
        drives.insert(block.id.clone(), name);
    }
    Ok(drives)
}

fn deprecated_gate_note(switch: &str, converter: &str, port: &str, reference: &str) -> String {
    format!(
        "block '{switch}': its gate is driven by converter.sig2phys '{converter}', which is \
         deprecated and will be refused in the next release -- draw a source.voltage.signal \
         with its p on '{switch}.{port}' and its n on '{switch}.{reference}', and wire the signal \
         '{converter}' reads to its 'u' input"
    )
}

/// A gate on no net: wired, if at all, by a signal wire.
fn gate_by_reference(
    scope: &Scope<'_>,
    block: &Block,
    port: &str,
    notes: &mut Vec<String>,
) -> Result<String, CompileError> {
    let peer = scope.resolved_peer(&block.id, port)?;
    if scope.def.is_some_and(|def| def.id == peer.block) {
        return scope.ref_name(&block.id, port);
    }
    let peer_type = scope.block(&peer.block).map(|b| b.r#type.as_str());
    if peer_type == Some(DEPRECATED_GATE_DRIVER) {
        let reference = spec::lookup(&block.r#type)
            .and_then(spec::gate_drive)
            .map(|(_, reference)| reference)
            .unwrap_or("s");
        notes.push(deprecated_gate_note(
            &block.id,
            &peer.block,
            port,
            reference,
        ));
        return scope.ref_name(&block.id, port);
    }
    Err(CompileError::GateDrive {
        switch: block.id.clone(),
        net: String::new(),
        problem: Box::new(GateProblem::SignalWired {
            peer: format!("{}.{}", peer.block, peer.port),
        }),
    })
}

/// A gate on a net: read what else is on it.
fn gate_on_a_net(
    scope: &Scope<'_>,
    block: &Block,
    port: &str,
    reference: &str,
    net: &str,
    notes: &mut Vec<String>,
) -> Result<String, CompileError> {
    let refuse = |problem| CompileError::GateDrive {
        switch: block.id.clone(),
        net: net.to_string(),
        problem: Box::new(problem),
    };
    if net == nets::REFERENCE_NET {
        return Err(refuse(GateProblem::TiedToReference));
    }
    let here = Endpoint::new(&block.id, port);
    let mut drivers: Vec<&Endpoint> = Vec::new();
    let mut blockers: Vec<(&Endpoint, &Block)> = Vec::new();
    let mut on_boundary = false;
    for (endpoint, other_net) in scope.nets.entries() {
        if other_net != net || *endpoint == here {
            continue;
        }
        if scope.def.is_some_and(|def| def.id == endpoint.block) {
            on_boundary = true;
            continue;
        }
        let Some(other) = scope.block(&endpoint.block) else {
            continue;
        };
        let other_port = endpoint.port.as_str();
        if other.subckt_ref.is_some() {
            // A subcircuit's terminal is a card position the ideal gate cannot see into.
            blockers.push((endpoint, other));
            continue;
        }
        let Some(other_spec) = spec::lookup(&other.r#type) else {
            continue;
        };
        let is_driver = (other.r#type == GATE_SOURCE && other_port == "p")
            || (other.r#type == DEPRECATED_GATE_DRIVER && other_port == "out");
        if is_driver {
            drivers.push(endpoint);
        } else if spec::gate_drive(other_spec).is_some_and(|(gate, _)| gate == other_port) {
            // Another device's gate on the same drive: each is checked on its own.
        } else if other_spec.node_ports.contains(&other_port) {
            blockers.push((endpoint, other));
        }
        // Anything else stamps nothing: a measurement, a junction.
    }
    if on_boundary {
        // Driven from outside this definition: the reference resolves to the boundary port.
        return scope.ref_name(&block.id, port);
    }
    if let Some((endpoint, other)) = blockers.first() {
        let problem = if other.r#type == GATE_SOURCE {
            GateProblem::Reversed {
                source: other.id.clone(),
            }
        } else if other.r#type.starts_with("source.current") {
            GateProblem::CurrentSource {
                block: other.id.clone(),
            }
        } else {
            GateProblem::Unrepresentable {
                block: other.id.clone(),
                port: endpoint.port.clone(),
                type_name: other.r#type.clone(),
            }
        };
        return Err(refuse(problem));
    }
    let driver = match drivers.as_slice() {
        [] => return Err(refuse(GateProblem::NoDriver)),
        [one] => *one,
        [first, second, ..] => {
            return Err(refuse(GateProblem::TwoDrivers {
                first: format!("{}.{}", first.block, first.port),
                second: format!("{}.{}", second.block, second.port),
            }))
        }
    };
    let source = scope
        .block(&driver.block)
        .expect("driver came from this scope");
    if source.r#type == DEPRECATED_GATE_DRIVER {
        notes.push(deprecated_gate_note(&block.id, &source.id, port, reference));
        return scope
            .outputs
            .name_of(&source.id, &driver.port)
            .map(str::to_string)
            .ok_or_else(|| CompileError::RefNotAnOutput {
                block: block.id.clone(),
                port: port.to_string(),
                peer_block: source.id.clone(),
                peer_port: driver.port.clone(),
            });
    }
    let source_net = scope.nets.net_of(&Endpoint::new(&source.id, "n"));
    let reference_net = scope.nets.net_of(&Endpoint::new(&block.id, reference));
    if source_net.is_none() || source_net != reference_net {
        return Err(refuse(GateProblem::WrongReference {
            source: source.id.clone(),
            source_net: source_net.unwrap_or("(unwired)").to_string(),
            reference_net: reference_net.unwrap_or("(unwired)").to_string(),
        }));
    }
    let source_spec = spec::lookup(&source.r#type).expect("the gate source has a spec");
    Ok(spec::signal_driver_name(
        &spec::card_name(&source.id, source_spec),
        "u",
    ))
}

/// How a component uses one of its [`spec::TypeSpec::unstamped_ports`].
///
/// Both shapes are drawn as electrical terminals and stamp nothing, and each has an opposite
/// failure: a driver must not share a net with a real terminal (#90), and a measurement must
/// not sit on a net without one (#144). Which a port is, is read off the spec — a field that
/// resolves the net reads it, an output port is driven by name — rather than from the component
/// name, which is what the first version of #90's check matched on.
enum UnstampedUse {
    /// A field carries the net this port sits on, e.g. `node=<net>`.
    ReadsTheNet,
    /// Whatever this drives names the block instead, e.g. a switch's `ctrl=`.
    DrivenByName,
}

fn unstamped_use(spec: &spec::TypeSpec, port: &str) -> Option<UnstampedUse> {
    let reads_the_net = spec
        .kind
        .as_ref()
        .map(|kind| kind.fields)
        .unwrap_or(&[])
        .iter()
        .any(|field| matches!(field, spec::FieldSpec::NetOrParam { port: p, .. } if *p == port));
    if reads_the_net {
        return Some(UnstampedUse::ReadsTheNet);
    }
    spec.output_ports
        .contains(&port)
        .then_some(UnstampedUse::DrivenByName)
}

/// Refuses the two ways an unstamped port can sit on a net and mean nothing (#90, #144).
///
/// A **driver** wired onto a net a real terminal also sits on: it stamps nothing, so that node
/// has no driver at all and KCL solves it to a silently wrong `0` — the drawn gate drive absent
/// from the circuit while the run reports numbers anyway.
///
/// A **measurement** on a net no real terminal sits on: there is no node there to read, so §9's
/// heuristic names it and the probe reports the reference rail however it was drawn.
///
/// What makes a terminal "real" is [`spec::TypeSpec::node_ports`] — a position on a card. A port
/// that is itself unstamped is neither: a switch's `g` is read off its net by
/// `resolve_gate_drives`, which runs first, and never becomes a node of its own.
///
/// The **declared reference** counts as a node for the measurement rule even with no device on
/// it. Node 0 exists because something says so — a ground block, or a `nets[]` entry marked
/// `is_reference` — so a probe wired to the rail reads a node the solver really has. A net that
/// merely *became* the reference does not count: §9 picks the largest net when nothing declares
/// one, which is how a probe on an island of unstamped ports came to report `node=0` and look
/// like a measurement (#144).
fn refuse_unstamped_ports_that_mean_nothing(
    scope: &Scope<'_>,
    declared_reference: &[Endpoint],
) -> Result<(), CompileError> {
    let stamps_into = |endpoint: &Endpoint| -> Option<(String, String)> {
        let block = scope.block(&endpoint.block)?;
        let spec = spec::lookup(&block.r#type)?;
        spec.node_ports
            .contains(&endpoint.port.as_str())
            .then(|| (block.id.clone(), endpoint.port.clone()))
    };

    for block in scope.blocks {
        let Some(spec) = spec::lookup(&block.r#type) else {
            continue;
        };
        for port in spec.unstamped_ports {
            let Some(use_of_it) = unstamped_use(spec, port) else {
                continue;
            };
            let here = Endpoint::new(&block.id, *port);
            // Not wired is not an error for either shape: a measurement may name its node in a
            // parameter (#91's fallback), and a driver that reaches only a `ctrl=` reference
            // never lands on a physical net at all.
            let Some(net) = scope.nets.net_of(&here) else {
                continue;
            };
            let on_this_net: Vec<&Endpoint> = scope
                .nets
                .entries()
                .into_iter()
                .filter(|(endpoint, other_net)| *other_net == net && **endpoint != here)
                .map(|(endpoint, _)| endpoint)
                .collect();
            let stamping = on_this_net
                .iter()
                .find_map(|endpoint| stamps_into(endpoint));
            let is_the_declared_reference = on_this_net
                .iter()
                .any(|endpoint| declared_reference.contains(endpoint));

            match (use_of_it, stamping) {
                (UnstampedUse::DrivenByName, Some((on_block, on_port))) => {
                    return Err(CompileError::Sig2PhysDrivesANode {
                        converter: block.id.clone(),
                        net: net.to_string(),
                        block: on_block,
                        port: on_port,
                    })
                }
                (UnstampedUse::ReadsTheNet, None) if !is_the_declared_reference => {
                    return Err(CompileError::MeasuresANetNothingStampsInto {
                        block: block.id.clone(),
                        port: (*port).to_string(),
                        net: net.to_string(),
                    })
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// Resolves each `routing.from` in a scope to the endpoint that really drives it.
///
/// [`routing::resolve_scope`] does the tag/port-kind matching; this walks the one further step
/// the netlist needs — from the matched `Goto` to whatever is wired to its `in` port. That
/// driver may itself be another `From` (a Goto rebroadcasting a tag it received), so the walk
/// loops, guarded by [`routing::Chase`] against a tag that closes back on itself.
fn resolve_from_sources(
    scope: &Scope<'_>,
    parents: &hierarchy::Parents,
) -> Result<BTreeMap<String, Endpoint>, CompileError> {
    let matched = routing::resolve_scope(scope.blocks, scope.wires, parents)?;
    let mut sources = BTreeMap::new();
    for from_id in matched.keys() {
        let mut chase = routing::Chase::new();
        let mut cursor = from_id.clone();
        let source = loop {
            let from_block = scope.block(&cursor).expect("id came from this scope");
            chase.visit(from_block)?;
            let goto_id = matched
                .get(&cursor)
                .expect("routing::resolve_scope covers every From in this scope");
            let peer = scope
                .peer_of(goto_id, routing::GOTO_IN_PORT)
                .ok_or_else(|| CompileError::UnconnectedRef {
                    block: goto_id.clone(),
                    port: routing::GOTO_IN_PORT.to_string(),
                })?;
            match scope.block(&peer.block) {
                Some(b) if routing::is_from(b) => cursor = peer.block.clone(),
                _ => break peer.clone(),
            }
        };
        sources.insert(from_id.clone(), source);
    }
    Ok(sources)
}

/// §9: "If no `is_reference` net is declared for an acausal sub-network, the compiler selects
/// one heuristically." The heuristic is the net with the most endpoints (ties broken by name,
/// so it is deterministic) — in practice the ground rail of any real circuit.
fn heuristic_reference(
    wires: &[Wire],
    scope: &NetScope,
    causal: &[Endpoint],
) -> Result<NetScope, CompileError> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for w in wires {
        for ep in [&w.from, &w.to] {
            if let Some(name) = scope.net_of(ep) {
                *counts.entry(name).or_default() += 1;
            }
        }
    }
    let Some((&winner, _)) = counts.iter().max_by_key(|(name, count)| (**count, *name)) else {
        return Ok(scope.clone());
    };
    let refs: Vec<Endpoint> = wires
        .iter()
        .flat_map(|w| [w.from.clone(), w.to.clone()])
        .filter(|ep| scope.net_of(ep) == Some(winner))
        .collect();
    nets::resolve_scope(
        wires,
        &ScopeOptions {
            reference_endpoints: &refs,
            boundary_block: None,
            causal_endpoints: causal,
        },
    )
}

/// Every wire endpoint whose port the component library declares **causal**.
///
/// Only the endpoints a wire actually touches are considered, so this is proportional to the
/// drawing rather than to the catalogue. An endpoint the library knows nothing about — an
/// unrecognised type, an undeclared port, a boundary port whose domain is a parameter's value —
/// contributes nothing, and the wire's own `kind` decides as it always did.
fn causal_endpoints(blocks: &[Block], wires: &[Wire]) -> Vec<Endpoint> {
    let mut causal = Vec::new();
    for wire in wires {
        for ep in [&wire.from, &wire.to] {
            let Some(block) = blocks.iter().find(|b| b.id == ep.block) else {
                continue;
            };
            let Some(domain) = library::port_domain(&block.r#type, &ep.port) else {
                continue;
            };
            if !nets::is_physical_kind(domain) {
                causal.push(ep.clone());
            }
        }
    }
    causal
}

/// Every target this crate can compile for.
///
/// One list, so that adding a target is one edit here and the cross-target guarantees pick it up
/// without their authors being told: `tests/universal_components.rs` sweeps this and asserts no
/// target emits a component the editor owns (see [`spec::is_universal`]). A target added to
/// `target_for` and not to this list gets no such sweep, which is the mistake this constant
/// exists to make visible.
pub const TARGETS: &[&str] = &["general-simulator"];

fn target_for(name: &str) -> Result<Box<dyn NetlistTarget>, CompileError> {
    match name {
        "general-simulator" => Ok(Box::new(GeneralSimulatorTarget)),
        other => Err(CompileError::UnknownTarget(other.to_string())),
    }
}

/// Compiles `model` for the named target.
pub fn compile(model: &Model, target: &str) -> Result<CompileOutput, CompileError> {
    compile_with(model, target_for(target)?.as_ref())
}

/// What the host knows about where a sheet is compiled that the document does not carry.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct CompileOptions {
    /// The tree a build plan may reach (#256). `None` keeps the build inside the schematic's
    /// own directory. See [`code_build::BuildRoot`].
    #[serde(default)]
    pub build_root: Option<code_build::BuildRoot>,
}

/// [`compile`], with what the host knows that the document does not. See [`CompileOptions`].
pub fn compile_in(
    model: &Model,
    target: &str,
    options: &CompileOptions,
) -> Result<CompileOutput, CompileError> {
    compile_with_options(model, target_for(target)?.as_ref(), options)
}

/// Every name a measurement on `model` may read, sorted: the engine's output columns for the
/// deck `model` compiles to. `V(<net>)` for every net but the reference that some card writes as
/// a node (#290), `I(<name>)` for every
/// element card whose current the engine writes (`V`, `L`, `E`, `H`, and since
/// general-simulator 0.19.0 `R`, `C`, `D`, `I`, `G`, `F`: see
/// [`provenance::CURRENT_LETTERS`]), and every signal block's name with the extra names its
/// `outputs=` list declares (#254, #265, #289).
///
/// The sheet's own `simulation.measurements` are left out of the compile, so a measurement
/// being edited cannot hide the names it is being edited to read. Any other refusal is
/// returned: a sheet that does not compile has no columns.
pub fn produced_signals(model: &Model, target: &str) -> Result<Vec<String>, CompileError> {
    let mut without = model.clone();
    without.simulation.remove("measurements");
    let out = compile(&without, target)?;
    Ok(out.provenance.produced.into_iter().collect())
}

/// Compiles `model` with a [`NetlistTarget`] the caller supplies.
///
/// Exists so that a target can be written and tested *outside* `target_for`'s match — which
/// is what `tests/universal_components.rs` does: it compiles with a deliberately naive target
/// that emits a line for every block it is handed, and asserts no component the editor owns
/// comes back. A guarantee about what every target receives has to be testable by a target that
/// does not already know the rule, or it is only a guarantee about the one target that does.
pub fn compile_with(
    model: &Model,
    target: &dyn NetlistTarget,
) -> Result<CompileOutput, CompileError> {
    compile_with_options(model, target, &CompileOptions::default())
}

/// [`compile_with`], with [`CompileOptions`].
pub fn compile_with_options(
    model: &Model,
    target: &dyn NetlistTarget,
    options: &CompileOptions,
) -> Result<CompileOutput, CompileError> {
    // §5 first, before nets or names: everything below reads parameter *values*, and a value
    // that is still `"{Rload * 2}"` is one every reader downstream would have to know how to
    // evaluate. Resolved once here, substituted into a clone, and the document on disk keeps
    // the expression -- see `crate::params`' module doc for why substituting at load time would
    // delete the user's parameterisation on the next save.
    // Promotion first, and before §5: it rewrites a promoted definition into an ordinary
    // parameterised one -- the inner device reads `{<name>}` and the definition declares that
    // formal -- so §5 substitution sees a reference whose formal is already declared and leaves
    // it for the solver (#121) instead of reporting a parameter nothing declares. See
    // `crate::promotion`.
    // Before everything: a virtual subsystem is drawing hierarchy and nothing else, so every
    // pass below should see the sheet a person would have drawn without it -- and none of them
    // has to learn that subsystems exist. Only where each block was drawn survives, for §10.1's
    // Goto visibilities (gsim-core#88, `docs/decisions/0008` §2).
    let flattened = hierarchy::flatten(model)?;
    let model = &flattened.model;
    // After flattening, so a group's identical declaration has already been kept once (#197)
    // and this sees exactly the sheet's own repeats (#228).
    bus::refuse_a_name_declared_twice(model)?;
    // Every declaration, used or not (#230): a malformed type is wrong on its own, and the
    // next block to refer to it would inherit the problem.
    bus::refuse_a_malformed_declaration(model)?;
    let promoted =
        crate::promotion::apply(model).map_err(|e| CompileError::BadPromotion(Box::new(e)))?;
    // Beside promotion and for the same reason: a `kind: "block"` initial condition becomes an
    // ordinary `ic` entry on that block, so from here on exactly one mechanism carries an
    // initial condition and §5 sees a model that has already settled what it holds (#133).
    let with_ics = crate::initial_conditions::apply(&promoted)
        .map_err(|e| CompileError::BadInitialCondition(Box::new(e)))?;
    let model = &with_ics;
    let table = crate::params::resolve_table(model).map_err(CompileError::BadParams)?;
    let substituted = crate::params::substitute(model, &table).map_err(CompileError::BadParams)?;
    let model = &substituted;
    let resolved_params = table.to_map().into_iter().collect();

    let mut notes = Vec::new();
    let top = build_scope(
        &model.blocks,
        &model.wires,
        None,
        model,
        &flattened.top,
        &mut notes,
    )?;
    let no_hierarchy = hierarchy::Parents::new();
    let mut defs = BTreeMap::new();
    for def in &model.subckt_defs {
        let parents = flattened.defs.get(&def.id).unwrap_or(&no_hierarchy);
        let scope = build_scope(
            &def.blocks,
            &def.wires,
            Some(def),
            model,
            parents,
            &mut notes,
        )?;
        defs.insert(def.id.clone(), scope);
    }
    let ctx = CompileContext {
        model,
        top,
        defs,
        notes,
    };
    // Before emission: a name claimed twice is a property of the document, and reporting it
    // from a half-written netlist would bury it under whatever the emitter tripped over next.
    let provenance = provenance::build(&ctx)?;
    // Also before emission, and for a stronger reason than tidiness: an underivable define has
    // to mean there is no deck at all (`docs/decisions/0009` §1). Resolving after emission
    // would still refuse, but it would refuse holding a netlist in its hand, and the next
    // person to touch this would be one `if` away from returning it.
    let code_build = code_build::resolve_in(model, options.build_root.as_ref())?;
    let mut out = target.emit(&ctx)?;
    // Last, because a measurement reads the finished deck: its signals are checked against
    // every name the deck produces, which provenance has just collected (#254).
    let measurements =
        crate::measurements::read(model).map_err(|e| CompileError::BadMeasurement {
            index: e.index,
            name: e.name,
            reason: e.reason,
        })?;
    for m in &measurements {
        for (field, signal) in &m.signals {
            if !provenance.produced.contains(signal) {
                return Err(CompileError::UnknownMeasuredSignal {
                    measurement: m.name.clone(),
                    field: field.to_string(),
                    signal: signal.clone(),
                    closest: crate::measurements::closest(signal, provenance.produced.iter(), 3),
                });
            }
        }
    }
    if !measurements.is_empty() {
        let body = out.netlist.trim_end_matches('\n').to_string();
        let cards: Vec<String> = measurements.iter().map(crate::measurements::card).collect();
        out.netlist = format!(
            "{body}\n\n* Measurements the sheet declares, evaluated after the run into <netlist>.log.\n{}\n",
            cards.join("\n")
        );
    }
    // A rule reads the finished deck the same way (#261): a bound rule's target is checked
    // against the names the deck produces, or it would watch nothing and never fire.
    let rules = crate::rules::read(model).map_err(|e| CompileError::BadRule {
        index: e.index,
        name: e.name,
        reason: e.reason,
    })?;
    for (index, rule) in rules.iter().enumerate() {
        if let Some(target) = &rule.target {
            // A clamp indicator is published by the engine without being a column (#283).
            let known =
                provenance.produced.contains(target) || provenance.indicators.contains(target);
            if !known {
                // A reason ends without a full stop: the message adds the hint after it.
                let reason = if target.starts_with("clamped(") {
                    let have: Vec<&str> =
                        provenance.indicators.iter().map(String::as_str).collect();
                    if have.is_empty() {
                        format!(
                            "watches '{target}', but no block in this netlist publishes a clamp \
                             indicator: only a PID, a discrete PID, a saturation and a limit do"
                        )
                    } else {
                        format!(
                            "watches '{target}', which no block in this netlist publishes: only \
                             a PID, a discrete PID, a saturation and a limit do. This netlist \
                             publishes: {}",
                            have.join(", ")
                        )
                    }
                } else {
                    let closest =
                        crate::measurements::closest(target, provenance.produced.iter(), 3);
                    let suggestion = if closest.is_empty() {
                        String::new()
                    } else {
                        format!(". The closest it produces: {}", closest.join(", "))
                    };
                    format!(
                        "watches '{target}', which this netlist does not produce, so the rule \
                         would never fire{suggestion}"
                    )
                };
                return Err(CompileError::BadRule {
                    index,
                    name: Some(rule.name.clone()),
                    reason,
                });
            }
        }
    }
    if !rules.is_empty() {
        let body = out.netlist.trim_end_matches('\n').to_string();
        let cards: Vec<String> = rules.iter().map(crate::rules::card).collect();
        out.netlist = format!(
            "{body}\n\n* Rules the sheet declares, checked by the engine while it runs.\n{}\n",
            cards.join("\n")
        );
    }
    out.notes.extend(ctx.notes.iter().cloned());
    out.provenance = provenance;
    out.code_build = code_build;
    out.params = resolved_params;
    // From `substituted`, not from the document: after `substitute` no §5.2 expression remains,
    // so these are the numbers the cards above were emitted from.
    out.block_params = model
        .blocks
        .iter()
        .filter(|block| !block.params.is_empty())
        .map(|block| {
            (
                block.id.clone(),
                block
                    .params
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            )
        })
        .collect();
    Ok(out)
}
