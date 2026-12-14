# Desktop design

These conventions apply to RushDino controls in `crates/desktop/`. Choose the composition, imagery and interaction that best fit the task. Documents, canvases and other user-created content follow their own brief.

- Use the shared theme. Indigo `accent` signals state or focus and fills the one primary button per view. Other buttons use neutral surfaces: tonal secondary, ghost for Cancel. Separate items with `item` fill, regions with `hair` and floating layers with `shadow_float()`. Avoid nested cards.
- Put fields on the page or dialog surface. An `item` group holds list rows, never a multi-field form: a form that edits a row takes the list's place. Editing one value inside its row is fine.
- Build lists with `grouped_list()`: `item` fill, `lg` corners, hair dividers, 16px row inset. A box holding one row of its own uses `list_surface()`. Side panels and Brain use the same list.
- Build every dialog with `dialog_frame()`: centred, 360, 440 or 560 px wide, `dialog_title()` and a `dialog_footer()` with ghost Cancel before the action. Confirm a change that is hard to undo with `confirm_dialog()`: a specific verb, and only its button confirms.
- Put labels above fields with `form_field()`. A dropdown inside a form is `select_button()`, as tall as the fields beside it; a field beside `sm` buttons is `field_control_sm()`. Mark the field that stopped a save with `field_invalid()` and say why in an `error_line()`.
- Show states with the theme: `loading_line()`, `notice()` for an empty or failed page, `section_error()` for a failed part, `retry_button()` ("Try again") and `plain_reason()` for what went wrong. Show status with `status_dot()` and a `DotTone`; amber `Attention` means the operator is needed.
- Use `work_panel()` for the main canvas and `shadow_panel()` for the collapsed layout. Apply `page_content_padding()` once at each outside edge, below any fixed toolbar. Leave the bottom inset after the last item.
- Use `page_title()` for standalone titles, `toolbar_title()` for compact titles and `section_heading()` for groups. Use sentence case and specific verbs for actions. Keep internal IDs and raw JSON out of ordinary flows.
- Prefer recognizable icons for common actions and official logos for services. Give icon-only controls a tooltip and keep text for ambiguous actions and states. Pair color with a label or icon for status. Reserve `Eyebrow` for alerts and approval gates.
- Give each region one scroll owner. Keep close controls and action footers reachable. Honor Reduce Motion and keep routine transitions under 300 ms with ease-out.

See `crates/desktop/clippy.toml`, `theme_tests.rs` and `design_rules_tests.rs` for enforced checks. The `capture_ui` example provides screenshots for visual review.
