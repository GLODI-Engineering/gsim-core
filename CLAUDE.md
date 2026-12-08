# Claude Code project notes

Read [`AGENTS.md`](AGENTS.md) first. There is no pre-commit hook installed yet in this
freshly-scaffolded repo — run the gates in `AGENTS.md` manually until that is set up.

Skills live in [`.agents/skills/`](.agents/skills/README.md) and are model-neutral — they are not
written for one assistant. Before starting a task, look for its skill and follow it. Any
documentation work, and **every deletion or rename**, follows
[`write-documentation`](.agents/skills/write-documentation/SKILL.md).
