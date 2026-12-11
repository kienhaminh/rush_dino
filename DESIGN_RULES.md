# Design rules

Judgment calls for new or redesigned UI in `crates/desktop/` (tokens, colors, shadows, gradients, bold weights, and generic button labels are enforced by `crates/desktop/clippy.toml`, `theme_tests.rs`, and `design_rules_tests.rs`).

- **Quiet grey, one blue signal:** Blue (`accent`) is a signal only, never a button face.
- **Flat tonal hierarchy:** No card borders or nested cards — separate items by `item` fill, regions by `hair`, floating layers by `shadow_float()`.
- Use `work_panel()` for the main canvas. The collapsed layout follows the notch with the same `shadow_panel()` elevation. Apply `page_content_padding()` once at each outside edge of the content, measuring from below a fixed toolbar. Scrolling pages carry the bottom inset after the last item.
- Match titles by role. Use `page_title()` for a standalone title (20 px type, 26 px line height), `toolbar_title()` for a compact window title (15/20), and `section_heading()` for a content group (13/18). Each uses medium weight.
- **Copy & lists:** Sentence case everywhere, verb-first button labels, grouped lists over tables (tables are for numbers). Keep raw JSON and internal IDs out of user flows.
- **Icons & status:** No icons in rounded boxes, no Unicode/emoji icons, no decorative pills/badges/eyebrows (`Eyebrow` is for approval gates/alerts only). Pair status color with a label or icon.
- **Layout & motion:** One vertical scroll owner per region; keep dialog close controls and action footers outside the scroll body. Keep motion `< 300ms`, ease-out, no bounce, honoring Reduce Motion.
- **Delete pass:** Before finishing UI changes, cut extra borders, subtitles, badges, and icon clutter. For optional manual screenshot inspection, see `crates/desktop/examples/capture_ui.rs`.
