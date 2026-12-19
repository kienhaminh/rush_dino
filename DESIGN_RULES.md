# Desktop design

These conventions apply to RushDino controls in `crates/desktop/`. Choose the composition, imagery and interaction that best fit the task. Documents, canvases and other user-created content follow their own brief.

- Use the shared theme. Indigo `accent` signals state or focus and fills the one primary button per view. Other buttons use neutral surfaces: raised secondary, ghost for Cancel. Use spacing first. Where a divider clarifies grouping, use `hair`. Use `shadow_float()` for floating layers. Avoid nested cards. The shared float uses the two drops of gpui-component's dialog with a 1px ring (black 6% light, white 7% dark). Dialogs already paint those animated drops. Apply only the ring color in `dialog_surface()`. Check both paths when updating gpui-component.
- Every control comes in one size (see "Sizes" below). Primary is indigo, one per view. Secondary is the flat `tonal` tint with no edge or shadow; buttons stay flat. Ghost is for Cancel and quiet actions. Destructive is tinted red inside a row and solid red with a white label when it confirms a removal. A disabled button keeps its resting face at `DISABLED_OPACITY`. Hover and pressed fills must differ. Keep label contrast at least 4.5:1 for enabled controls and the indigo focus edge at least 3:1 against its background in both themes.
- Put fields on the page or dialog surface. A multi-field form that edits a row takes the list's place. Editing one value inside its row is fine: it sits under the row's name with `row_body()`, never in a row of its own.
- Disclose progressively. Lead with what most people need to decide and act: what it is, its state in one line, a short summary (for a change: what it does and how big it is), and the main action. Put lists, long text, logs and occasional actions (a review form, advanced options) behind a `disclosure_row()` that names the part and sums it up on the right ("Checks  1 of 3 failing"); open it in place at `DISCLOSURE_INSET`. Hide a part that is empty. Give each card, row and dialog one job: never pack every fact into one unit, and move a choice that belongs to an action (how to merge) into that action's confirmation.
- Use `detail_heading()` for sections. Reserve `detail_list()` for substantial settings and multi-line records that benefit from a fine rule between entries. Use spacing for compact inspector metadata, member lists and search results. Align the label and optional explanation on the left and the current value or action on the right. Use a pencil for editing, a down chevron for choices and a plus for creation. In the chat inspector, keep row labels and descriptions static. Put the click target and hover and pressed fills on the trailing control. Pair each row action icon with a visible verb in a compact `secondary_button()`.
- Use `sidebar_row()` for destinations in the app and Settings. Keep labels muted until hovered or selected. Keep navigation, groups, conversations and task queues free of row dividers. Use spacing and rounded hover and selection fills. Group compact choices, search results, layers and menu commands with spacing. Add a separator only at a meaningful group boundary, for example before a destructive action. Keep the row height stable and reserve fills for hover, selection and focus. Keep the shadow on the floating surface.
- Build every dialog with `dialog_frame()`: centred, 360, 440 or 560 px wide, `dialog_title()` and a `dialog_footer()` with `ghost_button()` Cancel before the action. Return never closes a dialog; a form dialog saves on Return through `on_ok`. Confirm a change that is hard to undo with `confirm_dialog()`: a specific verb, and only its button confirms.
- Put labels above fields with `form_field()`. A dropdown inside a form is `select_button()`, as tall as the fields beside it. Mark the field that stopped a save with `field_invalid()` and say why in an `error_line()` next to the field. Reserve footer errors for failures that affect the whole form. A grid of picks (shapes, colours) is `choice_grid()`: equal columns across the field's full width. A command to copy and run in a terminal is `command_field()`.
- Show states with the theme: `loading_line()`, `notice()` for an empty or failed page, `section_error()` for a failed part, `retry_button()` ("Try again") and `plain_reason()` for what went wrong. Show status with `status_dot()` and a `DotTone`; amber `Attention` means the operator is needed.
- Use `work_panel()` for the main canvas and `shadow_panel()` for the collapsed layout. Apply `page_content_padding()` once at each outside edge, below any fixed toolbar. Leave the bottom inset after the last item.
- Use `page_title()` for standalone titles, `toolbar_title()` for compact titles and `section_heading()` for groups. Use sentence case and specific verbs for actions. Keep internal IDs and raw JSON out of ordinary flows.
- Set text with `type_size()` (labels, titles, rows: 11/14, 12/16, 13/18, 14/20, 15/20, 20/26, 24/30) or `prose_size()` for paragraphs read as text (1.5 lines). Size icons `ICON_SM` 12 beside a secondary line, `ICON_MD` 14 in buttons and rows, `ICON_LG` 16 in navigation; `ICON_TILE` only stands in for a logo or picture. Controls and tags use `RADIUS_SM` 6, rows and menus `RADIUS_MD` 10, lists, panels and dialogs `RADIUS_LG` 14, pills `RADIUS_PILL`, data marks `RADIUS_MARK`. A short label beside a name is `tag()`. Theme controls keep their size.
- Prefer recognizable icons for common actions and official logos for services. Give icon-only controls a tooltip and keep text for ambiguous actions and states. Pair color with a label or icon for status. Reserve `Eyebrow` for alerts and approval gates.
- Place the next action alongside its reason. Show a missing prerequisite in the empty workspace, one clearable notice for a filtered-out board and one reconnect action for the interrupted server. Offer new connection methods separately. Give each region one scroll owner. Keep close controls and action footers reachable. Honor Reduce Motion and keep routine transitions under 300 ms with ease-out.

