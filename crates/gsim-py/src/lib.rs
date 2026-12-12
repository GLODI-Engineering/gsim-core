//! PyO3 bindings for `gsim-core`.
//!
//! # Interface design
//!
//! Every function here is **stateless and JSON-in/JSON-out**: it takes Python `str` (JSON text),
//! parses it with `serde_json`, calls straight into `gsim-core`, and returns Python `str` (JSON
//! text) or raises a `ValueError` carrying the real Rust error's `Display` message. A refusal
//! the *document* earned — a `BuilderError` or a `CompileError` — additionally carries the L4
//! diagnostic record on the exception as `e.diagnostic`, so a caller reads a code and the
//! fields it applies to instead of parsing the sentence; see
//! `diagnostic_to_py` and `docs/contract/l4-diagnostics.md`. There is no
//! stateful Rust object (e.g. `ModelBuilder`) exposed across the FFI boundary — a caller builds a
//! `Model` up incrementally by round-tripping its JSON through successive calls
//! (`new_model` -> `add_block` -> `connect` -> ... -> `save_document`). This matches `gsim-core`'s
//! own internal philosophy of JSON as the interchange format everywhere, avoids needing GC/
//! lifetime integration for a wrapped Rust object living inside Python's object model, and keeps
//! this crate a thin wrapper rather than a second place schema/validation/layout logic could
//! drift. `crates/gsim-wasm` exposes the same JSON contracts to JavaScript.
//!
//! No function here reimplements schema, validation, or layout logic — see `AGENTS.md`'s "one
//! implementation, thin bindings" rule. A couple of small additive helpers were added to
//! `gsim-core` itself to support this thin-wrapper shape without duplicating shape definitions in
//! this crate: `Deserialize` on `document::NewBlockSpec`/`document::ConnectOptions`, `Serialize`
//! on `contract::ValidationFailure`, and `Serialize`/`Deserialize` on `layout::Rect` — see each
//! item's doc comment in `gsim-core` for why.

use gsim_core::compile::{compile_in as compile_model_in, CompileError, CompileOptions};
use gsim_core::contract::{self, ComponentContract, ContractRegistry};
use gsim_core::diagnostic::Diagnostic;
use gsim_core::document::{
    BuilderError, ConnectOptions, Endpoint, GsimSchDocument, Model, ModelBuilder, ModelParam,
    NewBlockSpec, NewSubcktInstanceSpec, SubcktDef,
};
use gsim_core::layout::{self, Axis, LayoutInput, Rect};
use gsim_core::params;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;

/// Converts any `Display`-able error into a Python `ValueError` carrying its real message —
/// never an opaque panic, and never a generic message that swallows which specific error variant
/// occurred.
fn to_py_err<E: std::fmt::Display>(e: E) -> PyErr {
    PyErr::new::<PyValueError, _>(e.to_string())
}

/// A refusal as an exception: the human-readable message callers already match on, plus the L4
/// record as an attribute.
///
/// # What callers had, and still have
///
/// The message is `"<code>: <the error's own message>"`, byte for byte what this binding has
/// always raised — the stable kebab-case keyword in front of `BuilderError`/`CompileError`'s own
/// `Display`. Nothing that reads `str(e)` or branches on that prefix breaks.
///
/// # What is new
///
/// `e.diagnostic` is the record of `docs/contract/l4-diagnostics.md`, as a `dict`: the same
/// `code`, plus `where` and `fields` built from the variant's own data rather than recovered
/// from the sentence. The keyword mapping used to live here, in two `match` blocks, and
/// `gsim-wasm` had no equivalent at all — so one binding gave a caller the variant and the other
/// gave it nothing, and each consumer regexed back whichever half it needed. Both now read
/// `gsim_core::diagnostic`, which is also what `docs/contract/codes.json` is generated from
/// (gsim-core#156, #206).
///
/// Attaching the record cannot fail the call: if the interpreter will not take the attribute,
/// the exception is still raised with its message, which is contract rule 5 — a diagnostic never
/// fails the run that produced it.
fn diagnostic_to_py(d: Diagnostic) -> PyErr {
    // `text()`: the message and its hint (#162), since an exception has one string.
    let err = PyErr::new::<PyValueError, _>(format!("{}: {}", d.code, d.text()));
    if let Ok(record) = serde_json::to_string(&d) {
        Python::attach(|py| {
            if let Ok(json) = py.import("json") {
                if let Ok(value) = json.call_method1("loads", (record,)) {
                    let _ = err.value(py).setattr("diagnostic", value);
                }
            }
        });
    }
    err
}

/// A document-building refusal, as the stage-`build` record — see [`diagnostic_to_py`].
fn builder_err_to_py(e: BuilderError) -> PyErr {
    diagnostic_to_py(Diagnostic::from_builder_error(&e))
}

/// A compile refusal, as the stage-`compile` record — see [`diagnostic_to_py`].
fn compile_err_to_py(e: CompileError) -> PyErr {
    diagnostic_to_py(Diagnostic::from_compile_error(&e))
}

fn parse_json<T: for<'de> Deserialize<'de>>(text: &str, what: &str) -> PyResult<T> {
    serde_json::from_str(text).map_err(|e| to_py_err(format!("invalid {what} JSON: {e}")))
}

fn to_json<T: Serialize>(value: &T) -> PyResult<String> {
    serde_json::to_string(value).map_err(to_py_err)
}

#[pyfunction]
fn version() -> &'static str {
    gsim_core::version()
}

/// Parses `contract_json` as a `ComponentContract` and `params_json` as a JSON object of
/// parameter values, evaluates it (GSF v2), and returns the resulting `EvaluatedSymbol`
/// (`{"bbox": [w, h], "ports": [...], "primitives": [...]}`) as JSON.
/// What this engine can compile, as JSON — see `gsim_core::compile::capabilities`.
///
/// The front end renders this instead of keeping its own list of supported types and their
/// parameters. That list used to exist and had drifted to the point where none of the 143
/// catalogue types matched it, so every block reported "not supported by the simulator".
#[pyfunction]
fn capabilities() -> String {
    gsim_core::compile::capabilities::capabilities_json()
}

/// The component library: everything a front end needs to show a palette, plus whether this
/// engine can compile each component.
///
/// The front end used to keep its own catalogue of components beside this -- labels, port
/// geometry, parameter names and defaults -- and the two drifted until a switch's parameters
/// disagreed about whether they were resistances or conductances. There is one description
/// now, and it is this one.
#[pyfunction]
fn catalog() -> String {
    gsim_core::compile::library::catalog_json()
}

#[pyfunction]
fn evaluate_component(contract_json: &str, params_json: &str) -> PyResult<String> {
    let contract: ComponentContract = parse_json(contract_json, "contract")?;
    let params: Map<String, Value> = parse_json(params_json, "params")?;
    let evaluated = contract::evaluate_component(&contract, &params).map_err(to_py_err)?;
    to_json(&evaluated)
}

/// Returns a JSON array of `{"parameter": ..., "message": ...}` failures (empty array `"[]"`
/// means every validated parameter passed). Never raises for validation failures themselves —
/// only for malformed input JSON.
#[pyfunction]
fn validate_parameters(contract_json: &str, params_json: &str) -> PyResult<String> {
    let contract: ComponentContract = parse_json(contract_json, "contract")?;
    let params: Map<String, Value> = parse_json(params_json, "params")?;
    let failures = contract::validate_parameters(&contract, &params);
    to_json(&failures)
}

/// What a draft's parameters resolve to. `declarations_json` is a model's `params` array and
/// `values_json` a JSON object of written values resolved against it; the reply is
/// `{"params": {...}, "values": {...}}`, each entry one of `{"resolved": v}`,
/// `{"asWritten": true}` or `{"refused": "<message>"}`. See `gsim_core::params::readout`.
///
/// The §5.2 grammar without a document: no circuit, no ports, no analyses, nothing that can be
/// incomplete. `compile` reports what every block parameter resolved to, but only for a sheet
/// that compiles whole — `gsim-core#106` records what that costs a caller answering while a
/// sheet is still being drawn. Raises only for malformed input JSON; a parameter that does not
/// resolve is reported as `refused` in the reply, because on a draft that is an ordinary state.
#[pyfunction]
fn resolve_params(declarations_json: &str, values_json: &str) -> PyResult<String> {
    let declarations: Vec<ModelParam> = parse_json(declarations_json, "declarations")?;
    let values: Map<String, Value> = parse_json(values_json, "values")?;
    to_json(&params::readout(&declarations, &values).to_json())
}

/// One port signature, parsed and resolved against one block's parameters (gsim-core#203).
///
/// `params_json` is a JSON object of the block's parameter values. Returns
/// `{"sig", "form", "port"?, "param"?, "width"}`: `form` names the form (`literal`, `inherit`,
/// `from`, `sum`, `partition`, `shape`, `rows`, `bus`) or is `null` for a string outside the
/// vocabulary; `width` is what the parameters alone give, or `null` when the form needs the
/// wiring. See `gsim_core::compile::port_sig::resolve`. Raises only for malformed JSON.
#[pyfunction]
fn port_sig(sig: &str, params_json: &str) -> PyResult<String> {
    let params: Map<String, Value> = parse_json(params_json, "params")?;
    to_json(&gsim_core::compile::port_sig::resolve(sig, &params))
}

/// Every port signature the library declares for `type_name`, each resolved as `port_sig`
/// resolves one, as a JSON object keyed by `port_sigs` key (`in*` covers a group); `null` when
/// the library does not describe the type. See `gsim_core::compile::port_sig::block_port_sigs`.
#[pyfunction]
fn port_sigs(type_name: &str, params_json: &str) -> PyResult<String> {
    let params: Map<String, Value> = parse_json(params_json, "params")?;
    to_json(&gsim_core::compile::port_sig::block_port_sigs(
        type_name, &params,
    ))
}

/// Returns a fresh, empty `Model` as JSON.
#[pyfunction]
fn new_model(id: &str, name: &str, grid: i64) -> PyResult<String> {
    to_json(&Model::new(id, name, grid))
}

