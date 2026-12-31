# Design rules

Rules for every RushDino UI surface (`crates/desktop/`, `landing/`, chat widgets, and future clients). Documents, canvases, and user-authored content follow their own brief.

## System first

1. Reuse the surface's design system and tokens before writing custom styles or controls; copy an existing caller so patterns stay uniform.
2. Add missing components to the shared system first (with a doc comment, test, and gallery/example where the surface has one).
3. Fix visual issues in the shared component, never one screen; record recurring operator corrections here or as a lint.
4. Keep one consistent control size and flat button fills in what a page shows; avoid ad-hoc sizes or outlines. Buttons, fields and tabs share one small corner; only tags, dots, switches and portraits are round from end to end.

## Layout and containers

- **Containers**: A section is a heading and content on the page. Wrap in a container only as one unit (list, dialog, floating menu), never nested; separate inside with spacing, weight, or one hairline (e.g., before destructive actions). Repeat items as list rows, not tile grids; items of an icon, a title and one line may stand two abreast, unframed, as in Brain.
- **Rows**: Label and explanation left, value or action right, stable height; fills only for hover, selection, and focus. Separate navigation, groups, conversations, and task queues with spacing alone.
- **Disclosure**: Lead with identity, one-line state, summary, and main action; put lists, long text, logs, and occasional actions behind a disclosure row, hide empty parts, and keep each row and dialog to one job.
- **Scroll and alignment**: One scroll owner per region; keep close controls and action footers reachable. Left-align text; center only an empty or failed page notice.

## Visuals and motion

- **Data over decoration**: Show numbers, charts, badges, and icons only when driving a decision from real data—skip hero stats, metric tiles, and sparklines.
- **Color**: Neutral surfaces; accent for state and one primary button per view; status color beside its word. A chosen row is told by its fill alone; one-sided stripes only for quotes and status; shadows only on floating layers.
- **Icons**: App icon set for chrome, in neutral ink (a sidebar's icons too: the chosen row's fill says which is open), service logos for services (emoji for user content only); familiar glyphs (pencil, plus, chevron), text for ambiguous actions, icon tile only for a missing logo/picture.
- **Focus**: A mouse press never outlines anything: rows, cards and links are `keyboard_stop()`, switches are `toggle()`, and only the keyboard shows where it is. Text fields firm up their neutral edge; the chat box keeps the same quiet edge, and its caret says it has the keys.
- **Motion**: Animate only for feedback, state change, or spatial origin: a panel slides from its edge, a part unfolds from its row, a choice glides to the next; spinners only for noticeably slow work; respect reduced motion.

## Copy and inline separators

- **Copy**: Say each thing once (subtitles add info, never restate headings); sentence case; specific verbs; plain language (no marketing filler, internal IDs, or raw JSON in ordinary flows).
- **Separate by layout, not `·`, `•`, or `|`**: Give each UI field its own layout role or natural copy instead of joining unrelated fields in one string:
  - Title + state/priority → title left, state right (status indicator, tag, or disclosure summary).
  - Label + value → key-value row in detail lists, or `Label: value` inline.
  - Secondary facts/metrics → horizontal spacing or a short comma-separated phrase.
  - Status + reason / tooltips → plain sentences, commas, or stacked lines.
  - Parallel items → commas or tags.

## Forms and dialogs

- **In place first**: Prefer inline edits, disclosure rows, or a side panel; use dialogs for short focused tasks or confirmations.
- **Fields**: Sit on the page or dialog surface, never inside an item fill; multi-field row edits replace the list.
- **Errors and confirmations**: Mark invalid values at the field; reserve footer errors for whole-form failures. Route hard-to-undo changes through a confirmation dialog with a specific verb.
- **Asking in a chat**: Whatever waits on the person in a chat (a bot's question, a paused run, a connector's question, a request for this computer) is one choice card: the question and a few choices. Anything they would type goes through the chat box, never a form. Permissions are not asked: the boundary reviewer decides.

## States and worst-case data

