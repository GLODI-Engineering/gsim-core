# Skills

A skill is a step-by-step procedure written so that **any** model follows it the same way. The
rules in [`../../AGENTS.md`](../../AGENTS.md) say *what* must hold; a skill says *how* a particular
job is done.

Before starting a task, look for its skill here and follow it.

| Skill | Use it when |
|---|---|
| [`write-documentation`](write-documentation/SKILL.md) | Writing or changing any prose that claims something about this code - an architecture page, a module header, a README, a contract, a decision record - and **whenever code is deleted or renamed**. |
| [`write-a-gate`](write-a-gate/SKILL.md) | Adding, changing or relying on a gate - a test, a CI job, a check script, a hook - writing a list by hand, or copying a file in from another repository. |
| [`add-a-capability`](add-a-capability/SKILL.md) | **Every** change that adds, fixes or renames a component, a parameter, an option, a flag, a setting, a message or a user-visible behaviour: which documents describe it, which generators to rerun, which gates prove it. |
| [`navigate-the-stack`](navigate-the-stack/SKILL.md) | Finding where a capability lives across the seven repositories: catalogue, card, parse, solve, editor, by file and symbol. |
| [`generate-a-reference-page`](generate-a-reference-page/SKILL.md) | A document restates a list the code already holds (flags, kinds, settings, codes, counts, versions), or a generator exists without a drift gate. |
| [`audit-documentation`](audit-documentation/SKILL.md) | Auditing one repository's documentation, the same way every time, as a dated record. |

Skills are model-neutral by rule: no skill names a particular assistant, and none depends on a
feature only one of them has.

## Shared with every repository

Every skill above, and the scripts that hold them (`check-anchored-statements.sh`,
`check-advertised-gates-tracked.sh`, `check-skill-copies.sh`), are written here and copied byte
for byte into every repository of the project (owner's decisions on gsim-core#158 and #170, and on
#247 for the four documentation skills). The shared skill files are:

<!-- shared-skills: the list scripts/check-skills-listed.sh reads -->
- `.agents/skills/write-documentation/SKILL.md`
- `.agents/skills/write-a-gate/SKILL.md`
- `.agents/skills/add-a-capability/SKILL.md`
- `.agents/skills/navigate-the-stack/SKILL.md`
- `.agents/skills/generate-a-reference-page/SKILL.md`
- `.agents/skills/audit-documentation/SKILL.md`
<!-- /shared-skills -->

A repository picks them up by copying each file to the same path and adding the path to its own
`.agents/skills/COPIED_FROM_GSIM_CORE`. Each
copying repository lists what it carries in `.agents/skills/COPIED_FROM_GSIM_CORE`, and its CI
runs `check-skill-copies.sh`, which fails when a copy differs from `gsim-core`'s default branch. So
a change to any of them is made here first. `scripts/test-check-skill-copies.sh` is how this
repository sees that check fail.
