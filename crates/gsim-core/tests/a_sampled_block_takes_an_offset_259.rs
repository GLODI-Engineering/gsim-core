//! A sampled block takes a sample offset `to` (#259).
//!
//! The engine runs a periodic block at $k T + t_o$ when its card carries `to=` beside `ts=`.
//! That is how two controllers sharing a period run out of phase, and how an interrupt is
//! placed inside a switching period. The five script blocks and the discrete blocks now offer
//! `to`, omitted at 0 (the engine's own default), and the three offsets the engine refuses are
//! refused when the sheet is compiled, in the engine's words: on `ts=variable`, with no period,
//! and outside $0 \le t_o < T$.
//!
//! With `GSIM_SIMULATOR` set, the last two tests run the engine: once to show the offset moves
//! the sampling instants, once to show each refusal's message is the one the engine prints.

use gsim_core::compile::{compile, CompileError, CompileOutput};
use gsim_core::diagnostic::Diagnostic;
use gsim_core::document::Model;
use serde_json::{json, Value};

fn block(id: &str, r#type: &str, params: Value) -> Value {
    json!({
        "id": id, "type": r#type, "paradigm": "signal-flow", "domain": "signal",
        "fidelity": "ideal", "position": [0, 0], "rotation": 0, "mirror": "none",
        "params": params, "ic": {}
    })
}

fn wire(id: &str, from: (&str, &str), to: (&str, &str)) -> Value {
    json!({
        "id": id, "from": {"block": from.0, "port": from.1}, "to": {"block": to.0, "port": to.1},
        "waypoints": [], "pinned": false, "net": null, "kind": "signal"
    })
}

fn sheet(blocks: Vec<Value>, wires: Vec<Value>) -> Model {
    serde_json::from_value(json!({
        "id": "m", "name": "m", "grid": 10, "params": [],
        "blocks": blocks, "wires": wires, "lines": [], "nets": [],
        "simulation": {}, "metadata": {}
    }))
    .expect("the sheet is a model")
}

/// A ramp y = t into a discrete transfer function that passes its input through at each
/// sample instant, so the output is the ramp sampled and held.
fn sampled_ramp(ts: f64, to: Value) -> Model {
    sheet(
        vec![
            block(
                "ramp",
                "source.pwl",
                json!({"points": [[0, 0], [1, 1]], "repeat": false}),
            ),
            block(
                "zoh",
                "control.discrete_transfer_function",
                json!({"num": [1, 0], "den": [1, 0], "ts": ts, "to": to}),
            ),
        ],
        vec![wire("w1", ("ramp", "out"), ("zoh", "in"))],
    )
}

fn script(ts: &str, to: Value) -> Model {
    sheet(
        vec![
            block("src", "source.const", json!({"value": 1})),
            block(
                "ctl",
                "extensibility.cscript",
                json!({"lib": "ctl.so", "input_names": ["u"], "output_names": ["y"],
                       "ts": ts, "to": to, "xc_count": 0}),
            ),
        ],
        vec![wire("w1", ("src", "out"), ("ctl", "in0"))],
    )
}

fn compiled(model: &Model) -> CompileOutput {
    compile(model, "general-simulator").unwrap_or_else(|e| panic!("refused: {e}"))
}

fn card<'a>(netlist: &'a str, name: &str) -> &'a str {
    netlist
        .lines()
        .find(|l| l.split_whitespace().next() == Some(name))
        .unwrap_or_else(|| panic!("no {name} card:\n{netlist}"))
}

fn refusal(model: &Model) -> CompileError {
    compile(model, "general-simulator").expect_err("the offset is refused")
}

#[test]
fn an_offset_is_carried_on_the_card() {
    let out = compiled(&sampled_ramp(0.1, json!(0.03)));
    assert!(
        card(&out.netlist, "zoh").contains(" ts=0.1 to=0.03 "),
        "{}",
        out.netlist
    );
    let out = compiled(&script("100u", json!("25u")));
    assert!(
        card(&out.netlist, "ctl").contains(" ts=100u to=25u "),
        "{}",
        out.netlist
    );
}

#[test]
fn a_zero_or_absent_offset_leaves_the_card_as_it_was() {
    for to in [json!(0), json!(0.0), json!(""), json!("0")] {
        let out = compiled(&sampled_ramp(0.1, to.clone()));
        assert!(
            !card(&out.netlist, "zoh").contains("to="),
            "{to}: {}",
            out.netlist
        );
    }
    // A script block without a period and without an offset is the continuous block it was.
    let out = compiled(&script("", json!(0)));
    assert!(
        !card(&out.netlist, "ctl").contains("to="),
        "{}",
        out.netlist
    );
}

#[test]
fn an_offset_on_a_variable_step_block_is_refused_in_the_engines_words() {
    let e = refusal(&script("variable", json!(1e-5)));
    assert!(
        matches!(
            e,
            CompileError::BadSampleOffset {
                rule: "variable",
                ..
            }
        ),
        "{e:?}"
    );
    assert_eq!(
        e.to_string(),
        "block 'ctl': ts=variable is exclusive with 'freq'/'to' (the block computes its own \
         schedule; there's no fixed period/offset to combine it with)"
    );
}

