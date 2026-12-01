# Design rules

Read before creating, editing, or reviewing any UI (web or GPUI desktop). Follow these rules instead of vague adjectives (`modern`, `clean`, `sleek`).

## Never

- **No gradients, no surface glow** (soft blue focus/live halos only).
- **No glass or blur** except desktop macOS vibrancy on the `chrome` frame (header, rail, page sidebars); content and floating layers stay opaque.
- **No card borders, no resting shadows, no nested cards** — separate items by fill, regions by `hair`, floating layers by `shadowFloat`.
- **No raw colors, arbitrary values, or inline style overrides** outside token files (`web/src/styles/tokens.css`, `crates/desktop/src/theme.rs`); web inline `style` is measured geometry only.
- **No duplicate primitives or call-site restyling** — compose from `web/src/components/ui/` (layout-only `className`, `shadcn/no-restyle`, no `data-slot` overrides) or `gpui_component` / shared desktop views.
- **No two primary buttons in one view, and blue is never a button face.**
- **No bold (`700+`), no all-caps labels, no decorative eyebrows** (`Eyebrow` is for approval gates/alerts only).
- **No icons in rounded boxes, no Unicode/emoji icons, no decorative pills or badges.**
- *Exception:* the chat bot inspector follows the Home mock — its grouped boxes and close control sit on `canvas` with a 1px `hair` ring, and the Telegram row keeps its 28px `fill` icon tile.
- **No performative copy, generic `OK`/`Submit` labels, or raw JSON/IDs in user flows.**
- **No code-only UI sign-off** — never declare UI work done from reading code alone.

## Always

- **Sentence case everywhere** and verb-first button labels.
- **Semantic tokens only** and **4-pt spacing grid**; grouped lists over tables (tables are for numbers).
- **Interaction shifts fill, not opacity** (`fill` hover, `selection` active; opacity only for disabled at `45%`).
- **Pair status color with a label or icon**, and name the exact command/file before asking approval.
- **Use shared `ScrollArea` (`min-height: 0`)**, keep dialog/sheet close controls and action footers outside the scroll body, and use `NumberInput` for numeric fields.
- **Motion under `300ms`, ease-out, no bounce**, honoring `prefers-reduced-motion`.
- **Sync all four token files** whenever a token changes.
- **Visually verify the rendered UI** via live app or screenshots — web (light, dark, `390px` mobile, keyboard) and desktop (`capture_ui` screenshots or `./scripts/dev-server-desktop.sh` across light, dark, window resize, keyboard) — then run a **delete pass** (cut extra borders, shadows, subtitles, badges, icon clutter).

## Workflow

1. Check existing primitives (`web/src/components/ui/` & `web/src/components/`, or `gpui_component` & `crates/desktop/src/views/`) before adding new UI.
2. Build with semantic tokens (`tokens.css` / `theme.rs`) and layout-only overrides.
3. Run checks — web: `(cd web && bun run typecheck && bun run lint)` (`0` errors/warnings); desktop: `(cd crates/desktop && cargo check --all-targets && cargo test)`.
4. Visually inspect rendered screenshots or the live app — web (browser/screenshot: light, dark, `390px`, keyboard) or desktop (`(cd crates/desktop && cargo run --example capture_ui -- <out-dir>)` / `./scripts/dev-server-desktop.sh`: light, dark, resize, keyboard) — then finish with a delete pass.

## Read on demand

| Need | Open |
| --- | --- |
| Tokens, type scale, spacing, components, motion, brand | [DESIGN.md](DESIGN.md) |
| Runtime web tokens & Tailwind theme | [web/src/styles/tokens.css](web/src/styles/tokens.css), [web/src/styles/theme.css](web/src/styles/theme.css) |
| Approved UI primitives & shared components | [web/src/components/ui/](web/src/components/ui/), [web/src/components/](web/src/components/) |
| Lint enforcement (`@shadcn/lint`, Stylelint) | [web/eslint.config.js](web/eslint.config.js), [web/stylelint.config.mjs](web/stylelint.config.mjs) |
| Desktop (GPUI) theme, shell, views & screenshot harness | [crates/desktop/src/theme.rs](crates/desktop/src/theme.rs), [crates/desktop/src/shell/](crates/desktop/src/shell/), [crates/desktop/src/views/](crates/desktop/src/views/), [crates/desktop/examples/capture_ui.rs](crates/desktop/examples/capture_ui.rs) |
