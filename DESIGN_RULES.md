# Design rules

Judgment calls for new or redesigned UI in `crates/desktop/` (tokens, colors, shadows, gradients, bold weights, and generic button labels are enforced by `crates/desktop/clippy.toml`, `theme_tests.rs`, and `design_rules_tests.rs`).

- **Quiet grey, one blue signal:** Blue (`accent`) is a signal only, never a button face.
- **Flat tonal hierarchy:** No card borders or nested cards — separate items by `item` fill, regions by `hair`, floating layers by `shadow_float()`.
- **Copy & lists:** Sentence case everywhere, verb-first button labels, grouped lists over tables (tables are for numbers). Keep raw JSON and internal IDs out of user flows.
- **Icons & status:** No icons in rounded boxes, no Unicode/emoji icons, no decorative pills/badges/eyebrows (`Eyebrow` is for approval gates/alerts only). Pair status color with a label or icon.
- **Layout & motion:** One vertical scroll owner per region; keep dialog close controls and action footers outside the scroll body. Keep motion `< 300ms`, ease-out, no bounce, honoring Reduce Motion.
- **Delete pass:** Before finishing UI changes, cut extra borders, subtitles, badges, and icon clutter. For optional manual screenshot inspection, see `crates/desktop/examples/capture_ui.rs`.
