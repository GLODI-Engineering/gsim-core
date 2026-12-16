//! The per-type-family emitter registry: what netlist line(s) each dotted `Block.type` renders
//! into, keyed by the same type strings GSF v2 already uses.
//!
//! # The two sub-grammars, and why one registry covers both
//!
//! `general-simulator`'s netlist format is two genuinely different grammars in one file
//! (`spice-lsp/docs/GRAMMAR.md` §3 and §12):
//!
//! 1. **Real SPICE element syntax** — `NAME node1 node2 [node3 node4] value_or_model_ref`.
//!    Positional node arguments resolving to shared net names.
//! 2. **The `kind=` block-graph syntax** — `NAME kind=<value> field=value ...`. No device
//!    letter, no node list; every `field=value` is either a literal or a **direct reference to
//!    another block's name**, never a net.
//!
//! A [`TypeSpec`] can declare either, or **both**: an ideal switch really is emitted as a pair
//! by a real switching-converter netlist —
//! `DEV d s idealswitchmodel` (the element card, supplying the nodes) plus
//! `DEV kind=ideal_switch r_on=... gate=block ctrl=GATE` (the fields card).
//!
//! # The device letter is load-bearing
//!
//! Verified directly against `general-mna/src/builder.rs`'s stamping loop, which dispatches on
//! `element.device_letter` — the **first character of the element's name** — with `'R'`, `'C'`,
//! `'L'`, `'V'`, `'I'`, `'G'`, `'E'`, `'F'`, `'H'`, `'K'`, `'D'` each stamping a different
//! device, and anything else rejected as unsupported. A resistor named `snub1` is therefore not
//! a resistor to this target at all. [`TypeSpec::device_letter`] records the required letter and
//! [`element_name`] prefixes an id that doesn't already start with it, rather than silently
//! emitting a line the simulator will refuse.

use crate::document::Block;
use serde_json::Value;

/// Every field name a **rating** may use on a device line, in the order they are emitted.
///
/// A rating is a datasheet limit written where the component is declared — `Ls a b 36u i_max=60`
/// — and `general-simulator` compiles it to exactly the [rule] a `kind=rule` card would
/// produce, so the event log, the hold times, the summary table and `stop` all behave
/// identically whichever way the limit was written.
///
/// [rule]: https://github.com/GLODI-Engineering/general-simulator
///
/// This list is the engine's `RATING_FIELDS` (`general-simulator-cli/src/rules.rs`), which that
/// crate also registers with `general-mna::BuildOptions::annotate` so a deck carrying these
/// names is valid for any consumer that opts in. It is duplicated here rather than imported
/// because this crate does not depend on the engine — and
/// [`crate::compile::capabilities`] exports it, so the front end reads it from the manifest and
/// never holds a third copy.
///
/// The order is fixed so a document compiles to one byte-identical netlist every time: a
/// `serde_json::Map` iterates in insertion or key order depending on how it was built, and
/// neither is a contract a diff should depend on.
pub const RATING_FIELDS: &[&str] = &[
    "i_max",
    "i_sat",
    "v_max",
    "hold",
    "on_violation",
    "severity",
];

/// The rating fields that *are* a limit, as opposed to a modifier of one.
///
/// The split is load-bearing: `on_violation=stop` written alone reads exactly like a guarded
/// deck and guards nothing, so the engine refuses a modifier with no limit beside it and the
/// `general-simulator` emitter refuses it at compile time, before a run is even started.
pub const RATING_LIMITS: &[&str] = &["i_max", "i_sat", "v_max"];

/// The device letters whose branch current the solver actually solves for, an MNA unknown.
///
/// A resistor's or a switch's current is *computed from* the solution rather than solved for.
/// A run writes it as a column and a rating reads it since general-simulator 0.19.0 (see
/// [`super::provenance::CURRENT_LETTERS`], which is what [`TypeSpec::ratings`] follows), but a
/// `kind=phys2sig` card's `branch=` still reads only these.
pub const BRANCH_CURRENT_LETTERS: &[char] = &['V', 'L', 'E', 'H'];

