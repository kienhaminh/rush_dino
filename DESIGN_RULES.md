# Desktop design rules

Rules for RushDino's own controls in `crates/desktop/`. Documents, canvases and other user content follow their own brief.

The design system is the theme in `crates/desktop/src/theme/`. Before writing or changing a view, list what it offers (`rg -n "^pub (fn|const)" crates/desktop/src/theme/`), read the doc comment of the one that fits (it says what it is for and holds its values), and copy how a view already calls it. A missing component goes into the theme first, with a doc comment, a test and an example in `crates/desktop/examples/gallery/`; a look changes in the theme, never in one view. This file holds only the rules a doc comment can't; `design_rules_tests.rs`, `theme_tests.rs` and `crates/desktop/clippy.toml` enforce the checkable ones.

## Habits that cause slop

RushDino is a tool the operator works in, not a landing page. Generated UI drifts toward decoration and demo-data looks ("AI slop"), and it gets there through habits more than through any one value. Work against these:

- **Flattering demo data.** A view that only looks right with short names and tidy counts is unfinished. Look at it with the worst realistic data before calling it done: a long Vietnamese name with diacritics, a one-letter name, an unbroken path or email, a missing optional field, zero, one and a thousand items, a huge number. Names wrap; secondary text truncates at the end; file names and paths truncate in the middle; numbers and dates never truncate; a count of one reads singular; a missing field leaves no orphaned dash. Add those states to the capture scenes.
- **Motion by default.** Motion shows feedback, a change of state or where something came from, or it goes. Keyboard-triggered actions and surfaces seen many times a day don't animate, data doesn't re-animate on refresh, and a spinner appears only for work that takes noticeably long. Every duration, easing and spring lives in `crates/desktop/src/theme/animation.rs`; a new motion adds its timing there.
- **References from memory.** When a pattern comes from another product, open the real thing, take the reason behind the detail and keep RushDino's own look. A detail whose constraint we don't share doesn't transfer.
- **Extras for polish.** Build what the task needs. A badge, stat, tile, icon or animation added "to make it feel finished" is the slop.
- **Fixing the instance.** When the operator corrects a look, fix the class in the theme rather than this screen, and record the rule with their reason here, or as a lint when code can show the violation. An unrecorded correction comes back next session.

## Restraint

Every container, colour, icon, number and word earns its place.

- Containers: a section is a heading and its content on the page surface. A container appears only where the person handles the group as one thing (a list, a dialog, a floating menu) and never holds another container; inside it, separate with spacing, type weight or one hairline where a divider clarifies, such as before a destructive action. Repeated things are rows in a list, not a grid of identical tiles.
- Colour carries meaning: neutral surfaces; the accent for state, focus and the one primary button per view; a status colour beside its word. Gradients, glows, glass and tinted panels stay out of the work area, a one-sided stripe marks only selection or status, and shadows belong to floating layers.
- Icons come from the app's icon set and logos from the services; emoji belong to user content. Use the familiar glyph (a pencil to edit, a plus to create, a down chevron for a choice) and keep text for ambiguous actions. An icon tile stands in only for a missing logo or picture.
- Numbers and charts appear when they drive a decision, from real data: no hero stats, metric tiles or decorative sparklines.
- Words say each thing once: a subtitle adds what the title doesn't, and nothing restates the heading. Sentence case, specific verbs, no filler such as "seamless" or "powerful", and no internal IDs or raw JSON in ordinary flows.
- Text aligns left; only a page's empty or failed notice is centred.
- Work happens in place first (an inline edit, a disclosure row, the side panel); a dialog is for a short focused task or a confirmation.

## Controls

- One size: every control has the one control height wherever it sits. A view picks a kind, never a size.
- Buttons stay flat: a fill, no outline or shadow.

## Layout

- Each region has one scroll owner; close controls and action footers stay reachable.
- Rows put the label and explanation on the left, the value or action on the right, at a stable height. Fills mark only hover, selection and focus. Navigation, groups, conversations and task queues have no row dividers. In the chat inspector the trailing control holds the click target and a visible verb.
- Disclose progressively: lead with what it is, its state in one line, a short summary and the main action. Lists, long text, logs and occasional actions go behind a disclosure row; empty parts are hidden. Each row and dialog does one job.

## Forms and dialogs

- Fields sit on the page or dialog surface, never inside an item fill. A multi-field form that edits a row takes the list's place.
- An invalid value is marked at its field. A footer error is only for a failure of the whole form.
- A change that is hard to undo goes through the confirm dialog with a specific verb.

## States

- Put the next action beside its reason: a missing prerequisite in the empty workspace, one clearable notice for a filtered-out board, one reconnect action for a dropped server.
- Before its first answer, a part whose shape is known holds the theme's skeleton, never an empty state or a "nothing yet" line, which would claim the data is gone; a refresh keeps what is shown. A failed or stopped server shows its plain state instead of a skeleton that never resolves.
- A switch to another server connects first: the connect dialog shows the attempt and its error, and the window changes only once the new server answers.
