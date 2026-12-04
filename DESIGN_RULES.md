# Design rules

Read before creating, editing, or reviewing any UI (the GPUI desktop app). Follow these rules instead of vague adjectives (`modern`, `clean`, `sleek`).

## Never

- **No gradients, no surface glow** (soft blue focus/live halos only). *Exception:* the chat's floating header fades `canvas` to transparent behind it so messages soften as they scroll under.
- **No glass or blur** except desktop macOS vibrancy on the `chrome` frame (rail, page sidebars); content and floating layers stay opaque. *Exception:* the chat's floating bot pill is frosted: a slightly see-through `surface` with a `hair` ring and the control shadow (GPUI has no backdrop blur).
- **No card borders, no resting shadows, no nested cards** — separate items by fill, regions by `hair`, floating layers by `shadowFloat`.
- **No raw colors or arbitrary values** outside the token file (`crates/desktop/src/theme.rs`).
- **No duplicate primitives or call-site restyling** — compose from `gpui_component` and the shared views in `crates/desktop/src/views/`.
- **No two primary buttons in one view, and blue is never a button face.**
- **No bold (`700+`), no all-caps labels, no decorative eyebrows** (`Eyebrow` is for approval gates/alerts only).
- **No icons in rounded boxes, no Unicode/emoji icons, no decorative pills or badges.**
- *Exception:* the chat bot inspector follows the Home mock — its grouped boxes and close control sit on `canvas` with a 1px `hair` ring, and the Telegram row keeps its 28px `fill` icon tile. The Channels page follows its mock the same way: its side panel uses those grouped boxes, its list keeps the 36px `hair`-ringed kind avatars, and its "Started from this chat" rows keep a 32px `canvas` icon tile and a `canvas` status chip.
- **No performative copy, generic `OK`/`Submit` labels, or raw JSON/IDs in user flows.**
- **No code-only UI sign-off** — never declare UI work done from reading code alone.

## Always

- **Sentence case everywhere** and verb-first button labels.
- **Semantic tokens only** and **4-pt spacing grid**; grouped lists over tables (tables are for numbers).
- **Interaction shifts fill, not opacity** (`fill` hover, `selection` active; opacity only for disabled at `45%`).
- **Pair status color with a label or icon**, and name the exact command/file before asking approval.
- **One scroll owner per region**; keep dialog close controls and action footers outside the scroll body.
- **Motion under `300ms`, ease-out, no bounce**, honoring Reduce Motion.
- **Change tokens only in `theme.rs`** (and the Design System artifact).
- **Visually verify the rendered UI** via the live app or screenshots (`capture_ui` screenshots or `./scripts/dev-server-desktop.sh` across light, dark, window resize, keyboard) — then run a **delete pass** (cut extra borders, shadows, subtitles, badges, icon clutter).

## Workflow

1. Check existing primitives (`gpui_component` & `crates/desktop/src/views/`) before adding new UI.
2. Build with semantic tokens (`theme.rs`) and layout-only overrides.
3. Run checks: `(cd crates/desktop && cargo clippy --all-targets -- -D warnings && cargo test)`.
4. Visually inspect rendered screenshots or the live app (`(cd crates/desktop && cargo run --example capture_ui -- <out-dir>)` / `./scripts/dev-server-desktop.sh`: light, dark, resize, keyboard), then finish with a delete pass.

## Read on demand

| Need | Open |
| --- | --- |
| Tokens, type scale, spacing, components, motion, brand | [DESIGN.md](DESIGN.md) |
| Theme, shell, approved primitives & shared views, screenshot harness | [crates/desktop/src/theme.rs](crates/desktop/src/theme.rs), [crates/desktop/src/shell/](crates/desktop/src/shell/), [crates/desktop/src/views/](crates/desktop/src/views/), [crates/desktop/examples/capture_ui.rs](crates/desktop/examples/capture_ui.rs) |