/// What follows an element card's positional nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementTail {
    /// One parameter rendered as the element's scalar value (`Rsnub d snub 20`).
    Value(&'static str),
    /// A fixed model-name token (`DEV d s idealswitchmodel`) — the `kind=` card carries the
    /// real parameters.
    Model(&'static str),
    /// A controlling *element name* parameter then a gain parameter (`Fxfmr PA PB Exfmr -3.5`).
    ControlThenValue {
        control: &'static str,
        gain: &'static str,
    },
    /// `SIN(V0 VA FREQ TD THETA PHASE)` -- real SPICE's own transient-source call, rendered as
    /// six separate whitespace tokens (`SIN(<v0>`, `<va>`, ..., `<phase>)`), matching
    /// `general-mna::transient_source`'s own tokenization (`SIN(0 10 1000)` arrives as three
    /// plain tokens, the open/close parens riding on the first/last). Field order fixed by that
    /// grammar, not configurable per type.
    Sin {
        v0: &'static str,
        va: &'static str,
        freq: &'static str,
        td: &'static str,
        theta: &'static str,
        phase: &'static str,
    },
    /// `PULSE(V1 V2 TD TR TF PW PER)` -- SPICE's own pulse source, rendered as seven
    /// whitespace tokens with the parens riding on the first and last, exactly as
    /// [`Self::Sin`] does and for the same reason: `general-mna`'s tokenizer splits on
    /// whitespace and never sees a bracketed literal.
    ///
    /// Field order is SPICE's, not configurable per type.
    Pulse {
        v1: &'static str,
        v2: &'static str,
        td: &'static str,
        tr: &'static str,
        tf: &'static str,
        pw: &'static str,
        per: &'static str,
    },
    /// `EXP(V1 V2 TD1 TAU1 TD2 TAU2)` -- SPICE's exponential source, six tokens with the
    /// parens riding on the first and last, exactly as [`Self::Sin`] and [`Self::Pulse`] do.
    Exp {
        v1: &'static str,
        v2: &'static str,
        td1: &'static str,
        tau1: &'static str,
        td2: &'static str,
        tau2: &'static str,
    },
    /// `SFFM(VO VA FC MDI FS)` -- SPICE's single-frequency FM source, five tokens, same
    /// convention.
    Sffm {
        vo: &'static str,
        va: &'static str,
        fc: &'static str,
        mdi: &'static str,
        fs: &'static str,
    },
    /// `PWL(T1 V1 T2 V2 ...)` -- SPICE's piecewise-linear source, rendered from one array
    /// parameter of `[time, value]` pairs: the catalogue's `points` is `[[0, 0], [1e-3, 5]]`
    /// and the card is `PWL(0 0 1e-3 5)`. Two tokens per pair, parens riding on the first and
    /// last, so `general-mna`'s whitespace tokenizer sees what it expects.
    ///
    /// This is the one transient shape that cannot be described by a fixed field list, which
    /// is why it needs its own variant rather than another `n`-field tuple.
    Pwl { points: &'static str },
    /// The value is a **signal**: the name of a companion `kind=sig2phys` card this block also
    /// emits, fed by the block's signal `input` port.
    ///
    /// ```text
    /// Vs n_Rload_p 0 Vs_u
    /// Vs_u kind=sig2phys domain=voltage in=SIG
    /// ```
    ///
    /// This is the one form in which `general-simulator` lets a signal set a source: a `V`/`I`
    /// card whose value is a bare symbol naming a declared block is a block-driven source, and
    /// that block must be a `kind=sig2phys` of the matching domain (`V` → `voltage`, `I` →
    /// `current`), or the run is refused as `source-not-sig2-physical-converter`. So the
    /// converter is not something the user draws and wires to a net -- it is part of the
    /// source, and the source's `p`/`n` are the only terminals the signal reaches the circuit
    /// through.
    ///
    /// The companion is named [`signal_driver_name`]: the element name, `_`, the input port.
    /// It cannot share the element's name the way an ideal switch's two cards do: the engine
    /// reads a `V`/`I` value that names the source itself as that source's own transient
    /// function, never as a block.
    SignalDriven {
        /// `voltage` or `current` -- must match the device letter, which the engine checks.
        domain: &'static str,
        /// The signal port whose driver feeds the companion's `in=`.
        input: &'static str,
    },
    /// A fixed value token: `0` for the series current sensor's 0 V source (#266), which is
    /// an ammeter and nothing else.
    Literal(&'static str),
    /// Nothing after the nodes.
    None,
}

/// What a 3-port sensor reads out of the circuit into a signal (#266): the mirror of a
/// signal-controlled source, which takes a signal into the circuit.
///
/// The only way a circuit quantity becomes a signal in `general-simulator` is a
/// `kind=phys2sig` card, which reads one node voltage or one branch current. A sensor is that
/// card drawn as the device a person means:
///
/// ```text
/// Vsense a b 0                                 sensor.current `sense`: the 0 V source is the
/// sense_i kind=phys2sig branch=Vsense          ammeter, and its branch current, p to n, is the signal
///
/// diff_p kind=phys2sig node=a                  sensor.voltage `diff`: both nodes read,
/// diff_n kind=phys2sig node=b
/// diff_v kind=sum inputs=diff_p,diff_n signs=1,-1   and the signal is V(p) - V(n)
/// ```
///
/// The signal is named [`sensor_output_name`]: the **block** name, `_`, the output port, for
/// both sensors. Only the current sensor's 0 V source takes the `V` its card needs; the name a
/// person reads in the waveform list, a measurement or a rule is the one they gave the block.
/// Like every `phys2sig`, it is one step old: at row $t$ it holds the quantity as of
/// $t - \Delta t$.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sensor {
    /// The branch current through a 0 V source between `p` and `n`, positive from `p` to `n`.
    Current,
    /// `V(p) - V(n)`. Stamps nothing: both terminals are read, not loaded.
    Voltage,
}

/// The name of a sensor's signal, from its block name and its output port: block `isen` with
/// output `i` is `isen_i`, block `vsen` with output `v` is `vsen_v`. The block name, not the
/// card name, so that a current sensor's signal does not carry the `V` of its 0 V source.
pub fn sensor_output_name(block: &str, port: &str) -> String {
    format!("{block}_{port}")
}

/// The name of the companion `kind=sig2phys` card an [`ElementTail::SignalDriven`] source
/// emits, from the source's own element name: `Vs` with input `u` is `Vs_u`.
///
/// Derived from the element name rather than the block id so the pair reads as one device in a
/// netlist and in a waveform list, and so two sources never collide: two blocks with distinct
/// element names have distinct companions. A *third* block whose own name happens to be
/// `Vs_u` is refused as [`crate::compile::CompileError::DuplicateName`], like any other
/// collision -- see `compile::provenance`.
pub fn signal_driver_name(element: &str, input: &str) -> String {
    format!("{element}_{input}")
}

/// How many ports a family whose port *count* is set by a parameter actually has.
///
/// GSF v2 already models these families with `for_each`-generated ports
/// (`extensibility.cscript`'s `in${{ i }}` over `params.input_names`,
/// `control.state_space`'s `in${{ i }}` over `count(at(params.b, 0))`), so the count is a
/// property of the *instance*, not of the type — a `&'static [&'static str]` cannot express it.
#[derive(Debug, Clone, Copy)]
pub enum Arity {
    /// The number of entries in an array parameter (`input_names`, `output_names`).
    ParamLen(&'static str),
    /// A plain non-negative integer parameter holding the count itself
    /// (`control.product`'s `n_inputs`, `logic.gate`'s `n_operands`) — the GSF v2 fixtures for
    /// both drive their `for_each` from `range(params.<n>)`, so the emitted `inputs=` list must
    /// use the same number.
    ParamCount(&'static str),
    /// The number of **names** in an ordered name list — a JSON array, or a comma-separated
    /// string, which are the two spellings a bus member list arrives in (see
    /// [`super::bus::name_list`]).
    ///
    /// Not [`Self::ParamLen`], and the difference is the string arm: that one counts
    /// *characters*, because `control.sum`'s `signs` really is `"++"` for two inputs. Counting
    /// `"a, b"` the same way would give a `routing.bus_selector` four output pins.
    NameListLen(&'static str),
    /// The column count of a matrix parameter. `general-mna`'s
    /// `parse_matrix_or_vector_shorthand` accepts either a real matrix (`b=[[1,0],[0,1]]`,
    /// `n x p` for `p` inputs) or a **flat vector as SISO shorthand** (`b=[1,0]` means one
    /// input), so a flat array here counts as exactly one column, not as its own length.
    MatrixCols(&'static str),
}

impl Arity {
    /// The block parameter the count is read from.
    pub fn param(&self) -> &'static str {
        match self {
            Arity::ParamLen(p)
            | Arity::ParamCount(p)
            | Arity::NameListLen(p)
            | Arity::MatrixCols(p) => p,
        }
    }

    pub fn count(&self, block: &Block) -> Option<usize> {
        match self {
            Arity::ParamLen(p) => match block.params.get(*p)? {
                Value::Array(items) => Some(items.len()),
                // `control.sum`'s `signs` is declared `type: string` in the component library,
                // "Sequence of `+` or `-` characters, one per input port", and defaults to
                // `"++"`. A sum dropped from the palette with its own default untouched
                // therefore had **no readable arity at all**, and the emitter reported
                // `needs 0 driver(s) for its 'inputs=' list` -- a message about a hole in a
                // positional list, when the real problem was that the list's length could not
                // be read. One character is one input, the same count the array spelling gives.
                Value::String(s) => Some(s.chars().filter(|c| !c.is_whitespace()).count()),
                _ => None,
            },
            Arity::NameListLen(p) => {
                let value = block.params.get(*p)?;
                Some(super::bus::name_list(Some(value)).len())
            }
            Arity::ParamCount(p) => {
                let n = block.params.get(*p)?.as_f64()?;
                (n >= 0.0).then_some(n as usize)
            }
            Arity::MatrixCols(p) => {
                let rows = block.params.get(*p)?.as_array()?;
                match rows.first() {
                    Some(Value::Array(first)) => Some(first.len()),
                    // Flat-vector SISO shorthand.
                    Some(_) => Some(1),
                    None => Some(0),
                }
            }
        }
    }
}

/// Output ports whose count is set by a parameter rather than fixed by the type.
#[derive(Debug, Clone, Copy)]
pub struct DynamicOutputs {
    /// Port ids are `<prefix><i>`, matching the GSF v2 fixture's own `for_each` emission.
    pub prefix: &'static str,
    pub arity: Arity,
    /// The array parameter holding each output's *declared* name, used as the emitted name's
    /// suffix so a generated `outputs=` list stays readable (`SCR,SCR_y2`).
    pub names_param: Option<&'static str>,
}

/// One `field=value` token on a `kind=` block card.
#[derive(Debug, Clone, Copy)]
pub enum FieldSpec {
    /// `field=<the block's param value>`.
    Param {
        field: &'static str,
        param: &'static str,
        required: bool,
    },
    /// `field=<the block's param value>`, **omitted** when the parameter is absent or
    /// numerically equal to `means_nothing`.
    ///
    /// For a field whose catalogue default is not a value but a statement that the user said
    /// nothing. A capacitor's `IC` defaults to `0`, and `ic=0` is not the same netlist as no
    /// `ic` at all: `general-mna`'s `initial_state` returns early when there are **no** initial
    /// conditions, so writing `ic=0` on every capacitor would give every existing sheet a
    /// declared starting vector it never had -- and a capacitor directly across a voltage
    /// source would start being refused as `InconsistentWithCircuit`, a topology that works
    /// today. So the value is carried when the user declares one and omitted when they leave
    /// the field alone.
    ///
    /// The comparison is **numeric**, not textual, because `0`, `0.0` and `0e0` are the same
    /// statement and a document may carry any of them -- see GLODI-Engineering/omni-schematics#268
    /// for why both spellings really do occur.
    ParamUnless {
        field: &'static str,
        param: &'static str,
        means_nothing: f64,
    },
    /// A sample offset, `to=<seconds>`, checked against the block's period parameter (#259).
    ///
    /// The engine's `parse_sample_time` takes an offset `to=` beside a periodic `ts=`: the
    /// block runs at $k T + t_o$ instead of $k T$, which is how two controllers sharing a period
    /// run out of phase, or how an interrupt is placed inside a switching period. Omitted at 0,
    /// which is the engine's own default, so every sheet saved before the parameter existed
    /// compiles to the card it did. A non-zero offset is refused here, with the engine's own
    /// wording, in the three cases the engine refuses: on `ts=variable`, with no period at all,
    /// and outside $0 \le t_o < T$ (checked only when both values are plain numbers; an
    /// expression is the engine's to evaluate and check).
    SampleOffset {
        field: &'static str,
        param: &'static str,
        period: &'static str,
    },
    /// `field=<the block's param value>`, or `fallback` when the parameter is absent.
    ///
    /// For a field the target **requires** and whose absence has a documented meaning. The
    /// integrator's clamps are the case: `general-mna`'s `kind=pid` reads `clamp_lo`/`clamp_hi`
    /// unconditionally, so they cannot simply be left out, and a sheet that does not carry the
    /// catalogue's `lo`/`hi` must still compile to the "effectively unbounded" pair it compiled
    /// to before those parameters were read at all.
    ParamOr {
        field: &'static str,
        param: &'static str,
        fallback: &'static str,
    },
    /// `field=<the block's array param, comma-joined, with no brackets>` — `signs=1,-1,1`.
    ///
    /// **Not** the same rendering as [`Self::Param`], and the difference is load-bearing:
    /// `kind=sum`'s own arm does `get_str("signs")?.split(',').map(|s| s.parse::<f64>())`, so the
    /// bracketed list literal [`render_value`] produces for a JSON array (`[1,-1,1]`) fails with
    /// `field 'signs' entry '[1' is not a number`. Only the matrix/vector fields
    /// (`a=`/`b=`/`points=`) go through `parse_matrix_rows`, which is what strips brackets.
    ParamList {
        field: &'static str,
        param: &'static str,
        required: bool,
    },
    /// `field=<fixed text>`.
    Literal {
        field: &'static str,
        value: &'static str,
    },
    /// `field=<the net this port sits on>`, falling back to `field=<param>` when no wire lands
    /// on it, and omitted when neither says anything.
    ///
    /// The point of #91. `converter.phys2sig` took its measurement point from a parameter whose
    /// value is a *net name* — while the compiler is the thing that invents net names
    /// (`n_<block>_<port>`), so a user drawing a feedback path had to name the net by hand or
    /// guess a generated id. `examples/buck_state_space_pi.py` named its three real nets for
    /// exactly that reason and said so in a comment.
    ///
    /// The wire is the drawing and wins. A block that carries **both** is refused rather than
    /// having one of its two statements silently dropped — see
    /// [`crate::compile::CompileError::ConflictingMeasurementPoint`]. No document written before this existed
    /// can hit that, because there was no port to wire.
    NetOrParam {
        field: &'static str,
        port: &'static str,
        param: &'static str,
    },
    /// `field=<name of whatever drives this port>` — resolved through wire adjacency to the
    /// peer block's *output name*, which is what §12's `in=`/`ctrl=`/`gate=` fields take.
    Ref {
        field: &'static str,
        port: &'static str,
    },
    /// `field=<comma-joined names of whatever drives each of these ports, in order>` —
    /// `inputs=ctrl_freq,ctrl_phase,ctrl_duty`.
    Refs {
        field: &'static str,
        ports: &'static [&'static str],
    },
    /// `field=<names>`, where `<names>` is the comma-joined drivers of ports `<prefix>0` to
    /// `<prefix>{n-1}` and `n` comes from an [`Arity`] rather than being fixed by the type.
    /// Every one of those ports must be driven — an `inputs=` list is positional and cannot have a hole.
    RefsIndexed {
        field: &'static str,
        prefix: &'static str,
        arity: Arity,
    },
    /// `field=<limit_param's value>`, or, when that's absent, `hi_param`'s value -- but only
    /// when `hi_param`/`lo_param` are a genuinely symmetric pair (`hi == -lo`). `control.saturation`
    /// is the one caller: its catalogue declares an asymmetric `[lo, hi]` interval, but
    /// `general-simulator`'s own `kind=saturation` only ever clamps to `[-limit, limit]` (see
    /// that entry's own comment) -- so a genuinely asymmetric instance is a real, reported
    /// [`super::CompileError::MissingParam`], not a silently wrong clamp.
    SymmetricLimit {
        field: &'static str,
        limit_param: &'static str,
        hi_param: &'static str,
        lo_param: &'static str,
    },
    /// `field=prev:<name of whatever drives this port>` -- the one-sample-delay reference
    /// `general-simulator`'s own `prev:` syntax provides (see `book/user-guide/src/signals.md`)
    /// for closing a same-step algebraic loop around a block, e.g. `control.delay`'s own `in`.
    PrevRef {
        field: &'static str,
        port: &'static str,
    },
    /// `field=<name of the sig2phys that drives this gate>` -- a gated device's `ctrl=`.
    ///
    /// The gate is a **physical-electrical** port referenced to the device's `reference`
    /// terminal (gsim-core#244): a signal enters the circuit only through a component that owns
    /// the crossing, and a gate is no exception. The port stamps nothing, because the ideal
    /// switch has no gate model. The compiler reads the gate's net instead: a
    /// `source.voltage.signal` with `p` on the gate and `n` on the reference terminal is the
    /// gate drive, and `ctrl=` names that source's own companion `<Vs>_u`. The engine's rule
    /// that `ctrl=` names a voltage-domain sig2phys is then met with no extra block and no lag.
    /// Everything else on the gate net is refused, in [`super::CompileError::GateDrive`]. See
    /// `super::resolve_gate_drives`.
    GateDrive {
        field: &'static str,
        port: &'static str,
        reference: &'static str,
    },
    /// Like [`Self::Ref`], but **omitted entirely** when the port is absent or undriven rather
    /// than being a hard [`super::CompileError::UnconnectedRef`].
    ///
    /// This is the emitter half of GSF v2's `when`-gated optional pins: `control.counter`'s
    /// `up_down`/`reset` and `logic.flip_flop`'s `reset` pins only exist on the symbol when the
    /// matching parameter is non-empty, and `general-mna` decides the block's *shape* from mere
    /// field presence (`let reset = fields.contains_key("reset")` in both arms) — emitting an
    /// empty `reset=` would build a reset-capable block with a bogus input, not a plain one.
    OptionalRef {
        field: &'static str,
        port: &'static str,
    },
    /// Emit `inner` only when parameter `param`'s rendered value is (or, with `negate`, is not)
    /// one of `values`.
    ///
    /// Needed by the two families whose *field set*, not just their `kind=` string, depends on a
    /// selector parameter: `logic.gate` (`op=not` reads a single `in=`, every other op reads a
    /// comma-joined `inputs=`) and `logic.flip_flop` (`d=` / `t=` / `j=`+`k=` per `kind=`). It
    /// also gates `control.counter`'s `modulus=`, which must not be emitted at its documented
    /// "unbounded" value of `0` — see that entry.
    Guarded {
        param: &'static str,
        values: &'static [&'static str],
        negate: bool,
        inner: &'static FieldSpec,
    },
    /// `outputs=<comma-joined output names>`, emitted only when this block declares more than
    /// one output and is not content with the target's own defaults.
    Outputs { field: &'static str },
    /// `kp= ki= kd= n=` for `control.pid`, from its `structure` and `form` (gsim-core#127).
    ///
    /// Two orthogonal choices reduce to the engine's one card. `structure` (`p`, `pi`, `pd`,
    /// `pid`; default `pid`) chooses which terms exist, and a term that does not exist is a zero
    /// gain. `form` (`parallel`, `ideal`; default `parallel`) chooses how the surviving gains are
    /// written. The parallel form is
    ///
    /// $$C(s) = K_p + \frac{K_i}{s} + K_d s$$
    ///
    /// and the ideal form is
    ///
    /// $$C(s) = K_p \left(1 + \frac{1}{T_i s} + T_d s\right)$$
    ///
    /// which is the parallel form under $K_i = K_p / T_i$ and $K_d = K_p T_d$, computed here.
    ///
    /// The engine filters the derivative, $K_d s \to \frac{K_d N s}{s + N}$, in both forms. So
    /// `n` keeps the engine's meaning in the ideal form too: the filter pole in rad/s, not the
    /// textbook ratio that writes the ideal filter as $\frac{T_d s}{1 + T_d s / N}$.
    ///
    /// The engine reads all four fields on every card, so an absent term is written as a zero
    /// gain, and `n` is written as `100` (the catalogue default) on a structure with no
    /// derivative term, where its value cannot change the transfer function -- whatever the
    /// sheet carries, because the catalogue hides `n` there (#186). A sheet carrying
    /// neither choice compiles to exactly the card it compiled to before either existed.
    PidGains,
}

/// How a type's `kind=` string is chosen.
#[derive(Debug, Clone, Copy)]
pub enum KindName {
    /// One fixed `kind=` string for the whole type.
    Fixed(&'static str),
    /// **One `kind=` string per function/variant.** Confirmed against
    /// `general-mna/src/system_builder.rs`'s actual dispatch: the coordinate-transform family
    /// really is `kind=clarke` / `kind=park` / `kind=clarkepark` / ..., *not*
    /// `kind=transform type=clarke`. A type whose GSF v2 contract models the variant as a
    /// parameter therefore has to map that parameter's value onto a distinct `kind=` string
    /// here — this is per-family, not one shape for everything.
    PerVariant {
        param: &'static str,
        map: &'static [(&'static str, &'static str)],
    },
}

#[derive(Debug, Clone, Copy)]
pub struct KindSpec {
    pub kind: KindName,
    pub fields: &'static [FieldSpec],
}

/// How one dotted `Block.type` is rendered.
#[derive(Debug, Clone, Copy)]
pub struct TypeSpec {
    pub type_name: &'static str,
    /// `Some` => emit a SPICE element card. The letter is the required first character of the
    /// emitted name — see the module doc.
    pub device_letter: Option<char>,
    /// Which of the block's ports become the element card's positional nodes, in order.
    pub node_ports: &'static [&'static str],
    /// Physical ports a wire may land on that **stamp nothing** into the MNA system.
    ///
    /// Drawn as an electrical terminal, resolved through
    /// [`crate::compile::nets::NetScope`] like any other, and contributing no position to this
    /// element's card. Two shapes have this property:
    ///
    /// * **A measurement.** `converter.phys2sig`'s `in` says *which* node to read, and the card
    ///   carries that as `node=<net>` (#91).
    /// * **A gate.** `ideal.switch`'s `g` is an electrical terminal of a device with no gate
    ///   model, so it is no position on the card: the compiler reads the gate's net and names
    ///   the `source.voltage.signal` driving it as `ctrl=` (#244, [`FieldSpec::GateDrive`]).
    ///
    /// The list exists rather than the ports being added to [`Self::node_ports`] because a
    /// card's nodes are positional and these are not, and
    /// `tests/the_two_answers_agree_about_a_components_terminals_281.rs` compares a component's
    /// two answers about its terminals by that positional list. Without somewhere to say
    /// "drawn, but not stamped", the only ways in are to lie about the card or to exempt the
    /// component — and an exemption stops checking it at all.
    ///
    /// Being unstamped is not a licence to be wired to anything: see
    /// [`crate::compile::CompileError::MeasuresANetNothingStampsInto`] for a measurement on a net
    /// no real terminal sits on.
    ///
    /// A third shape existed until 0.21.0: a **named driver**, `converter.sig2phys`, whose `out`
    /// stamped nothing and was read by name. A driver that stamps nothing leaves its net undriven,
    /// which is why it was refused on a real node (#90) and then retired altogether (#287). No
    /// port may be both unstamped and an output again:
    /// `no_type_has_an_unstamped_output` holds that.
    pub unstamped_ports: &'static [&'static str],
    pub tail: ElementTail,
    /// `Some` => emit a `kind=` block card.
    pub kind: Option<KindSpec>,
    /// This type's output ports, in the order `general-mna`'s own `output_names` convention
    /// uses. `output_ports[0]` aliases the block's own name; later ones need explicit names.
    pub output_ports: &'static [&'static str],
    /// Set instead of [`Self::output_ports`] when the output count is per-instance.
    pub dynamic_outputs: Option<DynamicOutputs>,
    /// This family emits **one vector-valued signal** under the block's own name rather than
    /// one separately-addressable signal per output.
    ///
    /// True for `kind=statespace`/`discretestatespace`, verified against
    /// `general-mna/src/system_builder.rs`: those two arms build their `BlockInstance` with no
    /// `output_names` at all (there is no `outputs=` field to parse), and
    /// `BlockKind::StateSpace`'s own doc states `outputs() > 1` produces a
    /// `SignalValue::Vector`. The GSF v2 contract still draws `out0..out{q-1}` pins, so a
    /// document *can* wire the second one — and referencing it would silently mean "the whole
    /// vector" instead. [`super::Scope::ref_name`] rejects that rather than emitting a netlist
    /// that parses and means something else.
    pub vector_output: bool,
    /// A structural block that emits no netlist line at all (a ground symbol only *names* a
    /// net; a subckt boundary only marks the def's interface).
    pub structural: bool,
    /// `Some` => this is a **composite**: it has no single element card of its own and is
    /// emitted as several, inline. Mutually exclusive with [`Self::device_letter`].
    pub expansion: Option<&'static [SubElement]>,
    /// Trailing `key=value` fields on this type's element card, after its value and before its
    /// ratings -- SPICE's own `C1 p n 1u ic=400`.
    ///
    /// Rendered by the very same `emit_field` a `kind=` card's fields go through, so a trailing
    /// field can be anything a block field can be, including guarded. It exists because a
    /// capacitor's and an inductor's initial condition are **element** parameters in SPICE and
    /// in `general-mna` (`accepted_fields` lists `ic` for `C` and `L`), with nowhere to live on
    /// a card that had only positional nodes and a value -- which is why they were offered by
    /// an inspector and read by nothing (GLODI-Engineering/omni-schematics#283).
    pub element_fields: &'static [FieldSpec],
    /// `Some` => a 3-port sensor: see [`Sensor`]. Its cards are written by the target from
    /// this, and its one output is named [`sensor_output_name`] rather than after the card.
    pub sensor: Option<Sensor>,
}

impl TypeSpec {
    /// The rating fields a block of this type may carry, in emission order.
    ///
    /// Derived, never stored: a current rating needs a device whose current the engine reads
    /// (see [`super::provenance::CURRENT_LETTERS`]: every letter but `K` since general-simulator
    /// 0.19.0, general-simulator#292) and a voltage rating needs exactly two terminals to be
    /// *across*, so both answers are already in this spec and a second list would only drift
    /// from it. A type that emits no element card at all carries no ratings: there is no device
    /// line to write them on.
    pub fn ratings(&self) -> Vec<&'static str> {
        let Some(letter) = self.device_letter else {
            return Vec::new();
        };
        // A sensor's 0 V source is an ammeter, not a device that can be overloaded.
        if self.sensor.is_some() {
            return Vec::new();
        }
        let current = super::provenance::CURRENT_LETTERS.contains(&letter);
        let voltage = self.node_ports.len() == 2;
        RATING_FIELDS
            .iter()
            .copied()
            .filter(|field| match *field {
                "i_max" | "i_sat" => current,
                "v_max" => voltage,
                // A modifier is offered exactly when there is some limit for it to modify.
                _ => current || voltage,
            })
            .collect()
    }

    /// A composite's terminals, one list per emitted card, in the order that card writes them.
    ///
    /// Empty for anything that is not a composite — a type with a single element card declares
    /// its own positional nodes in [`Self::node_ports`], and this would only be a second copy
    /// of them.
    ///
    /// **Derived, never stored**, for the same reason [`Self::ratings`] is: a composite's
    /// terminals are already written down in its expansion, where the emitter reads them, and a
    /// hand-maintained list beside it would be a third answer free to drift from the two that
    /// matter. A `SubNode::Internal` node is private to the expansion and `SubNode::Ground` is
    /// the global reference, so neither is a terminal of the component; only `SubNode::Port`
    /// names a pin the sheet wires.
    ///
    /// This exists for GLODI-Engineering/omni-schematics#282: the catalogue-agreement gate
    /// compares a component's drawn terminals against what the card writes, and for a composite
    /// the registry declared *nothing*, so the three components whose terminal order exchanges a
    /// transformer's windings were checked by nothing at all. What a consumer must **not** do
    /// with this is flatten it and compare positionally: see [`Self::composite_terminals`].
    pub fn composite_node_ports(&self) -> Vec<Vec<&'static str>> {
        self.expansion
            .unwrap_or(&[])
            .iter()
            .map(|sub| {
                sub.nodes
                    .iter()
                    .filter_map(|node| match node {
                        SubNode::Port(name) => Some(*name),
                        SubNode::Internal(_) | SubNode::Ground => None,
                    })
                    .collect()
            })
            .collect()
    }

    /// Every terminal a composite's expansion wires, de-duplicated, in first-use order.
    ///
    /// The order is **not** a claim about the component's pins and must not be compared
    /// positionally against a catalogue's terminal list. The ideal transformer's `E` card lists
    /// the secondary pair before the primary, because that is what `E` means; the component's
    /// pins are still primary-then-secondary. A composite has no single positional card and so
    /// has no positional terminal order to declare.
    ///
    /// What this list is good for is the **set**: a pin a catalogue draws and no card wires is a
    /// terminal a user connects to nothing, and a port a card wires and no catalogue draws is a
    /// node that appears in the netlist from nowhere. Both are silent, and both are now
    /// checkable.
    pub fn composite_terminals(&self) -> Vec<&'static str> {
        let mut seen: Vec<&'static str> = Vec::new();
        for card in self.composite_node_ports() {
            for port in card {
                if !seen.contains(&port) {
                    seen.push(port);
                }
            }
        }
        seen
    }

    pub const fn empty(type_name: &'static str) -> TypeSpec {
        TypeSpec {
            type_name,
            device_letter: None,
            node_ports: &[],
            unstamped_ports: &[],
            tail: ElementTail::None,
            kind: None,
            output_ports: &[],
            dynamic_outputs: None,
            vector_output: false,
            structural: false,
            expansion: None,
            element_fields: &[],
            sensor: None,
        }
    }

    /// This block's output port ids in declaration order — the static list, or the
    /// `<prefix><i>` ids a [`DynamicOutputs`] arity generates for this particular instance.
    pub fn output_port_ids(&self, block: &Block) -> Vec<String> {
        match &self.dynamic_outputs {
            Some(dynamic) => {
                let n = dynamic.arity.count(block).unwrap_or(0);
                (0..n).map(|i| format!("{}{i}", dynamic.prefix)).collect()
            }
            None => self.output_ports.iter().map(|p| (*p).to_string()).collect(),
        }
    }

    /// The suffix used to build the emitted name of output `index` (never used for index 0,
    /// which always aliases the block's own card name): the declared output name where the
    /// family has a `names_param`, else the port id itself.
    pub fn output_suffix(&self, block: &Block, index: usize, port: &str) -> String {
        let declared = self
            .dynamic_outputs
            .as_ref()
            .and_then(|d| d.names_param)
            .and_then(|p| block.params.get(p))
            .and_then(Value::as_array)
            .and_then(|names| names.get(index))
            .map(render_value);
        match declared {
            Some(name) if !name.is_empty() => name,
            _ => port.to_string(),
        }
    }
}