#[derive(Serialize)]
struct AddBlockResult {
    model: Model,
    block_id: String,
}

/// `spec_json` matches `NewBlockSpec`'s JSON shape (`type`, `paradigm`, `domain`, `fidelity?`,
/// `position`, `rotation`, `mirror?`, `params?`, `ic?`, `ratings?`, `label?`,
/// `comment_before?`, `comment_after?`, `id?`). `ratings` carries datasheet limits on the
/// component — `{"i_max": 60, "on_violation": "stop"}` — emitted as trailing fields on its
/// device line; they are a sibling of `params` so that changing a component's fidelity tier
/// cannot strip them, and `compile` refuses one the engine would (a current limit on a device
/// with no branch current, a modifier with no limit beside it).
/// `comment_before`/`comment_after` are lists of comment lines (a
/// single string containing newlines is split too) emitted as `*`-prefixed SPICE comment lines
/// immediately above/below this block's card(s) by `compile`. Returns
/// `{"model": <updated Model JSON>, "block_id": "<assigned id>"}`. Raises with the real
/// `BuilderError`/`BlockError` message (duplicate id, invalid id/type pattern, invalid rotation)
/// on failure.
#[pyfunction]
fn add_block(model_json: &str, spec_json: &str) -> PyResult<String> {
    let model: Model = parse_json(model_json, "model")?;
    let spec: NewBlockSpec = parse_json(spec_json, "block spec")?;
    let mut builder = ModelBuilder::from_model(model);
    let block_id = builder.add_block(spec).map_err(builder_err_to_py)?;
    to_json(&AddBlockResult {
        model: builder.into_model(),
        block_id,
    })
}

#[derive(Serialize)]
struct AddSubcktDefResult {
    model: Model,
    def_id: String,
}

/// Adds a reusable SPICE `.SUBCKT` definition to the model.
///
/// **Shared JSON contract** (identical in `gsim-wasm`'s `addSubcktDef`):
/// `def_json` is a `SubcktDef` — `{"id", "name", "ports": [{"id", "kind"}], "params"?,
/// "blocks"?, "wires"?, "instances"? : [{"id", "def_ref", "connections"?, "params"?}]}`.
/// Returns `{"model": <updated Model JSON>, "def_id": "<id>"}`, mirroring `add_block`'s
/// `{"model", "block_id"}` shape. Raises on an invalid id pattern (`invalid-subckt: ...`), an
/// invalid port kind (`invalid-subckt: ...`), a duplicate def id (`duplicate-subckt-def: ...`), or a
/// cyclic `def_ref` graph (`cyclic-subckt-def: Cyclic SubcktDef reference: a -> b -> a`).
#[pyfunction]
fn add_subckt_def(model_json: &str, def_json: &str) -> PyResult<String> {
    let model: Model = parse_json(model_json, "model")?;
    let def: SubcktDef = parse_json(def_json, "subckt def")?;
    let mut builder = ModelBuilder::from_model(model);
    let def_id = builder.add_subckt_def(def).map_err(builder_err_to_py)?;
    to_json(&AddSubcktDefResult {
        model: builder.into_model(),
        def_id,
    })
}

/// Instantiates an existing `SubcktDef` as a top-level `spice-subckt` block.
///
/// **Shared JSON contract** (identical in `gsim-wasm`'s `instantiateSubckt`): `spec_json`
/// matches `NewSubcktInstanceSpec` — `{"def_ref", "position": [x, y], "rotation"?, "domain"?,
/// "fidelity"?, "mirror"?, "params"?, "label"?, "comment_before"?, "comment_after"?, "id"?}`.
/// Returns
/// `{"model": <updated Model JSON>, "block_id": "<assigned id>"}`, the same shape `add_block`
/// returns. The created block's wireable ports are exactly the referenced def's `ports[].id`
/// list — wire them with ordinary `connect` calls. Raises `unknown-subckt-def: ...` if
/// `def_ref` names no def, `duplicate: ...` on a colliding block id.
#[pyfunction]
fn instantiate_subckt(model_json: &str, spec_json: &str) -> PyResult<String> {
    let model: Model = parse_json(model_json, "model")?;
    let spec: NewSubcktInstanceSpec = parse_json(spec_json, "subckt instance spec")?;
    let mut builder = ModelBuilder::from_model(model);
    let block_id = builder
        .instantiate_subckt(spec)
        .map_err(builder_err_to_py)?;
    to_json(&AddBlockResult {
        model: builder.into_model(),
        block_id,
    })
}

#[derive(Serialize)]
struct CompileResult {
    netlist: String,
    notes: Vec<String>,
    /// The document-to-netlist map — see `gsim_core::compile::provenance`. Carried across the
    /// boundary rather than re-derived, because a consumer cannot re-derive it: the device
    /// letter is prefixed onto a block id only when the id does not already start with it, so
    /// `load` and `Rload` both compile to `Rload`.
    provenance: gsim_core::compile::Provenance,
    /// How this sheet's code blocks are built, resolved against the same parameters this
    /// netlist came from — see `gsim_core::compile::code_build`. Absent from the JSON when the
    /// document carries no plan, so a script written before this field keeps working.
    #[serde(skip_serializing_if = "Option::is_none")]
    code_build: Option<gsim_core::compile::ResolvedCodeBuild>,
    /// `model.params` with §5.2 evaluated and §5.1 references followed — the table a caller
    /// should read a resolved value from rather than evaluating the grammar a second time.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    params: std::collections::BTreeMap<String, serde_json::Value>,
    /// What every **block** parameter resolved to, keyed by block id then parameter name
    /// (#106). `params` above is the model table, which answers a different question: the
    /// resolved value of `rload.R` used to reach the deck and nothing else, so a front end
    /// showing it had to evaluate §5.2 itself. Omitted when no block carries a parameter.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    block_params:
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, serde_json::Value>>,
}

/// Compiles a `Model` into netlist text for `target` (currently only `"general-simulator"`).
///
/// **Shared JSON contract** (identical in `gsim-wasm`'s `compile`): returns
/// `{"netlist": "<text>", "notes": ["<info-level compiler decision>", ...], "provenance":
/// {"elements": [{"element": "<netlist name>", "blocks": ["<block id>", ...], "role":
/// "element"|"block"|"element_and_block"|"part"|"instance"|"output", "suffix"?, "def"?,
/// "port"?}, ...],
/// "nets": [{"net": "<node name>", "ports": [{"blocks": [...], "port": "<port id>"}, ...]},
/// ...]}}`, plus `"code_build": {"steps": [...]}` when the document carries a build plan
/// (`docs/decisions/0009`), `"params": {"<name>": <resolved value>}` when the sheet declares
/// any (`.gsim_sch` §5.2, evaluated here so a caller does not implement the grammar twice), and
/// `"block_params": {"<block id>": {"<name>": <resolved value>}}` for the same question asked
/// about a drawn block's own parameter.
/// Raises a
/// `ValueError` whose message is keyword-prefixed the same way the builder errors are
/// (`duplicate-name:`, `duplicate-net:`, `unknown-type:`, `unknown-target:`, `floating-port:`, `unconnected-ref:`,
/// `missing-param:`, `unknown-subckt-def:`, `unconnected-subckt-port:`,
/// `undeclared-subckt-param:`, `retired-param:`, `pid-integral-time-zero:`,
/// `pid-gain-not-a-number:`, `unknown-variant:`, `vector-output-port:`,
/// `indexed-ref-arity:`, `unresolved-from-tag:`, `ambiguous-from-tag:`, `cyclic-from-tag:`,
/// `routing-kind-unsupported:`, `underivable-define:`, `bad-code-build:`, `bad-params:`,
/// `bad-promotion:`),
/// with the real underlying message following unmodified.
///
/// `options_json`, when given, is what the host knows that the document does not:
/// `{"build_root": {"root": "<as shown to the user>", "sheet_dir": "<the sheet's directory
/// relative to it>"}}` lets a build plan reach files elsewhere under that root (#256).
#[pyfunction]
#[pyo3(signature = (model_json, target, options_json=None))]
fn compile(model_json: &str, target: &str, options_json: Option<&str>) -> PyResult<String> {
    let model: Model = parse_json(model_json, "model")?;
    let options: CompileOptions = match options_json {
        Some(text) => parse_json(text, "options")?,
        None => CompileOptions::default(),
    };
    let out = compile_model_in(&model, target, &options).map_err(compile_err_to_py)?;
    to_json(&CompileResult {
        netlist: out.netlist,
        notes: out.notes,
        provenance: out.provenance,
        code_build: out.code_build,
        params: out.params,
        block_params: out.block_params,
    })
}

/// One `simulation.measurements` entry as its line in the engine's syntax (#265):
/// `Vout_rms type=rms out=V(vout) from=20m to=40m`. Raises with the `bad-measurement` record
/// compile would give the same entry.
///
/// **Shared JSON contract** (identical to `gsim-wasm`'s `measurementToText`).
#[pyfunction]
fn measurement_to_text(entry_json: &str) -> PyResult<String> {
    let entry: Value = parse_json(entry_json, "measurement")?;
    gsim_core::measurements::to_text(&entry).map_err(|e| {
        compile_err_to_py(CompileError::BadMeasurement {
            index: 0,
            name: e.name,
            reason: e.reason,
        })
    })
}

/// A measurement line read back into its entry, as JSON (#265). `produced_json`, when given,
/// is the list `produced_signals` returned, and every signal the line reads must be in it.
/// Raises with the `bad-measurement` or `unknown-measured-signal` record compile would give,
/// plus `fields.column` (1-based, in characters) and `fields.field`.
///
/// **Shared JSON contract** (identical to `gsim-wasm`'s `measurementFromText`).
#[pyfunction]
#[pyo3(signature = (line, produced_json=None))]
fn measurement_from_text(line: &str, produced_json: Option<&str>) -> PyResult<String> {
    let produced: Option<std::collections::BTreeSet<String>> = produced_json
        .map(|text| parse_json(text, "produced signals"))
        .transpose()?;
    let entry = gsim_core::measurements::from_text(line, produced.as_ref())
        .map_err(|e| diagnostic_to_py(Diagnostic::from_measurement_text(&e)))?;
    to_json(&entry)
}

