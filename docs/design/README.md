# Design references

Static pages for comparing the macOS app with the intended design. They are not shipped and need no build.

## `mock.html`

The redesigned macOS app as a clickable mock: Chat, Agents, Plans, Automations, Experiments, Project, Brain, Machine, Channels and Settings (General, Metrics, Providers, Coding Agents, API Keys, Security), each in light and dark.

```bash
open docs/design/mock.html
```

- Window size is 1180 x 780, built from the tokens in `docs/brand/tokens.json`. All data is sample data.
- The header switches theme and page state (normal, empty, loading, error). The notes under each page are in Vietnamese and list what changed and which parts are proposals rather than what the app does today.
- Deep links use the hash, for example `#screen=settings&sec=metrics&mxtab=compare&theme=dark` or `#screen=channels&copen=rel&st=empty`.
- The Brain graph loads three.js from unpkg, so that one view needs a network connection.
- Pages follow the `dev` app as of 2026-10-01 (Channels mirrors `TelegramChannelView`, Metrics mirrors `MetricsView` and the token analytics views).
- `mock-assets/` holds the agent portraits the mock shows.
