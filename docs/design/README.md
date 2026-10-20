# Design references

Unshipped static references for comparing the macOS app with its intended design; no build required. Apply the [brand rules](../brand/BRAND.md); use the [asset reference](../brand/app-icon.md) when changing mascot or icon assets.

## `mock.html`

A clickable light/dark mock of Chat, Agents, Workflows, Automations, Experiments, Project, Brain, Machine, Channels, Settings (General, Metrics, Providers, Coding Agents, API Keys, Security) and the web-only UI kit (`#screen=uikit`).

```bash
open docs/design/mock.html
```

- 1180 × 780 window using `docs/brand/tokens.json`; all data is sample data.
- Header controls select theme and state (normal, empty, loading, error). Vietnamese notes below each page list changes and distinguish proposals from current app behavior.
- Deep links use the hash, for example `#screen=settings&sec=metrics&mxtab=compare&theme=dark` or `#screen=channels&copen=rel&st=empty`.
- Brain loads three.js from unpkg and needs a network connection.
- Pages follow the `dev` app as of 2026-10-01 (Channels mirrors `TelegramChannelView`, Metrics mirrors `MetricsView` and the token analytics views).
- Agent portraits live in `mock-assets/`.

## `dino-preview.html`

Plays the six Lottie fixtures in `crates/common/templates/avatars/`: a card per dino with Working / Idle switch, 44 px list rows, size/speed controls and light/dark modes. The browser uses lottie-web 5.13.0; macOS plays the same files with lottie-ios.

```bash
open docs/design/dino-preview.html
python3 docs/design/dino-preview-assets/build-data.py   # after editing a fixture
```