/// The one name a block is known by in emitted netlist text.
///
/// For a type that emits **both** an element card and a `kind=` card (an ideal switch/diode),
/// the two lines MUST carry the same name: `general-mna` joins them by name, and its diode
/// stamping introduces the symbol `<name>_G` that the `kind=` card's own entry has to resolve.
/// Emitting `Dlega_high d s idealswitchmodel` next to `lega_high kind=ideal_switch ...` fails at
/// solve time with `MissingSymbol("Dlega_high_G")` -- found for real by running a compiled
/// netlist, not by inspection.
pub fn card_name(id: &str, spec: &TypeSpec) -> String {
    match spec.device_letter {
        Some(letter) => element_name(id, letter),
        None => id.to_string(),
    }
}

/// The emitted element name for a block: its own id when that already starts with the required
/// device letter (case-insensitively), else the letter prefixed onto it.
pub fn element_name(id: &str, letter: char) -> String {
    match id.chars().next() {
        Some(first) if first.eq_ignore_ascii_case(&letter) => id.to_string(),
        _ => format!("{letter}{id}"),
    }
}

/// Renders an `f64` as a netlist number token: integral values without a spurious `.0`,
/// very small/large magnitudes in exponent form (`2.2e-9` rather than `0.0000000022`), never
/// in a locale-dependent form. Both forms are accepted by `spice-lsp/docs/GRAMMAR.md` §2.
pub fn format_number(v: f64) -> String {
    if !v.is_finite() {
        return "0".to_string();
    }
    if v == 0.0 {
        return "0".to_string();
    }
    if v.fract() == 0.0 && v.abs() < 1e15 {
        return format!("{}", v as i64);
    }
    if v.abs() < 1e-4 || v.abs() >= 1e15 {
        return format!("{v:e}");
    }
    format!("{v}")
}

/// Renders a JSON param value as a netlist token. Numbers are rendered without a trailing
/// `.0` where they are integral, and never in a locale-dependent form; a JSON array becomes a
/// bracketed Python-style list literal, which is exactly what §12's grammar accepts for
/// matrix/vector fields (`a=[[1,2],[3,4]]`) — with **no whitespace**, since a field's value is
/// a single whitespace-free token.
pub fn render_value(value: &Value) -> String {
    match value {
        Value::Null => "0".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => format_number(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let inner: Vec<String> = items.iter().map(render_value).collect();
            format!("[{}]", inner.join(","))
        }
        Value::Object(_) => value.to_string().replace(' ', ""),
    }
}

