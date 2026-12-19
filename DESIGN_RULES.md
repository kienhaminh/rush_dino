# Desktop design rules

How to use the components mapped in [DESIGN.md](DESIGN.md), for RushDino's own controls in `crates/desktop/`. Documents, canvases and other user content follow their own brief. `design_rules_tests.rs`, `theme_tests.rs` and `crates/desktop/clippy.toml` enforce the checkable rules.

## System

- Change a look in the theme (a helper or token, with a test), never in one view. Views take sizes, colours, corners, text and icon sizes from the theme, and theme controls keep their size.
- Indigo `accent` marks state and focus, and fills the one primary button per view. Everything else is neutral.

## Controls

- One size: every button, icon button, field, select and segmented control is `CONTROL_HEIGHT` 28 px with `RADIUS_SM` corners. Button labels are 12 px, text in fields 13 px. Only `icon_button_xs()`, a 20 px frameless icon inside text or a dense tree, is smaller.

| Kind | Helper | Use |
|---|---|---|
| Primary | `primary_button()` | The one main action of a view, form or dialog |
| Secondary | `secondary_button()`, `retry_button()` | Other actions; "Try again" after a failure |
| Ghost | `ghost_button()` | Cancel, always; quiet actions |
| Destructive | `destructive_button()` | Solid red: confirms a removal or lost work |
| Removal | `removal_button()` | Tinted red: offers a removal inside a row |
| Icon | `icon_button()`, `action_icon()` | Same height, square, with a tooltip |

- Buttons are flat. Hover and pressed fills differ; disabled keeps its face at `DISABLED_OPACITY`. Labels reach 4.5:1 and the focus edge 3:1 in both themes.
- Icons: recognizable glyphs for common actions, official logos for services, a pencil to edit, a down chevron for a choice, a plus to create. Keep text for ambiguous actions and states.

## Layout

- Group with spacing first. Add `hair` only where a divider clarifies a group, for example before a destructive action. One surface per level: no nested cards. Floating layers use `floating_surface()`.
- Pages: `work_panel()` for the main canvas and `page_content_padding()` once at each outer edge, below any fixed toolbar. Each region has one scroll owner; close controls and action footers stay reachable.
- Titles: `page_title()`, `toolbar_title()`, `section_heading()`, `detail_heading()`. Sentence case, specific verbs, no internal IDs or raw JSON in ordinary flows.
- Rows put the label and explanation on the left, the value or action on the right, and keep a stable height. Fills mark only hover, selection and focus. `sidebar_row()` is for destinations, muted until hovered or selected. Navigation, groups, conversations and task queues have no row dividers; `detail_list()` is only for substantial settings and multi-line records. In the chat inspector the trailing control holds the click target and a visible verb.
- Disclose progressively: lead with what it is, its state in one line, a short summary and the main action. Lists, long text, logs and occasional actions go behind a `disclosure_row()` that names the part and sums it up on the right. Hide empty parts. Each card, row and dialog does one job.

## Forms and dialogs

- Labels sit above fields (`form_field()`), and fields sit on the page or dialog surface. A multi-field form that edits a row takes the list's place; one value edited in its row goes under the row's name with `row_body()`.
- Inside a form: `select_button()` for a dropdown, `choice_grid()` for a grid of picks, `command_field()` for a command to copy.
- An invalid value gets `field_invalid()` and an `error_line()` beside the field. A footer error is only for a failure of the whole form.
- Dialogs: `dialog_frame()` at 360, 440 or 560 px, `dialog_title()`, and a `dialog_footer()` with a `ghost_button()` Cancel before the action. Return never closes a dialog; a form dialog saves on Return through `on_ok`. A change that is hard to undo goes through `confirm_dialog()` with a specific verb.

## States

- `loading_line()` while loading; `notice()` for an empty or failed page; `section_error()` for a failed part; `retry_button()` to try again; `plain_reason()` for the cause.
- `status_dot()` with a `DotTone` shows status; amber `Attention` means the operator is needed. Pair colour with a label or icon. A short label beside a name is a `tag()`. `TYPE_EYEBROW` is only for alerts and approval gates.
- Put the next action beside its reason: a missing prerequisite in the empty workspace, one clearable notice for a filtered-out board, one reconnect action for a dropped server.

## Type, icons, corners, motion

- Text: `type_size()` (11/14, 12/16, 13/18, 14/20, 15/20, 20/26, 24/30), or `prose_size()` for paragraphs read as text.
- Icons: `ICON_SM` 12 beside a secondary line, `ICON_MD` 14 in buttons and rows, `ICON_LG` 16 in navigation, `ICON_TILE` only in place of a logo or picture.
- Corners: `RADIUS_SM` controls and tags, `RADIUS_MD` rows and menu items, `RADIUS_LG` lists, panels and dialogs, `RADIUS_PILL` pills, `RADIUS_MARK` data marks.
- Motion honours Reduce Motion (`motion_allowed()`); routine transitions stay under 300 ms with ease-out.
