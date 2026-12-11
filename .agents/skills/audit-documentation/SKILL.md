---
name: audit-documentation
description: Audit one repository's documentation the same way every time. Covers the inventory, the audience, three newcomer tasks, at least ten claims verified against code with file:line, what is missing, stale, duplicated, generated or gated, and the generator opportunities, written as a dated record. Use for the periodic audit of any of the seven repositories, and before planning documentation work on one.
---

# Audit a repository's documentation

This file is written once, in `gsim-core`, and copied byte for byte into every repository of the
project. Change it in `gsim-core` first.

An audit is a **record**. It says what was true on a date, against one commit, and it is never
edited afterwards. The next audit is a new file, and comparing the two measures progress. The first
set was written on 2026-12-11.

## Step 0: read only, from the default branch

- Run `git fetch` in the checkout, then read `origin/<default branch>`. That is `master` for
  gsim-core, gsim-tools and spice-lsp, and `main` for the others
  ([`navigate-the-stack`](../navigate-the-stack/SKILL.md) lists them). Check it with
  `git symbolic-ref refs/remotes/origin/HEAD`.
- Read files with `git show origin/HEAD:<path>` and search with `git grep <pattern> origin/HEAD`.
  If you need a tree on disk, extract a snapshot outside the repository:
  `git archive origin/HEAD | tar -x -C <scratch>/<repo>`.
  No branches, commits or edits in the audited repository.
- Write down the commit hash and date first. Every finding is against it.

## Step 1: the inventory

List every document, in one table: doc, kind (statement / record / how-to / reference / spec /
agent rules), audience, generated or hand-written, size. Cover:
- READMEs (including a package's README that becomes a registry page: crates.io, PyPI, the
  Marketplace);
- `docs/`, books, articles, specs, decisions, journals, gotchas, CHANGELOG;
- examples;
- generated API docs (rustdoc, TypeDoc, Sphinx) and how rich the doc comments are;
- user-facing data that is shown verbatim (gsim-core's catalogue `doc` strings and `unit`s);
- agent files.

Say where it is published, and check that the site answers.

## Step 2: audience and navigation

- For each document: who is it for? Note where a user-facing page is written in a contributor's
  voice (Rust symbols, source paths as evidence).
- Walk through **three concrete newcomer tasks** this repository's users have. Write where they
  would look, what they would find, and whether they succeed.

## Step 3: verify at least ten claims against the code

- Pick claims a reader would **act on**: a command, a flag, a default, a component or kind name, a
  message text, a file path, a count, a version, a link.
- For each, open the code and find the line that makes it true or false. Run it if that is cheap
  and safe (`--help`, a generator in the snapshot, an HTTP check of a link). Never install anything
  globally, and put a time limit on every command.
- Record each claim in a table: claim with doc:line, evidence with file:line, and a verdict
  (verified / wrong / stale / unverifiable). "Stale" means it was true once; "wrong" means it is
  false now in a way that misleads. Give the totals.
- Check every cross-repository link against the target's default branch.

## Step 4: findings

- **Missing:** what a user needs that no document gives.
- **Out of date:** list them with file:line.
- **Duplicated:** the same content in two places, and which copy is the truth.
- **Generated versus hand-written,** and **which gates already guard documents.** Name the CI job
  or script.

## Step 5: generator opportunities and verdict

- For each hand-kept list, name the source of truth (file and symbol) it could be generated from
  ([`generate-a-reference-page`](../generate-a-reference-page/SKILL.md)).
- End with a one-paragraph verdict.

## Rules for the record

- File it as a dated record, `audit-<YYYY-MM-DD>.md`. Where it goes is in the last section.
- Real LaTeX for mathematics (`$...$`, `$$...$$`). No competitor tool names: say "SPICE" for the
  standard netlist language, and in a quote replace another tool's name with "[a SPICE tool]". No
  private repository named or cited, and no assistant or vendor names.
- Do not fix as you go and do not file issues from the audit itself. Recommendations go in a
  separate, ranked file, each naming the repository, the files and the effort; once approved, each
  becomes an issue in its repository (the development cycle in `AGENTS.md`).

## Documentation lab (only where it exists)

Some machines keep a local documentation lab beside the checkouts: a working folder, not a
repository on GitHub. When it is present, the audit lives there:

- the record is `repos/<repo>/notes/audit-<YYYY-MM-DD>.md`; the 2026-12-11 set is the baseline;
- cross-repository findings go to its `notes/`, and behaviour gaps to its `notes/gaps.md`;
- recommendations go to its `notes/audit-recommendations-<YYYY-MM-DD>.md`.

Without the lab, write the record as a dated entry in the audited repository's `docs/journal/`
through an ordinary pull request after the audit is finished, so the audit itself stays read-only.
