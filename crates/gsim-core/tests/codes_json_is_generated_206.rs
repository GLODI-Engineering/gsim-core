//! `docs/contract/codes.json` is generated from this crate's own mapping, and lists nothing else
//! (#206).
//!
//! The file used to be "the whole vocabulary across every producer", so it kept a hand copy of
//! `general-simulator`'s codes beside the ones this crate raises. That copy is why a new engine
//! code needed a second pull request here and a parity test in the editor. The owner's decision
//! on general-simulator#195 is one source of truth per program and no code listed twice: each
//! producer publishes the codes it raises, generated from its own code, and the vocabulary is
//! their union.
//!
//! So this test **is** the generator. It reads `crates/gsim-core/src/diagnostic.rs` — the one
//! mapping both bindings carry a record out of — collects every `known("<code>"` per stage,
//! renders the file, and fails when the committed bytes differ. To regenerate:
//!
//! ```text
//! GSIM_REGENERATE_CODES=1 cargo test -p gsim-core --test codes_json_is_generated_206
//! ```
//!
//! It reads the source rather than enumerating variants at run time because a variant cannot be
//! enumerated without building one of each, and the exhaustive `match` in `diagnostic.rs` is
//! already what makes a variant without a code a compile error. What this adds is the other
//! half: a code the mapping raises is a code the published file declares, and the reverse.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use gsim_core::diagnostic::{hint_templates, Stage, HINTS};
use regex::Regex;
use serde::Serialize;

/// Which functions in `diagnostic.rs` raise which stage's codes. `diagnostic.rs`'s module doc
/// tells an editor to add a new mapping function here; the last check below fails when one is
/// missing.
const MAPPERS: &[(&str, &str, &[&str])] = &[
    (
        "build",
        "crates/gsim-core/src/document (BuilderError)",
        &[
            "builder_known",
            "port_incompatible_known",
            "block_error_known",
            "subckt_error_known",
        ],
    ),
    (
        "compile",
        "crates/gsim-core/src/compile (CompileError)",
        &[
            "compile_known",
            "param_error_known",
            "promotion_error_known",
            "initial_condition_known",
        ],
    ),
];

/// Bumped by the rule in `l4-diagnostics.md`'s `schema_version` table. 2 since #206: the file
/// stopped being the whole vocabulary, so a consumer reading it as before would be wrong.
const SCHEMA_VERSION: u32 = 2;

const REGENERATE: &str = "GSIM_REGENERATE_CODES";

#[derive(Serialize)]
struct CodesFile {
    schema_version: u32,
    producer: &'static str,
    comment: Vec<&'static str>,
    stages: serde_json::Map<String, serde_json::Value>,
}

#[derive(Serialize)]
struct StageCodes {
    source: &'static str,
    codes: Vec<String>,
    /// What to do about each code: its templates from `gsim_core::diagnostic::HINTS`, read from
    /// the table itself rather than out of source text (#249). A `{name}` is a key of the
    /// record's `fields`.
    hints: std::collections::BTreeMap<String, Vec<&'static str>>,
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the crate lives two directories below the repository root")
}

/// One function's body, found by counting braces from its own opening one. Nothing in the
/// mapping functions carries an unbalanced brace inside a string literal.
fn body_of<'a>(text: &'a str, function: &str) -> Result<&'a str, String> {
    let start = text.find(&format!("fn {function}(")).ok_or_else(|| {
        format!(
            "diagnostic.rs has no function `{function}`, which MAPPERS reads codes out of. \
             Either it was renamed (update MAPPERS) or the codes now come from somewhere this \
             generator cannot see."
        )
    })?;
    let close_paren = start + text[start..].find(')').expect("a signature closes");
    let opening = close_paren
        + text[close_paren..]
            .find('{')
            .expect("a function has a body");
    let mut depth = 0usize;
    for (offset, c) in text[opening..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Ok(&text[opening..=opening + offset]);
                }
            }
            _ => {}
        }
    }
    Err(format!("diagnostic.rs: `{function}` has unbalanced braces"))
}