/// One node of an expanded sub-element: where it comes from.
#[derive(Debug, Clone, Copy)]
pub enum SubNode {
    /// One of the parent block's own ports -- resolves to whatever net the sheet wired it to.
    Port(&'static str),
    /// A node private to this expansion, emitted as `<block id>_<name>` so two instances of the
    /// same composite never collide.
    Internal(&'static str),
    /// The global reference node.
    Ground,
}

/// What follows the nodes on one expanded sub-element card.
#[derive(Debug, Clone, Copy)]
pub enum SubTail {
    /// A parameter of the parent block, rendered as the value.
    Value(&'static str),
    /// Fixed text.
    Literal(&'static str),
    /// A sibling sub-element's emitted *name*, then a parent param -- `F` and `H` cards, whose
    /// controlling quantity is the current through another element.
    SiblingThenValue {
        sibling: &'static str,
        value: &'static str,
    },
    /// Two sibling names then a parameter -- the `K` coupling card.
    TwoSiblingsThenValue {
        a: &'static str,
        b: &'static str,
        value: &'static str,
    },
}

/// One element card inside a composite block's expansion.
///
/// A composite is emitted *inline*, not as a `.SUBCKT`: each instance substitutes its own
/// parameter values straight into its own cards. That sidesteps subcircuit parameter passing
/// entirely -- `general-mna` has no `.param` -- and it means a composite costs the solver
/// nothing it does not already understand, because every card emitted is an ordinary element
/// card it already parses.
#[derive(Debug, Clone, Copy)]
pub struct SubElement {
    /// Appended to the parent block's id to name this card, after the device letter.
    pub suffix: &'static str,
    pub device_letter: char,
    pub nodes: &'static [SubNode],
    pub tail: SubTail,
}

/// A parameter a catalogue once offered that no card reads, with the values the engine's
/// behaviour actually matches.
///
/// A document that still asks for an unimplemented value is **refused** by name
/// ([`super::CompileError::RetiredParam`]) rather than compiled into something else. An empty
/// value, or one the engine implements, passes -- there is nothing to warn anybody about.
///
/// **Empty since gsim-core#127.** Its one entry was `control.pid`'s `form`, which offered
/// `parallel` or `ideal` while the card implemented only the parallel sum, so `ideal` was
/// refused rather than compiled into the other transfer function. Both forms now compile (see
/// [`FieldSpec::PidGains`]). The table, its error and its L4 code are kept deliberately as the
/// place the next retired parameter goes (gsim-core#185): `docs/contract/l4-diagnostics.md`
/// records this as the one stated exception to "a fixture records what a producer can emit today".
pub const RETIRED_PARAMS: &[(&str, &str, &[&str])] = &[];

/// The type a sheet drew `converter.sig2phys` as before 0.21.0.
///
/// The raw converter stamped nothing and was read by name, so it was the one component that let
/// a signal cross into the circuit without owning the crossing. It is out of the library and the
/// registry since gsim-core#287, and a sheet that still draws it is refused as
/// [`super::CompileError::Sig2PhysRetired`], which says what to draw instead, rather than as an
/// unknown type. Its library aliases (`sig2phys`, `s2p`) were palette search words: neither is a
/// dotted type, so no block can carry one.
pub const RETIRED_SIG2PHYS: &str = "converter.sig2phys";

macro_rules! rc {
    ($type_name:literal, $letter:literal, $ports:expr, $value:literal) => {
        TypeSpec {
            device_letter: Some($letter),
            node_ports: $ports,
            tail: ElementTail::Value($value),
            ..TypeSpec::empty($type_name)
        }
    };
}

/// `NAME kind=<kind> inputs=<in ports, in order> outputs=<the three output names>` — the
/// whole shape of every coordinate-transform card.
macro_rules! transform {
    ($type_name:literal, $kind:literal, $inputs:expr, $outputs:expr) => {
        TypeSpec {
            kind: Some(KindSpec {
                kind: KindName::Fixed($kind),
                fields: &[
                    FieldSpec::Refs {
                        field: "inputs",
                        ports: $inputs,
                    },
                    FieldSpec::Outputs { field: "outputs" },
                ],
            }),
            output_ports: $outputs,
            ..TypeSpec::empty($type_name)
        }
    };
}

/// A script-hosted block (`cscript`/`pyblock`/`pyfunc`/`octfunc`/`octblock`): the given
/// source-locating fields, then the `inputs=`/`outputs=` lists whose lengths are this
/// instance's own `input_names`/`output_names` parameters — exactly the arity the GSF v2
/// fixtures' `for_each` port emission uses.
macro_rules! script_block {
    ($type_name:literal, $kind:literal, [$($field:expr),* $(,)?]) => {
        TypeSpec {
            kind: Some(KindSpec {
                kind: KindName::Fixed($kind),
                fields: &[
                    $($field,)*
                    FieldSpec::RefsIndexed {
                        field: "inputs",
                        prefix: "in",
                        arity: Arity::ParamLen("input_names"),
                    },
                    FieldSpec::Outputs { field: "outputs" },
                ],
            }),
            dynamic_outputs: Some(DynamicOutputs {
                prefix: "out",
                arity: Arity::ParamLen("output_names"),
                names_param: Some("output_names"),
            }),
            ..TypeSpec::empty($type_name)
        }
    };
}

/// `control.pid`'s `clamp` value that reads the clamp from two signal pins (#257).
const SIGNAL_CLAMP: &[&str] = &["signal"];
const PID_CLAMP_LO: FieldSpec = req("clamp_lo", "clamp_lo");
const PID_CLAMP_HI: FieldSpec = req("clamp_hi", "clamp_hi");
const PID_CLAMP_LO_IN: FieldSpec = FieldSpec::Ref {
    field: "clamp_lo_in",
    port: "clamp_lo",
};
const PID_CLAMP_HI_IN: FieldSpec = FieldSpec::Ref {
    field: "clamp_hi_in",
    port: "clamp_hi",
};

const fn req(field: &'static str, param: &'static str) -> FieldSpec {
    FieldSpec::Param {
        field,
        param,
        required: true,
    }
}

const fn opt(field: &'static str, param: &'static str) -> FieldSpec {
    FieldSpec::Param {
        field,
        param,
        required: false,
    }
}

/// A signal-flow block with exactly one implicit output (`out`) and no element card.
macro_rules! signal_block {
    ($type_name:literal, $kind:expr, [$($field:expr),* $(,)?]) => {
        TypeSpec {
            kind: Some(KindSpec {
                kind: $kind,
                fields: &[$($field,)*],
            }),
            output_ports: &["out"],
            ..TypeSpec::empty($type_name)
        }
    };
}

/// `general-mna`'s `build_kind` has **no `mathfn1`/`mathfn2`/`mathfn3` arm at all**: its final
/// `other =>` fallback tries `MathFn1::from_name(other)`, then `MathFn2`, then `MathFn3`, then
/// `LogicOp`, then `FlipFlopKind` — so the netlist form is `kind=sgn`, not
/// `kind=mathfn1 fn=sgn`, and likewise `kind=and` / `kind=dff`. Each map below is
/// value-for-value that family's own `from_name` table (in
/// `general-simulator/crates/continuous-blocks/src/{waveform_arithmetic,logic}.rs`), which is
/// also exactly the alternation each fixture's `fn`/`op`/`kind` regex already validates.
///
/// The `...wave` sources are named that way *because* of this fallback: a bare `kind=sin` is
/// already `MathFn1::Sin` (`sin(x)` of an input signal), so the time-varying source had to be
/// `kind=sinwave`. See `system_builder.rs`'s own comment above the `"sinwave"` arm.
const MATH_FN1: &[(&str, &str)] = &[
    ("abs", "abs"),
    ("acos", "acos"),
    ("acosh", "acosh"),
    ("asin", "asin"),
    ("asinh", "asinh"),
    ("atan", "atan"),
    ("atanh", "atanh"),
    ("buf", "buf"),
    ("ceil", "ceil"),
    ("cos", "cos"),
    ("cosh", "cosh"),
    ("exp", "exp"),
    ("floor", "floor"),
    ("int", "int"),
    ("inv", "inv"),
    ("ln", "ln"),
    ("log10", "log10"),
    ("round", "round"),
    ("sgn", "sgn"),
    ("sin", "sin"),
    ("sinh", "sinh"),
    ("sqrt", "sqrt"),
    ("tan", "tan"),
    ("tanh", "tanh"),
    ("u", "u"),
    ("uramp", "uramp"),
];

const MATH_FN2: &[(&str, &str)] = &[
    ("atan2", "atan2"),
    ("anglewrap", "anglewrap"),
    ("hypot", "hypot"),
    ("max", "max"),
    ("min", "min"),
    ("pow", "pow"),
    ("pwr", "pwr"),
    ("pwrs", "pwrs"),
];

const MATH_FN3: &[(&str, &str)] = &[("if", "if"), ("limit", "limit")];

const LOGIC_OPS: &[(&str, &str)] = &[
    ("and", "and"),
    ("or", "or"),
    ("xor", "xor"),
    ("nand", "nand"),
    ("nor", "nor"),
    ("xnor", "xnor"),
    ("not", "not"),
];

const FLIP_FLOP_KINDS: &[(&str, &str)] = &[("dff", "dff"), ("jkff", "jkff"), ("tff", "tff")];

/// The guarded inner specs, as named consts: a [`FieldSpec::Guarded`] holds a
/// `&'static FieldSpec`, and naming each one keeps the registry entries readable.
const GATE_UNARY_IN: FieldSpec = FieldSpec::Ref {
    // The unary arm reads `in=`, but GSF v2's `logic.gate` numbers even its single pin `in0`
    // (its `for_each` is `if(params.op == 'not', range(1), range(params.n_operands))`), so the
    // field name and the port id genuinely differ here.
    field: "in",
    port: "in0",
};
const GATE_INPUTS: FieldSpec = FieldSpec::RefsIndexed {
    field: "inputs",
    prefix: "in",
    arity: Arity::ParamCount("n_operands"),
};
const FF_D: FieldSpec = FieldSpec::Ref {
    field: "d",
    port: "d",
};
const FF_T: FieldSpec = FieldSpec::Ref {
    field: "t",
    port: "t",
};
const FF_J: FieldSpec = FieldSpec::Ref {
    field: "j",
    port: "j",
};
const FF_K: FieldSpec = FieldSpec::Ref {
    field: "k",
    port: "k",
};
const COUNTER_MODULUS: FieldSpec = FieldSpec::Param {
    field: "modulus",
    param: "modulus",
    required: false,
};

const NOT_OP: &[&str] = &["not"];
const DFF: &[&str] = &["dff"];
const TFF: &[&str] = &["tff"];
const JKFF: &[&str] = &["jkff"];
const UNBOUNDED_MODULUS: &[&str] = &["0"];

const TWO_PIN: &[&str] = &["p", "n"];
const SOURCE_PINS: &[&str] = &["p", "n"];
const ABC: &[&str] = &["a", "b", "c"];
const ALPHA_BETA_ZERO: &[&str] = &["alpha", "beta", "zero"];
const DQ_ZERO_THETA: &[&str] = &["d", "q", "zero", "theta"];
const DQ_ZERO_OUT: &[&str] = &["d", "q", "zero_out"];

/// Every type the compiler knows how to emit.
///
/// # `in=` versus `inputs=`
///
/// These are **not** interchangeable in `general-mna`. Its `build_kind` reads one or the other
/// per family, from `fields` directly:
///
/// | input field(s) | families |
/// |---|---|
/// | `in=` (single) | `gain`, `vco`, `saturation`, `hysteresis`, `pwm`, `tf`, `discretetf`, `sig2phys`, `pid`, `discretepid`, `table`, every `MathFn1` (`sin`/`sgn`/…), `not` |
/// | `inputs=` (comma-joined) | `pspwm`, `pmsm`, the six coordinate transforms, `product`, `sum`, every non-`not` logic gate |
/// | `inputs=` with `in=` as the one-input special case | `statespace`, `discretestatespace`, the script-hosted families |
/// | numbered `in1=`/`in2=`/`in3=` | every `MathFn2` (`atan2`/`max`/…) and `MathFn3` (`if`/`limit`) |
/// | named per-role fields | `srlatch` (`set=`/`reset=`), `counter` (`clk=`/`up_down=`/`reset=`), flip-flops (`clk=` plus `d=`/`t=`/`j=`+`k=`, optional `reset=`) |
/// | none at all | `const`, `time`, `phys2sig`, and the four `…wave` sources |
///
/// Getting this wrong produces `device '<name>' missing field 'in'` at load time, not a silent
/// mis-simulation -- but it is still a netlist that never runs, so each entry below names its
/// source arm.
///
/// # Other gotchas found by reading the real arms
///
/// * **There is no `mathfn1`/`logicgate`/`flipflop` kind.** `build_kind`'s final `other =>`
///   fallback resolves the `kind=` token through `MathFn1::from_name`, then `MathFn2`, `MathFn3`,
///   `LogicOp`, `FlipFlopKind` -- so it is `kind=sgn`, `kind=and`, `kind=dff`, never
///   `kind=mathfn1 fn=sgn`. That is also why the transient sources are `kind=sinwave` and not
///   `kind=sin`: the latter was already taken by `MathFn1::Sin`.
/// * **List fields come in two incompatible renderings.** `signs=` (and any `inputs=`) is split
///   on `,` and parsed entry by entry, so it must be bare (`signs=1,-1`); `a=`/`b=`/`points=` go
///   through `parse_matrix_rows`, which wants the bracketed literal (`points=[[0,0],[1,1]]`).
///   See [`FieldSpec::ParamList`].
/// * **Presence, not value, decides shape** for `counter`'s `up_down=`/`reset=` and a
///   flip-flop's `reset=` (`fields.contains_key(...)`), so an unwired optional pin must emit no
///   field at all -- see [`FieldSpec::OptionalRef`].
/// * **`counter`'s `modulus=0` is a run-time panic, not "unbounded"** (`count.rem_euclid(0)`);
///   omitting the field is what gives an unbounded counter.
/// * **`pid`'s and `discretepid`'s `clamp_lo=`/`clamp_hi=` are required**, with no engine-side
///   default.
///
/// Seeded with exactly the set a switching-converter acceptance circuit needs (that circuit
/// compiling and running is the acceptance bar), then extended across **every**
/// `tests/fixtures/general_simulator/*.json` family --
/// `tests/general_simulator_registry_coverage.rs` is the regression that keeps the two lists in
/// sync. An unregistered type is a hard `CompileError::UnknownType`, never a silently-dropped
/// block.
pub const REGISTRY: &[TypeSpec] = &[
    // -- structural ---------------------------------------------------------
    TypeSpec {
        structural: true,
        ..TypeSpec::empty("routing.ground")
    },
    TypeSpec {
        structural: true,
        ..TypeSpec::empty("spice-subckt.boundary")
    },
    // A wire tap. The front end splices one of these in when a branch is landed on an existing
    // conductor instead of on a port, so it is created by drawing, never placed from a palette
    // — and it had no entry here at all, which made every tapped schematic fail to compile with
    // `unknown-type: block 'junction-...' has type 'routing.junction'`. Structural like a
    // ground: it carries no device, and the net walk already merges the conductors that meet at
    // its `node` port.
    TypeSpec {
        structural: true,
        ..TypeSpec::empty("routing.junction")
    },
    // A scope is a display concern: it has no netlist spelling and needs none, because the
    // trace already carries every signal the run produced. Structural like a ground, so that
    // dropping a scope on an output -- the ordinary thing to do -- compiles instead of failing
    // the whole document with `unknown-type`. Both catalogue spellings are here: the palette
    // carries `sinks.scope` and `signal-flow.sink.scope`, and a sheet can hold either.
    TypeSpec {
        structural: true,
        ..TypeSpec::empty("sinks.scope")
    },
    TypeSpec {
        structural: true,
        ..TypeSpec::empty("signal-flow.sink.scope")
    },
    // Goto/From are pure connectivity annotations: `structural` keeps both out of the emitted
    // netlist entirely, and `super::routing` rewrites every reference that lands on a
    // `routing.from` to the real driver behind its matched `routing.goto`. See that module.
    TypeSpec {
        structural: true,
        ..TypeSpec::empty("routing.goto")
    },
    TypeSpec {
        structural: true,
        // A `From` *is* a driver as far as wire adjacency is concerned, so it declares its `out`
        // port: `Scope::peer_of` prefers a peer with a known output when a port carries several
        // wires (the chained fan-out convention), and a From must win that preference like any
        // other source. The recorded name is never emitted -- `ref_name` substitutes the real
        // driver's name before it is ever read.
        output_ports: &["out"],
        ..TypeSpec::empty("routing.from")
    },
    // A subsystem's boundary, from the inside. The editor synthesizes one of these per wire
    // that crosses a selection when a user groups blocks into a subsystem, so like a
    // `routing.junction` it is created by an editing gesture and never picked up from a
    // palette — and like a `spice-subckt.boundary` it only *marks* an interface, which is what
    // makes it structural: the body's contents emit, the boundary itself has no card.
    //
    // Both need a library entry even so, which no other structural type does except the
    // palette five: the editor reads its ports, its symbol and its `id`/`kind` params out of
    // the generated catalogue in order to draw and parametrise the blocks it just created. See
    // `docs/decisions/0007`, which this pair is the reason to amend: the library holds the
    // universals that *need describing to a front end*, not the ones a user places.
    TypeSpec {
        structural: true,
        // An inport drives the wire that continues into the body, so it declares its `out`
        // port for the same reason `routing.from` does: `Scope::peer_of` prefers a peer with a
        // known output when a port carries several wires, and a boundary source has to win
        // that preference like any other driver.
        output_ports: &["out"],
        ..TypeSpec::empty("hierarchy.inport")
    },
    TypeSpec {
        structural: true,
        ..TypeSpec::empty("hierarchy.outport")
    },
    // A virtual subsystem: blocks drawn together, and nothing else. Structural because by the
    // time any target is called there is none left -- `super::hierarchy` inlines its contents
    // and splices its ports through as the first step of a compile -- and listed here so that
    // `universal_types()` and the capability manifest report it, which is how the editor knows
    // it may draw one without asking (`docs/decisions/0008` §2, gsim-core#88). The atomic,
    // enabled and triggered variants are deliberately absent: they carry execution semantics.
    TypeSpec {
        structural: true,
        ..TypeSpec::empty("hierarchy.subsystem.virtual")
    },
    // The three bus blocks. Universal for the same reason a Goto is — bundling signals onto one
    // wire is a *wire* concept, it means the same thing on every sheet, and `super::bus`
    // resolves it into the N plain signals the bundle was built from before any target is
    // called. The engine gains no bundle: a `kind=` field takes one signal reference, and after
    // that pass one signal reference is all it is handed. See
    // `docs/decisions/0011-the-bus-type.md`.
    //
    // A creator's member inputs are `in0..in{n-1}`, one per member of the *declared* type, so
    // their count is not a parameter of this block and there is no arity here to read it from.
    // Its `out` is declared for the reason `routing.from`'s is: `Scope::peer_of` prefers a peer
    // with a known output, and a bundle's source has to win that preference like any other
    // driver. The recorded name is never emitted -- `ref_name` substitutes the real driver.
    TypeSpec {
        structural: true,
        output_ports: &["out"],
        ..TypeSpec::empty("routing.bus_creator")
    },
    // A selector's pins are per-instance: one per entry of its own `select` list, which names
    // the members it breaks out. `NameListLen` rather than `ParamLen` because the list is
    // commas, not characters -- see that variant.
    TypeSpec {
        structural: true,
        dynamic_outputs: Some(DynamicOutputs {
            prefix: "out",
            arity: Arity::NameListLen("select"),
            // No `outputs=` list to name: nothing of this block reaches a card, so the only
            // use of these ids is resolving a reference back to the member's real driver.
            names_param: None,
        }),
        ..TypeSpec::empty("routing.bus_selector")
    },
    TypeSpec {
        structural: true,
        output_ports: &["out"],
        ..TypeSpec::empty("routing.bus_assignment")
    },
    // -- passives -----------------------------------------------------------
    rc!("passive.resistor", 'R', TWO_PIN, "R"),
    // `IC` is an element field in SPICE (`C1 p n 1u ic=400`) and in `general-mna`, whose
    // `accepted_fields` lists `ic` for `C` and `L` and refuses any other key rather than
    // dropping it. Omitted at its catalogue default of 0, which means "nothing declared" --
    // see `FieldSpec::ParamUnless` for why `ic=0` is not the same netlist as no `ic`.
    TypeSpec {
        element_fields: &[FieldSpec::ParamUnless {
            field: "ic",
            param: "IC",
            means_nothing: 0.0,
        }],
        ..rc!("passive.capacitor", 'C', TWO_PIN, "C")
    },
    TypeSpec {
        element_fields: &[FieldSpec::ParamUnless {
            field: "ic",
            param: "IC",
            means_nothing: 0.0,
        }],
        ..rc!("passive.inductor", 'L', TWO_PIN, "L")
    },
    // -- independent sources ------------------------------------------------
    rc!("source.voltage.dc", 'V', SOURCE_PINS, "V"),
    rc!("source.current.dc", 'I', SOURCE_PINS, "I"),
    // `V<name> p n SIN(VO VA FREQ TD THETA PHASE)` -- the catalogue's own field names
    // (`VO`/`VA`/`FREQ`/`TD`/`THETA`/`PHASE`) already match `general-mna`'s SIN() order and
    // units (PHASE in degrees) exactly, so this is a direct field-for-field passthrough, not a
    // translation.
    TypeSpec {
        device_letter: Some('V'),
        node_ports: SOURCE_PINS,
        tail: ElementTail::Sin {
            v0: "VO",
            va: "VA",
            freq: "FREQ",
            td: "TD",
            theta: "THETA",
            phase: "PHASE",
        },
        ..TypeSpec::empty("source.voltage.sin")
    },
    // `V<name> p n PULSE(V1 V2 TD TR TF PW PER)`. The netlist grammar has accepted this since
    // before the compile registry existed -- `device V accepts SIN/PULSE/EXP/PWL/SFFM` is the
    // parser's own error -- but no *type* emitted it, so a schematic could not place a pulse
    // source at all while a hand-written deck could use one freely. Field names match the
    // catalogue's own, as the sine source's already do.
    TypeSpec {
        device_letter: Some('V'),
        node_ports: SOURCE_PINS,
        tail: ElementTail::Pulse {
            v1: "V1",
            v2: "V2",
            td: "TD",
            tr: "TR",
            tf: "TF",
            pw: "PW",
            per: "PER",
        },
        ..TypeSpec::empty("source.voltage.pulse")
    },
    // The remaining transient source shapes the netlist grammar accepts. `general-mna`'s own
    // parser error names the full set -- `device V accepts SIN/PULSE/EXP/PWL/SFFM` -- and
    // `transient_source.rs` implements every one, but only DC, SIN and PULSE had a type here,
    // so three shapes the engine can solve could not be drawn and two that existed for `V` had
    // no `I` counterpart. Parameter names are the catalogue's own throughout, which is why the
    // current sources' levels are `I1`/`I2` while the voltage sources' are `V1`/`V2`.
    //
    // PWL first, because it is the one that cannot be substituted: a measured waveform, a
    // datasheet curve or a recorded gate pattern has no other way into a drawn schematic.
    TypeSpec {
        device_letter: Some('V'),
        node_ports: SOURCE_PINS,
        tail: ElementTail::Pwl { points: "points" },
        ..TypeSpec::empty("source.voltage.pwl")
    },
    TypeSpec {
        device_letter: Some('I'),
        node_ports: SOURCE_PINS,
        tail: ElementTail::Pwl { points: "points" },
        ..TypeSpec::empty("source.current.pwl")
    },
    TypeSpec {
        device_letter: Some('V'),
        node_ports: SOURCE_PINS,
        tail: ElementTail::Exp {
            v1: "V1",
            v2: "V2",
            td1: "TD1",
            tau1: "TAU1",
            td2: "TD2",
            tau2: "TAU2",
        },
        ..TypeSpec::empty("source.voltage.exp")
    },
    TypeSpec {
        device_letter: Some('I'),
        node_ports: SOURCE_PINS,
        tail: ElementTail::Exp {
            v1: "I1",
            v2: "I2",
            td1: "TD1",
            tau1: "TAU1",
            td2: "TD2",
            tau2: "TAU2",
        },
        ..TypeSpec::empty("source.current.exp")
    },
    TypeSpec {
        device_letter: Some('V'),
        node_ports: SOURCE_PINS,
        tail: ElementTail::Sffm {
            vo: "VO",
            va: "VA",
            fc: "FC",
            mdi: "MDI",
            fs: "FS",
        },
        ..TypeSpec::empty("source.voltage.sffm")
    },
    TypeSpec {
        device_letter: Some('I'),
        node_ports: SOURCE_PINS,
        tail: ElementTail::Sffm {
            vo: "VO",
            va: "VA",
            fc: "FC",
            mdi: "MDI",
            fs: "FS",
        },
        ..TypeSpec::empty("source.current.sffm")
    },
    // The two `I` counterparts of shapes `V` already had. `I` takes the same time functions as
    // `V` in the grammar, so a current source being DC-only was a gap in this registry rather
    // than in the engine.
    TypeSpec {
        device_letter: Some('I'),
        node_ports: SOURCE_PINS,
        tail: ElementTail::Sin {
            v0: "VO",
            va: "VA",
            freq: "FREQ",
            td: "TD",
            theta: "THETA",
            phase: "PHASE",
        },
        ..TypeSpec::empty("source.current.sin")
    },
    TypeSpec {
        device_letter: Some('I'),
        node_ports: SOURCE_PINS,
        tail: ElementTail::Pulse {
            v1: "I1",
            v2: "I2",
            td: "TD",
            tr: "TR",
            tf: "TF",
            pw: "PW",
            per: "PER",
        },
        ..TypeSpec::empty("source.current.pulse")
    },
    // -- signal-controlled sources -------------------------------------------
    //
    // The one way a signal enters the electrical domain as a source: `V<name> p n <name>_u`
    // plus `<name>_u kind=sig2phys domain=... in=<driver of u>`. See ElementTail::SignalDriven.
    TypeSpec {
        device_letter: Some('V'),
        node_ports: SOURCE_PINS,
        tail: ElementTail::SignalDriven {
            domain: "voltage",
            input: "u",
        },
        ..TypeSpec::empty("source.voltage.signal")
    },
    TypeSpec {
        device_letter: Some('I'),
        node_ports: SOURCE_PINS,
        tail: ElementTail::SignalDriven {
            domain: "current",
            input: "u",
        },
        ..TypeSpec::empty("source.current.signal")
    },
    // -- 3-port sensors (#266): a circuit quantity out as a signal -----------
    TypeSpec {
        device_letter: Some('V'),
        node_ports: SOURCE_PINS,
        tail: ElementTail::Literal("0"),
        output_ports: &["i"],
        sensor: Some(Sensor::Current),
        ..TypeSpec::empty("sensor.current")
    },
    TypeSpec {
        unstamped_ports: SOURCE_PINS,
        output_ports: &["v"],
        sensor: Some(Sensor::Voltage),
        ..TypeSpec::empty("sensor.voltage")
    },
    // -- composites: emitted inline as several ordinary cards ----------------
    //
    // The ideal transformer is the E/F pair below, wired up once here instead of by hand on
    // every sheet that needs one. `E` forces the secondary voltage to `n` times the primary;
    // `F` forces the primary current to `n` times the current through that same `E`, which is
    // what makes the power balance and the element lossless. Both halves are required: an `E`
    // alone is a voltage amplifier that draws no primary current.
    TypeSpec {
        expansion: Some(&[
            SubElement {
                suffix: "sec",
                device_letter: 'E',
                nodes: &[
                    SubNode::Port("p2"),
                    SubNode::Port("n2"),
                    SubNode::Port("p1"),
                    SubNode::Port("n1"),
                ],
                tail: SubTail::Value("n"),
            },
            // The node order here is n1 then p1, not p1 then n1, and that is load-bearing.
            // `F` senses the branch current of the `E` above, whose reference direction is
            // opposite to the secondary current flowing out into the load -- the current
            // leaves the source at its negative terminal. Writing the nodes the other way
            // round makes the element deliver power instead of transferring it, and the
            // diode complementarity solve then fails to converge rather than giving a
            // visibly wrong answer.
            SubElement {
                suffix: "pri",
                device_letter: 'F',
                nodes: &[SubNode::Port("n1"), SubNode::Port("p1")],
                tail: SubTail::SiblingThenValue {
                    sibling: "sec",
                    value: "n",
                },
            },
        ]),
        ..TypeSpec::empty("passive.transformer")
    },
    // Two real inductors plus a `K` coupling card -- the magnetising inductance is physical
    // here, unlike the ideal transformer above, so this is the one to reach for when the
    // magnetising current matters.
    TypeSpec {
        expansion: Some(&[
            SubElement {
                suffix: "a",
                device_letter: 'L',
                nodes: &[SubNode::Port("p1"), SubNode::Port("n1")],
                tail: SubTail::Value("L1"),
            },
            SubElement {
                suffix: "b",
                device_letter: 'L',
                nodes: &[SubNode::Port("p2"), SubNode::Port("n2")],
                tail: SubTail::Value("L2"),
            },
            SubElement {
                suffix: "k",
                device_letter: 'K',
                nodes: &[],
                tail: SubTail::TwoSiblingsThenValue {
                    a: "a",
                    b: "b",
                    value: "k",
                },
            },
        ]),
        ..TypeSpec::empty("passive.mutual_inductor")
    },
    // Three coupled windings (#258): three inductors and the three pairwise `K` cards, which
    // `general-mna` stamps one mutual inductance each, so a centre-tapped secondary keeps its
    // leakage model instead of becoming two ideal transformers. Each coupling has its own
    // coefficient, because a centre-tapped secondary's two halves are usually coupled more
    // tightly to each other than to the primary.
    TypeSpec {
        expansion: Some(&[
            SubElement {
                suffix: "a",
                device_letter: 'L',
                nodes: &[SubNode::Port("p1"), SubNode::Port("n1")],
                tail: SubTail::Value("L1"),
            },
            SubElement {
                suffix: "b",
                device_letter: 'L',
                nodes: &[SubNode::Port("p2"), SubNode::Port("n2")],
                tail: SubTail::Value("L2"),
            },
            SubElement {
                suffix: "c",
                device_letter: 'L',
                nodes: &[SubNode::Port("p3"), SubNode::Port("n3")],
                tail: SubTail::Value("L3"),
            },
            SubElement {
                suffix: "ab",
                device_letter: 'K',
                nodes: &[],
                tail: SubTail::TwoSiblingsThenValue {
                    a: "a",
                    b: "b",
                    value: "k12",
                },
            },
            SubElement {
                suffix: "ac",
                device_letter: 'K',
                nodes: &[],
                tail: SubTail::TwoSiblingsThenValue {
                    a: "a",
                    b: "c",
                    value: "k13",
                },
            },
            SubElement {
                suffix: "bc",
                device_letter: 'K',
                nodes: &[],
                tail: SubTail::TwoSiblingsThenValue {
                    a: "b",
                    b: "c",
                    value: "k23",
                },
            },
        ]),
        ..TypeSpec::empty("passive.three_winding_inductor")
    },
    // Same shape, the catalogue's other spelling of it; its coupling param is capital `K` and
    // its two inductances name sibling blocks rather than carrying values, so only the
    // coupling differs in the rendering.
    TypeSpec {
        expansion: Some(&[
            SubElement {
                suffix: "a",
                device_letter: 'L',
                nodes: &[SubNode::Port("p1"), SubNode::Port("n1")],
                tail: SubTail::Value("L1"),
            },
            SubElement {
                suffix: "b",
                device_letter: 'L',
                nodes: &[SubNode::Port("p2"), SubNode::Port("n2")],
                tail: SubTail::Value("L2"),
            },
            SubElement {
                suffix: "k",
                device_letter: 'K',
                nodes: &[],
                tail: SubTail::TwoSiblingsThenValue {
                    a: "a",
                    b: "b",
                    value: "K",
                },
            },
        ]),
        ..TypeSpec::empty("passive.inductor.coupled")
    },
    // -- dependent sources (the E/F pair a true ideal transformer is built from) --
    TypeSpec {
        device_letter: Some('E'),
        node_ports: &["p", "n", "cp", "cn"],
        tail: ElementTail::Value("gain"),
        ..TypeSpec::empty("source.dependent.vcvs")
    },
    TypeSpec {
        device_letter: Some('G'),
        node_ports: &["p", "n", "cp", "cn"],
        tail: ElementTail::Value("gain"),
        ..TypeSpec::empty("source.dependent.vccs")
    },
    TypeSpec {
        device_letter: Some('F'),
        node_ports: SOURCE_PINS,
        tail: ElementTail::ControlThenValue {
            control: "control",
            gain: "gain",
        },
        ..TypeSpec::empty("source.dependent.cccs")
    },
    TypeSpec {
        device_letter: Some('H'),
        node_ports: SOURCE_PINS,
        tail: ElementTail::ControlThenValue {
            control: "control",
            gain: "gain",
        },
        ..TypeSpec::empty("source.dependent.ccvs")
    },
    // -- switching devices: element card + kind= card, exactly as the real .cir writes them --
    TypeSpec {
        device_letter: Some('D'),
        node_ports: &["d", "s"],
        tail: ElementTail::Model("idealswitchmodel"),
        kind: Some(KindSpec {
            kind: KindName::Fixed("ideal_switch"),
            fields: &[
                FieldSpec::Param {
                    field: "r_on",
                    param: "r_on",
                    required: true,
                },
                // A `kind=ideal_switch` line describes two devices: a channel (`r_on`, above)
                // and an intrinsic body diode. Every field belonging to the diode says so, so
                // that reading a switch line tells you which of its two devices each number
                // describes. See GLODI-Engineering/general-mna#27 -- the unprefixed spellings
                // used to collide with a standalone diode's, and `v_th` in particular read as
                // the MOSFET gate threshold to every engineer while meaning the body diode's
                // forward drop.
                FieldSpec::Param {
                    field: "body_g_breakdown",
                    param: "body_g_breakdown",
                    required: true,
                },
                FieldSpec::Param {
                    field: "body_v_breakdown",
                    param: "body_v_breakdown",
                    required: true,
                },
                FieldSpec::Param {
                    field: "body_g_off",
                    param: "body_g_off",
                    required: true,
                },
                FieldSpec::Param {
                    field: "body_v_f",
                    param: "body_v_f",
                    required: true,
                },
                FieldSpec::Param {
                    field: "body_g_on",
                    param: "body_g_on",
                    required: true,
                },
                // The gate threshold, $V_{GS(th)}$. Optional in the netlist, where it defaults
                // to 0.5, so a schematic that does not set it emits nothing and gets the same
                // behaviour the hard-coded comparison had.
                FieldSpec::Param {
                    field: "v_gs_th",
                    param: "v_gs_th",
                    required: false,
                },
                // Every gate is block-driven -- general-mna rejects any other gate= spelling.
                FieldSpec::Literal {
                    field: "gate",
                    value: "block",
                },
                FieldSpec::GateDrive {
                    field: "ctrl",
                    port: "g",
                    reference: "s",
                },
            ],
        }),
        // The gate is an electrical terminal that stamps nothing: the ideal switch has no gate
        // capacitance or resistance, so what drives the gate is read off its net (#244).
        unstamped_ports: &["g"],
        ..TypeSpec::empty("ideal.switch")
    },
    TypeSpec {
        device_letter: Some('D'),
        node_ports: &["a", "k"],
        tail: ElementTail::Model("idealdiodemodel"),
        kind: Some(KindSpec {
            kind: KindName::Fixed("ideal_diode"),
            fields: &[
                FieldSpec::Param {
                    field: "g_breakdown",
                    param: "g_breakdown",
                    required: true,
                },
                FieldSpec::Param {
                    field: "v_breakdown",
                    param: "v_breakdown",
                    required: true,
                },
                FieldSpec::Param {
                    field: "g_off",
                    param: "g_off",
                    required: true,
                },
                FieldSpec::Param {
                    field: "v_f",
                    param: "v_f",
                    required: true,
                },
                FieldSpec::Param {
                    field: "g_on",
                    param: "g_on",
                    required: true,
                },
            ],
        }),
        ..TypeSpec::empty("ideal.diode")
    },
    // -- converters ---------------------------------------------------------
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::Fixed("phys2sig"),
            fields: &[
                FieldSpec::NetOrParam {
                    field: "node",
                    port: "in",
                    param: "node",
                },
                // `branch=` stays a parameter, deliberately (#91 item 3). A branch current
                // belongs to an *element*, not a net, and only the device letters in
                // `BRANCH_CURRENT_LETTERS` have one the solver solves for. Landing the wire on a
                // two-terminal element's pin could imply `branch=<element>`, but "the current
                // through this" and "the voltage here" are different gestures and must not be
                // guessed from one wire.
                FieldSpec::Param {
                    field: "branch",
                    param: "branch",
                    required: false,
                },
            ],
        }),
        output_ports: &["out"],
        unstamped_ports: &["in"],
        ..TypeSpec::empty("converter.phys2sig")
    },
    // -- signal sources -----------------------------------------------------
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::Fixed("const"),
            fields: &[FieldSpec::Param {
                field: "value",
                param: "value",
                required: true,
            }],
        }),
        output_ports: &["out"],
        ..TypeSpec::empty("source.const")
    },
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::Fixed("time"),
            fields: &[],
        }),
        output_ports: &["out"],
        ..TypeSpec::empty("source.time")
    },
    // Breakpoint sources (#255): `points=` is the same `parse_xy_points` list as `table`'s, and
    // `repeat=` is matched exactly against `true`, which is what `render_value` writes for a
    // JSON `true`. Left off, the engine holds the last value, the same as `repeat=false`.
    signal_block!(
        "source.pwc",
        KindName::Fixed("pwc"),
        [req("points", "points"), opt("repeat", "repeat")]
    ),
    signal_block!(
        "source.pwl",
        KindName::Fixed("pwl"),
        [req("points", "points"), opt("repeat", "repeat")]
    ),
    // -- PWM modulators -----------------------------------------------------
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::Fixed("pspwm"),
            fields: &[
                FieldSpec::Param {
                    field: "f_min",
                    param: "f_min",
                    required: true,
                },
                FieldSpec::Param {
                    field: "f_max",
                    param: "f_max",
                    required: true,
                },
                FieldSpec::Param {
                    field: "red",
                    param: "red",
                    required: false,
                },
                FieldSpec::Param {
                    field: "fed",
                    param: "fed",
                    required: false,
                },
                FieldSpec::Refs {
                    field: "inputs",
                    ports: &["freq", "phase", "duty"],
                },
                FieldSpec::Outputs { field: "outputs" },
            ],
        }),
        // general-mna's own default is [name, "{name}_comp"] -- matched by the emitter.
        output_ports: &["main", "comp"],
        ..TypeSpec::empty("power.pwm2")
    },
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::Fixed("pwm"),
            fields: &[
                FieldSpec::Param {
                    field: "freq",
                    param: "freq",
                    required: true,
                },
                FieldSpec::Param {
                    field: "red",
                    param: "red",
                    required: false,
                },
                FieldSpec::Param {
                    field: "fed",
                    param: "fed",
                    required: false,
                },
                // `kind=pwm` reads a *single* `in=` duty signal (only `pspwm` takes a
                // three-entry `inputs=` list), and the GSF v2 fixture's input pin is `in`.
                FieldSpec::Ref {
                    field: "in",
                    port: "in",
                },
                FieldSpec::Outputs { field: "outputs" },
            ],
        }),
        output_ports: &["main", "comp"],
        ..TypeSpec::empty("power.pwm1")
    },
    // -- plain signal-flow blocks (one implicit output aliased to the block's own name) --
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::Fixed("gain"),
            fields: &[
                req("k", "k"),
                FieldSpec::Ref {
                    field: "in",
                    port: "in",
                },
            ],
        }),
        output_ports: &["out"],
        ..TypeSpec::empty("control.gain")
    },
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::Fixed("saturation"),
            fields: &[
                // A single *symmetric* bound (`|y| <= limit`), not a lower/upper pair --
                // `BlockKind::Saturation`'s netlist form is
                // `NAME kind=saturation in=<signal> limit=<f64>`. The catalogue's own
                // `control.saturation` declares asymmetric `lo=`/`hi=` (default -1/1); a
                // document authored straight from that catalogue (every real instance in this
                // codebase's own schematics) therefore has no `limit=` param at all --
                // `SymmetricLimit` derives it from `hi`/`lo` when they are genuinely symmetric
                // (`hi == -lo`), which is what every case seen so far actually is.
                FieldSpec::SymmetricLimit {
                    field: "limit",
                    limit_param: "limit",
                    hi_param: "hi",
                    lo_param: "lo",
                },
                FieldSpec::Ref {
                    field: "in",
                    port: "in",
                },
            ],
        }),
        output_ports: &["out"],
        ..TypeSpec::empty("control.saturation")
    },
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::Fixed("vco"),
            fields: &[
                req("f_min", "f_min"),
                req("f_max", "f_max"),
                FieldSpec::Ref {
                    field: "in",
                    port: "in",
                },
            ],
        }),
        output_ports: &["out"],
        ..TypeSpec::empty("control.vco")
    },
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::Fixed("hysteresis"),
            fields: &[
                req("low", "low"),
                req("high", "high"),
                FieldSpec::Ref {
                    field: "in",
                    port: "in",
                },
            ],
        }),
        output_ports: &["out"],
        ..TypeSpec::empty("logic.hysteresis")
    },
    // -- linear dynamics: state-space and transfer function ------------------
    //
    // Field spellings read out of `general-mna/src/system_builder.rs`'s own `"statespace"` /
    // `"tf"` / `"discretestatespace"` / `"discretetf"` arms, not from the fixtures alone:
    //   * matrices are Python list literals (`a=[[1,2],[3,4]]`) -- `parse_matrix_rows` strips
    //     one layer of brackets and splits on *top-level* commas, which is exactly what
    //     `render_value` already produces for a nested JSON array;
    //   * `b=`/`c=` also accept a flat vector as SISO shorthand, and `d=` is optional
    //     (defaulting to an all-zero `q x p` matrix), so neither is forced here;
    //   * inputs go through `inputs=<sig,...>`; `in=` is that same field's one-input special
    //     case, so the list form covers both;
    //   * there is deliberately **no** `outputs=` field on either state-space arm -- see
    //     `TypeSpec::vector_output`.
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::Fixed("statespace"),
            fields: &[
                req("a", "a"),
                req("b", "b"),
                req("c", "c"),
                opt("d", "d"),
                FieldSpec::RefsIndexed {
                    field: "inputs",
                    prefix: "in",
                    arity: Arity::MatrixCols("b"),
                },
            ],
        }),
        output_ports: &["out0"],
        vector_output: true,
        ..TypeSpec::empty("control.state_space")
    },
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::Fixed("discretestatespace"),
            fields: &[
                req("a", "a"),
                req("b", "b"),
                req("c", "c"),
                opt("d", "d"),
                // `parse_required_periodic_sample_time`: mandatory here, unlike the optional
                // `ts=` on cscript/pyblock/pyfunc.
                req("ts", "ts"),
                FieldSpec::SampleOffset {
                    field: "to",
                    param: "to",
                    period: "ts",
                },
                FieldSpec::RefsIndexed {
                    field: "inputs",
                    prefix: "in",
                    arity: Arity::MatrixCols("b"),
                },
            ],
        }),
        output_ports: &["out0"],
        vector_output: true,
        ..TypeSpec::empty("control.discrete_state_space")
    },
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::Fixed("tf"),
            fields: &[
                req("num", "num"),
                req("den", "den"),
                // Genuinely SISO: the `"tf"` arm reads `in=` only, with no `inputs=` branch.
                FieldSpec::Ref {
                    field: "in",
                    port: "in",
                },
            ],
        }),
        output_ports: &["out"],
        ..TypeSpec::empty("control.transfer_function")
    },
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::Fixed("discretetf"),
            fields: &[
                req("num", "num"),
                req("den", "den"),
                req("ts", "ts"),
                FieldSpec::SampleOffset {
                    field: "to",
                    param: "to",
                    period: "ts",
                },
                FieldSpec::Ref {
                    field: "in",
                    port: "in",
                },
            ],
        }),
        output_ports: &["out"],
        ..TypeSpec::empty("control.discrete_transfer_function")
    },
    // -- coordinate transforms ----------------------------------------------
    //
    // `KindName::PerVariant` turns out **not** to be what this family needs: GSF v2 already
    // gives each transform its own dotted type (`control.transform.clarke`, ...) with its own
    // port names, and `system_builder.rs` matches
    // `"clarke" | "clarkeinv" | "park" | "parkinv" | "clarkepark" | "clarkeparkinv"` as six
    // distinct `kind=` strings with no selector parameter anywhere. So the mapping is one
    // fixed `kind=` per type -- a plain `KindName::Fixed`.
    //
    // Input order is `CoordinateTransform::call`'s own positional order
    // (`general-simulator/crates/continuous-blocks/src/coordinate_transforms.rs`), which
    // matches each fixture's left-side port order exactly. `outputs=` is always emitted (all
    // six have exactly three outputs), because the implicit default names come from
    // `CoordinateTransform::output_names()`, not from GSF v2's port ids -- and the two differ:
    // `control.transform.park`'s third *output* port is `zero_out`, its `zero` id being taken
    // by an input. Leaving the names implicit would make document port and netlist symbol
    // disagree.
    transform!("control.transform.clarke", "clarke", ABC, ALPHA_BETA_ZERO),
    transform!(
        "control.transform.clarke_inv",
        "clarkeinv",
        ALPHA_BETA_ZERO,
        ABC
    ),
    transform!(
        "control.transform.park",
        "park",
        &["alpha", "beta", "zero", "theta"],
        DQ_ZERO_OUT
    ),
    transform!(
        "control.transform.park_inv",
        "parkinv",
        DQ_ZERO_THETA,
        &["alpha", "beta", "zero_out"]
    ),
    transform!(
        "control.transform.clarke_park",
        "clarkepark",
        &["a", "b", "c", "theta"],
        &["d", "q", "zero"]
    ),
    transform!(
        "control.transform.clarke_park_inv",
        "clarkeparkinv",
        DQ_ZERO_THETA,
        ABC
    ),
    // -- machines -----------------------------------------------------------
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::Fixed("pmsm"),
            fields: &[
                req("r_s", "r_s"),
                req("l_d", "l_d"),
                req("l_q", "l_q"),
                req("lambda_pm", "lambda_pm"),
                req("pole_pairs", "pole_pairs"),
                req("inertia", "inertia"),
                req("friction", "friction"),
                // Exactly three, in this order -- system_builder.rs rejects any other count
                // with "kind='pmsm' needs 3 inputs (vd,vq,t_load)".
                FieldSpec::Refs {
                    field: "inputs",
                    ports: &["vd", "vq", "t_load"],
                },
                FieldSpec::Outputs { field: "outputs" },
            ],
        }),
        output_ports: &["id", "iq", "omega_m", "theta_e"],
        ..TypeSpec::empty("machine.pmsm")
    },
    // -- script-hosted blocks -----------------------------------------------
    //
    // Every field re-read out of `system_builder.rs`'s own arms rather than carried over from
    // `.cir` files skimmed earlier. The one real surprise: **`kind=cscript` takes `lib=`, not
    // `path=`** -- it names a precompiled shared object, not a source file. The GSF v2 fixture
    // agrees; its parameter really is `lib`. Everything else in the family takes `path=`, and
    // `pyfunc`/`octfunc`/`octblock` additionally require `function=`. `xc_count=` exists only
    // on the three *stateful* arms (`cscript`/`pyblock`/`octblock`); `pyfunc`/`octfunc` never
    // parse it, so it is not emitted for them. `ts=` is optional throughout (`ts=variable` is
    // accepted by the stateful three and rejected by the stateless two -- a distinction the
    // simulator enforces on the value, which passes through here verbatim).
    // A file-backed source: structurally a script block with no inputs at all. It locates a
    // file and declares its own outputs, one per column the document says the capture has.
    //
    // `output_names` is what makes the symbol drawable **without the file**. The column count
    // is a property of a file on disk, which no other type in this registry depends on, and a
    // schematic whose ports appear only when its data file happens to be present is a schematic
    // nobody can review. So the document carries the names the user chose, the ports come from
    // those, and a file that no longer matches is the engine's diagnostic -- not a sheet that
    // silently redraws itself.
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::Fixed("filewave"),
            fields: &[
                req("path", "path"),
                opt("time", "time"),
                opt("cols", "cols"),
                opt("interp", "interp"),
                opt("after", "after"),
                opt("tshift", "tshift"),
                opt("scale", "scale"),
                opt("offset", "offset"),
                FieldSpec::Outputs { field: "outputs" },
            ],
        }),
        dynamic_outputs: Some(DynamicOutputs {
            prefix: "out",
            arity: Arity::ParamLen("output_names"),
            names_param: Some("output_names"),
        }),
        ..TypeSpec::empty("source.file")
    },
    script_block!(
        "extensibility.cscript",
        "cscript",
        [
            req("lib", "lib"),
            opt("ts", "ts"),
            FieldSpec::SampleOffset {
                field: "to",
                param: "to",
                period: "ts"
            },
            opt("xc_count", "xc_count")
        ]
    ),
    script_block!(
        "extensibility.pyblock",
        "pyblock",
        [
            req("path", "path"),
            opt("ts", "ts"),
            FieldSpec::SampleOffset {
                field: "to",
                param: "to",
                period: "ts"
            },
            opt("xc_count", "xc_count")
        ]
    ),
    script_block!(
        "extensibility.pyfunc",
        "pyfunc",
        [
            req("path", "path"),
            req("function", "function"),
            opt("ts", "ts"),
            FieldSpec::SampleOffset {
                field: "to",
                param: "to",
                period: "ts"
            }
        ]
    ),
    script_block!(
        "extensibility.octfunc",
        "octfunc",
        [
            req("path", "path"),
            req("function", "function"),
            opt("ts", "ts"),
            FieldSpec::SampleOffset {
                field: "to",
                param: "to",
                period: "ts"
            }
        ]
    ),
    script_block!(
        "extensibility.octblock",
        "octblock",
        [
            req("path", "path"),
            req("function", "function"),
            opt("ts", "ts"),
            FieldSpec::SampleOffset {
                field: "to",
                param: "to",
                period: "ts"
            },
            opt("xc_count", "xc_count")
        ]
    ),
    // -- summation and product ----------------------------------------------
    //
    // Both read a comma-joined `inputs=`; neither has an `in=` special case. `sum` additionally
    // needs `signs=`, which is **not** a bracketed list literal -- see [`FieldSpec::ParamList`].
    // Its own arm hard-errors when `inputs` and `signs` differ in length, which is exactly the
    // invariant GSF v2 already enforces by generating one `in<i>` pin per `signs` entry.
    signal_block!(
        "control.sum",
        KindName::Fixed("sum"),
        [
            FieldSpec::RefsIndexed {
                field: "inputs",
                prefix: "in",
                arity: Arity::ParamLen("signs"),
            },
            FieldSpec::ParamList {
                field: "signs",
                param: "signs",
                required: true,
            },
        ]
    ),
    signal_block!(
        "control.product",
        KindName::Fixed("product"),
        [FieldSpec::RefsIndexed {
            field: "inputs",
            prefix: "in",
            arity: Arity::ParamCount("n_inputs"),
        }]
    ),
    // -- PID ----------------------------------------------------------------
    //
    // `kind=pid` takes a single `in=` error signal plus `kp`/`ki`/`kd`/`n` and a **required**
    // fixed anti-windup clamp pair (`clamp_lo=`/`clamp_hi=`): its arm reads
    // `PidClamp::Fixed(get("clamp_lo")?, get("clamp_hi")?)` with no default. The GSF v2 fixture
    // originally declared only kp/ki/kd/n, so every compiled PID would have failed at load with
    // `missing field 'clamp_lo'`; the two parameters were added to the fixture (defaulting to
    // +/-1e30, the same "effectively unbounded" sentinel `source.pulsewave`'s `pw`/`per` already
    // use) rather than emitted as optional, since an omitted clamp is not a thing the engine has.
    //
    // The `PidClamp::Dynamic` form (`clamp_lo_in=`/`clamp_hi_in=`, both or neither) is chosen
    // by `clamp: signal` (#257). The block then reads its clamp from two signal pins,
    // `clamp_lo` and `clamp_hi`, so a dq current controller can be limited to the moving bus,
    // keeping the anti-windup a `limit` block after a fixed clamp would lose. Both pins are
    // required in that mode -- one unwired is the ordinary `UnconnectedRef` -- because the
    // engine refuses half the pair. `clamp` absent, as on every sheet saved before it existed,
    // is `fixed`, the card it always was.
    //
    // `kp`/`ki`/`kd`/`n` come from `structure` and `form` through one field spec, because which
    // parameters are read, and what arithmetic turns them into the card's gains, depends on both
    // (gsim-core#127). See [`FieldSpec::PidGains`].
    signal_block!(
        "control.pid",
        KindName::Fixed("pid"),
        [
            FieldSpec::PidGains,
            FieldSpec::Guarded {
                param: "clamp",
                values: SIGNAL_CLAMP,
                negate: true,
                inner: &PID_CLAMP_LO,
            },
            FieldSpec::Guarded {
                param: "clamp",
                values: SIGNAL_CLAMP,
                negate: true,
                inner: &PID_CLAMP_HI,
            },
            FieldSpec::Ref {
                field: "in",
                port: "in",
            },
            FieldSpec::Guarded {
                param: "clamp",
                values: SIGNAL_CLAMP,
                negate: false,
                inner: &PID_CLAMP_LO_IN,
            },
            FieldSpec::Guarded {
                param: "clamp",
                values: SIGNAL_CLAMP,
                negate: false,
                inner: &PID_CLAMP_HI_IN,
            },
        ]
    ),
    // `kind=discretepid` (general-mna's `"discretepid"` arm): the continuous PID's fields plus a
    // **required** periodic sample time, read by `parse_required_periodic_sample_time` exactly
    // as `discretetf`'s is, and `integration_method=forward|backward|trapezoidal` for the
    // integral action (the engine defaults to `forward`). The derivative filter is always
    // forward Euler in the engine, whatever the method. The gains are the parallel form's
    // `kp`/`ki`/`kd`, and `n` is the derivative filter's pole in rad/s, the same meaning as
    // `pid`'s. The clamp is `pid`'s too (#257): the fixed pair by default, or with
    // `clamp: signal` the two signal pins as `clamp_lo_in=`/`clamp_hi_in=`, which the engine's
    // `"discretepid"` arm reads exactly as its `"pid"` arm does. The sample offset `to` is
    // the discrete blocks' own (#259).
    signal_block!(
        "control.discrete_pid",
        KindName::Fixed("discretepid"),
        [
            req("kp", "kp"),
            req("ki", "ki"),
            req("kd", "kd"),
            req("n", "n"),
            req("ts", "ts"),
            FieldSpec::SampleOffset {
                field: "to",
                param: "to",
                period: "ts",
            },
            opt("integration_method", "integration_method"),
            FieldSpec::Guarded {
                param: "clamp",
                values: SIGNAL_CLAMP,
                negate: true,
                inner: &PID_CLAMP_LO,
            },
            FieldSpec::Guarded {
                param: "clamp",
                values: SIGNAL_CLAMP,
                negate: true,
                inner: &PID_CLAMP_HI,
            },
            FieldSpec::Ref {
                field: "in",
                port: "in",
            },
            FieldSpec::Guarded {
                param: "clamp",
                values: SIGNAL_CLAMP,
                negate: false,
                inner: &PID_CLAMP_LO_IN,
            },
            FieldSpec::Guarded {
                param: "clamp",
                values: SIGNAL_CLAMP,
                negate: false,
                inner: &PID_CLAMP_HI_IN,
            },
        ]
    ),
    // -- integrator / derivative ----------------------------------------------
    //
    // Neither has its own `kind=` in `general-mna` -- both are the `kind=pid` transfer function
    // with two of its three gain terms zeroed.
    //
    // The integrator's `x0`/`lo`/`hi` are read since #283. They were documented in the
    // catalogue, offered by an inspector and modelled by nothing: the clamps were emitted as
    // the fixed +/-1e30 "effectively unbounded" sentinel whatever the user typed, and the
    // initial state was dropped. An integrator *with clamps* is how an anti-windup loop is
    // built, so silently removing them changes a control loop's behaviour rather than its
    // accuracy; and an initial state is how a loop starts in its steady state instead of
    // winding up to it.
    //
    // `ic` is omitted at 0 and the clamps fall back to the old sentinels when a sheet does not
    // carry them, so every existing document compiles to exactly the netlist it did before.
    signal_block!(
        "control.integrator",
        KindName::Fixed("pid"),
        [
            FieldSpec::Literal {
                field: "kp",
                value: "0"
            },
            FieldSpec::Literal {
                field: "ki",
                value: "1"
            },
            FieldSpec::Literal {
                field: "kd",
                value: "0"
            },
            FieldSpec::Literal {
                field: "n",
                value: "1"
            },
            FieldSpec::ParamOr {
                field: "clamp_lo",
                param: "lo",
                fallback: "-1e30",
            },
            FieldSpec::ParamOr {
                field: "clamp_hi",
                param: "hi",
                fallback: "1e30",
            },
            // `kind=pid`'s own `ic` is the *output* at t = 0 (`settled_state`), which is what
            // the catalogue's "Integrator state at t = 0" means for a pure integrator: with
            // `kp = kd = 0` and `ki = 1` the output *is* the state. The solver refuses an `ic`
            // on a PID with `ki = 0`; this one's `ki` is the literal 1 above.
            FieldSpec::ParamUnless {
                field: "ic",
                param: "x0",
                means_nothing: 0.0,
            },
            FieldSpec::Ref {
                field: "in",
                port: "in",
            },
        ]
    ),
    // An ideal derivative (`Kd*s` alone) is non-causal -- `control.pid`'s own doc comment notes
    // the standard fix is the filtered form `Kd*N*s/(s+N)`, a larger `N` tracking the ideal
    // more closely. `n=1e5` here is chosen to sit well above every switching/control frequency
    // this codebase's own schematics use (tens of kHz at most), not derived from any catalogue
    // parameter -- `control.derivative` declares none.
    signal_block!(
        "control.derivative",
        KindName::Fixed("pid"),
        [
            FieldSpec::Literal {
                field: "kp",
                value: "0"
            },
            FieldSpec::Literal {
                field: "ki",
                value: "0"
            },
            FieldSpec::Literal {
                field: "kd",
                value: "1"
            },
            FieldSpec::Literal {
                field: "n",
                value: "1e5"
            },
            FieldSpec::Literal {
                field: "clamp_lo",
                value: "-1e30"
            },
            FieldSpec::Literal {
                field: "clamp_hi",
                value: "1e30"
            },
            FieldSpec::Ref {
                field: "in",
                port: "in",
            },
        ]
    ),
    // -- one-sample delay ------------------------------------------------------
    //
    // Not a real block-graph kind of its own: `book/user-guide/src/signals.md`'s own sanctioned
    // way to close a same-step algebraic loop is a plain `kind=sum` reading its one input
    // through `prev:`, e.g. `DELAY kind=sum inputs=prev:PROBE signs=1`. `control.delay` is that
    // pattern given its own catalogue type, so a schematic can draw the loop-breaking delay as
    // its own block instead of hand-authoring the netlist-level `prev:` prefix.
    signal_block!(
        "control.delay",
        KindName::Fixed("sum"),
        [
            FieldSpec::PrevRef {
                field: "inputs",
                port: "in",
            },
            FieldSpec::Literal {
                field: "signs",
                value: "1"
            },
        ]
    ),
    // -- table lookup -------------------------------------------------------
    //
    // `points=` goes through `parse_xy_points` -> `parse_matrix_rows`, so the bracketed nested
    // list `render_value` produces (`[[0,0],[1,1]]`) is the right form here -- the opposite of
    // `sum`'s `signs=`. The engine sorts the points by `x` itself.
    signal_block!(
        "math.table_lookup",
        KindName::Fixed("table"),
        [
            req("points", "points"),
            FieldSpec::Ref {
                field: "in",
                port: "in",
            },
        ]
    ),
    // -- waveform-arithmetic function families -------------------------------
    //
    // `kind=<the function name itself>` (see [`MATH_FN1`]). Arity and field spelling differ per
    // family and are **not** `inputs=`: `MathFn1` reads `in=`; `MathFn2` reads `in1=`/`in2=`;
    // `MathFn3` reads `in1=`/`in2=`/`in3=`. Each matches its fixture's own pin ids exactly.
    signal_block!(
        "math.fn1",
        KindName::PerVariant {
            param: "fn",
            map: MATH_FN1,
        },
        [FieldSpec::Ref {
            field: "in",
            port: "in",
        }]
    ),
    signal_block!(
        "math.fn2",
        KindName::PerVariant {
            param: "fn",
            map: MATH_FN2,
        },
        [
            FieldSpec::Ref {
                field: "in1",
                port: "in1",
            },
            FieldSpec::Ref {
                field: "in2",
                port: "in2",
            },
        ]
    ),
    signal_block!(
        "math.fn3",
        KindName::PerVariant {
            param: "fn",
            map: MATH_FN3,
        },
        [
            FieldSpec::Ref {
                field: "in1",
                port: "in1",
            },
            FieldSpec::Ref {
                field: "in2",
                port: "in2",
            },
            FieldSpec::Ref {
                field: "in3",
                port: "in3",
            },
        ]
    ),
    // -- logic --------------------------------------------------------------
    //
    // `kind=<the op itself>`, and the *field set* changes with it: `LogicOp::is_unary` sends
    // `not` down a `get_str("in")` path while every other op reads a comma-joined `inputs=` of
    // at least two entries. Hence the guarded pair rather than one shape for the family.
    signal_block!(
        "logic.gate",
        KindName::PerVariant {
            param: "op",
            map: LOGIC_OPS,
        },
        [
            FieldSpec::Guarded {
                param: "op",
                values: NOT_OP,
                negate: false,
                inner: &GATE_UNARY_IN,
            },
            FieldSpec::Guarded {
                param: "op",
                values: NOT_OP,
                negate: true,
                inner: &GATE_INPUTS,
            },
        ]
    ),
    // `kind=srlatch set=<sig> reset=<sig> priority=set|reset` -- level-triggered, no clock.
    // `priority` is optional in the engine (defaulting to `set`); emitted unconditionally here
    // because the fixture always has a value for it.
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::Fixed("srlatch"),
            fields: &[
                req("priority", "priority"),
                FieldSpec::Ref {
                    field: "set",
                    port: "set",
                },
                FieldSpec::Ref {
                    field: "reset",
                    port: "reset",
                },
            ],
        }),
        output_ports: &["q"],
        ..TypeSpec::empty("logic.sr_latch")
    },
    // `kind=dff|jkff|tff clk=<sig> (d=|t=|j=+k=) [reset=<sig>]`. The data-input *field names*
    // are per-variant, matching the fixture's own `when`-gated `d`/`t`/`j`/`k` pins. `reset=` is
    // presence-detected (`fields.contains_key("reset")`), so it is emitted only when actually
    // wired -- see [`FieldSpec::OptionalRef`].
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::PerVariant {
                param: "kind",
                map: FLIP_FLOP_KINDS,
            },
            fields: &[
                FieldSpec::Ref {
                    field: "clk",
                    port: "clk",
                },
                FieldSpec::Guarded {
                    param: "kind",
                    values: DFF,
                    negate: false,
                    inner: &FF_D,
                },
                FieldSpec::Guarded {
                    param: "kind",
                    values: TFF,
                    negate: false,
                    inner: &FF_T,
                },
                FieldSpec::Guarded {
                    param: "kind",
                    values: JKFF,
                    negate: false,
                    inner: &FF_J,
                },
                FieldSpec::Guarded {
                    param: "kind",
                    values: JKFF,
                    negate: false,
                    inner: &FF_K,
                },
                FieldSpec::OptionalRef {
                    field: "reset",
                    port: "reset",
                },
            ],
        }),
        output_ports: &["q"],
        ..TypeSpec::empty("logic.flip_flop")
    },
    // `kind=counter clk=<sig> [up_down=<sig>] [reset=<sig>] [modulus=<n>]`, output pin `count`.
    //
    // Two presence-detected optional inputs, same as the flip-flop's `reset`. `modulus=` is
    // guarded on its *value*, not on presence: GSF v2 documents `modulus = 0` as "unbounded",
    // but the engine's counter does `count.rem_euclid(modulus as i64)` on every rising edge, so
    // emitting `modulus=0` is a divide-by-zero panic at run time rather than an unbounded
    // counter. Omitting the field is what actually produces `modulus: None`.
    TypeSpec {
        kind: Some(KindSpec {
            kind: KindName::Fixed("counter"),
            fields: &[
                FieldSpec::Guarded {
                    param: "modulus",
                    values: UNBOUNDED_MODULUS,
                    negate: true,
                    inner: &COUNTER_MODULUS,
                },
                FieldSpec::Ref {
                    field: "clk",
                    port: "clk",
                },
                FieldSpec::OptionalRef {
                    field: "up_down",
                    port: "up_down",
                },
                FieldSpec::OptionalRef {
                    field: "reset",
                    port: "reset",
                },
            ],
        }),
        output_ports: &["count"],
        ..TypeSpec::empty("control.counter")
    },
    // -- time-varying signal sources ----------------------------------------
    //
    // Four distinct `kind=` values, zero input pins (they read `t` directly, like
    // `converter.phys2sig` reads circuit state). Field names/order/defaults are ngspice's own
    // SIN()/PULSE()/EXP()/SFFM(); `general-mna` reuses `TransientFunction` verbatim so a
    // `kind=sinwave` block and a `V1 a 0 SIN(...)` card built from the same numbers are the same
    // waveform. Which fields are required is read straight off each arm: a `get(...)` is
    // required, a `get_opt(..., default)` is not. Every optional one is still emitted here,
    // because the fixture always carries a value for it -- and one of those defaults genuinely
    // differs between the two sides (`expwave`'s `td2` is `f64::MAX/4` in the engine and `1e30`
    // in the fixture; both mean "never falls", and emitting the fixture's value keeps the
    // netlist honest about what the document says).
    signal_block!(
        "source.sinwave",
        KindName::Fixed("sinwave"),
        [
            req("va", "va"),
            req("freq", "freq"),
            opt("v0", "v0"),
            opt("td", "td"),
            opt("theta", "theta"),
            opt("phase", "phase"),
        ]
    ),
    // A step is a pulse whose period outlasts the run, so it maps onto `kind=pulsewave`
    // rather than needing a `kind=step` the engine does not have: `before`/`after` are the
    // pulse's two levels, `t_step` its delay, and `pw`/`per` are pinned at the same
    // "effectively never" sentinel `source.pulsewave`'s own catalogue defaults use, so the
    // level never comes back down.
    //
    // This mapping was impossible until GLODI-Engineering/general-mna#39: `PULSE` answered
    // with the *pulsed* value before its own delay whenever `tr == 0`, so a step built this
    // way would have been high from t = 0. Both catalogue spellings are here.
    signal_block!(
        "signal.step",
        KindName::Fixed("pulsewave"),
        [
            req("v1", "before"),
            req("v2", "after"),
            opt("td", "t_step"),
            FieldSpec::Literal {
                field: "pw",
                value: "1e30",
            },
            FieldSpec::Literal {
                field: "per",
                value: "1e30",
            },
        ]
    ),
    signal_block!(
        "signal-flow.source.step",
        KindName::Fixed("pulsewave"),
        [
            req("v1", "before"),
            req("v2", "after"),
            opt("td", "t_step"),
            FieldSpec::Literal {
                field: "pw",
                value: "1e30",
            },
            FieldSpec::Literal {
                field: "per",
                value: "1e30",
            },
        ]
    ),
    signal_block!(
        "source.pulsewave",
        KindName::Fixed("pulsewave"),
        [
            req("v1", "v1"),
            req("v2", "v2"),
            opt("td", "td"),
            opt("tr", "tr"),
            opt("tf", "tf"),
            opt("pw", "pw"),
            opt("per", "per"),
        ]
    ),
    signal_block!(
        "source.expwave",
        KindName::Fixed("expwave"),
        [
            req("v1", "v1"),
            req("v2", "v2"),
            opt("td1", "td1"),
            opt("tau1", "tau1"),
            opt("td2", "td2"),
            opt("tau2", "tau2"),
        ]
    ),
    signal_block!(
        "source.sffmwave",
        KindName::Fixed("sffmwave"),
        [
            req("va", "va"),
            req("fc", "fc"),
            req("fs", "fs"),
            opt("v0", "v0"),
            opt("mdi", "mdi"),
        ]
    ),
];

