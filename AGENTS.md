# Repository instructions

- Priority: the web app (`web/`) and local server (`crates/`). The macOS app (`macos/`) waits until the web is stable; touch it or run its checks only when the task names it.
- Before changing source, tests, documentation, doing manual runtime work, or committing, read [CODING_STANDARDS.md](CODING_STANDARDS.md).
- For schema changes, read [docs/schema.md](docs/schema.md).
- For worktrees, dependencies, build output, dead-code analysis, or changes affecting boot time, memory, or turn latency, read [docs/agents/development.md](docs/agents/development.md).
- For domain or architecture changes, use [GLOSSARY.md](GLOSSARY.md), [ARCHITECTURE.md](ARCHITECTURE.md), and the relevant [ADRs](docs/adr/).
- When fixing a known gap, update [docs/tech-debt.md](docs/tech-debt.md) and remove its entry when resolved.
- Before finishing a task, sync the docs with what you changed, in the same commit:
  - A new or changed decision updates its section in the matching `docs/adr/<area>.md` (new decisions take the next ADR number).
  - A new, renamed or removed domain term updates [GLOSSARY.md](GLOSSARY.md); drop "(planned)" once a term is built.
  - A boundary, rule or direction change updates [ARCHITECTURE.md](ARCHITECTURE.md); a changed setup command updates the README that documents it.
  - A gap you ship on purpose gets a line in [docs/tech-debt.md](docs/tech-debt.md).
  - Delete any doc text your change made false. Do not add docs that restate code.
- After completing and verifying changes, rebuild and restart the affected local development services automatically, then confirm they are healthy. The user has authorized this; do not ask again for routine restarts.
