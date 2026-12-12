//! wasm-bindgen bindings for `gsim-core`, exposed to the schematic editor's front end.
//!
//! **Interface design**: stateless, JSON-in/JSON-out free functions -- deliberately not a
//! stateful `#[wasm_bindgen]` struct wrapping a `ModelBuilder` across the FFI boundary. A
//! long-lived wasm object needs JS-side lifecycle management (explicit `.free()` calls, easy to
//! leak or double-free) that isn't worth the complexity for a first pass; a JSON round-trip is
//! simpler, more robust, and matches this crate's own internal philosophy of JSON as the
//! interchange format everywhere. Every function here takes/returns a JS `string` (JSON text)
//! and throws a real JS `Error` (never an opaque panic/trap) on failure. A refusal the
//! *document* earned — a `BuilderError` or a `CompileError` — carries the L4 diagnostic record
//! on that `Error` as its `diagnostic` property, so a front end branches on
//! `e.diagnostic.code` and highlights `e.diagnostic.where.blocks` instead of regexing
//! `e.message`; see `Refusal` and `docs/contract/l4-diagnostics.md`. `crates/gsim-py` builds
//! the same JSON contracts as a PyO3 equivalent — that record included — so a frontend and a
//! Python caller can perform the same operations against the same shapes.
//!
//! This crate is a thin wrapper only: it does not reimplement any schema/validation/layout
//! logic. See `../gsim-core/src/lib.rs` for the actual implementation.
//!
//! **Why every `#[wasm_bindgen]`-exported function's body is one line**: `wasm-bindgen`'s
//! `JsValue`/`js_sys` bindings are backed by real JS imports that exist only on the `wasm32`
//! target -- constructing *any* `JsValue` (even `JsValue::from_str`) on the host test target
//! panics ("function not implemented on non-wasm32 targets"). Since `cargo test` on the host
//! target is this crate's primary verification path (per the crate's process notes), all real
//! logic lives in a private `*_impl` function returning `Result<String, Refusal>` (or `String`
//! for the one infallible case), which touches no wasm-bindgen type at all and is fully testable
//! on the host; each public `#[wasm_bindgen]` function is a one-line wrapper converting that
//! `Result`'s `Err` into a thrown `JsValue` via `js_err` or `js_refusal` -- the only two
//! places in this file that construct a `JsValue`, and therefore the only ones host tests must
//! avoid calling directly.

use gsim_core::compile;
use gsim_core::contract::{self, ComponentContract, ContractRegistry};
use gsim_core::diagnostic::Diagnostic;
use gsim_core::document::{
    deserialize_comment, ConnectOptions, Endpoint, GsimSchDocument, Mirror, Model, ModelBuilder,
    ModelParam, NewBlockSpec, NewSubcktInstanceSpec, Paradigm, SubcktDef,
};
use gsim_core::layout::{self, Axis, LayoutInput, Rect};
use gsim_core::params;
use serde::Deserialize;
use serde_json::{Map, Value};
use wasm_bindgen::prelude::*;

/// Converts an error message into a thrown JS value carrying that message, so a caller never
/// sees an opaque panic/trap. On the real `wasm32` target this constructs a genuine JS `Error`
/// object (idiomatic: gives callers `.message`/stack, not just a bare string). This function
/// itself is never exercised by the host test suite (see the module doc) -- only the `*_impl`
/// functions it wraps are.
fn js_err(msg: impl std::fmt::Display) -> JsValue {
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Error::new(&msg.to_string()).into()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Host target: js_sys::Error's imports don't exist here. Unreachable in practice since
        // nothing calls js_err from #[cfg(test)] code, but kept total rather than panicking.
        let _ = msg;
        JsValue::UNDEFINED
    }
}

/// Why a call was refused: a plain message, or the typed L4 record.
///
/// A caller's JSON that is not JSON is about the *call*, and stays a message. A refusal the
/// document earned — a `BuilderError` or a `CompileError` — carries
/// `gsim_core::diagnostic::Diagnostic`, so the front end receives the variant's code, the blocks
/// it is about and its fields instead of a sentence to regex. This binding used to throw
/// `e.to_string()` for both, which is what made the editor's canvas recover a block id with
/// `/define '([^']+)'/` (gsim-core#156).
///
/// [`Display`](std::fmt::Display) is the thrown `Error`'s message, and for a diagnostic it is
/// the error's own `Display` — byte for byte what was thrown before the record existed.
///
/// Boxed because a `Diagnostic` is an order of magnitude larger than a `String` and every
/// `*_impl` in this file returns this type in its `Result` (`clippy::result_large_err`).
#[derive(Debug)]
enum Refusal {
    Message(String),
    Diagnostic(Box<Diagnostic>),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Message(message) => f.write_str(message),
            // The message and its hint (#162): an `Error` has one string, and a person reading
            // only that should still be told what to do.
            Refusal::Diagnostic(d) => f.write_str(&d.text()),
        }
    }
}

impl From<String> for Refusal {
    fn from(message: String) -> Refusal {
        Refusal::Message(message)
    }
}

impl From<Diagnostic> for Refusal {
    fn from(d: Diagnostic) -> Refusal {
        Refusal::Diagnostic(Box::new(d))
    }
}

/// Throws a refusal: always a real JS `Error` so `instanceof Error`, `.message` and a stack
/// still work, and for a typed one with the L4 record attached as its `diagnostic` property.
///
/// A consumer reads `e.diagnostic.code` and branches on that (contract rule 1) instead of
/// reading `e.message`, which is prose and may be reworded without warning.
///
/// Attaching cannot turn a refusal into something worse: if the property will not set, the
/// `Error` is thrown with its message anyway — contract rule 5.
fn js_refusal(refusal: Refusal) -> JsValue {
    #[cfg(target_arch = "wasm32")]
    {
        let err = js_sys::Error::new(&refusal.to_string());
        if let Refusal::Diagnostic(d) = &refusal {
            if let Ok(text) = serde_json::to_string(d) {
                if let Ok(record) = js_sys::JSON::parse(&text) {
                    let _ = js_sys::Reflect::set(&err, &JsValue::from_str("diagnostic"), &record);
                }
            }
        }
        err.into()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Host target, as [`js_err`]: nothing here calls this from a test.
        let _ = refusal;
        JsValue::UNDEFINED
    }
}

fn parse_json<T: for<'de> Deserialize<'de>>(json: &str, what: &str) -> Result<T, String> {
    serde_json::from_str(json).map_err(|e| format!("invalid {what} JSON: {e}"))
}

fn respond_json<T: serde::Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(|e| format!("failed to serialize result: {e}"))
}

#[wasm_bindgen]
pub fn version() -> String {
    gsim_core::version().to_string()
}

/// What this engine can compile, as JSON — see [`gsim_core::compile::capabilities`].
///
/// # Why a front end needs this from the compiler and not from a file
///
/// The editor used to keep its own list of supported types and their parameters. It drifted
/// until **none of the 143 catalogue types matched it**, because the two sides spelled type
/// names differently, so every block on every sheet reported "not supported by the simulator".
/// The direction was fixed then: the engine declares, the front end renders.
///
/// `gsim-py` has exposed this since that fix; this binding did not, so a browser-hosted editor
/// could compile a document but could not ask what was compilable — and had to be handed a
/// generated JSON file instead, checked into its own repository with a drift job to notice when
/// it went stale. A generated file with a drift job is a copy with an alarm on it. This is the
/// call that makes the copy unnecessary.
///
/// The manifest carries `universal_types` as well as `types`: the components the *editor* owns
/// rather than any library — Goto/From, a ground, a wire junction, a scope. A palette that
/// filters on engine support must not filter those out, because no engine's catalogue gets to
/// withhold them (see [`gsim_core::compile::spec::is_universal`] and decision 0006).
#[wasm_bindgen]
pub fn capabilities() -> String {
    gsim_core::compile::capabilities::capabilities_json()
}

/// The component library: everything a front end needs to draw a palette, plus whether this
/// engine can compile each component — see [`gsim_core::compile::library`].
///
/// The same drift story as [`capabilities`], one layer up and with a worse symptom. The editor
/// kept its own catalogue beside this one — labels, port geometry, parameter names and defaults
/// — and the two disagreed until a switch's parameters could not agree on whether they were
/// resistances or conductances. There is one description now, and it is this one.
#[wasm_bindgen]
pub fn catalog() -> String {
    gsim_core::compile::library::catalog_json()
}

fn evaluate_component_impl(contract_json: &str, params_json: &str) -> Result<String, String> {
    let contract: ComponentContract = parse_json(contract_json, "contract")?;
    let params: Map<String, Value> = parse_json(params_json, "params")?;
    let evaluated = contract::evaluate_component(&contract, &params).map_err(|e| e.to_string())?;
    respond_json(&evaluated)
}

/// Parses `contract_json` as a `ComponentContract` and `params_json` as a JSON object of
/// parameter values, evaluates it, and returns the resulting `EvaluatedSymbol` as JSON.
#[wasm_bindgen(js_name = evaluateComponent)]
pub fn evaluate_component(contract_json: &str, params_json: &str) -> Result<String, JsValue> {
    evaluate_component_impl(contract_json, params_json).map_err(js_err)
}

fn validate_parameters_impl(contract_json: &str, params_json: &str) -> Result<String, String> {
    let contract: ComponentContract = parse_json(contract_json, "contract")?;
    let params: Map<String, Value> = parse_json(params_json, "params")?;
    let failures = contract::validate_parameters(&contract, &params);
    let json = failures
        .into_iter()
        .map(|f| serde_json::json!({"parameter": f.parameter, "message": f.message}))
        .collect::<Vec<_>>();
    respond_json(&json)
}

/// Returns a JSON array of `ValidationFailure` (`{"parameter":..., "message":...}`); an empty
/// array means every parameter with a `validate` rule passed. Only errors on malformed input
/// JSON -- validation failures themselves are reported in the returned array, never as a thrown
/// error.
#[wasm_bindgen(js_name = validateParameters)]
pub fn validate_parameters(contract_json: &str, params_json: &str) -> Result<String, JsValue> {
    validate_parameters_impl(contract_json, params_json).map_err(js_err)
}

fn resolve_params_impl(declarations_json: &str, values_json: &str) -> Result<String, String> {
    let declarations: Vec<ModelParam> = parse_json(declarations_json, "declarations")?;
    let values: Map<String, Value> = parse_json(values_json, "values")?;
    respond_json(&params::readout(&declarations, &values).to_json())
}