/// Up to `n` compilable type names close to `type_name`, nearest first: one whose last segment
/// is `type_name` itself (`resistor` for `passive.resistor`), then by edit distance within a
/// third of the name's length.
pub fn closest_types(type_name: &str, n: usize) -> Vec<&'static str> {
    let wanted = type_name.to_ascii_lowercase();
    let limit = (wanted.chars().count() / 3).max(2);
    let mut scored: Vec<(usize, &'static str)> = REGISTRY
        .iter()
        .filter_map(|spec| {
            let name = spec.type_name;
            let distance = if name.rsplit('.').next() == Some(wanted.as_str()) {
                0
            } else {
                edit_distance(&wanted, &name.to_ascii_lowercase())
            };
            (distance <= limit).then_some((distance, name))
        })
        .collect();
    scored.sort();
    scored.dedup_by_key(|(_, name)| *name);
    scored.into_iter().take(n).map(|(_, name)| name).collect()
}

/// Levenshtein distance, by characters.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (above + 1)
                .min(row[j] + 1)
                .min(diagonal + usize::from(ca != *cb));
            diagonal = above;
        }
    }
    row[b.len()]
}

/// A gated device's gate port and the terminal its gate voltage is measured against, or `None`
/// for a type with no gate. See [`FieldSpec::GateDrive`].
pub fn gate_drive(spec: &TypeSpec) -> Option<(&'static str, &'static str)> {
    spec.kind
        .as_ref()?
        .fields
        .iter()
        .find_map(|field| match field {
            FieldSpec::GateDrive {
                port, reference, ..
            } => Some((*port, *reference)),
            _ => None,
        })
}

