# Desktop design rules

Rules for RushDino's own controls in `crates/desktop/`. Documents, canvases and other user content follow their own brief.

The design system is the theme in `crates/desktop/src/theme/`. Before writing or changing a view, list what it offers (`rg -n "^pub (fn|const)" crates/desktop/src/theme/`), read the doc comment of the one that fits (it says what it is for and holds its values), and copy how a view already calls it. A missing component goes into the theme first, with a doc comment, a test and an example in `crates/desktop/examples/gallery/`. This file holds only the rules a doc comment can't; `design_rules_tests.rs`, `theme_tests.rs` and `crates/desktop/clippy.toml` enforce the checkable ones.

## System

- Change a look in the theme (a helper or token, with a test), never in one view.
- The accent colour marks state and focus and fills the one primary button per view. Everything else is neutral.

## Controls

- One size: every control has the one control height wherever it sits. A view picks a kind, never a size.
- Buttons stay flat: a fill, no outline or shadow.
- Icons: recognizable glyphs for common actions, official logos for services, a pencil to edit, a down chevron for a choice, a plus to create. Keep text for ambiguous actions and states.

## Layout

- Group with spacing first. Add a hairline only where a divider clarifies a group, for example before a destructive action. One surface per level: no nested cards.
- Each region has one scroll owner; close controls and action footers stay reachable.
- Titles are sentence case with specific verbs, and show no internal IDs or raw JSON in ordinary flows.
- Rows put the label and explanation on the left, the value or action on the right, at a stable height. Fills mark only hover, selection and focus. Navigation, groups, conversations and task queues have no row dividers. In the chat inspector the trailing control holds the click target and a visible verb.
- Disclose progressively: lead with what it is, its state in one line, a short summary and the main action. Lists, long text, logs and occasional actions go behind a disclosure row; empty parts are hidden. Each card, row and dialog does one job.

## Forms and dialogs

- Fields sit on the page or dialog surface, never inside an item fill. A multi-field form that edits a row takes the list's place.
- An invalid value is marked at its field. A footer error is only for a failure of the whole form.
- A change that is hard to undo goes through the confirm dialog with a specific verb.

## States

- Pair a status colour with a word or an icon.
- Put the next action beside its reason: a missing prerequisite in the empty workspace, one clearable notice for a filtered-out board, one reconnect action for a dropped server.
