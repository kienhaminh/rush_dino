# Repository instructions

- Before changing source, tests, documentation, doing manual runtime work, or committing, read [CODING_STANDARDS.md](CODING_STANDARDS.md).
- For schema changes, read [docs/schema.md](docs/schema.md).
- For worktrees, dependencies, build output, dead-code analysis, or changes affecting boot time, memory, or turn latency, read [docs/agents/development.md](docs/agents/development.md).
- For domain or architecture changes, use [CONTEXT.md](CONTEXT.md), [ARCHITECTURE.md](ARCHITECTURE.md), and the relevant [ADRs](docs/adr/).
- When fixing a known gap, update [docs/tech-debt.md](docs/tech-debt.md) and remove its entry when resolved.
- After completing and verifying changes, rebuild and restart the affected local development services automatically, then confirm they are healthy. The user has authorized this; do not ask again for routine restarts.