/// What a draft's parameters resolve to: `declarations_json` is a model's `params` array and
/// `values_json` a JSON object of written values — one block's parameters, say — resolved
/// against it. Returns `{"params": {...}, "values": {...}}`, each entry one of
/// `{"resolved": v}`, `{"asWritten": true}` or `{"refused": "<message>"}`. See
/// [`gsim_core::params::readout`].
///
/// # Why a front end needs this and not only [`compile()`]
///
/// This is the binding that lets an editor delete its own §5.2 evaluator, and `#106` is the
/// record of why [`compile()`] could not. `compile` reports what every block parameter resolved
/// to, but only for a document that compiles whole; an inspector answers while the user is
/// typing, on a sheet where one wire is usually still undrawn. Served from a compile, a single
/// floating port anywhere blanked every resolved-value readout on the panel — so the editor
/// kept a second implementation of the grammar for the one case it actually displayed, which is
/// the asymmetry the engine resolving was supposed to end.
///
/// It takes exactly what a front end has in its hands, and only that: the declarations and the
/// written values. No circuit, no ports, no analyses — nothing that can be incomplete, and
/// nothing to construct a throwaway document out of in order to borrow an evaluator.
///
/// Errors are thrown only for malformed input JSON. A parameter that does not resolve is
/// reported as `refused` in the reply, because on a draft that is an ordinary state and not a
/// failure of the call.
#[wasm_bindgen(js_name = resolveParams)]
pub fn resolve_params(declarations_json: &str, values_json: &str) -> Result<String, JsValue> {
    resolve_params_impl(declarations_json, values_json).map_err(js_err)
}

fn port_sig_impl(sig: &str, params_json: &str) -> Result<String, String> {
    let params: Map<String, Value> = parse_json(params_json, "params")?;
    respond_json(&compile::port_sig::resolve(sig, &params))
}

/// One port signature, parsed and resolved against one block's parameters (gsim-core#203).
///
/// `params_json` is a JSON object of the block's parameter values. Returns
/// `{"sig", "form", "port"?, "param"?, "width"}`: `form` is the vocabulary's name for the form
/// (`literal`, `inherit`, `from`, `sum`, `partition`, `shape`, `rows`, `bus`) or `null` for a
/// string outside it; `port`/`param` are the names the form refers to; `width` is what the
/// parameters alone give, or `null` when the form needs the wiring. See
/// [`gsim_core::compile::port_sig::resolve`].
///
/// This is what lets the editor's signal-dimension overlay stop parsing signature strings
/// itself: each form added to the engine reached it only when someone taught a second parser
/// by hand. Throws only for malformed `params_json`.
#[wasm_bindgen(js_name = portSig)]
pub fn port_sig(sig: &str, params_json: &str) -> Result<String, JsValue> {
    port_sig_impl(sig, params_json).map_err(js_err)
}

fn port_sigs_impl(type_name: &str, params_json: &str) -> Result<String, String> {
    let params: Map<String, Value> = parse_json(params_json, "params")?;
    respond_json(&compile::port_sig::block_port_sigs(type_name, &params))
}

/// Every port signature the library declares for `type_name` (its id, legacy type or alias),
/// each resolved as [`port_sig`] resolves one, as a JSON object keyed by `port_sigs` key (`in*`
/// covers a group). `null` when the library does not describe the type. See
/// [`gsim_core::compile::port_sig::block_port_sigs`]. Throws only for malformed `params_json`.
#[wasm_bindgen(js_name = portSigs)]
pub fn port_sigs(type_name: &str, params_json: &str) -> Result<String, JsValue> {
    port_sigs_impl(type_name, params_json).map_err(js_err)
}

/// Returns a fresh, empty `Model` as JSON. Cannot fail.
#[wasm_bindgen(js_name = newModel)]
pub fn new_model(id: &str, name: &str, grid: i64) -> String {
    let model = Model::new(id, name, grid);
    // A freshly constructed Model always serializes cleanly -- no user input to fail on.
    serde_json::to_string(&model).expect("Model always serializes")
}

#[derive(Deserialize)]
struct NewBlockSpecJson {
    r#type: String,
    paradigm: Paradigm,
    domain: String,
    #[serde(default)]
    fidelity: Option<String>,
    position: (i64, i64),
    #[serde(default)]
    rotation: i64,
    #[serde(default)]
    mirror: Mirror,
    #[serde(default)]
    params: Map<String, Value>,
    #[serde(default)]
    ic: Map<String, Value>,
    /// Datasheet limits on this component — see `gsim_core::document::Block::ratings`.
    #[serde(default)]
    ratings: Map<String, Value>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default, deserialize_with = "deserialize_comment")]
    comment_before: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_comment")]
    comment_after: Vec<String>,
    /// See `gsim_core::document::Block::source` — the file the user edits, which a `cscript`
    /// block's `lib` does not name.
    #[serde(default)]
    source: Option<String>,
    /// See `gsim_core::document::Block::build` — the build step that produces this block's
    /// artifact.
    #[serde(default)]
    build: Option<String>,
    #[serde(default)]
    id: Option<String>,
}

impl From<NewBlockSpecJson> for NewBlockSpec {
    fn from(spec: NewBlockSpecJson) -> Self {
        NewBlockSpec {
            r#type: spec.r#type,
            paradigm: spec.paradigm,
            domain: spec.domain,
            fidelity: spec.fidelity,
            position: spec.position,
            rotation: spec.rotation,
            mirror: spec.mirror,
            params: spec.params,
            ic: spec.ic,
            ratings: spec.ratings,
            label: spec.label,
            comment_before: spec.comment_before,
            comment_after: spec.comment_after,
            source: spec.source,
            build: spec.build,
            id: spec.id,
        }
    }
}

fn add_block_impl(model_json: &str, spec_json: &str) -> Result<String, Refusal> {
    let model: Model = parse_json(model_json, "model")?;
    let spec: NewBlockSpecJson = parse_json(spec_json, "block spec")?;
    let mut builder = ModelBuilder::from_model(model);
    let block_id = builder
        .add_block(spec.into())
        .map_err(|e| Diagnostic::from_builder_error(&e))?;
    let result = serde_json::json!({"model": builder.into_model(), "block_id": block_id});
    Ok(respond_json(&result)?)
}

/// Adds a block to `model_json` from `spec_json` (matching `NewBlockSpec`'s fields). Returns
/// `{"model": <updated Model JSON>, "block_id": "<assigned id>"}`.
#[wasm_bindgen(js_name = addBlock)]
pub fn add_block(model_json: &str, spec_json: &str) -> Result<String, JsValue> {
    add_block_impl(model_json, spec_json).map_err(js_refusal)
}

fn compile_impl(model_json: &str, target: &str) -> Result<String, Refusal> {
    compile_in_impl(model_json, target, None)
}

fn compile_in_impl(
    model_json: &str,
    target: &str,
    options_json: Option<&str>,
) -> Result<String, Refusal> {
    let model: Model = parse_json(model_json, "model")?;
    let options: compile::CompileOptions = match options_json {
        Some(text) => parse_json(text, "options")?,
        None => compile::CompileOptions::default(),
    };
    let out = compile::compile_in(&model, target, &options)
        .map_err(|e| Diagnostic::from_compile_error(&e))?;
    Ok(respond_json(&serde_json::json!({
        "netlist": out.netlist,
        "notes": out.notes,
        // The front end's half of the bridge: which drawn block each netlist name came from.
        // Not derivable here -- see `gsim_core::compile::provenance`.
        "provenance": out.provenance,
        // Null when the document carries no build plan, so a front end that does not look for
        // this field sees exactly what it saw before `docs/decisions/0009`.
        "code_build": out.code_build,
        // `.gsim_sch` §5.2, evaluated. The front end reads a resolved parameter from here
        // instead of evaluating the grammar itself -- which is how the inspector came to show a
        // confident number beside a field that could not compile.
        "params": out.params,
        // The same, for a *block's* parameter (#106). `params` above is the model table, which
        // is a different question: a sheet whose `rload.R` is `"{3 + 4}"` emitted the resolved
        // `7` into the deck and reported it nowhere, so the inspector's own readout had to
        // evaluate §5.2 a second time -- the asymmetry `#94` set out to end.
        "block_params": out.block_params,
    }))?)
}

/// Compiles a `Model` into netlist text for `target` (currently only `"general-simulator"`).
///
/// **Shared JSON contract** (identical to `gsim-py`'s `compile`): returns
/// `{"netlist": "<text>", "notes": [...], "provenance": {"elements": [...], "nets": [...]},
/// "code_build": {"steps": [...]} | null, "params": {"<name>": <resolved value>},
/// "block_params": {"<block id>": {"<name>": <resolved value>}}}`;
/// throws a real JS `Error` carrying the compiler's own message on failure. See
/// `gsim_core::compile::provenance` for the provenance shape and why it is carried rather than
/// re-derived on the JS side.
#[wasm_bindgen(js_name = compile)]
pub fn compile(model_json: &str, target: &str) -> Result<String, JsValue> {
    compile_impl(model_json, target).map_err(js_refusal)
}

/// [`compile()`], with what the host knows that the document does not, as JSON:
/// `{"build_root": {"root": "<as shown to the user>", "sheet_dir": "<the sheet's directory
/// relative to it>"}}`. With a build root, a build plan may reach files elsewhere under that
/// root, and is still refused outside it (#256). Same result shape as `compile`.
#[wasm_bindgen(js_name = compileIn)]
pub fn compile_in(model_json: &str, target: &str, options_json: &str) -> Result<String, JsValue> {
    compile_in_impl(model_json, target, Some(options_json)).map_err(js_refusal)
}

fn measurement_to_text_impl(entry_json: &str) -> Result<String, Refusal> {
    let entry: Value = parse_json(entry_json, "measurement")?;
    gsim_core::measurements::to_text(&entry).map_err(|e| {
        Diagnostic::from_compile_error(&compile::CompileError::BadMeasurement {
            index: 0,
            name: e.name,
            reason: e.reason,
        })
        .into()
    })
}

/// One `simulation.measurements` entry as its line in the engine's syntax (#265):
/// `Vout_rms type=rms out=V(vout) from=20m to=40m`. Throws with the `bad-measurement` record
/// compile would give the same entry.
///
/// **Shared JSON contract** (identical to `gsim-py`'s `measurement_to_text`).
#[wasm_bindgen(js_name = measurementToText)]
pub fn measurement_to_text(entry_json: &str) -> Result<String, JsValue> {
    measurement_to_text_impl(entry_json).map_err(js_refusal)
}

fn measurement_from_text_impl(
    line: &str,
    produced_json: Option<String>,
) -> Result<String, Refusal> {
    let produced: Option<std::collections::BTreeSet<String>> = produced_json
        .map(|text| parse_json(&text, "produced signals"))
        .transpose()?;
    let entry = gsim_core::measurements::from_text(line, produced.as_ref())
        .map_err(|e| Diagnostic::from_measurement_text(&e))?;
    Ok(respond_json(&entry)?)
}

/// A measurement line read back into its entry, as JSON (#265). `producedJson`, when given, is
/// the list `producedSignals` returned, and every signal the line reads must be in it. Throws
/// with the `bad-measurement` or `unknown-measured-signal` record compile would give, plus
/// `fields.column` (1-based, in characters) and `fields.field`.
///
/// **Shared JSON contract** (identical to `gsim-py`'s `measurement_from_text`).
#[wasm_bindgen(js_name = measurementFromText)]
pub fn measurement_from_text(line: &str, produced_json: Option<String>) -> Result<String, JsValue> {
    measurement_from_text_impl(line, produced_json).map_err(js_refusal)
}