/// The names a measurement on `model_json` may read, as a sorted JSON list: the engine's
/// output columns for the deck it compiles to (#265). The sheet's own measurements are left
/// out of the compile; any other refusal raises as `compile` does.
///
/// **Shared JSON contract** (identical to `gsim-wasm`'s `producedSignals`).
#[pyfunction]
fn produced_signals(model_json: &str, target: &str) -> PyResult<String> {
    let model: Model = parse_json(model_json, "model")?;
    let names = gsim_core::compile::produced_signals(&model, target).map_err(compile_err_to_py)?;
    to_json(&names)
}

/// Removes a block and cascades to every wire touching it. Returns the updated `Model` JSON.
#[pyfunction]
fn remove_block(model_json: &str, block_id: &str) -> PyResult<String> {
    let model: Model = parse_json(model_json, "model")?;
    let mut builder = ModelBuilder::from_model(model);
    builder.remove_block(block_id);
    to_json(&builder.into_model())
}

/// Sets one parameter on one block. Returns the updated `Model` JSON. Raises if `block_id`
/// doesn't exist.
#[pyfunction]
fn set_param(model_json: &str, block_id: &str, name: &str, value_json: &str) -> PyResult<String> {
    let model: Model = parse_json(model_json, "model")?;
    let value: Value = parse_json(value_json, "value")?;
    let mut builder = ModelBuilder::from_model(model);
    builder
        .set_param(block_id, name, value)
        .map_err(builder_err_to_py)?;
    to_json(&builder.into_model())
}

/// Adds a model-level (schematic-wide) parameter. Returns the updated `Model` JSON. Raises on a
/// duplicate parameter name.
#[pyfunction]
fn add_model_param(model_json: &str, name: &str, value_json: &str) -> PyResult<String> {
    let model: Model = parse_json(model_json, "model")?;
    let value: Value = parse_json(value_json, "value")?;
    let mut builder = ModelBuilder::from_model(model);
    builder
        .add_model_param(name, value)
        .map_err(builder_err_to_py)?;
    to_json(&builder.into_model())
}

/// Declares a bus type on the model: `model.bus_types` gains `{"name", "members"}`
/// (`docs/decisions/0011-the-bus-type.md`). Returns the updated `Model` JSON.
///
/// **Shared JSON contract** (identical in `gsim-wasm`'s `declareBusType`): `members_json` is a
/// JSON array of member names, e.g. `'["v_out", "i_l"]'`, kept in the order given, which is the
/// order a `routing.bus_creator`'s `in0`..`in{n-1}` pins are read in. A second declaration of
/// the same name raises with the stage-`build` record `duplicate-bus-type`, as `add_model_param`
/// does with `duplicate-param`.
///
/// The members are **not** checked here, exactly as `ModelBuilder::declare_bus_type` does not
/// check them: a blank or repeated member is the compile-time refusal `invalid-bus-type`, so a
/// sheet that never went through this function is held to the same rule.
#[pyfunction]
fn declare_bus_type(model_json: &str, name: &str, members_json: &str) -> PyResult<String> {
    let model: Model = parse_json(model_json, "model")?;
    let members: Vec<String> = parse_json(members_json, "bus type members")?;
    let mut builder = ModelBuilder::from_model(model);
    builder
        .declare_bus_type(name, members)
        .map_err(builder_err_to_py)?;
    to_json(&builder.into_model())
}

#[derive(Serialize)]
struct ConnectResult {
    model: Model,
    wire_id: String,
}

/// `from_json`/`to_json` are `{"block": "...", "port": "..."}` endpoints; `opts_json` matches
/// `ConnectOptions` (`waypoints?`, `net?`, `id?`, `pinned?`, `label?`, all optional -- `"{}"` is a
/// valid payload). Returns `{"model": <updated Model JSON>, "wire_id": "<assigned id>"}`. Raises
/// with the real `BuilderError` message on failure -- the message text always names the specific
/// case ("dangling", "cross-paradigm", "duplicate") rather than a generic "connect failed", since
/// `BuilderError`'s `Display` impl already does this and this wrapper does not paper over it.
///
/// Beyond the block-level cross-paradigm boundary, the per-port §8.1/§8.2 rules in
/// `gsim_core::document::port_compat` also apply, raising with the keyword
/// `port-reserved-kind`, `port-kind-mismatch`, `port-fan-in-on-signal` or `port-dim-mismatch`.
///
/// `contracts_json` is optional and defaults to none. When supplied it is a
/// `{"<block type>": <ComponentContract>, ...}` object -- the same contract shape
/// `evaluate_component` takes, one entry per block `type` used in the model. Supplying it lets
/// the per-port check resolve each endpoint's real `kind` and `dim` from the block's own
/// `params` instead of approximating from the block's `domain`, which is what makes
/// `port-kind-mismatch` exact for ordinary components and makes `port-dim-mismatch` possible at
/// all. **Omitting it changes nothing that used to work**: an unregistered type keeps the
/// coarser `domain`-based check.
///
/// It is passed per call rather than registered once because every function in this module is
/// stateless JSON-in/JSON-out -- there is no session object to hold a registry, and putting one
/// in the `Model` would write a caller's component library into the saved document. A Python
/// caller builds the dict once and passes it to each `connect`.
#[pyfunction]
#[pyo3(signature = (model_json, from_json, to_json_, kind, opts_json, contracts_json=None))]
fn connect(
    model_json: &str,
    from_json: &str,
    to_json_: &str,
    kind: &str,
    opts_json: &str,
    contracts_json: Option<&str>,
) -> PyResult<String> {
    let model: Model = parse_json(model_json, "model")?;
    let from: Endpoint = parse_json(from_json, "from endpoint")?;
    let to: Endpoint = parse_json(to_json_, "to endpoint")?;
    let opts: ConnectOptions = parse_json(opts_json, "connect options")?;
    let contracts: ContractRegistry = match contracts_json {
        Some(text) => parse_json(text, "contract registry")?,
        None => ContractRegistry::new(),
    };
    let mut builder = ModelBuilder::from_model(model).with_contracts(contracts);
    let wire_id = builder
        .connect(from, to, kind, opts)
        .map_err(builder_err_to_py)?
        .to_string();
    to_json(&ConnectResult {
        model: builder.into_model(),
        wire_id,
    })
}

/// `bbox_map_json` is `{"<block_id>": [w, h], ...}` for each block in the model -- the caller is
/// expected to have already evaluated each block's GSF v2 contract to get its bbox (this
/// function does not itself know about contracts, matching `ModelBuilder::auto_arrange`'s
/// decoupled `bbox_of` design). If a block id is missing from the map, `(0, 0)` is used as its
/// size rather than raising. Returns the updated `Model` JSON with positions rewritten.
#[pyfunction]
fn auto_arrange(
    model_json: &str,
    bbox_map_json: &str,
    column_gap: i64,
    row_gap: i64,
) -> PyResult<String> {
    let model: Model = parse_json(model_json, "model")?;
    let bbox_map: HashMap<String, (i64, i64)> = parse_json(bbox_map_json, "bbox map")?;
    let mut builder = ModelBuilder::from_model(model);
    builder.auto_arrange(
        |b| bbox_map.get(&b.id).copied().unwrap_or((0, 0)),
        column_gap,
        row_gap,
    );
    to_json(&builder.into_model())
}

/// Parses `json` as a full `.gsim_sch` document (rejects a non-v2 `schema_version` with a clear
/// message), and returns the canonical re-serialized JSON -- proving round-trip validity.
#[pyfunction]
fn load_document(json: &str) -> PyResult<String> {
    let doc = GsimSchDocument::from_json(json).map_err(to_py_err)?;
    to_json(&doc)
}

/// Wraps a `Model` JSON into a full `{"schema_version": 2, "model": ...}` document, written in
/// the `.gsim_sch` canonical form -- see `gsim_core::document::canonical_json` (gsim-core#168).
#[pyfunction]
fn save_document(model_json: &str) -> PyResult<String> {
    let model: Model = parse_json(model_json, "model")?;
    GsimSchDocument::new(model)
        .to_json_pretty()
        .map_err(to_py_err)
}