/// The file this crate's code implies, byte for byte.
fn generate() -> String {
    let source = std::fs::read_to_string(repo_root().join("crates/gsim-core/src/diagnostic.rs"))
        .expect("diagnostic.rs is readable");
    let raised = Regex::new(r#"known\(\s*"([a-z0-9-]+)""#).unwrap();

    let mut problems = Vec::new();
    let mut seen = BTreeSet::new();
    let mut stages = serde_json::Map::new();
    for (stage, origin, functions) in MAPPERS {
        let mut codes = BTreeSet::new();
        for function in *functions {
            match body_of(&source, function) {
                Ok(body) => codes.extend(raised.captures_iter(body).map(|c| c[1].to_string())),
                Err(problem) => problems.push(problem),
            }
        }
        // Not unique across stages: `unknown-subckt-def` is both a build and a compile code,
        // and a record carries its stage beside its code.
        seen.extend(codes.iter().cloned());
        let stage_value = match *stage {
            "build" => Stage::Build,
            "compile" => Stage::Compile,
            other => panic!("MAPPERS names stage {other}, which has no Stage"),
        };
        let mut hints = std::collections::BTreeMap::new();
        for code in &codes {
            let templates = hint_templates(stage_value, code);
            if templates.is_empty() {
                problems.push(format!(
                    "{stage} code `{code}` has no row in diagnostic.rs's HINTS. Every code says \
                     what to do about it (#249): add one."
                ));
            }
            hints.insert(code.clone(), templates.to_vec());
        }
        for (s, code, _) in HINTS {
            if *s == stage_value && !codes.contains(*code) {
                problems.push(format!(
                    "HINTS has a {stage} row for `{code}`, which nothing raises. Remove it, or \
                     raise the code."
                ));
            }
        }
        stages.insert(
            stage.to_string(),
            serde_json::to_value(StageCodes {
                source: origin,
                codes: codes.into_iter().collect(),
                hints,
            })
            .unwrap(),
        );
    }

    // A code raised from a function MAPPERS does not name would be missing from the file
    // without anything noticing, which is the silent half of the drift.
    let everywhere: BTreeSet<String> = raised
        .captures_iter(&source)
        .map(|c| c[1].to_string())
        .collect();
    for code in everywhere.difference(&seen) {
        problems.push(format!(
            "`{code}` is raised in diagnostic.rs from a function MAPPERS does not name. Add that \
             function to MAPPERS in this file, under the stage it belongs to."
        ));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));

    let file = CodesFile {
        schema_version: SCHEMA_VERSION,
        producer: "gsim-core",
        comment: vec![
            "The L4 diagnostic codes gsim-core raises, and only those. The contract is",
            "l4-diagnostics.md beside this file.",
            "",
            "Generated, never edited by hand: crates/gsim-core/tests/codes_json_is_generated_206.rs",
            "derives every code from the mapping in crates/gsim-core/src/diagnostic.rs and fails",
            "when this file differs. Regenerate with",
            "  GSIM_REGENERATE_CODES=1 cargo test -p gsim-core --test codes_json_is_generated_206",
            "",
            "Each producer publishes the codes it raises, generated from its own code; the engine's",
            "are in general-simulator's docs/contract/. The vocabulary is their union, and no code",
            "is in two files.",
            "",
            "schema_version follows the table in l4-diagnostics.md: a code added leaves it",
            "unchanged (rule 4 covers it); a code removed or respelled bumps it.",
            "",
            "Each stage's `hints` says what to do about each of its codes: the templates a",
            "record's `hint` is rendered from. A {name} is a key of the record's `fields`; an",
            "array renders as 'a', 'b', and {name|or} as 'a' or 'b'. A code with several",
            "templates covers several cases, and its record carries the one that applies.",
        ],
        stages,
    };
    let mut text = serde_json::to_string_pretty(&file).unwrap();
    text.push('\n');
    text
}

#[test]
fn the_committed_codes_json_is_the_generated_one() {
    let path = repo_root().join("docs/contract/codes.json");
    let generated = generate();
    if std::env::var_os(REGENERATE).is_some() {
        std::fs::write(&path, &generated).expect("docs/contract/codes.json is writable");
        return;
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        committed == generated,
        "docs/contract/codes.json is not what crates/gsim-core/src/diagnostic.rs raises.\n\
         Regenerate it with\n  \
         {REGENERATE}=1 cargo test -p gsim-core --test codes_json_is_generated_206\n\
         and commit the result. Never edit the file by hand, and never delete a code to make \
         this pass: a removed code is a schema_version bump.\n\n--- generated ---\n{generated}"
    );
}

/// `retired-param` has no producer today and is kept deliberately (gsim-core#185); it is in the
/// file because the variant and its mapping are. Removing the mapping would remove the code, and
/// that is a `schema_version` bump the owner decided against.
#[test]
fn the_deliberately_kept_retired_param_is_still_declared() {
    let generated: serde_json::Value = serde_json::from_str(&generate()).unwrap();
    let compile = generated["stages"]["compile"]["codes"]
        .as_array()
        .expect("compile codes are a list");
    assert!(compile.contains(&serde_json::json!("retired-param")));
}

/// This crate raises no `solve`, `usage`, `io` or `parse` code, so none of those stages is in
/// its file: listing one would be a second copy of another producer's vocabulary.
#[test]
fn only_the_stages_this_crate_raises_are_listed() {
    let generated: serde_json::Value = serde_json::from_str(&generate()).unwrap();
    let stages: Vec<&String> = generated["stages"].as_object().unwrap().keys().collect();
    assert_eq!(stages, ["build", "compile"]);
}