fn produced_signals_impl(model_json: &str, target: &str) -> Result<String, Refusal> {
    let model: Model = parse_json(model_json, "model")?;
    let names = compile::produced_signals(&model, target)
        .map_err(|e| Diagnostic::from_compile_error(&e))?;
    Ok(respond_json(&names)?)
}

/// The names a measurement on `modelJson` may read, as a sorted JSON list: the engine's output
/// columns for the deck it compiles to (#265). The editor's signal picker reads this before any
/// run. The sheet's own measurements are left out of the compile; any other refusal throws as
/// `compile` does.
///
/// **Shared JSON contract** (identical to `gsim-py`'s `produced_signals`).
#[wasm_bindgen(js_name = producedSignals)]
pub fn produced_signals(model_json: &str, target: &str) -> Result<String, JsValue> {
    produced_signals_impl(model_json, target).map_err(js_refusal)
}

fn add_subckt_def_impl(model_json: &str, def_json: &str) -> Result<String, Refusal> {
    let model: Model = parse_json(model_json, "model")?;
    let def: SubcktDef = parse_json(def_json, "subckt def")?;
    let mut builder = ModelBuilder::from_model(model);
    let def_id = builder
        .add_subckt_def(def)
        .map_err(|e| Diagnostic::from_builder_error(&e))?;
    Ok(respond_json(
        &serde_json::json!({"model": builder.into_model(), "def_id": def_id}),
    )?)
}

/// Adds a reusable SPICE `.SUBCKT` definition to `model_json`.
///
/// **Shared JSON contract** (identical to `gsim-py`'s `add_subckt_def`): `def_json` is a
/// `SubcktDef` — `{"id", "name", "ports": [{"id", "kind"}], "params"?, "blocks"?, "wires"?,
/// "instances"?: [{"id", "def_ref", "connections"?, "params"?}]}`. Returns
/// `{"model": <updated Model JSON>, "def_id": "<id>"}`, mirroring `addBlock`'s
/// `{"model", "block_id"}` shape. Throws with the real error message on an invalid id/port
/// kind, a duplicate def id, or a cyclic `def_ref` graph (the thrown message names the actual
/// cycle, e.g. `"Cyclic SubcktDef reference: a -> b -> a"`).
#[wasm_bindgen(js_name = addSubcktDef)]
pub fn add_subckt_def(model_json: &str, def_json: &str) -> Result<String, JsValue> {
    add_subckt_def_impl(model_json, def_json).map_err(js_refusal)
}

fn instantiate_subckt_impl(model_json: &str, spec_json: &str) -> Result<String, Refusal> {
    let model: Model = parse_json(model_json, "model")?;
    let spec: NewSubcktInstanceSpec = parse_json(spec_json, "subckt instance spec")?;
    let mut builder = ModelBuilder::from_model(model);
    let block_id = builder
        .instantiate_subckt(spec)
        .map_err(|e| Diagnostic::from_builder_error(&e))?;
    Ok(respond_json(
        &serde_json::json!({"model": builder.into_model(), "block_id": block_id}),
    )?)
}

/// Instantiates an existing `SubcktDef` as a top-level `spice-subckt` block.
///
/// **Shared JSON contract** (identical to `gsim-py`'s `instantiate_subckt`): `spec_json` is
/// `{"def_ref", "position": [x, y], "rotation"?, "domain"?, "fidelity"?, "mirror"?, "params"?,
/// "label"?, "comment_before"?, "comment_after"?, "id"?}`. Returns `{"model": <updated Model JSON>, "block_id": "<assigned id>"}`,
/// the same shape `addBlock` returns. The created block's wireable ports are exactly the
/// referenced def's `ports[].id` list — wire them with ordinary `connect` calls.
#[wasm_bindgen(js_name = instantiateSubckt)]
pub fn instantiate_subckt(model_json: &str, spec_json: &str) -> Result<String, JsValue> {
    instantiate_subckt_impl(model_json, spec_json).map_err(js_refusal)
}

fn remove_block_impl(model_json: &str, block_id: &str) -> Result<String, String> {
    let model: Model = parse_json(model_json, "model")?;
    let mut builder = ModelBuilder::from_model(model);
    builder.remove_block(block_id);
    respond_json(&builder.into_model())
}

/// Removes a block (and cascades wire deletion) from `model_json`. Returns updated `Model` JSON.
#[wasm_bindgen(js_name = removeBlock)]
pub fn remove_block(model_json: &str, block_id: &str) -> Result<String, JsValue> {
    remove_block_impl(model_json, block_id).map_err(js_err)
}

fn set_param_impl(
    model_json: &str,
    block_id: &str,
    name: &str,
    value_json: &str,
) -> Result<String, Refusal> {
    let model: Model = parse_json(model_json, "model")?;
    let value: Value = parse_json(value_json, "value")?;
    let mut builder = ModelBuilder::from_model(model);
    builder
        .set_param(block_id, name, value)
        .map_err(|e| Diagnostic::from_builder_error(&e))?;
    Ok(respond_json(&builder.into_model())?)
}

/// Sets a block parameter. Errors if `block_id` doesn't exist. Returns updated `Model` JSON.
#[wasm_bindgen(js_name = setParam)]
pub fn set_param(
    model_json: &str,
    block_id: &str,
    name: &str,
    value_json: &str,
) -> Result<String, JsValue> {
    set_param_impl(model_json, block_id, name, value_json).map_err(js_refusal)
}

fn add_model_param_impl(model_json: &str, name: &str, value_json: &str) -> Result<String, Refusal> {
    let model: Model = parse_json(model_json, "model")?;
    let value: Value = parse_json(value_json, "value")?;
    let mut builder = ModelBuilder::from_model(model);
    builder
        .add_model_param(name, value)
        .map_err(|e| Diagnostic::from_builder_error(&e))?;
    Ok(respond_json(&builder.into_model())?)
}

/// Adds a model-level parameter. Returns updated `Model` JSON.
#[wasm_bindgen(js_name = addModelParam)]
pub fn add_model_param(model_json: &str, name: &str, value_json: &str) -> Result<String, JsValue> {
    add_model_param_impl(model_json, name, value_json).map_err(js_refusal)
}

fn declare_bus_type_impl(
    model_json: &str,
    name: &str,
    members_json: &str,
) -> Result<String, Refusal> {
    let model: Model = parse_json(model_json, "model")?;
    let members: Vec<String> = parse_json(members_json, "bus type members")?;
    let mut builder = ModelBuilder::from_model(model);
    builder
        .declare_bus_type(name, members)
        .map_err(|e| Diagnostic::from_builder_error(&e))?;
    Ok(respond_json(&builder.into_model())?)
}

/// Declares a bus type on the model: `model.bus_types` gains `{"name", "members"}`
/// (`docs/decisions/0011-the-bus-type.md`). Returns the updated `Model` JSON.
///
/// **Shared JSON contract** (identical to `gsim-py`'s `declare_bus_type`): `members_json` is a
/// JSON array of member names, kept in the order given -- the order a `routing.bus_creator`'s
/// `in0`..`in{n-1}` pins are read in. A second declaration of the same name throws with the
/// stage-`build` record `duplicate-bus-type` on the `Error`'s `diagnostic`, as `addModelParam`
/// does with `duplicate-param`.
/// The members are not checked here: a blank or repeated one is the compile-time refusal
/// `invalid-bus-type`, the same split `ModelBuilder::declare_bus_type` makes.
#[wasm_bindgen(js_name = declareBusType)]
pub fn declare_bus_type(
    model_json: &str,
    name: &str,
    members_json: &str,
) -> Result<String, JsValue> {
    declare_bus_type_impl(model_json, name, members_json).map_err(js_refusal)
}

#[derive(Deserialize)]
struct EndpointJson {
    block: String,
    port: String,
}

impl From<EndpointJson> for Endpoint {
    fn from(e: EndpointJson) -> Self {
        Endpoint::new(e.block, e.port)
    }
}

#[derive(Deserialize, Default)]
struct ConnectOptionsJson {
    #[serde(default)]
    waypoints: Vec<(i64, i64)>,
    #[serde(default)]
    net: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    label: Option<String>,
}

impl From<ConnectOptionsJson> for ConnectOptions {
    fn from(o: ConnectOptionsJson) -> Self {
        ConnectOptions {
            waypoints: o.waypoints,
            net: o.net,
            id: o.id,
            pinned: o.pinned,
            label: o.label,
        }
    }
}

fn connect_impl(
    model_json: &str,
    from_json: &str,
    to_json: &str,
    kind: &str,
    opts_json: &str,
    contracts_json: Option<String>,
) -> Result<String, Refusal> {
    let model: Model = parse_json(model_json, "model")?;
    let from: EndpointJson = parse_json(from_json, "from endpoint")?;
    let to: EndpointJson = parse_json(to_json, "to endpoint")?;
    let opts: ConnectOptionsJson = parse_json(opts_json, "connect options")?;
    let contracts: ContractRegistry = match &contracts_json {
        Some(text) => parse_json(text, "contract registry")?,
        None => ContractRegistry::new(),
    };
    let mut builder = ModelBuilder::from_model(model).with_contracts(contracts);
    let wire_id = builder
        .connect(from.into(), to.into(), kind, opts.into())
        .map_err(|e| Diagnostic::from_builder_error(&e))?
        .to_string();
    let result = serde_json::json!({"model": builder.into_model(), "wire_id": wire_id});
    Ok(respond_json(&result)?)
}

/// Connects two block ports. `from_json`/`to_json` are `{"block":"...","port":"..."}`,
/// `opts_json` matches `ConnectOptions` (all fields optional -- `"{}"` is a valid default).
/// Returns `{"model": <updated Model JSON>, "wire_id": "<assigned id>"}`.
///
/// The thrown `Error`'s message clearly states which failure case occurred (cross-paradigm /
/// dangling endpoint / duplicate id / port incompatibility) -- see
/// `gsim_core::document::BuilderError`'s `Display` impl -- so the frontend can distinguish a
/// cross-paradigm attempt (which needs immediate red-X feedback per
/// `docs/specs/gsim-sch-format.md` §8.3) from every other failure.
///
/// A §8.1/§8.2 port-kind rejection additionally embeds the **same reason token
/// `apps/frontend/src/canvas/port-compat.ts`'s own `canConnect` returns** -- `reserved-kind`,
/// `kind-mismatch`, `fan-in-on-signal` or `dim-mismatch` -- so the canvas's existing
/// reject-flash branching needs no new vocabulary to handle a rejection that came from this
/// crate instead.
///
/// `contractsJson` is optional (pass `undefined`/`null` to omit) and is a
/// `{"<block type>": <ComponentContract>}` object -- the same contract shape
/// `evaluateComponent` takes. The frontend already holds exactly this per block type in its own
/// catalogue, and passing it lets `connect` resolve each endpoint's real `kind` and `dim` from
/// the block's own `params`, which is what makes `kind-mismatch` exact for ordinary components
/// and `dim-mismatch` possible at all -- i.e. what makes this the same check `canConnect`
/// performs, rather than a coarser one. Omitting it changes nothing that used to work: an
/// unregistered type keeps the block-`domain`-based approximation. See
/// `gsim_core::document::port_compat` for exactly what each source of truth can decide.
#[wasm_bindgen]
pub fn connect(
    model_json: &str,
    from_json: &str,
    to_json: &str,
    kind: &str,
    opts_json: &str,
    contracts_json: Option<String>,
) -> Result<String, JsValue> {
    connect_impl(
        model_json,
        from_json,
        to_json,
        kind,
        opts_json,
        contracts_json,
    )
    .map_err(js_refusal)
}