pub fn lookup(type_name: &str) -> Option<&'static TypeSpec> {
    if let Some(exact) = REGISTRY.iter().find(|s| s.type_name == type_name) {
        return Some(exact);
    }
    // Not in the registry under that spelling — but this crate's own component library may
    // know the name as an alias of one that is.
    //
    // `super::library::find_component` was written for exactly this and its doc comment says
    // so: "Documents already on disk name components the way the front end's catalogue did
    // (`physical-electrical.passive.resistor`), while the library is now keyed the way the
    // engine names them (`passive.resistor`). Those older spellings are kept as aliases, and
    // this is what makes a saved sheet still resolve." It had **no callers**, so it made
    // nothing resolve: `lookup` was exact-match, and one crate gave two answers about the same
    // name — the library saying `physical-electrical.source.voltage_dc` is a compilable DC
    // source, the compiler saying `unknown-type`.
    //
    // Found by compiling real saved sheets through the WASM binding: every one of this
    // project's `.gsim_sch` fixtures failed on an alias spelling, and the editor only gets away
    // with it because its own loader canonicalises types on deserialize. A document written by
    // hand, or saved before that canonicalisation existed, did not compile at all.
    // `id` is the engine's own name and `r#type` is the *legacy* catalogue spelling -- the
    // opposite of what the field names suggest, and worth stating because getting it the wrong
    // way round resolves every alias to another name the registry does not have.
    let component = super::library::find_component(type_name)?;
    REGISTRY.iter().find(|s| s.type_name == component.id)
}