#[test]
fn an_offset_without_a_period_is_refused_in_the_engines_words() {
    let e = refusal(&script("", json!(1e-5)));
    assert!(
        matches!(
            e,
            CompileError::BadSampleOffset {
                rule: "no-period",
                ..
            }
        ),
        "{e:?}"
    );
    assert_eq!(
        e.to_string(),
        "block 'ctl': 'to' requires 'ts' or 'freq' (a phase offset has nothing to offset \
         without a period)"
    );
}

#[test]
fn an_offset_of_a_period_or_more_is_refused_in_the_engines_words() {
    for (ts, to) in [(0.1, json!(0.1)), (0.1, json!(0.2)), (0.1, json!(-0.01))] {
        let e = refusal(&sampled_ramp(ts, to.clone()));
        assert!(
            matches!(
                e,
                CompileError::BadSampleOffset {
                    rule: "out-of-range",
                    ..
                }
            ),
            "{to}: {e:?}"
        );
    }
    // Suffixes read as the engine reads them, and the numbers print as the engine prints them.
    let e = refusal(&script("100u", json!("200u")));
    assert_eq!(
        e.to_string(),
        "block 'ctl': 'to' (0.0002) must satisfy 0 <= to < ts (0.0001)"
    );
    compiled(&script("100u", json!("99u")));
}

#[test]
fn the_record_names_the_rule_and_says_what_to_do() {
    let d = Diagnostic::from_compile_error(&refusal(&script("100u", json!("200u"))));
    let record = serde_json::to_value(&d).unwrap();
    assert_eq!(record["code"], "bad-sample-offset");
    assert_eq!(record["fields"]["rule"], "out-of-range");
    assert_eq!(record["fields"]["period"], "100u");
    assert_eq!(
        record["hint"],
        "Set 'to' to at least 0 and less than the sample period 100u."
    );
}

fn engine() -> Option<std::ffi::OsString> {
    let found = std::env::var_os("GSIM_SIMULATOR");
    if found.is_none() {
        eprintln!("GSIM_SIMULATOR not set: the sample offset was not run through an engine");
    }
    found
}

fn run(simulator: &std::ffi::OsStr, tag: &str, netlist: &str) -> std::process::Output {
    let dir = std::env::temp_dir().join(format!("gsim-core-259-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let deck = dir.join("deck.cir");
    std::fs::write(&deck, netlist).unwrap();
    let out = std::process::Command::new(simulator)
        .arg(&deck)
        .args(["--mode", "transient", "--tfinal", "0.35", "--dt", "0.01"])
        .output()
        .expect("the engine runs");
    std::fs::remove_dir_all(&dir).ok();
    out
}

#[test]
fn the_engine_samples_at_k_t_plus_the_offset() {
    let Some(simulator) = engine() else { return };
    let out = compiled(&sampled_ramp(0.1, json!(0.03)));
    let run = run(&simulator, "ramp", &out.netlist);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    let mut lines = stdout.lines();
    let header: Vec<&str> = lines.next().unwrap().split(',').collect();
    let col = header
        .iter()
        .position(|h| *h == "zoh")
        .expect("a zoh column");
    let mut checked = 0;
    for line in lines {
        let v: Vec<f64> = line.split(',').map(|x| x.parse().unwrap()).collect();
        let t = v[0];
        // The last instant k*0.1 + 0.03 at or before t, read a step away from any edge.
        let since = (t - 0.03) / 0.1;
        if since < 0.0 || (since - since.round()).abs() < 1e-6 {
            continue;
        }
        let want = 0.1 * since.floor() + 0.03;
        assert!(
            (v[col] - want).abs() < 1e-9,
            "t = {t}: {} read, {want} sampled",
            v[col]
        );
        checked += 1;
    }
    assert!(checked > 20, "only {checked} rows checked");
}

#[test]
fn each_refusal_is_the_message_the_engine_prints() {
    let Some(simulator) = engine() else { return };
    // The card the sheet would have written, had it not been refused, run as is.
    let cases = [
        (
            script("variable", json!(1e-5)),
            "variable",
            "ts=variable to=1e-5",
        ),
        (script("", json!(1e-5)), "none", "to=1e-5"),
        (script("100u", json!("200u")), "range", "ts=100u to=200u"),
    ];
    for (model, tag, fields) in cases {
        let ours = refusal(&model).to_string();
        let ours = ours
            .strip_prefix("block 'ctl': ")
            .expect("the block is named");
        let netlist = format!(
            "* {tag}\nsrc kind=const value=1\nctl kind=cscript lib=ctl.so {fields} in=src\n.end\n"
        );
        let run = run(&simulator, tag, &netlist);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success(), "{tag}: the engine took it");
        assert!(
            stderr.contains(&format!("device 'ctl': {ours}")),
            "{tag}: ours is {ours:?}, the engine said {stderr}"
        );
    }
}
