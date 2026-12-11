# Claude Code project notes

Read [`AGENTS.md`](AGENTS.md) first. There is no pre-commit hook installed: run
`./scripts/gates.sh` before pushing. It is the same gate CI runs.

Skills live in [`.agents/skills/`](.agents/skills/README.md) and are model-neutral — they are not
written for one assistant. Before starting a task, look for its skill and follow it. Any
documentation work, and **every deletion or rename**, follows
[`write-documentation`](.agents/skills/write-documentation/SKILL.md); every gate and every copied
file follows [`write-a-gate`](.agents/skills/write-a-gate/SKILL.md).