fn auto_arrange_impl(
    model_json: &str,
    bbox_map_json: &str,
    column_gap: i64,
    row_gap: i64,
) -> Result<String, String> {
    let model: Model = parse_json(model_json, "model")?;
    let bbox_map: Map<String, Value> = parse_json(bbox_map_json, "bbox map")?;
    let mut builder = ModelBuilder::from_model(model);
    builder.auto_arrange(
        |block| {
            bbox_map
                .get(&block.id)
                .and_then(|v| v.as_array())
                .and_then(|arr| {
                    let w = arr.first()?.as_i64()?;
                    let h = arr.get(1)?.as_i64()?;
                    Some((w, h))
                })
                .unwrap_or((0, 0))
        },
        column_gap,
        row_gap,
    );
    respond_json(&builder.into_model())
}

/// Arranges every block via `gsim_core::layout::layered_layout`. `bbox_map_json` is
/// `{"<block_id>": [w, h], ...}` -- the caller has already evaluated each block's GSF v2
/// contract to get its bbox; this function doesn't know about contracts. Missing block ids
/// default to `(0, 0)`, never error. Returns updated `Model` JSON.
#[wasm_bindgen(js_name = autoArrange)]
pub fn auto_arrange(
    model_json: &str,
    bbox_map_json: &str,
    column_gap: i64,
    row_gap: i64,
) -> Result<String, JsValue> {
    auto_arrange_impl(model_json, bbox_map_json, column_gap, row_gap).map_err(js_err)
}

fn load_document_impl(json: &str) -> Result<String, String> {
    let doc = GsimSchDocument::from_json(json).map_err(|e| e.to_string())?;
    respond_json(&doc)
}

/// Parses `json` via `GsimSchDocument::from_json` (rejects a non-v2 `schema_version` with a
/// clear message) and returns canonical re-serialized JSON.
#[wasm_bindgen(js_name = loadDocument)]
pub fn load_document(json: &str) -> Result<String, JsValue> {
    load_document_impl(json).map_err(js_err)
}

fn save_document_impl(model_json: &str) -> Result<String, String> {
    let model: Model = parse_json(model_json, "model")?;
    let doc = GsimSchDocument::new(model);
    doc.to_json_pretty().map_err(|e| e.to_string())
}

/// Wraps a `Model` JSON into `{"schema_version": 2, "model": ...}`, written in the
/// `.gsim_sch` canonical form -- see `gsim_core::document::canonical_json` (gsim-core#168).
#[wasm_bindgen(js_name = saveDocument)]
pub fn save_document(model_json: &str) -> Result<String, JsValue> {
    save_document_impl(model_json).map_err(js_err)
}