/// Whether `type_name` is a **universal component** — one the *editor* owns rather than any
/// library.
///
/// # What makes a component universal
///
/// A resistor belongs to a device library: it models a thing, a target decides how to spell it,
/// and an engine that cannot model one may legitimately refuse it. A Goto does not. It is not a
/// part anyone could buy; it is a way of saying *this signal continues over there*, and it means
/// the same thing on every sheet whatever engine the sheet is bound for. So are a ground symbol
/// (which only *names* the reference net), a wire junction (which the front end splices in when
/// a branch lands on a conductor), a scope (a display concern), and a `.SUBCKT` boundary.
///
/// A bus block is universal for the same reason, one level up: bundling signals onto one wire
/// says nothing about any engine, and `super::bus` resolves a bundle into the N plain signals it
/// was built from before a target is called — see `docs/decisions/0011-the-bus-type.md`.
///
/// These are the schematic's own vocabulary. The editor owns them, which has a consequence this
/// crate is responsible for: **every target must support them**, because they are not the
/// target's components to support or decline. A sheet can contain a Goto whatever it compiles
/// for.
///
/// # How that requirement is met, and why it is not the target's job
///
/// By never handing them to a target in the first place. The pipeline resolves each one into
/// something target-independent *before* [`super::NetlistTarget::emit`] is called —
/// [`super::routing::resolve_scope`] turns Goto/From into the redirect table on
/// [`super::Scope::from_source`], [`super::bus::resolve_scope`] turns a bundle into the one on
/// [`super::Scope::bus_source`], the net walk merges the conductors meeting at a junction, and
/// a ground becomes [`super::nets::REFERENCE_NET`] — and then [`super::Scope::emittable`] leaves
/// them out of what a target iterates.
///
/// The alternative, which this crate did until gsim-core#54, was for each target to remember to
/// skip them. `general_simulator.rs` did remember, in two places. A second target would have had
/// to remember too, in its own two places, and nothing would have told its author so: the spec
/// of a `routing.goto` declares no device letter and no `kind=` name, so emitting one produces
/// a malformed card rather than a compile error.
pub fn is_universal(type_name: &str) -> bool {
    lookup(type_name).is_some_and(|spec| spec.structural)
}