- **Actionable states**: Pair empty, filtered, and error states with reason and next action (missing prerequisite, clearable filter notice, reconnect).
- **Loading vs. empty**: Before first answer, hold a skeleton for known shapes or a loading line for unknown—never an empty state. Keep data visible on refresh; show a plain state for failed/stopped services instead of an endless skeleton.
- **Worst-case data**: Verify views and capture scenes with: long Vietnamese name with diacritics, one-letter name, unbroken path/email, missing optional field, zero / one / a thousand items, huge number. Wrap names; end-truncate secondary text; middle-truncate file names/paths; never truncate numbers/dates; singularize one; omit orphaned dashes.

## Desktop (`crates/desktop/`)

The app follows Apple's Human Interface Guidelines for macOS, in a restrained way: plain surfaces, few frames, and content louder than controls. Where a rule above and the guidelines differ, the rules here win.

- **Glass**: Only what the system floats for a moment stands on glass: its own menus, a popover, and the panel of the menu bar icon. The window itself is opaque: sidebar, header rows, tabs, the chat box and tools over a page are plain surfaces, and nothing in the app imitates glass. Only the system draws it (`src/glass.rs`); what stands on it takes its colours from `popover_theme()` or `on_glass()`, which turn faces into tints, and reads the same without it: full screen, Reduce transparency, older macOS, Windows, Linux.
- **Menus**: `theme::menu` makes every menu, so on a Mac it is the system's own, glass and keys included. Give a group icons for all its lines or none, a check to what is on, an ellipsis to a line that asks more first, and `.destructive()` to one that removes; it comes last, after a separator. A menu that belongs to a right-click holds only what works there, and everything in it can be reached without the right button.
- **Floating layers**: `theme::popover` holds a few related choices or facts beside the button that opened it, one at a time, on glass on a Mac; its content takes its colors from `popover_theme()` and brings no surface. A question or a warning is a dialog in the page, asked with `in_page()`. What floats takes its shape from what it is: `floating_surface()` for a menu-like list, a hover card or a note, `sheet_surface()` for a sheet with controls, `capsule_surface()` for one row of tools. Its shadow is soft: enough to part it from the page, never a glow.
- **Long lists to choose from**: What is too long for a menu goes in a popover as `option_row()`s under `option_heading()`s, with one search over all of it and the keyboard in that field: arrow keys move the one highlight, which the pointer shares, and Return takes it. What is in use comes first, a group past a handful shows a few and offers the rest, and a choice that cannot work now says why and still can be made. The popover keeps its height while the search narrows the list.
- **Type and color**: Text is the system's own typeface (`src/fonts.rs`), never a copy shipped with the app. The accent is the one the person chose on their Mac, and ours while theirs is Multicolor (`theme::accent`), so nothing may count on a hue: what a state means takes its own color (`live`, attention, success, danger). A color of the accent keeps its label readable at every choice.
- **Names**: Write the names of what a person presses or picks (buttons, menu items, tabs, choices) and every heading the way macOS does, each main word with a capital, and end one that asks for more with an ellipsis. Field labels, checkbox labels, states, tooltips and whole sentences stay in sentence case.
- **Buttons with a menu**: A button that shows the choice in force carries `choice_mark()`; one whose menu only acts has the crate's own caret or its icon. A choice in a form is `select_button()`.
- **Fields and switches**: What a form fills in is one family with its buttons: the same tint, the same height, the same corner (`field_control()`, `search_field()`, `field_area()` for several lines), and no edge until it has focus or an error. A choice of a few is `segmented_control()`. The tabs of a page are its `.toolbar()` form: bare words with a quiet fill behind the chosen one, no track and no line under them. On and off is `toggle()`, a box to tick `checkbox()`, an amount `slider_row()`.
- **Dialogs**: Leaving is `cancel_button()` right before the action, and then the dialog has no close button. The solid main button is the only color in the footer.
- **Settings**: Rows that belong together are `grouped_rows()`: one quiet sheet, a hairline between rows, the heading above and a note below.
- **Header rows**: A page's title and its controls stand bare on the page, with no bar, capsule, edge or shadow around them (`src/theme/toolbar.rs`). An icon button shows its face only under the pointer or while it is on. The details of a whole page (a chat's bot, its group) are shown and hidden by `details_toggle()`, which ends the row and stays there either way, never by an X inside them. Group icon buttons by what they do with `toolbar_group()`, at most three groups; one that stands alone is a `header_icon_button()`; a labelled action or menu is `toolbar_button()`; the page's one main action comes last as `toolbar_primary()`. Search is `toolbar_search()` there, `search_field()` elsewhere.
- **Theme**: List exports (`rg -n "^pub (fn|const)" crates/desktop/src/theme/`), read doc comments, and add new components to `crates/desktop/src/theme/` with a test and `crates/desktop/examples/gallery/` entry.
- **Helpers & tokens**: `CONTROL_HEIGHT`, `disclosure_row()`, `reveal()`, `side_panel()`, `pick_row()`, `menu_button()`, `kv_row()`, `meta_row()`, `status_dot()`, `tag()`, `field_invalid()`, `confirm_dialog()`, `skeleton_row()`, `skeleton_text()`, `loading_line()`, `notice()`, `load_failed()`, `choice_card()`, `choice_row()`, `callout()`, `data_table()`, `sort_heading()`, `named_value()`, `share_bar()`, `keyboard_stop()`.
- **Animation**: Define all durations, easings, and springs in `crates/desktop/src/theme/animation.rs`.
- **Parts of a message**: What a bot shows in a reply (tables, charts, figures, controls, diagrams) sits open on the page, its text on the prose's edge, with no frame around it. What must read as one group (a note, a card, a choice card, code) is told by a quiet fill, `RushTheme::inset()`, and never by a line around it. A tone goes to a small sign and its word, not to the whole face; only the nodes of a diagram, which are small, take a tinted face. A control or a bar with its value on the right stays narrow enough for the two to be read together.
- **Tables**: One `data_table()` for replies, widgets and records, drawn as macOS draws its own: small, quiet column headings over a hairline, every other row on a band, numbers on the right except in the first column, and a chevron beside the heading that sorts. It fits the chat while its text still reads well; past that its columns open up and it scrolls sideways, with the cut-off side faded, a scrollbar showing, and a button at its top right that opens the whole table in a dialog (`viewable()`). The button beside it opens the table's actions menu (`menu()`) for copy formats and export, or copies directly (`copyable()`) when a table has no menu. Never squeeze text into slivers.
- **Charts**: The data is the loudest part. The value axis stands on the right, so the plot starts on the prose's edge, in about four round steps on hairlines, and always holds 0; a zero draws nothing and a negative goes below. Colors come from `series_marks()`, in order and never by turns, so a hue means a series and not a state; one series is one color. Lines carry no dots until read. The pointer anywhere over the plot reads the nearest point: a rule, and a small note beside it with every series' value. The whole chart speaks its values to assistive technology.
- **Diagrams**: Its boxes are filled, without lines around them, a group is a fainter fill behind its boxes, and a line stops short of its label. Drawn whole: when the chat is narrower, the steps move closer, then the drawing shrinks while its text still reads; past that it scrolls sideways like a table (`Sideways`). Zoom scales the text with its boxes. Whatever a bot names a step, in any language, it shows; never leave a step out.
- **Desktop specifics**: A chat message acts like a Slack message: on hover, one row of unframed icons at its top right, aligned with the sender when present, with no shared background or padding (Copy, then More when the message has tables, code, data, images or widgets); right-click opens the same menu. In the artifact Thread, reserve room beside user bubbles and below replies so hover actions never cover text. Only tinted rows pass their hover color to table controls and scroll fades. Parts of a message show no buttons of their own (only tables, data and diagrams do, small and at their top right: table actions menu or copy, source, zoom, open whole): their actions also open on right-click and from More. Nothing in a message is labelled with its kind (JSON, Flowchart, Table): the message says what it is, and only a title its bot wrote shows. Links read as links (link colour, underline on hover), never a filled row. Chat inspector puts the click target and visible verb on the trailing control. Server switching connects in the dialog first (showing attempt and error) and switches the window only once the new server answers.
- **Automated gates**: `crates/desktop/clippy.toml` and `crates/desktop/src/design_rules_tests.rs`.