#[derive(Deserialize)]
struct RectJson {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

impl From<RectJson> for Rect {
    fn from(r: RectJson) -> Self {
        Rect {
            x: r.x,
            y: r.y,
            w: r.w,
            h: r.h,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn place_without_overlap_impl(
    existing_json: &str,
    w: i64,
    h: i64,
    desired_x: i64,
    desired_y: i64,
    axis: &str,
    margin: i64,
    grid: i64,
) -> Result<String, String> {
    let existing: Vec<RectJson> = parse_json(existing_json, "existing rects")?;
    let existing: Vec<Rect> = existing.into_iter().map(Into::into).collect();
    let axis = match axis {
        "horizontal" => Axis::Horizontal,
        "vertical" => Axis::Vertical,
        other => {
            return Err(format!(
                "invalid axis '{other}' (expected \"horizontal\" or \"vertical\")"
            ))
        }
    };
    let (x, y) = layout::place_without_overlap(
        &existing,
        (w, h),
        (desired_x, desired_y),
        axis,
        margin,
        grid,
    );
    respond_json(&[x, y])
}

/// `existing_json` is a JSON array of `{"x":..,"y":..,"w":..,"h":..}`; `axis` is `"horizontal"`
/// or `"vertical"`. Returns `[x, y]` as JSON.
#[wasm_bindgen(js_name = placeWithoutOverlap)]
#[allow(clippy::too_many_arguments)]
pub fn place_without_overlap(
    existing_json: &str,
    w: i64,
    h: i64,
    desired_x: i64,
    desired_y: i64,
    axis: &str,
    margin: i64,
    grid: i64,
) -> Result<String, JsValue> {
    place_without_overlap_impl(
        existing_json,
        w,
        h,
        desired_x,
        desired_y,
        axis,
        margin,
        grid,
    )
    .map_err(js_err)
}

#[derive(Deserialize)]
struct LayoutBlockJson {
    id: String,
    w: i64,
    h: i64,
}

fn layered_layout_impl(
    blocks_json: &str,
    edges_json: &str,
    column_gap: i64,
    row_gap: i64,
    grid: i64,
) -> Result<String, String> {
    let blocks: Vec<LayoutBlockJson> = parse_json(blocks_json, "blocks")?;
    let edges: Vec<(String, String)> = parse_json(edges_json, "edges")?;

    let inputs: Vec<LayoutInput> = blocks
        .iter()
        .map(|b| LayoutInput {
            id: &b.id,
            size: (b.w, b.h),
        })
        .collect();
    let edge_refs: Vec<(&str, &str)> = edges
        .iter()
        .map(|(from, to)| (from.as_str(), to.as_str()))
        .collect();

    let positions = layout::layered_layout(&inputs, &edge_refs, column_gap, row_gap, grid);
    let map: std::collections::BTreeMap<String, (i64, i64)> = positions.into_iter().collect();
    respond_json(&map)
}

/// `blocks_json` is `[{"id":"...","w":..,"h":..}, ...]`, `edges_json` is
/// `[["from_id","to_id"], ...]`. Returns `{"<block_id>": [x, y], ...}`.
#[wasm_bindgen(js_name = layeredLayout)]
pub fn layered_layout(
    blocks_json: &str,
    edges_json: &str,
    column_gap: i64,
    row_gap: i64,
    grid: i64,
) -> Result<String, JsValue> {
    layered_layout_impl(blocks_json, edges_json, column_gap, row_gap, grid).map_err(js_err)
}

#[cfg(test)]
mod tests {
    //! All assertions call the `*_impl` functions directly (`Result<String, Refusal>`), never
    //! the `#[wasm_bindgen]`-wrapped public functions' `Err` path -- constructing any `JsValue`
    //! on this host test target panics (see the module doc), so `js_err`/`js_refusal` and the
    //! public wrappers' error-conversion step are exercised only by the `wasm32` build, not
    //! `cargo test`. The `Ok` path of the public wrappers never touches `JsValue` at all, so
    //! those are exercised directly (`version`, `new_model`) where convenient.
    //!
    //! What a refusal *contains* is therefore tested here, on the [`Refusal`] the impl returns,
    //! and against the same recorded bytes `gsim-py` tests against --
    //! `docs/contract/fixtures/`. The one step beyond the host target's reach is attaching the
    //! record to a JS `Error` object, which is four lines of `js_sys`.

    use super::*;
    use serde_json::json;

    /// One of `docs/contract/fixtures/`, read from the contract rather than restated here: the
    /// point of a fixture is that both bindings test against the same bytes.
    fn fixture(name: &str) -> Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/contract/fixtures")
            .join(name);
        let text =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("reading {path:?}: {e}"));
        serde_json::from_str(&text).expect("a fixture is JSON")
    }

    /// The record a refusal carries, or a panic naming the message it carried instead.
    fn record_of(refusal: Refusal) -> Value {
        match refusal {
            Refusal::Diagnostic(d) => serde_json::to_value(&d).expect("a diagnostic serialises"),
            Refusal::Message(m) => {
                panic!("this refusal is still a bare sentence, with no record on it: {m}")
            }
        }
    }

    /// The whole record, `message` and `hint` included: the `build` and `compile` fixtures are
    /// generated from this producer (gsim-core#162), so this binding handing back anything else
    /// means it is not handing back what `gsim_core::diagnostic` built.
    fn assert_agrees_with_fixture(record: &Value, fixture_name: &str) {
        assert_eq!(
            record,
            &fixture(fixture_name),
            "this binding's record is not {fixture_name}"
        );
    }

    fn pid_contract_json() -> String {
        json!({
            "name": "control.pid",
            "label": "PID",
            "parameters": [
                {"name": "kp", "type": "number", "default": 1.0}
            ],
            "ports": [
                {"id": "in", "side": "left", "kind": "signal", "direction": "in"},
                {"id": "out", "side": "right", "kind": "signal", "direction": "out"}
            ],
            "geometry": {
                "bbox": [60, 40],
                "primitives": [{"type": "rect", "x": 0, "y": 0, "w": 60, "h": 40}]
            }
        })
        .to_string()
    }

    #[test]
    fn version_is_not_empty() {
        assert!(!version().is_empty());
    }

    // --- evaluate_component ---

    #[test]
    fn evaluate_component_returns_evaluated_symbol_json() {
        let result = evaluate_component_impl(&pid_contract_json(), "{}").unwrap();
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["bbox"], json!([60.0, 40.0]));
        assert_eq!(v["ports"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn evaluate_component_errors_on_bad_contract_json() {
        let err = evaluate_component_impl("not json", "{}").unwrap_err();
        assert!(err.contains("invalid contract JSON"));
    }

    // --- validate_parameters ---

    #[test]
    fn validate_parameters_empty_array_when_valid() {
        let contract = json!({
            "name": "x", "label": "X",
            "parameters": [{"name": "n", "type": "number", "default": 5, "validate": "${{ value > 0 }}"}],
            "ports": [], "geometry": {"bbox": [10, 10], "primitives": []}
        }).to_string();
        let result = validate_parameters_impl(&contract, "{}").unwrap();
        assert_eq!(result, "[]");
    }

    #[test]
    fn validate_parameters_reports_failures_not_errors() {
        let contract = json!({
            "name": "x", "label": "X",
            "parameters": [{"name": "n", "type": "number", "default": -1, "validate": "${{ value > 0 }}", "error": "must be positive"}],
            "ports": [], "geometry": {"bbox": [10, 10], "primitives": []}
        }).to_string();
        let result = validate_parameters_impl(&contract, "{}").unwrap();
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 1);
        assert_eq!(v[0]["parameter"], "n");
        assert_eq!(v[0]["message"], "must be positive");
    }

    // --- new_model / add_block / connect / auto_arrange / save/load round trip ---

    #[test]
    fn full_flow_new_model_add_blocks_connect_auto_arrange_save_load() {
        let model_json = new_model("m1", "My Model", 10);

        let spec1 = json!({
            "type": "signal.step", "paradigm": "signal-flow", "domain": "signal",
            "position": [0, 0], "rotation": 0, "id": "src1"
        })
        .to_string();
        let r1 = add_block_impl(&model_json, &spec1).unwrap();
        let r1v: Value = serde_json::from_str(&r1).unwrap();
        assert_eq!(r1v["block_id"], "src1");
        let model_json = r1v["model"].to_string();

        let spec2 = json!({
            "type": "control.gain", "paradigm": "signal-flow", "domain": "signal",
            "position": [100, 0], "rotation": 0, "id": "gain1"
        })
        .to_string();
        let r2 = add_block_impl(&model_json, &spec2).unwrap();
        let r2v: Value = serde_json::from_str(&r2).unwrap();
        let model_json = r2v["model"].to_string();

        let from = json!({"block": "src1", "port": "out"}).to_string();
        let to = json!({"block": "gain1", "port": "in"}).to_string();
        let r3 = connect_impl(&model_json, &from, &to, "signal", "{}", None).unwrap();
        let r3v: Value = serde_json::from_str(&r3).unwrap();
        assert_eq!(r3v["wire_id"], "wire1");
        let model_json = r3v["model"].to_string();

        let bbox_map = json!({"src1": [40, 20], "gain1": [40, 20]}).to_string();
        let model_json = auto_arrange_impl(&model_json, &bbox_map, 20, 10).unwrap();

        let saved = save_document_impl(&model_json).unwrap();
        let loaded = load_document_impl(&saved).unwrap();
        let loaded_v: Value = serde_json::from_str(&loaded).unwrap();
        assert_eq!(loaded_v["schema_version"], 2);
        assert_eq!(loaded_v["model"]["id"], "m1");
        assert_eq!(loaded_v["model"]["blocks"].as_array().unwrap().len(), 2);
        assert_eq!(loaded_v["model"]["wires"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn add_block_rejects_duplicate_id() {
        let model_json = new_model("m1", "M", 10);
        let spec = json!({
            "type": "passive.resistor", "paradigm": "physical-network", "domain": "physical-electrical",
            "position": [0, 0], "rotation": 0, "id": "r1"
        })
        .to_string();
        let r1 = add_block_impl(&model_json, &spec).unwrap();
        let model_json = serde_json::from_str::<Value>(&r1).unwrap()["model"].to_string();
        let err = add_block_impl(&model_json, &spec).unwrap_err().to_string();
        assert!(err.contains("duplicate id"));
    }

    #[test]
    fn add_block_rejects_invalid_rotation() {
        let model_json = new_model("m1", "M", 10);
        let spec = json!({
            "type": "passive.resistor", "paradigm": "physical-network", "domain": "physical-electrical",
            "position": [0, 0], "rotation": 45
        })
        .to_string();
        let err = add_block_impl(&model_json, &spec).unwrap_err().to_string();
        assert!(err.contains("rotation"));
    }

    #[test]
    fn remove_block_cascades_wire_deletion() {
        let model_json = new_model("m1", "M", 10);
        let spec1 = json!({
            "type": "passive.resistor", "paradigm": "physical-network", "domain": "physical-electrical",
            "position": [0, 0], "rotation": 0, "id": "r1"
        })
        .to_string();
        let model_json =
            serde_json::from_str::<Value>(&add_block_impl(&model_json, &spec1).unwrap()).unwrap()
                ["model"]
                .to_string();
        let spec2 = json!({
            "type": "passive.capacitor", "paradigm": "physical-network", "domain": "physical-electrical",
            "position": [100, 0], "rotation": 0, "id": "c1"
        })
        .to_string();
        let model_json =
            serde_json::from_str::<Value>(&add_block_impl(&model_json, &spec2).unwrap()).unwrap()
                ["model"]
                .to_string();
        let from = json!({"block": "r1", "port": "p"}).to_string();
        let to = json!({"block": "c1", "port": "p"}).to_string();
        let model_json = serde_json::from_str::<Value>(
            &connect_impl(&model_json, &from, &to, "physical-electrical", "{}", None).unwrap(),
        )
        .unwrap()["model"]
            .to_string();

        let removed = remove_block_impl(&model_json, "r1").unwrap();
        let v: Value = serde_json::from_str(&removed).unwrap();
        assert_eq!(v["blocks"].as_array().unwrap().len(), 1);
        assert_eq!(v["wires"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn set_param_errors_on_unknown_block() {
        let model_json = new_model("m1", "M", 10);
        let err = set_param_impl(&model_json, "ghost", "R", "1000")
            .unwrap_err()
            .to_string();
        assert!(err.contains("no block with id"));
    }

    #[test]
    fn set_param_attaches_the_declared_form_on_the_editor_s_own_path() {
        // #107 through the surface the editor actually calls. `1000` in, `1000.0` out, because
        // the library declares `R` real -- so `omni-schematics`' writer no longer has to decide
        // a number's form at write time, and a document saved through this binding says what
        // the library declares.
        //
        // The serialized text is asserted, not the `Value`: serde_json compares a `Value` to an
        // `f64` through `as_f64()`, so `Number(1000) == 1000.0` is true and an assertion
        // written that way would pass against the old behaviour.
        let model_json = new_model("m1", "M", 10);
        let spec = r#"{"type":"passive.resistor","paradigm":"physical-network","domain":"physical-electrical","position":[0,0],"rotation":0,"id":"r1"}"#;
        let added: Value =
            serde_json::from_str(&add_block_impl(&model_json, spec).unwrap()).unwrap();
        let model = added["model"].to_string();
        let updated = set_param_impl(&model, "r1", "R", "1000").unwrap();
        let v: Value = serde_json::from_str(&updated).unwrap();
        assert_eq!(
            serde_json::to_string(&v["blocks"][0]["params"]["R"]).unwrap(),
            "1000.0"
        );
    }

    #[test]
    fn set_param_refuses_a_fractional_value_for_an_integer_parameter() {
        let model_json = new_model("m1", "M", 10);
        let spec = r#"{"type":"control.product","paradigm":"signal-flow","domain":"signal","position":[0,0],"rotation":0,"id":"p1"}"#;
        let added: Value =
            serde_json::from_str(&add_block_impl(&model_json, spec).unwrap()).unwrap();
        let model = added["model"].to_string();
        let err = set_param_impl(&model, "p1", "n_inputs", "4.5")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("block 'p1' parameter 'n_inputs'"),
            "got: {err}"
        );
        assert!(err.contains("4.5"), "got: {err}");
    }

    #[test]
    fn add_model_param_round_trips() {
        let model_json = new_model("m1", "M", 10);
        let updated = add_model_param_impl(&model_json, "vcc", "5.0").unwrap();
        let v: Value = serde_json::from_str(&updated).unwrap();
        assert_eq!(v["params"][0]["name"], "vcc");
        assert_eq!(v["params"][0]["value"], 5.0);
    }

    // -- bus types (#167) ----------------------------------------------------

    /// One block through `add_block_impl`, in the shape a bus sheet uses: the three bus blocks
    /// are `routing`, everything else `signal-flow`.
    fn add_signal_block(model: &str, id: &str, type_name: &str, params: Value) -> String {
        let paradigm = if type_name.starts_with("routing.bus_") {
            "routing"
        } else {
            "signal-flow"
        };
        let spec = json!({
            "type": type_name, "paradigm": paradigm, "domain": "signal",
            "position": [0, 0], "rotation": 0, "id": id, "params": params
        })
        .to_string();
        let added: Value = serde_json::from_str(&add_block_impl(model, &spec).unwrap()).unwrap();
        added["model"].to_string()
    }

    fn wire_up(model: &str, from: (&str, &str), to: (&str, &str), kind: &str) -> String {
        let from = json!({"block": from.0, "port": from.1}).to_string();
        let to = json!({"block": to.0, "port": to.1}).to_string();
        let wired: Value =
            serde_json::from_str(&connect_impl(model, &from, &to, kind, "{}", None).unwrap())
                .unwrap();
        wired["model"].to_string()
    }

    #[test]
    fn declare_bus_type_round_trips_and_keeps_the_member_order() {
        let model = new_model("m1", "M", 10);
        let model = declare_bus_type_impl(&model, "meas", r#"["v_out", "i_l"]"#).unwrap();
        let v: Value = serde_json::from_str(&model).unwrap();
        assert_eq!(
            v["bus_types"],
            json!([{"name": "meas", "members": ["v_out", "i_l"]}])
        );
    }

    #[test]
    fn declare_bus_type_refuses_a_second_declaration_of_one_name_as_the_l4_record() {
        let model = new_model("m1", "M", 10);
        let model = declare_bus_type_impl(&model, "meas", r#"["v", "i"]"#).unwrap();
        let record = record_of(declare_bus_type_impl(&model, "meas", r#"["x"]"#).unwrap_err());
        assert_eq!(record["stage"], "build", "{record}");
        assert_eq!(record["code"], "duplicate-bus-type", "{record}");
    }

    #[test]
    fn declare_bus_type_refuses_members_that_are_not_a_list_of_names() {
        let model = new_model("m1", "M", 10);
        let err = declare_bus_type_impl(&model, "meas", r#""v, i""#)
            .unwrap_err()
            .to_string();
        assert!(err.contains("invalid bus type members JSON"), "got: {err}");
    }

    /// Repeated or blank members are `CompileError::InvalidBusType`, not a builder refusal, so a
    /// hand-written sheet is held to the same rule. The binding keeps that split.
    #[test]
    fn a_repeated_member_is_refused_at_compile_as_invalid_bus_type() {
        let model = new_model("m1", "M", 10);
        let model =
            declare_bus_type_impl(&model, "meas", r#"["v", "v"]"#).expect("not checked here");
        let model = add_signal_block(
            &model,
            "bus1",
            "routing.bus_creator",
            json!({"bus_type": "meas"}),
        );
        let record = record_of(compile_impl(&model, "general-simulator").unwrap_err());
        assert_eq!(record["stage"], "compile", "{record}");
        assert_eq!(record["code"], "invalid-bus-type", "{record}");
    }

    /// The door opens: a bundle built end to end through this binding alone, from the
    /// declaration to a netlist in which the selected member reads its real driver.
    #[test]
    fn a_bundle_built_through_the_binding_compiles_to_its_real_driver() {
        let mut model = new_model("m1", "Bus", 10);
        model = declare_bus_type_impl(&model, "meas", r#"["v", "i"]"#).unwrap();
        for id in ["v_src", "i_src"] {
            model = add_signal_block(&model, id, "source.const", json!({"value": 1.0}));
        }
        model = add_signal_block(&model, "reader", "control.gain", json!({"k": 2.0}));
        model = add_signal_block(
            &model,
            "bus1",
            "routing.bus_creator",
            json!({"bus_type": "meas"}),
        );
        model = add_signal_block(
            &model,
            "sel1",
            "routing.bus_selector",
            json!({"bus_type": "meas", "select": ["i"]}),
        );
        model = wire_up(&model, ("v_src", "out"), ("bus1", "in0"), "signal");
        model = wire_up(&model, ("i_src", "out"), ("bus1", "in1"), "signal");
        model = wire_up(&model, ("bus1", "out"), ("sel1", "in"), "signal-bus");
        model = wire_up(&model, ("sel1", "out0"), ("reader", "in"), "signal");

        let out: Value =
            serde_json::from_str(&compile_impl(&model, "general-simulator").unwrap()).unwrap();
        let netlist = out["netlist"].as_str().unwrap();
        let card = netlist
            .lines()
            .map(str::trim)
            .find(|line| line.split_whitespace().next() == Some("reader"))
            .unwrap_or_else(|| panic!("no card for the reader:\n{netlist}"));
        assert!(card.contains("in=i_src"), "{card}");
    }

    #[test]
    fn connect_rejects_dangling_endpoint() {
        let model_json = new_model("m1", "M", 10);
        let spec = json!({
            "type": "passive.resistor", "paradigm": "physical-network", "domain": "physical-electrical",
            "position": [0, 0], "rotation": 0, "id": "r1"
        })
        .to_string();
        let model_json =
            serde_json::from_str::<Value>(&add_block_impl(&model_json, &spec).unwrap()).unwrap()
                ["model"]
                .to_string();
        let from = json!({"block": "r1", "port": "p"}).to_string();
        let to = json!({"block": "ghost", "port": "p"}).to_string();
        let err = connect_impl(&model_json, &from, &to, "physical-electrical", "{}", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("unknown block 'ghost'"));
    }

    #[test]
    fn connect_rejects_cross_paradigm_with_clear_message() {
        let model_json = new_model("m1", "M", 10);
        let spec1 = json!({
            "type": "passive.resistor", "paradigm": "physical-network", "domain": "physical-electrical",
            "position": [0, 0], "rotation": 0, "id": "r1"
        })
        .to_string();
        let model_json =
            serde_json::from_str::<Value>(&add_block_impl(&model_json, &spec1).unwrap()).unwrap()
                ["model"]
                .to_string();
        let spec2 = json!({
            "type": "control.gain", "paradigm": "signal-flow", "domain": "signal",
            "position": [100, 0], "rotation": 0, "id": "gain1"
        })
        .to_string();
        let model_json =
            serde_json::from_str::<Value>(&add_block_impl(&model_json, &spec2).unwrap()).unwrap()
                ["model"]
                .to_string();
        let from = json!({"block": "r1", "port": "p"}).to_string();
        let to = json!({"block": "gain1", "port": "in"}).to_string();
        let err = connect_impl(&model_json, &from, &to, "signal", "{}", None)
            .unwrap_err()
            .to_string();
        assert!(
            err.to_lowercase().contains("cannot connect")
                && err.contains("PhysicalNetwork")
                && err.contains("SignalFlow"),
            "expected a clear cross-paradigm message, got: {err}"
        );
    }

    #[test]
    fn connect_consults_a_supplied_contract_registry_for_kind_and_dim() {
        // The payload the frontend already holds per block type: a gain whose port `dim`
        // follows its own `width` parameter.
        let contracts = json!({
            "control.gain": {
                "name": "control.gain",
                "label": "Gain",
                "parameters": [{"name": "width", "type": "number", "default": 1}],
                "ports": [
                    {"id": "in", "side": "left", "kind": "signal", "direction": "in",
                     "dim": ["${{ params.width }}"]},
                    {"id": "out", "side": "right", "kind": "signal", "direction": "out",
                     "dim": ["${{ params.width }}"]}
                ],
                "geometry": {"bbox": [40, 30], "primitives": []}
            }
        })
        .to_string();

        let mut model_json = new_model("m1", "M", 10);
        for (id, width) in [("g1", 3), ("g2", 1)] {
            let spec = json!({
                "type": "control.gain", "paradigm": "signal-flow", "domain": "signal",
                "position": [0, 0], "rotation": 0, "id": id, "params": {"width": width}
            })
            .to_string();
            model_json =
                serde_json::from_str::<Value>(&add_block_impl(&model_json, &spec).unwrap())
                    .unwrap()["model"]
                    .to_string();
        }
        let from = json!({"block": "g1", "port": "out"}).to_string();
        let to = json!({"block": "g2", "port": "in"}).to_string();

        let err = connect_impl(
            &model_json,
            &from,
            &to,
            "signal",
            "{}",
            Some(contracts.clone()),
        )
        .unwrap_err()
        .to_string();
        // The message carries `canConnect`'s own reason token, so the canvas's existing
        // reject-flash branching needs no new vocabulary.
        assert!(err.contains("dim-mismatch"), "got: {err}");
        assert!(
            err.contains("the source produces dim [3], but the destination requires dim [1]"),
            "got: {err}"
        );

        // Omitting the registry leaves the old behaviour untouched -- the document alone cannot
        // see a dimension, so the same call succeeds.
        connect_impl(&model_json, &from, &to, "signal", "{}", None).unwrap();
    }

    #[test]
    fn connect_rejects_duplicate_wire_id() {
        let model_json = new_model("m1", "M", 10);
        let spec1 = json!({
            "type": "passive.resistor", "paradigm": "physical-network", "domain": "physical-electrical",
            "position": [0, 0], "rotation": 0, "id": "r1"
        })
        .to_string();
        let model_json =
            serde_json::from_str::<Value>(&add_block_impl(&model_json, &spec1).unwrap()).unwrap()
                ["model"]
                .to_string();
        let spec2 = json!({
            "type": "passive.capacitor", "paradigm": "physical-network", "domain": "physical-electrical",
            "position": [100, 0], "rotation": 0, "id": "c1"
        })
        .to_string();
        let model_json =
            serde_json::from_str::<Value>(&add_block_impl(&model_json, &spec2).unwrap()).unwrap()
                ["model"]
                .to_string();
        let from = json!({"block": "r1", "port": "p"}).to_string();
        let to = json!({"block": "c1", "port": "n"}).to_string();
        let opts = json!({"id": "w1"}).to_string();
        let model_json = serde_json::from_str::<Value>(
            &connect_impl(&model_json, &from, &to, "physical-electrical", &opts, None).unwrap(),
        )
        .unwrap()["model"]
            .to_string();
        let err = connect_impl(&model_json, &from, &to, "physical-electrical", &opts, None)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("a wire with id 'w1' already exists"),
            "got: {err}"
        );
    }

    // --- load_document / save_document ---

    #[test]
    fn load_document_rejects_non_v2_schema_version() {
        let json = r#"{"schema_version":1,"model":{"id":"m","name":"M","blocks":[],"wires":[]}}"#;
        let err = load_document_impl(json).unwrap_err();
        assert!(err.contains("schema_version"));
    }

    #[test]
    fn save_document_wraps_model_with_schema_version_2() {
        let model_json = new_model("m1", "M", 10);
        let saved = save_document_impl(&model_json).unwrap();
        let v: Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(v["schema_version"], 2);
        assert_eq!(v["model"]["id"], "m1");
    }

    #[test]
    fn load_document_errors_on_malformed_json() {
        let err = load_document_impl("{not json").unwrap_err();
        assert!(!err.is_empty());
    }

    // --- place_without_overlap / layered_layout ---

    #[test]
    fn place_without_overlap_avoids_existing_rects() {
        let existing = json!([{"x": 0, "y": 0, "w": 60, "h": 40}]).to_string();
        let result =
            place_without_overlap_impl(&existing, 60, 40, 0, 0, "horizontal", 5, 10).unwrap();
        let v: Value = serde_json::from_str(&result).unwrap();
        let arr = v.as_array().unwrap();
        assert_ne!((arr[0].as_i64().unwrap(), arr[1].as_i64().unwrap()), (0, 0));
    }

    #[test]
    fn place_without_overlap_rejects_invalid_axis() {
        let err = place_without_overlap_impl("[]", 10, 10, 0, 0, "diagonal", 0, 10).unwrap_err();
        assert!(err.contains("invalid axis"));
    }

    #[test]
    fn layered_layout_places_chain_left_to_right() {
        let blocks = json!([
            {"id": "a", "w": 40, "h": 20},
            {"id": "b", "w": 40, "h": 20},
            {"id": "c", "w": 40, "h": 20}
        ])
        .to_string();
        let edges = json!([["a", "b"], ["b", "c"]]).to_string();
        let result = layered_layout_impl(&blocks, &edges, 20, 10, 10).unwrap();
        let v: Value = serde_json::from_str(&result).unwrap();
        let ax = v["a"][0].as_i64().unwrap();
        let bx = v["b"][0].as_i64().unwrap();
        let cx = v["c"][0].as_i64().unwrap();
        assert!(ax < bx);
        assert!(bx < cx);
    }

    #[test]
    fn layered_layout_errors_on_bad_json() {
        let err = layered_layout_impl("not json", "[]", 20, 10, 10).unwrap_err();
        assert!(err.contains("invalid blocks JSON"));
    }

    #[test]
    fn auto_arrange_defaults_missing_bbox_to_zero() {
        let model_json = new_model("m1", "M", 10);
        let spec = json!({
            "type": "signal.step", "paradigm": "signal-flow", "domain": "signal",
            "position": [5, 5], "rotation": 0, "id": "src1"
        })
        .to_string();
        let model_json =
            serde_json::from_str::<Value>(&add_block_impl(&model_json, &spec).unwrap()).unwrap()
                ["model"]
                .to_string();
        // Empty bbox map -- src1 is missing, must default to (0,0) rather than error.
        let result = auto_arrange_impl(&model_json, "{}", 20, 10);
        assert!(result.is_ok());
    }

    // -- subckt ------------------------------------------------------------

    const LEAF_DEF: &str = r#"{"id":"leaf","name":"LEAF","ports":[
        {"id":"a","kind":"physical-electrical"},
        {"id":"b","kind":"physical-electrical"}]}"#;

    #[test]
    fn add_subckt_def_then_instantiate_twice_and_wire_both() {
        let model = new_model("m1", "M", 10);
        let added: Value = serde_json::from_str(&add_subckt_def_impl(&model, LEAF_DEF).unwrap())
            .expect("valid JSON");
        assert_eq!(added["def_id"], "leaf");
        let mut model = added["model"].to_string();

        for id in ["x1", "x2"] {
            let spec = format!(r#"{{"def_ref":"leaf","position":[0,0],"id":"{id}"}}"#);
            let r: Value =
                serde_json::from_str(&instantiate_subckt_impl(&model, &spec).unwrap()).unwrap();
            assert_eq!(r["block_id"], id);
            model = r["model"].to_string();
        }

        let r: Value = serde_json::from_str(
            &connect_impl(
                &model,
                r#"{"block":"x1","port":"b"}"#,
                r#"{"block":"x2","port":"a"}"#,
                "physical-electrical",
                "{}",
                None,
            )
            .unwrap(),
        )
        .unwrap();
        let model = r["model"].to_string();

        let doc = save_document_impl(&model).unwrap();
        let reloaded: Value = serde_json::from_str(&load_document_impl(&doc).unwrap()).unwrap();
        assert_eq!(reloaded["schema_version"], 2);
        assert_eq!(
            reloaded["model"]["subckt_defs"].as_array().unwrap().len(),
            1
        );
        assert_eq!(reloaded["model"]["blocks"].as_array().unwrap().len(), 2);
        assert_eq!(reloaded["model"]["blocks"][0]["subckt_ref"], "leaf");
        assert_eq!(reloaded["model"]["blocks"][0]["paradigm"], "spice-subckt");
        assert_eq!(
            reloaded["model"]["blocks"][0]["type"],
            "spice-subckt.instance"
        );
    }

    #[test]
    fn add_subckt_def_rejects_a_duplicate_id() {
        let model = new_model("m1", "M", 10);
        let added: Value =
            serde_json::from_str(&add_subckt_def_impl(&model, LEAF_DEF).unwrap()).unwrap();
        let model = added["model"].to_string();
        let err = add_subckt_def_impl(&model, LEAF_DEF)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("subcircuit definition with id 'leaf' already exists"),
            "got: {err}"
        );
    }

    #[test]
    fn add_subckt_def_cycle_error_names_the_actual_cycle() {
        let model = new_model("m1", "M", 10);
        let a = r#"{"id":"a","name":"A","instances":[{"id":"X1","def_ref":"b"}]}"#;
        let added: Value = serde_json::from_str(&add_subckt_def_impl(&model, a).unwrap()).unwrap();
        let model = added["model"].to_string();
        let b = r#"{"id":"b","name":"B","instances":[{"id":"X1","def_ref":"a"}]}"#;
        let err = add_subckt_def_impl(&model, b).unwrap_err().to_string();
        assert!(err.starts_with("Cyclic SubcktDef reference:"), "got: {err}");
        assert!(
            err.contains("a -> b -> a") || err.contains("b -> a -> b"),
            "the message must name the actual cycle, got: {err}"
        );
    }

    #[test]
    fn add_subckt_def_self_reference_rejected() {
        let model = new_model("m1", "M", 10);
        let d = r#"{"id":"loopy","name":"L","instances":[{"id":"X1","def_ref":"loopy"}]}"#;
        let err = add_subckt_def_impl(&model, d).unwrap_err().to_string();
        assert!(err.contains("loopy -> loopy"), "got: {err}");
    }

    #[test]
    fn add_subckt_def_rejects_a_bad_port_kind() {
        let model = new_model("m1", "M", 10);
        let d = r#"{"id":"d1","name":"D","ports":[{"id":"bus","kind":"physical-signal"}]}"#;
        let err = add_subckt_def_impl(&model, d).unwrap_err().to_string();
        assert!(err.contains("physical-signal"), "got: {err}");
    }

    #[test]
    fn instantiate_subckt_rejects_an_unknown_def_ref() {
        let model = new_model("m1", "M", 10);
        let err = instantiate_subckt_impl(&model, r#"{"def_ref":"ghost","position":[0,0]}"#)
            .unwrap_err()
            .to_string();
        assert!(err.contains("no SubcktDef with id 'ghost'"), "got: {err}");
    }

    #[test]
    fn subckt_functions_reject_bad_json_without_panicking() {
        let model = new_model("m1", "M", 10);
        assert!(add_subckt_def_impl(&model, "{not json").is_err());
        assert!(instantiate_subckt_impl(&model, "{not json").is_err());
    }

    #[test]
    fn compile_emits_a_netlist() {
        let model = new_model("m1", "M", 10);
        let step = |m: &str, s: &str| -> String {
            serde_json::from_str::<Value>(&add_block_impl(m, s).unwrap()).unwrap()["model"]
                .to_string()
        };
        let model = step(
            &model,
            r#"{"type":"passive.resistor","paradigm":"physical-network","domain":"physical-electrical","position":[0,0],"rotation":0,"id":"R1","params":{"R":1000}}"#,
        );
        let model = step(
            &model,
            r#"{"type":"routing.ground","paradigm":"physical-network","domain":"physical-electrical","position":[0,0],"rotation":0,"id":"gnd"}"#,
        );
        let mut model = model;
        for port in ["p", "n"] {
            model = serde_json::from_str::<Value>(
                &connect_impl(
                    &model,
                    &format!(r#"{{"block":"R1","port":"{port}"}}"#),
                    r#"{"block":"gnd","port":"gnd"}"#,
                    "physical-electrical",
                    "{}",
                    None,
                )
                .unwrap(),
            )
            .unwrap()["model"]
                .to_string();
        }
        let out: Value =
            serde_json::from_str(&compile_impl(&model, "general-simulator").unwrap()).unwrap();
        assert!(
            out["netlist"].as_str().unwrap().contains("R1 0 0 1000"),
            "{out}"
        );
    }

    #[test]
    fn compile_rejects_an_unknown_target() {
        let model = new_model("m1", "M", 10);
        let err = compile_impl(&model, "ngspice").unwrap_err().to_string();
        assert!(
            err.contains("unknown netlist target 'ngspice'"),
            "got: {err}"
        );
    }

    // --- the L4 record (#156) ----------------------------------------------

    /// A refused compile hands back the record, not a sentence.
    ///
    /// This binding used to `map_err(|e| e.to_string())` here, which is why the editor's canvas
    /// recovered which block to outline with a regular expression over the English.
    #[test]
    fn a_refused_compile_hands_back_the_recorded_l4_record() {
        let model = new_model("m1", "M", 10);
        let spec = json!({
            "type": "control.pid", "paradigm": "signal-flow", "domain": "signal",
            "position": [0, 0], "rotation": 0, "id": "pid1",
            "params": {"kp": 1.0, "ti": 0.0, "td": 0.0, "n": 100.0, "form": "ideal"}
        })
        .to_string();
        let model = serde_json::from_str::<Value>(&add_block_impl(&model, &spec).unwrap()).unwrap()
            ["model"]
            .to_string();

        let refusal = compile_impl(&model, "general-simulator").unwrap_err();
        let record = record_of(refusal);
        assert_agrees_with_fixture(&record, "compile-pid-integral-time-zero.json");
        // In document terms, which is the half rule 2 gives the compiler: the block the user
        // drew, by the id they gave it.
        assert_eq!(record["where"], json!({"blocks": ["pid1"]}));
    }

    /// The same for a refused connection — and the same bytes `gsim-py` is tested against, so
    /// the two bindings cannot drift apart again.
    #[test]
    fn a_refused_connection_hands_back_the_recorded_l4_record() {
        let contracts = json!({
            "control.sum": {
                "name": "control.sum",
                "label": "Sum",
                "ports": [
                    {"id": "in1", "side": "left", "kind": "signal", "direction": "in"},
                    {"id": "in2", "side": "left", "kind": "signal", "direction": "in"},
                    {"id": "out", "side": "right", "kind": "signal", "direction": "out"}
                ],
                "geometry": {"bbox": [40, 30], "primitives": []}
            }
        })
        .to_string();

        let mut model = new_model("m1", "M", 10);
        for (id, kind) in [("src1", "signal.step"), ("sum1", "control.sum")] {
            let spec = json!({
                "type": kind, "paradigm": "signal-flow", "domain": "signal",
                "position": [0, 0], "rotation": 0, "id": id
            })
            .to_string();
            model = serde_json::from_str::<Value>(&add_block_impl(&model, &spec).unwrap()).unwrap()
                ["model"]
                .to_string();
        }

        let refusal = connect_impl(
            &model,
            &json!({"block": "src1", "port": "out"}).to_string(),
            &json!({"block": "sum1", "port": "in2"}).to_string(),
            "physical-electrical",
            "{}",
            Some(contracts),
        )
        .unwrap_err();
        assert_agrees_with_fixture(&record_of(refusal), "build-port-kind-mismatch.json");
    }

    /// A caller's broken JSON is about the call, not about the document, so it stays a message.
    ///
    /// The alternative would be a code for it, and a code is the API (rule 1): inventing one
    /// here would put a word in `docs/contract/codes.json` that no variant raises.
    #[test]
    fn a_callers_malformed_json_stays_a_message() {
        let refusal = compile_impl("{not json", "general-simulator").unwrap_err();
        match refusal {
            Refusal::Message(m) => assert!(m.contains("invalid model JSON"), "got: {m}"),
            Refusal::Diagnostic(d) => {
                panic!("a malformed input invented the code {:?}", d.code)
            }
        }
    }

    /// The message a caller already reads is the error's own words, unchanged by the record
    /// being there — the editor's current handling of a failed compile keeps working. Since
    /// gsim-core#249 every code has a hint, so the thrown text is the message and then the hint.
    #[test]
    fn a_measurement_line_round_trips_and_a_bad_one_carries_its_column_265() {
        let entry = r#"{"name":"Vout_rms","type":"rms","out":"V(vout)","from":0.02,"to":0.04}"#;
        let line = measurement_to_text_impl(entry).unwrap();
        assert_eq!(line, "Vout_rms type=rms out=V(vout) from=20m to=40m");
        let back: Value =
            serde_json::from_str(&measurement_from_text_impl(&line, None).unwrap()).unwrap();
        assert_eq!(back["from"], serde_json::json!(0.02));

        let produced = Some(r#"["V(vout)","I(V1)"]"#.to_string());
        let Err(Refusal::Diagnostic(d)) =
            measurement_from_text_impl("Vout_rms type=rms out=V(vot)", produced)
        else {
            panic!("an unknown signal is a typed refusal")
        };
        assert_eq!(d.code, "unknown-measured-signal");
        assert_eq!(d.fields["column"], serde_json::json!(23));
        assert_eq!(d.fields["closest"][0], serde_json::json!("V(vout)"));

        let Err(Refusal::Diagnostic(d)) = measurement_to_text_impl(r#"{"name":"V","type":"rms"}"#)
        else {
            panic!("an entry compile refuses is a typed refusal")
        };
        assert_eq!(d.code, "bad-measurement");
    }

    #[test]
    fn the_produced_signals_are_the_compiles_265() {
        let mut model = new_model("m1", "Measured", 10);
        model = add_signal_block(&model, "c1", "source.const", json!({"value": 1.0}));
        model = add_signal_block(&model, "g1", "control.gain", json!({"k": 2.0}));
        model = wire_up(&model, ("c1", "out"), ("g1", "in"), "signal");
        // A measurement that reads a name nothing produces does not hide the names.
        let mut doc: Value = serde_json::from_str(&model).unwrap();
        doc["simulation"]["measurements"] =
            json!([{"name": "M", "type": "max", "out": "not_yet_typed"}]);
        let names: Vec<String> = serde_json::from_str(
            &produced_signals_impl(&doc.to_string(), "general-simulator").unwrap(),
        )
        .unwrap();
        assert_eq!(names, ["c1", "g1"]);
    }

    #[test]
    fn the_record_is_added_beside_the_message_not_instead_of_it() {
        let model = new_model("m1", "M", 10);
        let refusal = compile_impl(&model, "ngspice").unwrap_err();
        let said = refusal.to_string();
        let record = record_of(refusal);
        let message = record["message"].as_str().unwrap();
        let hint = record["hint"]
            .as_str()
            .expect("every code has a hint (#249)");
        assert_eq!(said, format!("{message}. {hint}"));
        assert_eq!(record["code"], json!("unknown-target"));
        assert!(
            said.contains("unknown netlist target 'ngspice'"),
            "got: {said}"
        );
    }

    /// The manifest a browser-hosted editor renders its palette from.
    ///
    /// Asserted on shape rather than on contents: the contents are the registry's, and
    /// `gsim-core`'s own tests own them. What this checks is that the call reaches them at all
    /// from *this* binding, which is the thing that was missing.
    #[test]
    fn capabilities_reaches_the_registry() {
        let manifest: Value = serde_json::from_str(&capabilities()).expect("valid JSON");

        assert!(
            manifest["schema_version"].as_u64().is_some(),
            "a consumer refuses a manifest whose version it cannot read: {manifest}"
        );
        assert!(
            manifest["generator"]
                .as_str()
                .is_some_and(|g| g.starts_with("gsim-core ")),
            "the manifest says which compiler produced it: {manifest}"
        );
        let types = manifest["types"].as_array().expect("types array");
        assert!(
            types.len() > 50,
            "the whole registry, not a handful: {} types",
            types.len()
        );
        // The components the editor owns, carried separately -- a palette that filters on
        // engine support must not filter these out. Decision 0006.
        let universal = manifest["universal_types"]
            .as_array()
            .expect("universal_types array");
        let names: Vec<&str> = universal.iter().filter_map(|v| v.as_str()).collect();
        assert!(
            names.contains(&"routing.goto") && names.contains(&"routing.from"),
            "Goto/From are the case that contract exists for: {names:?}"
        );
    }

    /// The component library, likewise.
    #[test]
    fn catalog_reaches_the_library() {
        let catalog: Value = serde_json::from_str(&catalog()).expect("valid JSON");

        let components = catalog
            .get("components")
            .and_then(|c| c.as_array())
            .or_else(|| catalog.as_array())
            .expect("a components array, however the library nests it");
        assert!(
            components.len() > 50,
            "the whole library, not a handful: {} components",
            components.len()
        );
    }

    /// This binding and `gsim-py` expose the same surface.
    ///
    /// Not a nicety. The two drifted for real: `capabilities` and `catalog` existed in `gsim-py`
    /// and not here, so a browser-hosted editor could compile a document but could not ask what
    /// was compilable, and had to be handed a generated JSON file checked into its own
    /// repository instead. Nothing noticed, because nothing compared the two lists.
    ///
    /// # Why this is a reference and not a comparison
    ///
    /// The first version of this test compared two hand-written lists of names. Both were typed
    /// by the same hand in the same minute, so it passed by construction and could never fail —
    /// the same trap as asserting a tolerant emitter drops a block it was never handed.
    ///
    /// So it *references* every function instead. A `fn` item coerced to a function pointer of a
    /// stated signature does not compile if the function is missing, renamed, or has a different
    /// shape — so the guarantee is the build, not an assertion, and the failure arrives at the
    /// line naming what went. The list below is `dir(gsim_py)` as of the commit that added
    /// `capabilities` and `catalog`; a `cfg(test)` build here cannot introspect a PyO3 module,
    /// so keeping it in step is still a human job — but forgetting is now a compile error on
    /// this side rather than silence.
    #[test]
    fn every_gsim_py_function_exists_in_this_binding_too() {
        // add_block, add_model_param, add_subckt_def, auto_arrange
        let _: fn(&str, &str) -> Result<String, JsValue> = add_block;
        let _: fn(&str, &str, &str) -> Result<String, JsValue> = add_model_param;
        let _: fn(&str, &str) -> Result<String, JsValue> = add_subckt_def;

        // capabilities, catalog -- the two this commit adds
        let _: fn() -> String = capabilities;
        let _: fn() -> String = catalog;

        // compile, connect
        let _: fn(&str, &str) -> Result<String, JsValue> = compile;

        // declare_bus_type (#167)
        let _: fn(&str, &str, &str) -> Result<String, JsValue> = declare_bus_type;

        // evaluate_component, instantiate_subckt
        let _: fn(&str, &str) -> Result<String, JsValue> = evaluate_component;
        let _: fn(&str, &str) -> Result<String, JsValue> = instantiate_subckt;

        // load_document, new_model, remove_block, save_document
        let _: fn(&str) -> Result<String, JsValue> = load_document;
        let _: fn(&str, &str, i64) -> String = new_model;
        let _: fn(&str, &str) -> Result<String, JsValue> = remove_block;
        let _: fn(&str) -> Result<String, JsValue> = save_document;

        // validate_parameters, version
        let _: fn(&str, &str) -> Result<String, JsValue> = validate_parameters;
        let _: fn() -> String = version;

        // The remaining four -- auto_arrange, connect, layered_layout, place_without_overlap --
        // take more arguments than are worth spelling twice; referencing them by name is enough
        // to make a removal a compile error here.
        let _ = auto_arrange;
        let _ = connect;
        let _ = layered_layout;
        let _ = place_without_overlap;
        let _ = set_param;
    }

    /// A `Model` carrying the four features `gsim-core` does not model, plus a key no struct
    /// anywhere models. See `gsim-core/tests/the_document_keeps_what_it_does_not_model_78.rs`.
    const MODEL_WITH_UNMODELLED_FIELDS: &str = r#"{
        "id": "top", "name": "Top", "grid": 10,
        "blocks": [{
            "id": "sub1", "type": "hierarchy.subsystem", "paradigm": "hierarchy",
            "domain": "mixed", "position": [0, 0],
            "subsystem": { "id": "inner", "name": "Inner", "blocks": [], "wires": [] }
        }],
        "wires": [],
        "subckt_defs": [{ "id": "od", "name": "OPAMP", "body": "E1 out 0 inp inn 1e5" }],
        "ports": [{ "id": "p1", "direction": "in", "kind": "signal" }],
        "parent_param_aliases": [{ "inner": "x", "outer": "fsw" }],
        "a_field_from_a_later_format_version": 42
    }"#;

    /// `saveDocument` is what `omni-schematics` ships a committed bundle of, and
    /// `apps/frontend/src/file/engine-agreement.test.ts` is what measured the loss over there.
    /// Asserting it on this side too means the editor's gate and this crate cannot drift.
    #[test]
    fn save_document_keeps_the_fields_the_engine_does_not_model_78() {
        let doc: Value =
            serde_json::from_str(&save_document_impl(MODEL_WITH_UNMODELLED_FIELDS).unwrap())
                .unwrap();
        let model = &doc["model"];
        assert_eq!(model["blocks"][0]["subsystem"]["id"], "inner");
        assert_eq!(model["subckt_defs"][0]["body"], "E1 out 0 inp inn 1e5");
        assert_eq!(model["ports"][0]["id"], "p1");
        assert_eq!(model["parent_param_aliases"][0]["outer"], "fsw");
        assert_eq!(model["a_field_from_a_later_format_version"], 42);

        let again: Value =
            serde_json::from_str(&load_document_impl(&doc.to_string()).unwrap()).unwrap();
        assert_eq!(again["model"]["blocks"][0]["subsystem"]["id"], "inner");
        assert_eq!(
            again["model"]["subckt_defs"][0]["body"],
            "E1 out 0 inp inn 1e5"
        );
    }

    // --- resolve_params ---

    #[test]
    fn resolve_params_reports_the_three_outcomes_under_their_own_keys() {
        // One call, all three states, because a front end has all three on one panel: a
        // resolved expression, a netlist-level name that §5.1 gives no meaning to, and a
        // reference to nothing. A binding that collapsed any two of them would make the
        // editor guess which it had.
        let out: Value = serde_json::from_str(
            &resolve_params_impl(
                r#"[{"name": "Rload", "value": 1000}]"#,
                r#"{"R": "{Rload / 2}", "ts": "variable", "W": "{Rnothing}"}"#,
            )
            .unwrap(),
        )
        .unwrap();

        assert_eq!(out["params"]["Rload"]["resolved"], json!(1000));
        assert_eq!(out["values"]["R"]["resolved"], json!(500));
        assert_eq!(out["values"]["ts"]["asWritten"], json!(true));
        assert!(
            out["values"]["W"]["refused"]
                .as_str()
                .expect("a refusal carries its message")
                .contains("Rnothing"),
            "got {:?}",
            out["values"]["W"]
        );
    }

    #[test]
    fn resolve_params_needs_no_document_and_no_circuit() {
        // The whole point of the binding: an empty declaration list and a bare expression is a
        // complete, answerable question. `compile` cannot be asked it.
        let out: Value =
            serde_json::from_str(&resolve_params_impl("[]", r#"{"R": "{3 + 4}"}"#).unwrap())
                .unwrap();
        assert_eq!(out["values"]["R"]["resolved"], json!(7));
    }

    #[test]
    fn resolve_params_throws_only_on_malformed_input() {
        // A parameter that does not resolve is an ordinary answer; input that is not JSON is
        // not an answer at all, and the message has to say which argument was wrong.
        let err = resolve_params_impl("not json", "{}").unwrap_err();
        assert!(err.contains("declarations"), "got {err}");
        let err = resolve_params_impl("[]", "not json").unwrap_err();
        assert!(err.contains("values"), "got {err}");
    }

    #[test]
    fn port_sig_parses_and_resolves_one_signature() {
        let out: Value =
            serde_json::from_str(&port_sig_impl("rows(c)", r#"{"c": [[1, 0], [0, 1]]}"#).unwrap())
                .unwrap();
        assert_eq!(
            out,
            json!({"sig": "rows(c)", "form": "rows", "param": "c", "width": [2]})
        );
        let out: Value = serde_json::from_str(&port_sig_impl("cols(c)", "{}").unwrap()).unwrap();
        assert_eq!(out["form"], Value::Null);
        assert!(port_sig_impl("[1]", "not json")
            .unwrap_err()
            .contains("params"));
    }

    #[test]
    fn port_sigs_answers_for_a_component_and_null_for_an_unknown_one() {
        let out: Value = serde_json::from_str(
            &port_sigs_impl("control.state_space", r#"{"c": [[1], [1], [1]]}"#).unwrap(),
        )
        .unwrap();
        assert_eq!(out["out0"]["form"], json!("rows"));
        assert_eq!(out["out0"]["width"], json!([3]));
        assert_eq!(out["in*"]["width"], json!([1]));
        assert_eq!(port_sigs_impl("no.such.type", "{}").unwrap(), "null");
    }
}