/// Every universal component type, in registry order.
///
/// One list, derived from the registry rather than written beside it, so it cannot fall behind:
/// marking a new [`TypeSpec`] `structural` is the only edit needed to add one. Used by the
/// capability manifest (the editor renders these as always available, since no engine's
/// catalogue gets to withhold a component the editor owns) and by the cross-target test that
/// asserts none of them reaches a netlist.
pub fn universal_types() -> impl Iterator<Item = &'static str> {
    REGISTRY
        .iter()
        .filter(|spec| spec.structural)
        .map(|spec| spec.type_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn element_name_prefixes_only_when_the_letter_is_missing() {
        assert_eq!(element_name("Rsnub", 'R'), "Rsnub");
        assert_eq!(element_name("rsnub", 'R'), "rsnub");
        assert_eq!(element_name("snub", 'R'), "Rsnub");
        // A switch instance conventionally named DEV/DEVA/DEVB already starts with 'D'.
        assert_eq!(element_name("DEV", 'D'), "DEV");
        assert_eq!(element_name("sw1", 'D'), "Dsw1");
    }

    #[test]
    fn no_type_has_an_unstamped_output() {
        // A driver that stamps nothing leaves its net undriven, and the one that did,
        // `converter.sig2phys`, is retired (#90, #287). `refuse_unstamped_ports_that_mean_nothing`
        // checks only the measurement shape, so a new one would go unchecked.
        for spec in REGISTRY {
            for port in spec.unstamped_ports {
                assert!(
                    !spec.output_ports.contains(port),
                    "{}.{port} is unstamped and an output",
                    spec.type_name
                );
            }
        }
    }

    #[test]
    fn the_retired_converter_resolves_to_nothing() {
        assert!(lookup(RETIRED_SIG2PHYS).is_none());
    }

    #[test]
    fn registry_type_names_are_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for spec in REGISTRY {
            assert!(seen.insert(spec.type_name), "duplicate {}", spec.type_name);
        }
    }

    #[test]
    fn param_count_arity_reads_the_integer_itself_not_the_length_of_anything() {
        let block = |params: serde_json::Value| {
            Block::new(crate::document::NewBlock {
                id: "b".to_string(),
                r#type: "control.product".to_string(),
                paradigm: crate::document::Paradigm::SignalFlow,
                domain: "physical-electrical".to_string(),
                fidelity: None,
                position: (0, 0),
                rotation: 0,
                mirror: crate::document::Mirror::default(),
                params: params.as_object().cloned().unwrap_or_default(),
                ic: Default::default(),
                ratings: Default::default(),
                label: None,
                comment_before: Vec::new(),
                comment_after: Vec::new(),
                source: None,
                build: None,
                subckt_ref: None,
            })
            .unwrap()
        };
        let arity = Arity::ParamCount("n_inputs");
        assert_eq!(
            arity.count(&block(serde_json::json!({"n_inputs": 5}))),
            Some(5)
        );
        assert_eq!(
            arity.count(&block(serde_json::json!({"n_inputs": 0}))),
            Some(0)
        );
        // A negative count is not an arity at all -- reported as unknown so the emitter raises
        // IndexedRefArity rather than silently emitting an empty `inputs=`.
        assert_eq!(
            arity.count(&block(serde_json::json!({"n_inputs": -1}))),
            None
        );
        assert_eq!(arity.count(&block(serde_json::json!({}))), None);
    }

    #[test]
    fn per_variant_kind_maps_are_identity_maps_over_the_engines_own_from_name_tables() {
        // Every one of these families selects its kind= by the function/op name itself, so a
        // map entry whose two halves differ would be a typo, not a translation.
        for map in [MATH_FN1, MATH_FN2, MATH_FN3, LOGIC_OPS, FLIP_FLOP_KINDS] {
            for (from, to) in map {
                assert_eq!(from, to, "{from} maps to a different kind= string");
            }
        }
        assert_eq!(MATH_FN1.len(), 26);
        assert_eq!(MATH_FN2.len(), 8);
        assert_eq!(MATH_FN3.len(), 2);
        assert_eq!(LOGIC_OPS.len(), 7);
        assert_eq!(FLIP_FLOP_KINDS.len(), 3);
    }

    #[test]
    fn renders_values_without_locale_or_whitespace_surprises() {
        assert_eq!(render_value(&serde_json::json!(20)), "20");
        assert_eq!(render_value(&serde_json::json!(2.2e-9)), "2.2e-9");
        assert_eq!(render_value(&serde_json::json!(300000.0)), "300000");
        assert_eq!(render_value(&serde_json::json!(-1e6)), "-1000000");
        assert_eq!(render_value(&serde_json::json!("voltage")), "voltage");
        assert_eq!(
            render_value(&serde_json::json!([[1, 2], [3, 4]])),
            "[[1,2],[3,4]]"
        );
    }
}