## Sizes

Every button, icon button, field, select and segmented control is one size: `CONTROL_HEIGHT` 28 px and `RADIUS_SM` 6 corners. Button and segment labels are 12 px with a 10 px side inset; text inside fields and selects is 13 px. A dialog footer, a toolbar, a list row and a chat card use the same size, so nothing in a row is taller than its neighbour and nobody picks a size.

| Kind | Helper | Use |
|---|---|---|
| Primary | `primary_button` | The one main action of a view, form or dialog |
| Secondary | `secondary_button`, `retry_button` | Other actions; "Try again" after a failure |
| Ghost | `ghost_button` | Cancel (always) and quiet actions |
| Destructive | `destructive_button` | Solid red: confirms a removal or anything that loses work, usually in `confirm_dialog()` |
| Removal | `removal_button` | Tinted red: offers a removal inside a row |
| Icon | `icon_button`, `action_icon` | A square of the same height, with a tooltip |
| Fields | `field_control`, `select_button`, `segmented`, `command_field` | As tall as the buttons beside them; `field_area` grows with its text |

The only exception is `icon_button_xs`: a 20 px frameless icon inside a line of text or a dense tree (a disclosure chevron, a message's hover tools, a chip's dismiss), never beside labelled buttons. `design_rules_tests.rs` checks that Cancel is a ghost, that no view resizes a theme control, and that a dialog footer holds no `removal_button` or `icon_button_xs`. The gallery's Sizes page shows the size in place.

See `crates/desktop/clippy.toml`, `theme_tests.rs` and `design_rules_tests.rs` for enforced checks. The `capture_ui` example provides screenshots for visual review.


## Review components

From `crates/desktop/`, run `cargo run --example component_gallery` to interact with the shared controls. Switch Light and Dark in the header, tab through fields, hold buttons down and try menus and confirmations. The preview runs independently of the desktop session.

Run `cargo run --features visual-snapshot --example capture_ui -- /tmp/rushdino-review` for native screenshots and a side-by-side `gallery.html`. Append `gallery` to capture just the controls. Use a separate output directory for each filtered run, since the page indexes only that run. Open the HTML file locally and keep the PNG files alongside it. Verify the pictured state when a layout moves a simulated click target.
