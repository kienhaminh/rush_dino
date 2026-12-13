# Desktop design

These conventions apply to RushDino controls in `crates/desktop/`. Choose the composition, imagery and interaction that best fit the task. Documents, canvases and other user-created content follow their own brief.

- Use the shared theme. Indigo `accent` signals state or focus and fills the one primary button per view. Other buttons use neutral surfaces: tonal secondary, ghost for Cancel. Separate items with `item` fill, regions with `hair` and floating layers with `shadow_float()`. Avoid nested cards.
- Put fields on the page or dialog surface. An `item` group holds list rows, never a multi-field form: a form that edits a row takes the list's place. Editing one value inside its row is fine.
- Use `work_panel()` for the main canvas and `shadow_panel()` for the collapsed layout. Apply `page_content_padding()` once at each outside edge, below any fixed toolbar. Leave the bottom inset after the last item.
- Use `page_title()` for standalone titles, `toolbar_title()` for compact titles and `section_heading()` for groups. Use sentence case and specific verbs for actions. Keep internal IDs and raw JSON out of ordinary flows.
- Prefer recognizable icons for common actions and official logos for services. Give icon-only controls a tooltip and keep text for ambiguous actions and states. Pair color with a label or icon for status. Reserve `Eyebrow` for alerts and approval gates.
- Give each region one scroll owner. Keep close controls and action footers reachable. Honor Reduce Motion and keep routine transitions under 300 ms with ease-out.

See `crates/desktop/clippy.toml`, `theme_tests.rs` and `design_rules_tests.rs` for enforced checks. The `capture_ui` example provides screenshots for visual review.
