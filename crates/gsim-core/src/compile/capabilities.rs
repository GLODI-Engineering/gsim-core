//! What this engine supports, as data the front end can render.
//!
//! The compile registry in [`super::spec`] already knows, for every type it can emit, which
//! ports become nodes, which block parameters the card consumes, and which of those are
//! required. Until this module existed none of it left the binary, so a GUI had to keep its
//! own copy of the same list — and the copy drifted. It was measured drifting: of 143 types in
//! the editor's catalogue, **zero** matched its hand-written "supported" list,
//! because that list spelled types the way this registry does and a schematic spells them the
//! way the catalogue does. Every block on every sheet reported "not supported by the
//! simulator".
//!
//! So the direction is fixed here: the engine declares, the front end renders. A manifest is
//! generated from [`REGISTRY`] rather than written by hand, which is
//! what makes drift impossible rather than merely discouraged — there is no second list to
//! forget.
//!
//! What a consumer gets per type: the dotted type name, whether it emits a SPICE element card
//! (and under which device letter) or a `kind=` block card or nothing at all, the node ports in
//! positional order, the output ports, and every parameter the card reads with its netlist
//! field name and whether it is required.
//!
//! What it deliberately does not carry: labels, units, defaults and widget hints. Those are
//! presentation, they are already in the catalogue's own metadata, and putting them here would
//! make this file the second copy of *that*.

use serde::Serialize;

use super::spec::{self, ElementTail, FieldSpec, KindName, SubTail, TypeSpec, REGISTRY};

/// The manifest's own version, so a consumer can refuse one it does not understand.
///
/// 4 since GLODI-Engineering/omni-schematics#282: a composite's `emits` carries `cards`, the
/// terminals each emitted card writes. An older consumer ignores the new field harmlessly, but
/// a consumer that *checks* a composite's terminals cannot do it against a version 3 manifest
/// at all -- there, the registry declared nothing about them -- and the point of a version is to
/// let it say so instead of silently passing a component it never examined.
///
/// 5 since #149, for the same reason one level along: `unstamped_ports` names the terminals a
/// component draws and does not stamp. Without it a consumer comparing a catalogue's terminals
/// against a card's positions reads `converter.phys2sig`'s `in` as a pin wired to nothing --
/// which is exactly the defect that comparison exists to catch, so the honest answer from a
/// version 4 manifest is that the component cannot be checked, not that it agrees.
pub const CAPABILITIES_SCHEMA_VERSION: u32 = 5;

#[derive(Debug, Clone, Serialize)]
pub struct Capabilities {
    pub schema_version: u32,
    /// The crate version that produced this.
    pub generator: String,
    pub types: Vec<TypeCapability>,
    /// The rating vocabulary, once, for the whole manifest — see [`RatingsCapability`].
    pub ratings: RatingsCapability,
    /// The components the **editor** owns rather than any library: Goto/From, a ground, a wire
    /// junction, a scope, a `.SUBCKT` boundary, the two subsystem boundary ports and the three
    /// bus blocks. See [`super::spec::is_universal`] for what qualifies.
    ///
    /// Carried separately from [`Self::types`] because the answer a front end needs about these
    /// is not "how does this engine spell it" — no engine spells them, they never reach a
    /// netlist — but "may I always offer this component?". The answer is yes, whatever engine a
    /// sheet is bound for, which is what makes them the editor's: no engine's catalogue gets to
    /// withhold one. A palette that filters on engine support must not filter these out.
    pub universal_types: Vec<String>,
    /// What a sheet may measure (#254): every type `simulation.measurements` accepts, with the
    /// fields it takes, each field's form (`number`, `integer`, `signal`, `occurrence`, or
    /// `choice` with its `choices`), whether it is required, the groups of fields of which at
    /// most or exactly one is given, and what the `.log` holds for it. A front end builds its
    /// measurement form from this; a field of form `signal` is picked from the names the
    /// compiled netlist produces. Added without a schema bump: a consumer that does not read
    /// it reads the rest as before.
    pub measurements: Vec<serde_json::Map<String, serde_json::Value>>,
    /// The rule types `simulation.rules` accepts (#261), the engine's own fourteen. Each
    /// type's fields are the engine's to document and check; a front end offers the type and
    /// passes the fields through. Added without a schema bump, as `measurements` was.
    pub rule_types: Vec<String>,
    /// Which elements' currents a run writes as `I(<name>)` columns, so which a measurement may
    /// read (#289). Added without a schema bump, as `measurements` was.
    pub element_currents: ElementCurrentsCapability,
}