/// `existing_json` is a JSON array of `{"x":.., "y":.., "w":.., "h":..}` rectangles; `axis` is
/// `"horizontal"` or `"vertical"`. Returns `[x, y]` as a JSON array.
#[pyfunction]
#[allow(clippy::too_many_arguments)]
fn place_without_overlap(
    existing_json: &str,
    w: i64,
    h: i64,
    desired_x: i64,
    desired_y: i64,
    axis: &str,
    margin: i64,
    grid: i64,
) -> PyResult<String> {
    let existing: Vec<Rect> = parse_json(existing_json, "existing rects")?;
    let axis = match axis {
        "horizontal" => Axis::Horizontal,
        "vertical" => Axis::Vertical,
        other => {
            return Err(to_py_err(format!(
                "invalid axis '{other}' (must be \"horizontal\" or \"vertical\")"
            )))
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
    to_json(&(x, y))
}

#[derive(Deserialize)]
struct LayoutBlockSpec {
    id: String,
    w: i64,
    h: i64,
}

/// `blocks_json` is `[{"id": "...", "w": .., "h": ..}, ...]`, `edges_json` is
/// `[["from_id","to_id"], ...]`. Returns `{"<block_id>": [x, y], ...}`.
#[pyfunction]
fn layered_layout(
    blocks_json: &str,
    edges_json: &str,
    column_gap: i64,
    row_gap: i64,
    grid: i64,
) -> PyResult<String> {
    let block_specs: Vec<LayoutBlockSpec> = parse_json(blocks_json, "blocks")?;
    let edge_specs: Vec<(String, String)> = parse_json(edges_json, "edges")?;

    let inputs: Vec<LayoutInput> = block_specs
        .iter()
        .map(|b| LayoutInput {
            id: &b.id,
            size: (b.w, b.h),
        })
        .collect();
    let edges: Vec<(&str, &str)> = edge_specs
        .iter()
        .map(|(from, to)| (from.as_str(), to.as_str()))
        .collect();

    let positions = layout::layered_layout(&inputs, &edges, column_gap, row_gap, grid);
    to_json(&positions)
}

#[pymodule]
fn gsim_py(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(version, m)?)?;
    m.add_function(wrap_pyfunction!(capabilities, m)?)?;
    m.add_function(wrap_pyfunction!(catalog, m)?)?;
    m.add_function(wrap_pyfunction!(evaluate_component, m)?)?;
    m.add_function(wrap_pyfunction!(validate_parameters, m)?)?;
    m.add_function(wrap_pyfunction!(resolve_params, m)?)?;
    m.add_function(wrap_pyfunction!(port_sig, m)?)?;
    m.add_function(wrap_pyfunction!(port_sigs, m)?)?;
    m.add_function(wrap_pyfunction!(new_model, m)?)?;
    m.add_function(wrap_pyfunction!(add_block, m)?)?;
    m.add_function(wrap_pyfunction!(compile, m)?)?;
    m.add_function(wrap_pyfunction!(measurement_to_text, m)?)?;
    m.add_function(wrap_pyfunction!(measurement_from_text, m)?)?;
    m.add_function(wrap_pyfunction!(produced_signals, m)?)?;
    m.add_function(wrap_pyfunction!(add_subckt_def, m)?)?;
    m.add_function(wrap_pyfunction!(instantiate_subckt, m)?)?;
    m.add_function(wrap_pyfunction!(remove_block, m)?)?;
    m.add_function(wrap_pyfunction!(set_param, m)?)?;
    m.add_function(wrap_pyfunction!(add_model_param, m)?)?;
    m.add_function(wrap_pyfunction!(declare_bus_type, m)?)?;
    m.add_function(wrap_pyfunction!(connect, m)?)?;
    m.add_function(wrap_pyfunction!(auto_arrange, m)?)?;
    m.add_function(wrap_pyfunction!(load_document, m)?)?;
    m.add_function(wrap_pyfunction!(save_document, m)?)?;
    m.add_function(wrap_pyfunction!(place_without_overlap, m)?)?;
    m.add_function(wrap_pyfunction!(layered_layout, m)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn full_flow_new_model_add_blocks_connect_auto_arrange_save_load_round_trips() {
        let model = new_model("m1", "My Model", 10).unwrap();

        let spec1 = r#"{"type":"signal.step","paradigm":"signal-flow","domain":"signal","position":[0,0],"rotation":0,"id":"src1"}"#;
        let add1: Value = serde_json::from_str(&add_block(&model, spec1).unwrap()).unwrap();
        let model = add1["model"].to_string();
        assert_eq!(add1["block_id"], "src1");

        let spec2 = r#"{"type":"control.gain","paradigm":"signal-flow","domain":"signal","position":[0,0],"rotation":0,"id":"gain1"}"#;
        let add2: Value = serde_json::from_str(&add_block(&model, spec2).unwrap()).unwrap();
        let model = add2["model"].to_string();
        assert_eq!(add2["block_id"], "gain1");

        let from = r#"{"block":"src1","port":"out"}"#;
        let to = r#"{"block":"gain1","port":"in"}"#;
        let conn: Value =
            serde_json::from_str(&connect(&model, from, to, "signal", "{}", None).unwrap())
                .unwrap();
        let model = conn["model"].to_string();
        assert_eq!(conn["wire_id"], "wire1");

        let bbox_map = r#"{"src1": [40, 20], "gain1": [40, 20]}"#;
        let model = auto_arrange(&model, bbox_map, 20, 10).unwrap();

        let saved = save_document(&model).unwrap();
        assert!(saved.contains("\"schema_version\": 2"));

        let reloaded = load_document(&saved).unwrap();
        let reloaded_val: Value = serde_json::from_str(&reloaded).unwrap();
        assert_eq!(reloaded_val["model"]["id"], "m1");
        assert_eq!(reloaded_val["model"]["blocks"].as_array().unwrap().len(), 2);
        assert_eq!(reloaded_val["model"]["wires"].as_array().unwrap().len(), 1);

        // auto_arrange actually moved src1 before gain1.
        let model_val: Value = serde_json::from_str(&model).unwrap();
        let blocks = model_val["blocks"].as_array().unwrap();
        let src_x = blocks.iter().find(|b| b["id"] == "src1").unwrap()["position"][0]
            .as_i64()
            .unwrap();
        let gain_x = blocks.iter().find(|b| b["id"] == "gain1").unwrap()["position"][0]
            .as_i64()
            .unwrap();
        assert!(src_x < gain_x);
    }

    #[test]
    fn remove_block_cascades_wire_removal() {
        let model = new_model("m1", "M", 10).unwrap();
        let spec1 = r#"{"type":"passive.resistor","paradigm":"physical-network","domain":"physical-electrical","position":[0,0],"rotation":0,"id":"r1"}"#;
        let add1: Value = serde_json::from_str(&add_block(&model, spec1).unwrap()).unwrap();
        let model = add1["model"].to_string();
        let spec2 = r#"{"type":"passive.capacitor","paradigm":"physical-network","domain":"physical-electrical","position":[0,0],"rotation":0,"id":"c1"}"#;
        let add2: Value = serde_json::from_str(&add_block(&model, spec2).unwrap()).unwrap();
        let model = add2["model"].to_string();

        let from = r#"{"block":"r1","port":"n"}"#;
        let to = r#"{"block":"c1","port":"p"}"#;
        let conn: Value = serde_json::from_str(
            &connect(&model, from, to, "physical-electrical", "{}", None).unwrap(),
        )
        .unwrap();
        let model = conn["model"].to_string();

        let after_remove: Value =
            serde_json::from_str(&remove_block(&model, "r1").unwrap()).unwrap();
        assert_eq!(after_remove["blocks"].as_array().unwrap().len(), 1);
        assert_eq!(after_remove["wires"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn set_param_and_add_model_param_round_trip() {
        let model = new_model("m1", "M", 10).unwrap();
        let spec = r#"{"type":"passive.resistor","paradigm":"physical-network","domain":"physical-electrical","position":[0,0],"rotation":0,"id":"r1"}"#;
        let add: Value = serde_json::from_str(&add_block(&model, spec).unwrap()).unwrap();
        let model = add["model"].to_string();

        // `1000` in, `1000.0` out, and that is #107 seen from the binding a `gsim-tools`
        // caller actually uses: the library declares `R` real, so the value carries that form
        // from the moment it enters the document and no writer downstream has to remember to
        // ask. The serialized text is asserted rather than the `Value`, because serde_json
        // compares a `Value` to an `f64` through `as_f64()` -- `Number(1000) == 1000.0` is
        // true, so an assertion written that way would pass against the old behaviour and
        // prove nothing.
        let model = set_param(&model, "r1", "R", "1000").unwrap();
        let model_val: Value = serde_json::from_str(&model).unwrap();
        assert_eq!(
            serde_json::to_string(&model_val["blocks"][0]["params"]["R"]).unwrap(),
            "1000.0"
        );

        // A model-level parameter has no declaration, so it is carried exactly as given -- one
        // of the 11 document-level sites #268 declined on purpose.
        let model = add_model_param(&model, "vcc", "5").unwrap();
        let model_val: Value = serde_json::from_str(&model).unwrap();
        assert_eq!(model_val["params"][0]["name"], "vcc");
        assert_eq!(
            serde_json::to_string(&model_val["params"][0]["value"]).unwrap(),
            "5"
        );
    }

    // -- bus types (#167) ----------------------------------------------------

    /// One block through `add_block`, in the shape a bus sheet uses: the three bus blocks are
    /// `routing`, everything else `signal-flow`.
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
        let added: Value = serde_json::from_str(&add_block(model, &spec).unwrap()).unwrap();
        added["model"].to_string()
    }

    fn wire_up(model: &str, from: (&str, &str), to: (&str, &str), kind: &str) -> String {
        let from = json!({"block": from.0, "port": from.1}).to_string();
        let to = json!({"block": to.0, "port": to.1}).to_string();
        let wired: Value =
            serde_json::from_str(&connect(model, &from, &to, kind, "{}", None).unwrap()).unwrap();
        wired["model"].to_string()
    }

    #[test]
    fn declare_bus_type_round_trips_and_keeps_the_member_order() {
        let model = new_model("m1", "M", 10).unwrap();
        let model = declare_bus_type(&model, "meas", r#"["v_out", "i_l"]"#).unwrap();
        let v: Value = serde_json::from_str(&model).unwrap();
        assert_eq!(
            v["bus_types"],
            json!([{"name": "meas", "members": ["v_out", "i_l"]}])
        );
    }

    #[test]
    fn declare_bus_type_refuses_a_second_declaration_of_one_name_as_the_l4_record() {
        let model = new_model("m1", "M", 10).unwrap();
        let model = declare_bus_type(&model, "meas", r#"["v", "i"]"#).unwrap();
        let err = declare_bus_type(&model, "meas", r#"["x"]"#).unwrap_err();
        let record = attached_record(err);
        assert_eq!(record["stage"], "build", "{record}");
        assert_eq!(record["code"], "duplicate-bus-type", "{record}");
    }

    #[test]
    fn declare_bus_type_refuses_members_that_are_not_a_list_of_names() {
        let model = new_model("m1", "M", 10).unwrap();
        let msg = err_msg(declare_bus_type(&model, "meas", r#""v, i""#).unwrap_err());
        assert!(msg.contains("invalid bus type members JSON"), "got: {msg}");
    }

    /// Repeated or blank members are not the builder's to refuse -- they are
    /// `CompileError::InvalidBusType`, so a hand-written sheet is held to the same rule. This
    /// pins that the binding keeps that split rather than inventing an earlier refusal.
    #[test]
    fn a_repeated_member_is_refused_at_compile_as_invalid_bus_type() {
        let model = new_model("m1", "M", 10).unwrap();
        let model = declare_bus_type(&model, "meas", r#"["v", "v"]"#).expect("not checked here");
        let model = add_signal_block(
            &model,
            "bus1",
            "routing.bus_creator",
            json!({"bus_type": "meas"}),
        );
        let record = attached_record(compile(&model, "general-simulator", None).unwrap_err());
        assert_eq!(record["stage"], "compile", "{record}");
        assert_eq!(record["code"], "invalid-bus-type", "{record}");
    }

    /// The door opens: a bundle built end to end through this binding alone, from the
    /// declaration to a netlist in which the selected member reads its real driver.
    #[test]
    fn a_bundle_built_through_the_binding_compiles_to_its_real_driver() {
        let mut model = new_model("m1", "Bus", 10).unwrap();
        model = declare_bus_type(&model, "meas", r#"["v", "i"]"#).unwrap();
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
            serde_json::from_str(&compile(&model, "general-simulator", None).unwrap()).unwrap();
        let netlist = out["netlist"].as_str().unwrap();
        let card = netlist
            .lines()
            .map(str::trim)
            .find(|line| line.split_whitespace().next() == Some("reader"))
            .unwrap_or_else(|| panic!("no card for the reader:\n{netlist}"));
        assert!(card.contains("in=i_src"), "{card}");
    }

    #[test]
    fn set_param_refuses_a_fractional_value_for_an_integer_parameter() {
        // The keyword a caller branches on, and the message a user reads. Truncating 4.5 to 4
        // is the silent wrongness #107 exists to end, so this is refused at the call that
        // wrote it rather than at compile or not at all.
        let model = new_model("m1", "M", 10).unwrap();
        let spec = r#"{"type":"control.product","paradigm":"signal-flow","domain":"signal","position":[0,0],"rotation":0,"id":"p1"}"#;
        let add: Value = serde_json::from_str(&add_block(&model, spec).unwrap()).unwrap();
        let model = add["model"].to_string();

        let err = set_param(&model, "p1", "n_inputs", "4.5").unwrap_err();
        Python::attach(|py| {
            // `err.value(py)` rather than `err.to_string()`, matching the port-compat tests
            // below: that is the message a Python caller reads, without `PyErr`'s own
            // exception-type prefix, so the keyword can be asserted where it really is.
            let said = err.value(py).to_string();
            assert!(said.starts_with("wrong-number-form: "), "got: {said}");
            assert!(
                said.contains("block 'p1' parameter 'n_inputs'"),
                "got: {said}"
            );
            assert!(said.contains("4.5"), "got: {said}");
        });
    }

    #[test]
    fn set_param_on_unknown_block_raises_with_real_message() {
        let model = new_model("m1", "M", 10).unwrap();
        let err = set_param(&model, "ghost", "R", "1000").unwrap_err();
        Python::attach(|py| {
            let msg = err.value(py).to_string();
            assert!(msg.contains("no block with id 'ghost'"), "got: {msg}");
        });
    }

    #[test]
    fn connect_dangling_endpoint_raises_with_dangling_in_message() {
        let model = new_model("m1", "M", 10).unwrap();
        let spec = r#"{"type":"passive.resistor","paradigm":"physical-network","domain":"physical-electrical","position":[0,0],"rotation":0,"id":"r1"}"#;
        let add: Value = serde_json::from_str(&add_block(&model, spec).unwrap()).unwrap();
        let model = add["model"].to_string();

        let from = r#"{"block":"r1","port":"p"}"#;
        let to = r#"{"block":"ghost","port":"p"}"#;
        let err = connect(&model, from, to, "physical-electrical", "{}", None).unwrap_err();
        Python::attach(|py| {
            let msg = err.value(py).to_string();
            assert!(
                msg.to_lowercase().contains("unknown block")
                    || msg.to_lowercase().contains("dangling")
                    || msg.contains("ghost"),
                "got: {msg}"
            );
        });
    }

    #[test]
    fn connect_cross_paradigm_raises_with_cross_paradigm_in_message() {
        let model = new_model("m1", "M", 10).unwrap();
        let spec1 = r#"{"type":"passive.resistor","paradigm":"physical-network","domain":"physical-electrical","position":[0,0],"rotation":0,"id":"r1"}"#;
        let add1: Value = serde_json::from_str(&add_block(&model, spec1).unwrap()).unwrap();
        let model = add1["model"].to_string();
        let spec2 = r#"{"type":"control.gain","paradigm":"signal-flow","domain":"signal","position":[0,0],"rotation":0,"id":"gain1"}"#;
        let add2: Value = serde_json::from_str(&add_block(&model, spec2).unwrap()).unwrap();
        let model = add2["model"].to_string();

        let from = r#"{"block":"r1","port":"p"}"#;
        let to = r#"{"block":"gain1","port":"in"}"#;
        let err = connect(&model, from, to, "signal", "{}", None).unwrap_err();
        Python::attach(|py| {
            let msg = err.value(py).to_string();
            // `BuilderError::CrossParadigm`'s `Display` names both paradigms and the reason
            // rather than using the literal word "cross-paradigm" -- this asserts the specific
            // variant's message (not a generic "connect failed"), matching what the task
            // description means by "include ... literally".
            assert!(
                msg.contains(
                    "cannot connect a PhysicalNetwork block directly to a SignalFlow block"
                ),
                "got: {msg}"
            );
        });
    }

    #[test]
    fn connect_two_different_physical_domains_raises_port_kind_mismatch() {
        let model = new_model("m1", "M", 10).unwrap();
        let spec1 = r#"{"type":"passive.resistor","paradigm":"physical-network","domain":"physical-electrical","position":[0,0],"rotation":0,"id":"r1"}"#;
        let add1: Value = serde_json::from_str(&add_block(&model, spec1).unwrap()).unwrap();
        let model = add1["model"].to_string();
        let spec2 = r#"{"type":"thermal.resistance","paradigm":"physical-network","domain":"physical-thermal","position":[0,0],"rotation":0,"id":"rth"}"#;
        let add2: Value = serde_json::from_str(&add_block(&model, spec2).unwrap()).unwrap();
        let model = add2["model"].to_string();

        let from = r#"{"block":"r1","port":"p"}"#;
        let to = r#"{"block":"rth","port":"a"}"#;
        let err = connect(&model, from, to, "physical-electrical", "{}", None).unwrap_err();
        Python::attach(|py| {
            let msg = err.value(py).to_string();
            // The stable keyword prefix, then the full underlying message naming both the port
            // and the kind it actually declares -- the wrapper adds, never replaces.
            assert!(msg.starts_with("port-kind-mismatch: "), "got: {msg}");
            assert!(msg.contains("'rth.a' is declared 'thermal'"), "got: {msg}");
            assert!(
                msg.contains("as a 'physical-electrical' wire"),
                "got: {msg}"
            );
        });
    }

    #[test]
    fn connect_fanning_in_on_a_signal_port_raises_port_fan_in_on_signal() {
        let mut model = new_model("m1", "M", 10).unwrap();
        for id in ["s1", "s2", "g1"] {
            let spec = format!(
                r#"{{"type":"control.gain","paradigm":"signal-flow","domain":"signal","position":[0,0],"rotation":0,"id":"{id}"}}"#
            );
            let add: Value = serde_json::from_str(&add_block(&model, &spec).unwrap()).unwrap();
            model = add["model"].to_string();
        }
        let to = r#"{"block":"g1","port":"in"}"#;
        let first: Value = serde_json::from_str(
            &connect(
                &model,
                r#"{"block":"s1","port":"out"}"#,
                to,
                "signal",
                "{}",
                None,
            )
            .unwrap(),
        )
        .unwrap();
        let model = first["model"].to_string();

        let err = connect(
            &model,
            r#"{"block":"s2","port":"out"}"#,
            to,
            "signal",
            "{}",
            None,
        )
        .unwrap_err();
        Python::attach(|py| {
            let msg = err.value(py).to_string();
            assert!(msg.starts_with("port-fan-in-on-signal: "), "got: {msg}");
            assert!(
                msg.contains("causal port 'g1.in' is already driven"),
                "got: {msg}"
            );
        });
    }

    #[test]
    fn connect_a_reserved_kind_raises_port_reserved_kind() {
        let mut model = new_model("m1", "M", 10).unwrap();
        for id in ["m1b", "m2b"] {
            let spec = format!(
                r#"{{"type":"magnetic.core","paradigm":"physical-network","domain":"mixed","position":[0,0],"rotation":0,"id":"{id}"}}"#
            );
            let add: Value = serde_json::from_str(&add_block(&model, &spec).unwrap()).unwrap();
            model = add["model"].to_string();
        }
        let err = connect(
            &model,
            r#"{"block":"m1b","port":"p"}"#,
            r#"{"block":"m2b","port":"p"}"#,
            "reserved.physical-magnetic",
            "{}",
            None,
        )
        .unwrap_err();
        Python::attach(|py| {
            let msg = err.value(py).to_string();
            assert!(msg.starts_with("port-reserved-kind: "), "got: {msg}");
            assert!(msg.contains("reserved.physical-magnetic"), "got: {msg}");
        });
    }

    /// A `{"<block type>": <contract>}` payload for `connect`'s optional sixth argument: one
    /// gain whose port `dim` follows its own `width` parameter.
    fn gain_registry_json() -> String {
        r#"{"control.gain": {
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
        }}"#
        .to_string()
    }

    /// Two `control.gain` blocks of the given widths, wired `g1.out -> g2.in`, with the registry
    /// above supplied (or not).
    fn gain_chain(from_width: i64, to_width: i64, contracts: Option<&str>) -> PyResult<String> {
        let mut model = new_model("m1", "M", 10).unwrap();
        for (id, width) in [("g1", from_width), ("g2", to_width)] {
            let spec = format!(
                r#"{{"type":"control.gain","paradigm":"signal-flow","domain":"signal","position":[0,0],"rotation":0,"id":"{id}","params":{{"width":{width}}}}}"#
            );
            let add: Value = serde_json::from_str(&add_block(&model, &spec).unwrap()).unwrap();
            model = add["model"].to_string();
        }
        connect(
            &model,
            r#"{"block":"g1","port":"out"}"#,
            r#"{"block":"g2","port":"in"}"#,
            "signal",
            "{}",
            contracts,
        )
    }

    #[test]
    fn connect_a_dim_mismatch_raises_port_dim_mismatch_only_when_contracts_are_supplied() {
        let registry = gain_registry_json();

        let err = gain_chain(3, 1, Some(&registry)).unwrap_err();
        Python::attach(|py| {
            let msg = err.value(py).to_string();
            assert!(msg.starts_with("port-dim-mismatch: "), "got: {msg}");
            assert!(
                msg.contains("cannot connect 'g1.out' to 'g2.in'"),
                "got: {msg}"
            );
            assert!(
                msg.contains("the source produces dim [3], but the destination requires dim [1]"),
                "got: {msg}"
            );
        });

        // Same widths -> accepted, so this is not a checker that rejects everything.
        gain_chain(3, 3, Some(&registry)).unwrap();

        // And with no registry the mismatch is simply invisible, exactly as before: the document
        // alone has no idea what dimension either port carries.
        gain_chain(3, 1, None).unwrap();
    }

    #[test]
    fn connect_a_signal_wire_onto_a_contract_declared_physical_port_raises_port_kind_mismatch() {
        // Neither block-level check can see this: both blocks are `physical-network` with
        // `domain: "mixed"`. Only the registered contract knows `sen2.p` is conserving.
        let contracts = r#"{"sensor.voltage": {
            "name": "sensor.voltage",
            "label": "Voltage sensor",
            "ports": [
                {"id": "p", "side": "left", "kind": "physical-electrical", "direction": "inout"},
                {"id": "out", "side": "right", "kind": "signal", "direction": "out"}
            ],
            "geometry": {"bbox": [40, 30], "primitives": []}
        }}"#;

        let mut model = new_model("m1", "M", 10).unwrap();
        for id in ["sen", "sen2"] {
            let spec = format!(
                r#"{{"type":"sensor.voltage","paradigm":"physical-network","domain":"mixed","position":[0,0],"rotation":0,"id":"{id}"}}"#
            );
            let add: Value = serde_json::from_str(&add_block(&model, &spec).unwrap()).unwrap();
            model = add["model"].to_string();
        }
        let from = r#"{"block":"sen","port":"out"}"#;
        let to = r#"{"block":"sen2","port":"p"}"#;

        let err = connect(&model, from, to, "signal", "{}", Some(contracts)).unwrap_err();
        Python::attach(|py| {
            let msg = err.value(py).to_string();
            assert!(msg.starts_with("port-kind-mismatch: "), "got: {msg}");
            assert!(
                msg.contains("'sen2.p' is declared 'physical-electrical'"),
                "got: {msg}"
            );
        });

        // Without the contract this is still accepted -- the fallback is preserved, not tightened.
        connect(&model, from, to, "signal", "{}", None).unwrap();
    }

    #[test]
    fn connect_with_malformed_contracts_json_raises_value_error_not_panic() {
        let err = gain_chain(1, 1, Some("not json")).unwrap_err();
        Python::attach(|py| {
            let msg = err.value(py).to_string();
            assert!(msg.contains("invalid contract registry JSON"), "got: {msg}");
        });
    }

    /// `gsim-tools` and any agent building a schematic in code reach this crate, not the Rust
    /// API, so the rating slot has to survive *this* JSON contract too. A rating dropped here
    /// would be a limit the author wrote and nothing enforces.
    #[test]
    fn add_block_carries_a_rating_and_compile_emits_it() {
        let mut model = new_model("m1", "M", 10).unwrap();
        for spec in [
            r#"{"type":"source.voltage.dc","paradigm":"physical-network","domain":"physical-electrical","position":[0,0],"rotation":0,"id":"Vin","params":{"V":10.0}}"#,
            r#"{"type":"passive.inductor","paradigm":"physical-network","domain":"physical-electrical","position":[0,0],"rotation":0,"id":"L1","params":{"L":3.6e-5},"ratings":{"i_max":60,"on_violation":"stop"}}"#,
            r#"{"type":"routing.ground","paradigm":"physical-network","domain":"physical-electrical","position":[0,0],"rotation":0,"id":"gnd"}"#,
        ] {
            let add: Value = serde_json::from_str(&add_block(&model, spec).unwrap()).unwrap();
            model = add["model"].to_string();
        }
        let parsed: Value = serde_json::from_str(&model).unwrap();
        let rated = parsed["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["id"] == "L1")
            .unwrap();
        assert_eq!(rated["ratings"]["i_max"], 60);

        for (from, to) in [
            (
                r#"{"block":"Vin","port":"p"}"#,
                r#"{"block":"L1","port":"p"}"#,
            ),
            (
                r#"{"block":"L1","port":"n"}"#,
                r#"{"block":"gnd","port":"gnd"}"#,
            ),
            (
                r#"{"block":"Vin","port":"n"}"#,
                r#"{"block":"gnd","port":"gnd"}"#,
            ),
        ] {
            let conn: Value = serde_json::from_str(
                &connect(&model, from, to, "physical-electrical", "{}", None).unwrap(),
            )
            .unwrap();
            model = conn["model"].to_string();
        }

        let out = compile(&model, "general-simulator", None).unwrap();
        let netlist: Value = serde_json::from_str(&out).unwrap();
        let netlist = netlist["netlist"].as_str().unwrap();
        assert!(netlist.contains("i_max=60 on_violation=stop"), "{netlist}");
    }

    #[test]
    fn add_block_duplicate_id_raises_with_duplicate_in_message() {
        let model = new_model("m1", "M", 10).unwrap();
        let spec = r#"{"type":"passive.resistor","paradigm":"physical-network","domain":"physical-electrical","position":[0,0],"rotation":0,"id":"r1"}"#;
        let add: Value = serde_json::from_str(&add_block(&model, spec).unwrap()).unwrap();
        let model = add["model"].to_string();

        let err = add_block(&model, spec).unwrap_err();
        Python::attach(|py| {
            let msg = err.value(py).to_string();
            assert!(msg.to_lowercase().contains("duplicate"), "got: {msg}");
        });
    }

    #[test]
    fn add_block_invalid_rotation_raises() {
        let model = new_model("m1", "M", 10).unwrap();
        let spec = r#"{"type":"passive.resistor","paradigm":"physical-network","domain":"physical-electrical","position":[0,0],"rotation":45,"id":"r1"}"#;
        let err = add_block(&model, spec).unwrap_err();
        Python::attach(|py| {
            let msg = err.value(py).to_string();
            assert!(msg.to_lowercase().contains("rotation"), "got: {msg}");
        });
    }

    #[test]
    fn bad_json_raises_value_error_not_panic() {
        let result = add_block(r#"{not json"#, "{}");
        assert!(result.is_err());
    }

    #[test]
    fn evaluate_component_and_validate_parameters_on_a_real_contract() {
        let contract_json = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../gsim-core/tests/fixtures/general_simulator/control.sum.json"
        ))
        .unwrap();

        let evaluated = evaluate_component(&contract_json, r#"{"signs": [1, 1, -1]}"#).unwrap();
        let evaluated_val: Value = serde_json::from_str(&evaluated).unwrap();
        assert_eq!(evaluated_val["ports"].as_array().unwrap().len(), 4); // 3 inputs + out

        let failures = validate_parameters(&contract_json, r#"{"signs": []}"#).unwrap();
        let failures_val: Value = serde_json::from_str(&failures).unwrap();
        assert_eq!(failures_val.as_array().unwrap().len(), 1);
        assert_eq!(failures_val[0]["parameter"], "signs");

        let ok = validate_parameters(&contract_json, r#"{"signs": [1, -1]}"#).unwrap();
        assert_eq!(ok, "[]");
    }

    #[test]
    fn evaluate_component_bad_contract_json_raises() {
        let err = evaluate_component("{not json", "{}").unwrap_err();
        Python::attach(|py| {
            let msg = err.value(py).to_string();
            assert!(!msg.is_empty());
        });
    }

    #[test]
    fn place_without_overlap_steps_around_a_blocker() {
        let existing = r#"[{"x":100,"y":100,"w":20,"h":20}]"#;
        let result =
            place_without_overlap(existing, 20, 20, 100, 100, "horizontal", 5, 10).unwrap();
        let pos: (i64, i64) = serde_json::from_str(&result).unwrap();
        assert_ne!(pos, (100, 100));
    }

    #[test]
    fn place_without_overlap_invalid_axis_raises() {
        let err = place_without_overlap("[]", 20, 20, 0, 0, "diagonal", 5, 10).unwrap_err();
        Python::attach(|py| {
            let msg = err.value(py).to_string();
            assert!(msg.contains("axis"), "got: {msg}");
        });
    }

    #[test]
    fn layered_layout_orders_a_chain_left_to_right() {
        let blocks =
            r#"[{"id":"a","w":40,"h":20},{"id":"b","w":40,"h":20},{"id":"c","w":40,"h":20}]"#;
        let edges = r#"[["a","b"],["b","c"]]"#;
        let result = layered_layout(blocks, edges, 20, 10, 10).unwrap();
        let positions: HashMap<String, (i64, i64)> = serde_json::from_str(&result).unwrap();
        assert!(positions["a"].0 < positions["b"].0);
        assert!(positions["b"].0 < positions["c"].0);
    }

    #[test]
    fn load_document_rejects_non_v2_schema_version() {
        let text = r#"{"schema_version":1,"model":{"id":"m","name":"M","blocks":[],"wires":[]}}"#;
        let err = load_document(text).unwrap_err();
        Python::attach(|py| {
            let msg = err.value(py).to_string();
            assert!(
                msg.contains("schema_version") || msg.contains("2"),
                "got: {msg}"
            );
        });
    }

    #[test]
    fn version_is_not_empty() {
        assert!(!version().is_empty());
    }

    // -- subckt ------------------------------------------------------------

    const LEAF_DEF: &str = r#"{"id":"leaf","name":"LEAF","ports":[
        {"id":"a","kind":"physical-electrical"},
        {"id":"b","kind":"physical-electrical"}]}"#;

    fn err_msg(err: PyErr) -> String {
        Python::attach(|py| err.value(py).to_string())
    }

    /// The record a raised exception carries, as JSON — read back the way a Python caller reads
    /// it, through the attribute rather than through anything Rust-side.
    fn attached_record(err: PyErr) -> Value {
        Python::attach(|py| {
            let attached = err
                .value(py)
                .getattr("diagnostic")
                .expect("a refusal carries its L4 record on the exception");
            let text: String = py
                .import("json")
                .unwrap()
                .call_method1("dumps", (attached,))
                .unwrap()
                .extract()
                .unwrap();
            serde_json::from_str(&text).expect("the attribute is a JSON-shaped dict")
        })
    }

    /// One of `docs/contract/fixtures/`, read from the contract rather than restated here: the
    /// point of a fixture is that both bindings and both consumers test against the same bytes.
    fn fixture(name: &str) -> Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/contract/fixtures")
            .join(name);
        let text =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("reading {path:?}: {e}"));
        serde_json::from_str(&text).expect("a fixture is JSON")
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

    /// A compile refusal reaches Python as the L4 record, not only as a sentence (#156).
    ///
    /// The message is tested elsewhere and is unchanged; what is new is the attribute, and this
    /// compares it against the bytes the contract recorded for this very refusal.
    #[test]
    fn a_compile_refusal_carries_the_recorded_l4_record() {
        let model = new_model("m1", "M", 10).unwrap();
        let spec = r#"{"type":"control.pid","paradigm":"signal-flow","domain":"signal","position":[0,0],"rotation":0,"id":"pid1","params":{"kp":1.0,"ti":0.0,"td":0.0,"n":100.0,"form":"ideal"}}"#;
        let added: Value = serde_json::from_str(&add_block(&model, spec).unwrap()).unwrap();
        let model = added["model"].to_string();

        let err = compile(&model, "general-simulator", None).unwrap_err();
        let record = attached_record(err);
        assert_agrees_with_fixture(&record, "compile-pid-integral-time-zero.json");
        // `where` in document terms is the whole point: this is what the editor's canvas had to
        // recover from the English with a regular expression.
        assert_eq!(record["where"], json!({"blocks": ["pid1"]}));
    }

    /// The same, for a build refusal — the stage whose vocabulary this binding used to own.
    #[test]
    fn a_refused_connection_carries_the_recorded_l4_record() {
        let contracts = r#"{"control.sum": {
            "name": "control.sum",
            "label": "Sum",
            "ports": [
                {"id": "in1", "side": "left", "kind": "signal", "direction": "in"},
                {"id": "in2", "side": "left", "kind": "signal", "direction": "in"},
                {"id": "out", "side": "right", "kind": "signal", "direction": "out"}
            ],
            "geometry": {"bbox": [40, 30], "primitives": []}
        }}"#;
        let mut model = new_model("m1", "M", 10).unwrap();
        for (id, kind) in [("src1", "signal.step"), ("sum1", "control.sum")] {
            let spec = format!(
                r#"{{"type":"{kind}","paradigm":"signal-flow","domain":"signal","position":[0,0],"rotation":0,"id":"{id}"}}"#
            );
            let add: Value = serde_json::from_str(&add_block(&model, &spec).unwrap()).unwrap();
            model = add["model"].to_string();
        }

        let err = connect(
            &model,
            r#"{"block":"src1","port":"out"}"#,
            r#"{"block":"sum1","port":"in2"}"#,
            "physical-electrical",
            "{}",
            Some(contracts),
        )
        .unwrap_err();
        assert_agrees_with_fixture(&attached_record(err), "build-port-kind-mismatch.json");
    }

    /// The message a caller already matches on still starts the way it did before the record
    /// existed: the code, then the error's own words. Since gsim-core#249 every code has a hint,
    /// so the record's hint follows the message, as it already did for codes that had one.
    #[test]
    fn the_record_is_added_beside_the_message_not_instead_of_it() {
        let model = new_model("m1", "M", 10).unwrap();
        let err = set_param(&model, "ghost", "R", "1000").unwrap_err();
        let said = Python::attach(|py| err.value(py).to_string());
        assert!(said.starts_with("unknown-block: "), "got: {said}");
        let record = attached_record(err);
        assert_eq!(record["code"], json!("unknown-block"));
        assert_eq!(
            format!(
                "{}: {}. {}",
                record["code"].as_str().unwrap(),
                record["message"].as_str().unwrap(),
                record["hint"]
                    .as_str()
                    .expect("every code has a hint (#249)")
            ),
            said,
            "the code, the record's own message, then its hint"
        );
    }

    #[test]
    fn add_subckt_def_then_instantiate_twice_and_wire_both() {
        let model = new_model("m1", "M", 10).unwrap();
        let added: Value =
            serde_json::from_str(&add_subckt_def(&model, LEAF_DEF).unwrap()).unwrap();
        assert_eq!(added["def_id"], "leaf");
        let model = serde_json::to_string(&added["model"]).unwrap();

        let mut model = model;
        for id in ["x1", "x2"] {
            let spec = format!(r#"{{"def_ref":"leaf","position":[0,0],"id":"{id}"}}"#);
            let r: Value =
                serde_json::from_str(&instantiate_subckt(&model, &spec).unwrap()).unwrap();
            assert_eq!(r["block_id"], id);
            model = serde_json::to_string(&r["model"]).unwrap();
        }

        // Ordinary connect() wires the def's own port ids -- no catalogue lookup involved.
        let r: Value = serde_json::from_str(
            &connect(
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
        let model = serde_json::to_string(&r["model"]).unwrap();

        let doc = save_document(&model).unwrap();
        let reloaded: Value = serde_json::from_str(&load_document(&doc).unwrap()).unwrap();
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
    fn add_subckt_def_duplicate_id_raises_with_duplicate_in_message() {
        let model = new_model("m1", "M", 10).unwrap();
        let added: Value =
            serde_json::from_str(&add_subckt_def(&model, LEAF_DEF).unwrap()).unwrap();
        let model = serde_json::to_string(&added["model"]).unwrap();
        let msg = err_msg(add_subckt_def(&model, LEAF_DEF).unwrap_err());
        assert!(msg.starts_with("duplicate-subckt-def:"), "got: {msg}");
    }

    #[test]
    fn add_subckt_def_cycle_raises_naming_the_actual_cycle() {
        let model = new_model("m1", "M", 10).unwrap();
        let a = r#"{"id":"a","name":"A","instances":[{"id":"X1","def_ref":"b"}]}"#;
        let added: Value = serde_json::from_str(&add_subckt_def(&model, a).unwrap()).unwrap();
        let model = serde_json::to_string(&added["model"]).unwrap();
        let b = r#"{"id":"b","name":"B","instances":[{"id":"X1","def_ref":"a"}]}"#;
        let msg = err_msg(add_subckt_def(&model, b).unwrap_err());
        assert!(msg.starts_with("cyclic-subckt-def:"), "got: {msg}");
        assert!(
            msg.contains("a -> b -> a") || msg.contains("b -> a -> b"),
            "the message must name the actual cycle, got: {msg}"
        );
    }

    #[test]
    fn add_subckt_def_self_reference_raises() {
        let model = new_model("m1", "M", 10).unwrap();
        let d = r#"{"id":"loopy","name":"L","instances":[{"id":"X1","def_ref":"loopy"}]}"#;
        let msg = err_msg(add_subckt_def(&model, d).unwrap_err());
        assert!(msg.contains("loopy -> loopy"), "got: {msg}");
    }

    #[test]
    fn add_subckt_def_bad_port_kind_raises() {
        let model = new_model("m1", "M", 10).unwrap();
        let d = r#"{"id":"d1","name":"D","ports":[{"id":"bus","kind":"physical-signal"}]}"#;
        let msg = err_msg(add_subckt_def(&model, d).unwrap_err());
        assert!(msg.starts_with("invalid-subckt:"), "got: {msg}");
        assert!(msg.contains("physical-signal"), "got: {msg}");
    }

    #[test]
    fn instantiate_unknown_def_ref_raises() {
        let model = new_model("m1", "M", 10).unwrap();
        let msg = err_msg(
            instantiate_subckt(&model, r#"{"def_ref":"ghost","position":[0,0]}"#).unwrap_err(),
        );
        assert!(msg.starts_with("unknown-subckt-def:"), "got: {msg}");
        assert!(msg.contains("ghost"), "got: {msg}");
    }

    #[test]
    fn compiling_an_instance_parameter_the_def_does_not_declare_raises_its_own_keyword() {
        // The code is the contract: a front end routes on it, so a new refusal that reached
        // Python under someone else's code would be worse than one that reached it under none.
        // The exhaustive match that decides it is now `gsim_core::diagnostic`, which the whole
        // workspace compiles -- a new variant with no code is a compile error there rather
        // than, as it was until gsim-core#156, a missing arm only this crate could see (which
        // is how #107's keyword was nearly shipped missing). What is left to test here is that
        // the code reaches a Python caller, in the message and on the record.
        let model = new_model("m1", "M", 10).unwrap();
        // No ports, so the positional-connection refusal cannot fire first and hide this one.
        let d = r#"{"id":"d1","name":"D","ports":[],"params":[{"name":"Rv","value":1000.0}]}"#;
        let model = {
            let r: serde_json::Value =
                serde_json::from_str(&add_subckt_def(&model, d).unwrap()).unwrap();
            r["model"].to_string()
        };
        let model = {
            let spec = r#"{"def_ref":"d1","position":[0,0],"id":"X1","params":{"Rw":10.0}}"#;
            let r: serde_json::Value =
                serde_json::from_str(&instantiate_subckt(&model, spec).unwrap()).unwrap();
            r["model"].to_string()
        };
        let msg = err_msg(compile(&model, "general-simulator", None).unwrap_err());
        assert!(msg.starts_with("undeclared-subckt-param:"), "got: {msg}");
        assert!(msg.contains("Rw"), "got: {msg}");
        assert!(msg.contains("Rv"), "got: {msg}");
    }

    #[test]
    fn compiling_an_ideal_pid_with_no_integral_time_raises_its_own_keyword() {
        // The same contract: the code is what a front end routes on, and this checks it
        // reaches a Python caller. Since gsim-core#156 the mapping itself is in `gsim-core`,
        // so a variant with no code fails the workspace build rather than only this crate's.
        //
        // gsim-core#127: the ideal form compiles through ki = kp/ti, so ti = 0 is an infinite
        // integral gain. It is refused by name rather than read as "no integral action".
        let model = new_model("m1", "M", 10).unwrap();
        let spec = r#"{"type":"control.pid","paradigm":"signal-flow","domain":"signal","position":[0,0],"rotation":0,"id":"pid1","params":{"kp":1.0,"ti":0.0,"td":0.0,"n":100.0,"form":"ideal"}}"#;
        let added: Value = serde_json::from_str(&add_block(&model, spec).unwrap()).unwrap();
        let model = added["model"].to_string();
        let msg = err_msg(compile(&model, "general-simulator", None).unwrap_err());
        assert!(msg.starts_with("pid-integral-time-zero:"), "got: {msg}");
        assert!(msg.contains("'ti'"), "got: {msg}");
    }

    #[test]
    fn a_pid_asking_for_the_form_the_engine_does_implement_still_compiles() {
        // A sheet saved while `form` was offered, carrying its default, compiles to the card it
        // always did.
        //
        // A PID needs its clamps (`control.pid` declares them required -- which is exactly why
        // the *integrator*'s new clamp fields fall back to a literal instead) and something
        // driving its `in`.
        let model = new_model("m1", "M", 10).unwrap();
        let step = r#"{"type":"signal.step","paradigm":"signal-flow","domain":"signal","position":[0,0],"rotation":0,"id":"src1","params":{"t_step":0.001,"before":0.0,"after":1.0}}"#;
        let added: Value = serde_json::from_str(&add_block(&model, step).unwrap()).unwrap();
        let model = added["model"].to_string();
        let spec = r#"{"type":"control.pid","paradigm":"signal-flow","domain":"signal","position":[100,0],"rotation":0,"id":"pid1","params":{"kp":1.0,"ki":1.0,"kd":0.0,"n":100.0,"clamp_lo":-10.0,"clamp_hi":10.0,"form":"parallel"}}"#;
        let added: Value = serde_json::from_str(&add_block(&model, spec).unwrap()).unwrap();
        let model = added["model"].to_string();
        let from = r#"{"block":"src1","port":"out"}"#;
        let to = r#"{"block":"pid1","port":"in"}"#;
        let conn: Value =
            serde_json::from_str(&connect(&model, from, to, "signal", "{}", None).unwrap())
                .unwrap();
        let model = conn["model"].to_string();
        let out = compile(&model, "general-simulator", None);
        assert!(out.is_ok(), "got: {}", err_msg(out.unwrap_err()));
        let netlist: Value = serde_json::from_str(&out.unwrap()).unwrap();
        let netlist = netlist["netlist"].as_str().unwrap_or_default().to_string();
        assert!(
            netlist.contains("kind=pid"),
            "the PID still reaches the netlist: {netlist}"
        );
        assert!(
            !netlist.contains("form="),
            "`form` is not a field any card has: {netlist}"
        );
    }

    #[test]
    fn compiling_a_promotion_that_cannot_be_honoured_raises_its_own_keyword() {
        // Same contract as every other code, and since gsim-core#156 the exhaustive match
        // that assigns it lives in `gsim-core`, where the whole workspace compiles it.
        //
        // A composite promotes an inner device's value as its own parameter (gsim-core#112).
        // A promotion naming a block that is not in the body would otherwise be a field a
        // user sets on the outside that changes nothing on the inside -- so it is refused,
        // and a front end has to be able to route on the refusal.
        let model = new_model("m1", "M", 10).unwrap();
        let def = r#"{"id":"d1","name":"D","ports":[],
                      "promoted":[{"name":"R","block":"R9","param":"R"}],"blocks":[]}"#;
        let model = {
            let r: serde_json::Value =
                serde_json::from_str(&add_subckt_def(&model, def).unwrap()).unwrap();
            r["model"].to_string()
        };
        let msg = err_msg(compile(&model, "general-simulator", None).unwrap_err());
        assert!(msg.starts_with("bad-promotion:"), "got: {msg}");
        assert!(msg.contains("R9"), "got: {msg}");
    }

    #[test]
    fn instantiate_subckt_bad_json_raises_value_error_not_panic() {
        let model = new_model("m1", "M", 10).unwrap();
        assert!(instantiate_subckt(&model, "{not json").is_err());
        assert!(add_subckt_def(&model, "{not json").is_err());
    }

    #[test]
    fn compile_emits_a_netlist_and_reports_notes() {
        let model = new_model("m1", "M", 10).unwrap();
        let r = |m: &str, s: &str| -> String {
            let v: Value = serde_json::from_str(&add_block(m, s).unwrap()).unwrap();
            serde_json::to_string(&v["model"]).unwrap()
        };
        let model = r(
            &model,
            r#"{"type":"passive.resistor","paradigm":"physical-network","domain":"physical-electrical","position":[0,0],"rotation":0,"id":"R1","params":{"R":1000}}"#,
        );
        let model = r(
            &model,
            r#"{"type":"routing.ground","paradigm":"physical-network","domain":"physical-electrical","position":[0,0],"rotation":0,"id":"gnd"}"#,
        );
        let mut model = model;
        for port in ["p", "n"] {
            let v: Value = serde_json::from_str(
                &connect(
                    &model,
                    &format!(r#"{{"block":"R1","port":"{port}"}}"#),
                    r#"{"block":"gnd","port":"gnd"}"#,
                    "physical-electrical",
                    "{}",
                    None,
                )
                .unwrap(),
            )
            .unwrap();
            model = serde_json::to_string(&v["model"]).unwrap();
        }
        let out: Value =
            serde_json::from_str(&compile(&model, "general-simulator", None).unwrap()).unwrap();
        assert!(
            out["netlist"].as_str().unwrap().contains("R1 0 0 1000"),
            "{out}"
        );
        assert!(out["notes"].is_array());
    }

    #[test]
    fn compile_unknown_target_raises_keyword_prefixed() {
        let model = new_model("m1", "M", 10).unwrap();
        let msg = err_msg(compile(&model, "ngspice", None).unwrap_err());
        assert!(msg.starts_with("unknown-target:"), "got: {msg}");
    }

    #[test]
    fn compile_unknown_type_raises_keyword_prefixed() {
        let model = new_model("m1", "M", 10).unwrap();
        let v: Value = serde_json::from_str(
            &add_block(
                &model,
                r#"{"type":"made.up.type","paradigm":"physical-network","domain":"physical-electrical","position":[0,0],"rotation":0,"id":"z1"}"#,
            )
            .unwrap(),
        )
        .unwrap();
        let model = serde_json::to_string(&v["model"]).unwrap();
        let msg = err_msg(compile(&model, "general-simulator", None).unwrap_err());
        assert!(msg.starts_with("unknown-type:"), "got: {msg}");
        assert!(msg.contains("made.up.type"), "got: {msg}");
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

    /// The wheel is the officially recommended way to build a document programmatically, so
    /// this is the surface a user actually loses data through -- #78 is only fixed if it is
    /// fixed *here*, not merely on the Rust struct.
    #[test]
    fn save_document_keeps_the_fields_the_engine_does_not_model_78() {
        let doc: Value =
            serde_json::from_str(&save_document(MODEL_WITH_UNMODELLED_FIELDS).unwrap()).unwrap();
        let model = &doc["model"];
        assert_eq!(model["blocks"][0]["subsystem"]["id"], "inner");
        assert_eq!(model["subckt_defs"][0]["body"], "E1 out 0 inp inn 1e5");
        assert_eq!(model["ports"][0]["id"], "p1");
        assert_eq!(model["parent_param_aliases"][0]["outer"], "fsw");
        assert_eq!(model["a_field_from_a_later_format_version"], 42);

        // ...and a second trip through the pair the editor actually calls keeps them too.
        let again: Value = serde_json::from_str(&load_document(&doc.to_string()).unwrap()).unwrap();
        assert_eq!(again["model"]["blocks"][0]["subsystem"]["id"], "inner");
        assert_eq!(
            again["model"]["subckt_defs"][0]["body"],
            "E1 out 0 inp inn 1e5"
        );
    }

    #[test]
    fn port_sig_parses_and_resolves_one_signature() {
        let out: Value =
            serde_json::from_str(&port_sig("rows(c)", r#"{"c": [[1, 0], [0, 1]]}"#).unwrap())
                .unwrap();
        assert_eq!(
            out,
            serde_json::json!({"sig": "rows(c)", "form": "rows", "param": "c", "width": [2]})
        );
    }

    #[test]
    fn port_sigs_answers_for_a_component_and_null_for_an_unknown_one() {
        let out: Value = serde_json::from_str(
            &port_sigs("control.state_space", r#"{"c": [[1], [1], [1]]}"#).unwrap(),
        )
        .unwrap();
        assert_eq!(out["out0"]["width"], serde_json::json!([3]));
        assert_eq!(port_sigs("no.such.type", "{}").unwrap(), "null");
    }
}
