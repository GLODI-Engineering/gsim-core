# Skills

A skill is a step-by-step procedure written so that **any** model follows it the same way. The
rules in [`../../AGENTS.md`](../../AGENTS.md) say *what* must hold; a skill says *how* a particular
job is done.

Before starting a task, look for its skill here and follow it.

| Skill | Use it when |
|---|---|
| [`write-documentation`](write-documentation/SKILL.md) | Writing or changing any prose that claims something about this code - an architecture page, a module header, a README, a contract, a decision record - and **whenever code is deleted or renamed**. |
| [`write-a-gate`](write-a-gate/SKILL.md) | Adding, changing or relying on a gate - a test, a CI job, a check script, a hook - writing a list by hand, or copying a file in from another repository. |

Skills are model-neutral by rule: no skill names a particular assistant, and none depends on a
feature only one of them has.

## Shared with every repository

Both skills above, and the scripts that hold them (`check-anchored-statements.sh`,
`check-advertised-gates-tracked.sh`, `check-skill-copies.sh`), are written here and copied byte
for byte into every repository of the project (owner's decision on gsim-core#158 and #170). Each
copying repository lists what it carries in `.agents/skills/COPIED_FROM_GSIM_CORE`, and its CI
runs `check-skill-copies.sh`, which fails when a copy differs from `gsim-core`'s default branch. So
a change to any of them is made here first. `scripts/test-check-skill-copies.sh` is how this
repository sees that check fail.