/// See [`Capabilities::element_currents`].
#[derive(Debug, Clone, Serialize)]
pub struct ElementCurrentsCapability {
    /// Every device letter whose element card's current is a column:
    /// [`super::provenance::CURRENT_LETTERS`].
    pub letters: Vec<String>,
    /// The letters among them whose current is a column only from [`Self::since_engine`] on.
    /// The others (`V`, `L`, `E`, `H`) carry it as a branch-current unknown and always have.
    pub computed: Vec<String>,
    /// The first general-simulator version that writes the [`Self::computed`] currents
    /// (general-simulator#291). A front end driving an older engine finds no such column.
    pub since_engine: String,
}

/// What a **rating** is, as data: a datasheet limit written on the component itself rather than
/// as a separate rule card.
///
/// Carried at the top level because the vocabulary is the engine's, not any one type's: the
/// per-type answer is which of these fields that type can take, which is
/// [`TypeCapability::ratings`]. A front end renders a *Ratings* section in its inspector from
/// the two together, and holds no list of its own — the same reason the rest of this manifest
/// exists.
#[derive(Debug, Clone, Serialize)]
pub struct RatingsCapability {
    /// Every rating field, in the order a device line emits them.
    pub fields: Vec<String>,
    /// Those that are a limit; the rest modify one, and are refused without a limit beside
    /// them (a `on_violation=stop` that guards nothing reads exactly like a document that is
    /// guarded).
    pub limits: Vec<String>,
    /// What to do when a limit is crossed — the closed set `on_violation` may take.
    pub on_violation: Vec<String>,
    /// How loud it is — the closed set `severity` may take, quietest first.
    pub severity: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TypeCapability {
    /// The dotted type a `.gsim_sch` block carries, e.g. `source.voltage.sin`.
    pub r#type: String,
    /// How this type reaches the netlist.
    pub emits: Emits,
    /// Ports that become an element card's positional nodes, in order.
    pub node_ports: Vec<String>,
    /// Ports drawn as electrical terminals that stamp **nothing** into the MNA system.
    ///
    /// A `converter.phys2sig`'s `in` says which node to read and is carried as `node=<net>`; a
    /// `converter.sig2phys`'s `out` says what the block drives and is read back by name. Both
    /// are terminals a user wires and neither is a position on a card, so a consumer comparing
    /// drawn terminals against [`Self::node_ports`] has to subtract these or it reports a
    /// correct component as a defect (#149).
    pub unstamped_ports: Vec<String>,
    /// Output ports in `output_names` order; empty when the count is per-instance.
    pub output_ports: Vec<String>,
    /// True when the output count depends on a parameter rather than the type.
    pub dynamic_outputs: bool,
    /// True when this family emits one vector-valued signal rather than one per output.
    pub vector_output: bool,
    /// Parameters this type reads, in the order the card consumes them.
    pub params: Vec<ParamCapability>,
    /// The rating fields a block of this type may carry — a subset of
    /// [`RatingsCapability::fields`], derived from this type's device letter and terminal
    /// count. Empty for every type that emits no device line to write one on.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ratings: Vec<String>,
    /// For a family whose `kind=` is chosen by a parameter, the values that parameter may
    /// take. Empty otherwise.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "card", rename_all = "snake_case")]
pub enum Emits {
    /// A SPICE element card under this device letter, e.g. `V`.
    Element { letter: char },
    /// A `kind=` block card.
    Block { kind: String },
    /// Both — an element card whose real parameters live on an accompanying block card.
    ///
    /// The two usually share one name (an ideal switch's `DSW` element and `DSW kind=...`
    /// card). A signal-controlled source is the exception: its `kind=sig2phys` card is named
    /// apart from the element (`Vs_u` beside `Vs`), because the engine reads a source value
    /// naming the source itself as its own transient function. The provenance map lists both.
    ElementAndBlock { letter: char, kind: String },
    /// Several ordinary element cards, emitted inline -- a composite device such as an ideal
    /// transformer (an `E`/`F` pair) or coupled inductors (`L`, `L`, `K`). `letters` lists the
    /// device letters it expands into, in emission order.
    ///
    /// `cards` is the terminals each of those cards writes, in its own positional order and in
    /// the same order as `letters` -- which is what [`TypeCapability::node_ports`] cannot say
    /// for a composite, because there is no single card to be positional about. A consumer
    /// checking a composite's terminals against a catalogue compares the **union as a set**:
    /// the ideal transformer's `E` card writes its secondary pair first, and that is a fact
    /// about `E`, not a claim that the component's pins are secondary-then-primary. See
    /// `TypeSpec::composite_terminals`, and GLODI-Engineering/omni-schematics#282 for the gap
    /// this closes.
    Composite {
        letters: Vec<char>,
        cards: Vec<Vec<String>>,
    },
    /// Nothing: a ground only names a net, a subckt boundary only marks an interface.
    Nothing,
}

#[derive(Debug, Clone, Serialize)]
pub struct ParamCapability {
    /// The block parameter's own name, as a `.gsim_sch` document spells it.
    pub param: String,
    /// The netlist field or positional role it is rendered into.
    pub field: String,
    pub required: bool,
    /// How the value is rendered, which is what tells a front end what shape to collect.
    pub form: ParamForm,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamForm {
    /// A single scalar.
    Scalar,
    /// A comma-joined list, rendered without brackets.
    List,
    /// The name of another block, resolved through wire adjacency rather than typed.
    Reference,
    /// One of a fixed set of positional fields of a transient source call, e.g. `SIN(...)`.
    SourceFunctionField,
    /// One of a closed set of values, listed in the type's own `choices`.
    Choice,
}

fn param_from_field(field: &FieldSpec, out: &mut Vec<ParamCapability>) {
    match field {
        FieldSpec::Param {
            field,
            param,
            required,
        } => out.push(ParamCapability {
            param: (*param).to_string(),
            field: (*field).to_string(),
            required: *required,
            form: ParamForm::Scalar,
        }),
        // Both of these are optional by construction: one is omitted when the user says
        // nothing, the other falls back to a literal. Reported all the same -- a front end
        // offering a field needs to know the card reads it, and this manifest is the only
        // place that says so. That is the whole of omni-schematics#283: a parameter offered
        // and read by nothing is a field a user fills in for nothing.
        // #91: the parameter is still read, as the fallback for a block whose sense port is
        // not wired, so a front end must still be told the card takes it. What this manifest
        // cannot yet say is that a *wire* also sets it -- a shape of capability no consumer
        // asks for today, and inventing one here would be a second opinion about connectivity
        // that nothing checks.
        FieldSpec::NetOrParam { field, param, .. } => out.push(ParamCapability {
            param: (*param).to_string(),
            field: (*field).to_string(),
            required: false,
            form: ParamForm::Scalar,
        }),
        FieldSpec::ParamUnless { field, param, .. } => out.push(ParamCapability {
            param: (*param).to_string(),
            field: (*field).to_string(),
            required: false,
            form: ParamForm::Scalar,
        }),
        FieldSpec::SampleOffset { field, param, .. } => out.push(ParamCapability {
            param: (*param).to_string(),
            field: (*field).to_string(),
            required: false,
            form: ParamForm::Scalar,
        }),
        FieldSpec::ParamOr { field, param, .. } => out.push(ParamCapability {
            param: (*param).to_string(),
            field: (*field).to_string(),
            required: false,
            form: ParamForm::Scalar,
        }),
        FieldSpec::ParamList {
            field,
            param,
            required,
        } => out.push(ParamCapability {
            param: (*param).to_string(),
            field: (*field).to_string(),
            required: *required,
            form: ParamForm::List,
        }),
        // One field rendered from three parameters: a symmetric limit, or the explicit
        // hi/lo pair that overrides it. All three are things a user sets.
        FieldSpec::SymmetricLimit {
            field,
            limit_param,
            hi_param,
            lo_param,
        } => {
            for param in [limit_param, hi_param, lo_param] {
                out.push(ParamCapability {
                    param: (*param).to_string(),
                    field: (*field).to_string(),
                    required: false,
                    form: ParamForm::Scalar,
                });
            }
        }
        // A `Guarded` field is only emitted when its guard parameter says so, but the parameter
        // it wraps is still one a user can set — so the guard is unwrapped rather than skipped.
        //
        // The guard parameter is read too: it decides which fields the card carries. A selector
        // that only guards (`control.pid`'s `clamp`, #257) would otherwise be offered and
        // reported read by nothing. Reported once, against the first field it guards, and not
        // at all when another field spec already reports it.
        FieldSpec::Guarded { param, inner, .. } => {
            if !out.iter().any(|p| p.param == *param) {
                if let Some(field) = guarded_field(inner) {
                    out.push(ParamCapability {
                        param: (*param).to_string(),
                        field: field.to_string(),
                        required: false,
                        form: ParamForm::Scalar,
                    });
                }
            }
            param_from_field(inner, out)
        }
        // Every parameter `control.pid`'s gains are computed from. Only `kp` is read on every
        // card; which of the rest are read depends on `structure` and `form`, so they are
        // reported as optional -- each is required by some combination and read by no other.
        FieldSpec::PidGains => {
            for (param, field, required) in [
                ("structure", "kp,ki,kd", false),
                ("form", "ki,kd", false),
                ("kp", "kp", true),
                ("ki", "ki", false),
                ("kd", "kd", false),
                ("ti", "ki", false),
                ("td", "kd", false),
                ("n", "n", false),
            ] {
                out.push(ParamCapability {
                    param: param.to_string(),
                    field: field.to_string(),
                    required,
                    form: ParamForm::Scalar,
                });
            }
        }
        // Everything else is resolved from the document's own wiring or is a fixed token: a
        // front end has nothing to ask for.
        FieldSpec::Literal { .. }
        | FieldSpec::Ref { .. }
        | FieldSpec::Refs { .. }
        | FieldSpec::RefsIndexed { .. }
        | FieldSpec::PrevRef { .. }
        | FieldSpec::GateDrive { .. }
        | FieldSpec::OptionalRef { .. }
        | FieldSpec::Outputs { .. } => {}
    }
}

/// The card field a guarded spec writes, for reporting its guard against it.
fn guarded_field(inner: &FieldSpec) -> Option<&'static str> {
    match inner {
        FieldSpec::Param { field, .. }
        | FieldSpec::ParamUnless { field, .. }
        | FieldSpec::ParamOr { field, .. }
        | FieldSpec::ParamList { field, .. }
        | FieldSpec::Ref { field, .. }
        | FieldSpec::Refs { field, .. }
        | FieldSpec::RefsIndexed { field, .. }
        | FieldSpec::OptionalRef { field, .. }
        | FieldSpec::Literal { field, .. } => Some(field),
        FieldSpec::Guarded { inner, .. } => guarded_field(inner),
        _ => None,
    }
}

fn params_of(spec: &TypeSpec) -> Vec<ParamCapability> {
    let mut params = Vec::new();

    // A composite has no tail of its own; its parameters are whatever its sub-element cards
    // read. The same parameter can feed more than one card (a turns ratio drives both halves
    // of an ideal transformer), so it is reported once, on first use.
    if let Some(parts) = spec.expansion {
        for part in parts {
            let value = match part.tail {
                SubTail::Value(v)
                | SubTail::SiblingThenValue { value: v, .. }
                | SubTail::TwoSiblingsThenValue { value: v, .. } => Some(v),
                SubTail::Literal(_) => None,
            };
            if let Some(v) = value {
                if !params.iter().any(|p: &ParamCapability| p.param == v) {
                    params.push(ParamCapability {
                        param: v.to_string(),
                        field: "value".to_string(),
                        required: true,
                        form: ParamForm::Scalar,
                    });
                }
            }
        }
        return params;
    }

    // The element card's tail comes first: it is what follows the positional nodes.
    match spec.tail {
        ElementTail::Value(param) => params.push(ParamCapability {
            param: param.to_string(),
            field: "value".to_string(),
            required: true,
            form: ParamForm::Scalar,
        }),
        ElementTail::ControlThenValue { control, gain } => {
            params.push(ParamCapability {
                param: control.to_string(),
                field: "control".to_string(),
                required: true,
                form: ParamForm::Reference,
            });
            params.push(ParamCapability {
                param: gain.to_string(),
                field: "gain".to_string(),
                required: true,
                form: ParamForm::Scalar,
            });
        }
        ElementTail::Sin {
            v0,
            va,
            freq,
            td,
            theta,
            phase,
        } => {
            for (param, field) in [
                (v0, "SIN.v0"),
                (va, "SIN.va"),
                (freq, "SIN.freq"),
                (td, "SIN.td"),
                (theta, "SIN.theta"),
                (phase, "SIN.phase"),
            ] {
                params.push(ParamCapability {
                    param: param.to_string(),
                    field: field.to_string(),
                    required: true,
                    form: ParamForm::SourceFunctionField,
                });
            }
        }
        ElementTail::Pulse {
            v1,
            v2,
            td,
            tr,
            tf,
            pw,
            per,
        } => {
            for (param, field) in [
                (v1, "PULSE.v1"),
                (v2, "PULSE.v2"),
                (td, "PULSE.td"),
                (tr, "PULSE.tr"),
                (tf, "PULSE.tf"),
                (pw, "PULSE.pw"),
                (per, "PULSE.per"),
            ] {
                params.push(ParamCapability {
                    param: param.to_string(),
                    field: field.to_string(),
                    required: true,
                    form: ParamForm::SourceFunctionField,
                });
            }
        }
        ElementTail::Exp {
            v1,
            v2,
            td1,
            tau1,
            td2,
            tau2,
        } => {
            for (param, field) in [
                (v1, "EXP.v1"),
                (v2, "EXP.v2"),
                (td1, "EXP.td1"),
                (tau1, "EXP.tau1"),
                (td2, "EXP.td2"),
                (tau2, "EXP.tau2"),
            ] {
                params.push(ParamCapability {
                    param: param.to_string(),
                    field: field.to_string(),
                    required: true,
                    form: ParamForm::SourceFunctionField,
                });
            }
        }
        ElementTail::Sffm {
            vo,
            va,
            fc,
            mdi,
            fs,
        } => {
            for (param, field) in [
                (vo, "SFFM.vo"),
                (va, "SFFM.va"),
                (fc, "SFFM.fc"),
                (mdi, "SFFM.mdi"),
                (fs, "SFFM.fs"),
            ] {
                params.push(ParamCapability {
                    param: param.to_string(),
                    field: field.to_string(),
                    required: true,
                    form: ParamForm::SourceFunctionField,
                });
            }
        }
        // The one source function whose parameter is a list rather than a field set: a front
        // end has to offer a `[[t, v], ...]` editor for it, which is why the form matters.
        ElementTail::Pwl { points } => params.push(ParamCapability {
            param: points.to_string(),
            field: "PWL.points".to_string(),
            required: true,
            form: ParamForm::List,
        }),
        // A model token names a `.MODEL` card; the parameters live on the `kind=` card below.
        // A signal-driven source's value is the companion card's name and that card's `in=`
        // is resolved from the wiring: neither is something a user types.
        ElementTail::Model(_)
        | ElementTail::SignalDriven { .. }
        | ElementTail::Literal(_)
        | ElementTail::None => {}
    }

    // Trailing element fields (`C1 p n 1u ic=400`) are parameters a card reads just as much
    // as a `kind=` card's fields are, and a manifest that left them out would describe the
    // capacitor's `IC` as read by nothing -- which is what it was until #283.
    for field in spec.element_fields {
        param_from_field(field, &mut params);
    }

    if let Some(kind) = spec.kind {
        for field in kind.fields {
            param_from_field(field, &mut params);
        }
    }
    params
}

/// The `kind=` string this type emits, and — when a parameter chooses it — that parameter
/// and the values it may take.
///
/// The second case is worth surfacing rather than flattening: a family whose variant is a
/// parameter (`kind=clarke` / `kind=park` / ...) is exactly a closed set of choices, which is
/// what a front end wants to render as a list rather than a free-text field.
fn kind_of(spec: &TypeSpec) -> Option<(String, Option<ParamCapability>, Vec<String>)> {
    let kind = spec.kind?;
    match kind.kind {
        KindName::Fixed(name) => Some((name.to_string(), None, Vec::new())),
        KindName::PerVariant { param, map } => {
            let chooser = ParamCapability {
                param: param.to_string(),
                field: "kind".to_string(),
                required: true,
                form: ParamForm::Choice,
            };
            let first = map
                .first()
                .map(|(_, kind)| (*kind).to_string())
                .unwrap_or_default();
            let choices = map.iter().map(|(value, _)| (*value).to_string()).collect();
            Some((first, Some(chooser), choices))
        }
    }
}

fn emits_of(spec: &TypeSpec, kind: Option<&String>) -> Emits {
    if let Some(parts) = spec.expansion {
        return Emits::Composite {
            letters: parts.iter().map(|p| p.device_letter).collect(),
            cards: spec
                .composite_node_ports()
                .into_iter()
                .map(|card| card.into_iter().map(str::to_string).collect())
                .collect(),
        };
    }
    // A signal-controlled source writes its element card and a `kind=sig2phys` companion
    // under a name of its own (`Vs` and `Vs_u`, see `ElementTail::SignalDriven`): both cards,
    // so both are declared. The names are in the provenance map, never re-derived from this.
    if let (Some(letter), ElementTail::SignalDriven { .. }) = (spec.device_letter, spec.tail) {
        return Emits::ElementAndBlock {
            letter,
            kind: "sig2phys".to_string(),
        };
    }
    // A sensor (#266) writes its cards from `spec.sensor`, not from a `kind=` spec. The kind
    // declared is the card its signal is named on: the current sensor's `phys2sig` beside its
    // 0 V `V` element, the voltage sensor's `sum` of its two node reads.
    match (spec.sensor, spec.device_letter) {
        (Some(spec::Sensor::Current), Some(letter)) => {
            return Emits::ElementAndBlock {
                letter,
                kind: "phys2sig".to_string(),
            }
        }
        (Some(spec::Sensor::Voltage), _) => {
            return Emits::Block {
                kind: "sum".to_string(),
            }
        }
        _ => {}
    }
    match (spec.device_letter, kind) {
        (Some(letter), Some(kind)) => Emits::ElementAndBlock {
            letter,
            kind: kind.clone(),
        },
        (Some(letter), None) => Emits::Element { letter },
        (None, Some(kind)) => Emits::Block { kind: kind.clone() },
        (None, None) => Emits::Nothing,
    }
}

/// Everything this engine can compile, as data.
pub fn capabilities() -> Capabilities {
    Capabilities {
        schema_version: CAPABILITIES_SCHEMA_VERSION,
        generator: format!("gsim-core {}", env!("CARGO_PKG_VERSION")),
        universal_types: spec::universal_types().map(str::to_string).collect(),
        measurements: crate::measurements::kinds_json(),
        rule_types: crate::rules::TYPES.iter().map(|t| t.to_string()).collect(),
        element_currents: ElementCurrentsCapability {
            letters: super::provenance::CURRENT_LETTERS
                .iter()
                .map(|c| c.to_string())
                .collect(),
            computed: super::provenance::CURRENT_LETTERS
                .iter()
                .filter(|c| !matches!(c, 'V' | 'L' | 'E' | 'H'))
                .map(|c| c.to_string())
                .collect(),
            since_engine: "0.19.0".to_string(),
        },
        ratings: RatingsCapability {
            fields: spec::RATING_FIELDS
                .iter()
                .map(|f| (*f).to_string())
                .collect(),
            limits: spec::RATING_LIMITS
                .iter()
                .map(|f| (*f).to_string())
                .collect(),
            // Both closed sets are the engine's own, read off `ratings_of`'s match arms
            // (`general-simulator-cli/src/rules.rs`): a value outside them is a hard error
            // there, so offering a fifth action in a dropdown would offer a document that
            // cannot run.
            on_violation: ["log", "console", "stop", "pause"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            severity: ["info", "warning", "error", "fatal"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
        },
        types: REGISTRY
            .iter()
            .map(|spec| {
                let kind = kind_of(spec);
                let mut params = params_of(spec);
                if let Some((_, Some(chooser), _)) = &kind {
                    params.insert(0, chooser.clone());
                }
                TypeCapability {
                    r#type: spec.type_name.to_string(),
                    emits: emits_of(spec, kind.as_ref().map(|(name, _, _)| name)),
                    node_ports: spec.node_ports.iter().map(|s| (*s).to_string()).collect(),
                    unstamped_ports: spec
                        .unstamped_ports
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect(),
                    output_ports: spec.output_ports.iter().map(|s| (*s).to_string()).collect(),
                    dynamic_outputs: spec.dynamic_outputs.is_some(),
                    vector_output: spec.vector_output,
                    params,
                    ratings: spec.ratings().iter().map(|f| (*f).to_string()).collect(),
                    choices: kind.map(|(_, _, c)| c).unwrap_or_default(),
                }
            })
            .collect(),
    }
}

/// [`capabilities`] as JSON — the form every consumer actually wants.
pub fn capabilities_json() -> String {
    serde_json::to_string_pretty(&capabilities())
        .expect("Capabilities is plain data and cannot fail to serialise")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_registry_type_is_described() {
        let caps = capabilities();
        assert_eq!(caps.types.len(), REGISTRY.len());
        assert_eq!(caps.schema_version, CAPABILITIES_SCHEMA_VERSION);
    }

    #[test]
    fn a_sine_source_declares_its_six_fields_in_spice_order() {
        // The point of the manifest in one case: a front end reading this knows to collect
        // six numbers, in this order, under these names — without a second copy of the list.
        let caps = capabilities();
        let sin = caps
            .types
            .iter()
            .find(|t| t.r#type == "source.voltage.sin")
            .expect("the registry has a sine source");

        let names: Vec<&str> = sin.params.iter().map(|p| p.param.as_str()).collect();
        assert_eq!(names, ["VO", "VA", "FREQ", "TD", "THETA", "PHASE"]);
        assert!(matches!(sin.emits, Emits::Element { letter: 'V' }));
        assert_eq!(sin.node_ports, ["p", "n"]);
    }

    #[test]
    fn a_structural_type_declares_that_it_emits_nothing() {
        let caps = capabilities();
        let ground = caps
            .types
            .iter()
            .find(|t| t.r#type == "routing.ground")
            .expect("the registry has a ground");
        assert!(matches!(ground.emits, Emits::Nothing));
        assert!(ground.params.is_empty());
    }

    #[test]
    fn a_resistor_declares_the_one_value_it_takes() {
        let caps = capabilities();
        let r = caps
            .types
            .iter()
            .find(|t| t.r#type == "passive.resistor")
            .expect("the registry has a resistor");
        assert_eq!(r.params.len(), 1);
        assert_eq!(r.params[0].param, "R");
        assert!(r.params[0].required);
    }

    #[test]
    fn the_manifest_names_the_terminals_that_stamp_nothing() {
        // #149. A consumer comparing drawn terminals against card positions has to be able to
        // subtract these, or it reads a correct component as a pin wired to nothing -- which is
        // what omni's catalogue gate did the moment 0.14.0 reached it.
        let caps = capabilities();
        let of = |name: &str| {
            caps.types
                .iter()
                .find(|t| t.r#type == name)
                .unwrap_or_else(|| panic!("the registry has {name}"))
        };

        // The measurement: drawn so a wire can say which node, carried as `node=<net>`.
        let phys2sig = of("converter.phys2sig");
        assert_eq!(phys2sig.unstamped_ports, vec!["in".to_string()]);
        assert!(phys2sig.node_ports.is_empty(), "it stamps no card position");

        // The named driver: drawn so a wire can say what it drives, read back by name.
        let sig2phys = of("converter.sig2phys");
        assert_eq!(sig2phys.unstamped_ports, vec!["out".to_string()]);

        // And an ordinary device declares none, so the field is not a licence everything holds.
        assert!(of("passive.resistor").unstamped_ports.is_empty());
        assert_eq!(of("passive.resistor").node_ports, vec!["p", "n"]);

        // The field and the version are one statement. A consumer refuses a manifest it cannot
        // read by looking at the version, so a manifest that carries this field and still calls
        // itself 4 tells a version-4 consumer it may compare terminals -- which is the mistake
        // this field exists to prevent. Nothing else in this crate failed when the bump was
        // reverted, so it is asserted here.
        assert!(
            caps.schema_version >= 5,
            "unstamped_ports is a schema-5 field; schema_version says {}",
            caps.schema_version
        );
    }

    #[test]
    fn the_manifest_is_json_a_consumer_can_read() {
        let json = capabilities_json();
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(parsed["schema_version"], CAPABILITIES_SCHEMA_VERSION);
        assert!(parsed["types"].as_array().expect("types is an array").len() > 10);
    }
}
