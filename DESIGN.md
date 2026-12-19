# Desktop components

Every desktop screen is built from the shared components in `crates/desktop/src/theme/`. Before writing or changing a view, find the component that already does the job and use it. [DESIGN_RULES.md](DESIGN_RULES.md) says how to put them together.

## Find a component

1. Open the file for the family in the map below.
2. List what it offers: `rg -n "^pub (fn|const)" <file>`. The doc comment above each one says what it is for and holds its values.
3. Copy how a screen already calls it: `rg -n "name\(" crates/desktop/src/views/`, or try it live with `cargo run --example component_gallery` from `crates/desktop/`.

Done when every control, colour, size, corner, text size, icon size and state on the screen comes from the theme.

## Map

| Family | File |
|---|---|
| Tokens: colours (`RushTheme`), type, icons, corners, control height, motion | `crates/desktop/src/theme/mod.rs` |
| Buttons, fields, selects, segmented controls, rows, lists, page surfaces | `crates/desktop/src/theme/mod.rs` |
| Dialogs, forms, confirmations, choice grids, commands to copy | `crates/desktop/src/theme/dialogs.rs` |
| Loading, empty, failed and error states, status dots, tags | `crates/desktop/src/theme/states.rs` |
| Button faces and transitions | `crates/desktop/src/theme/motion.rs` |
| Avatars and service logos | `crates/desktop/src/views/chat/avatar.rs`, `crates/desktop/src/brand_logos.rs` |
| Markdown, Mermaid, data and tree content; charts and diagrams | `crates/desktop/src/content_render/`, `crates/desktop/src/native_ui/` |

gpui-component widgets the theme does not wrap (`Input`, popovers, menus) are used directly, styled only with theme tokens.

## Add a missing component

When nothing fits, add it to the theme, never inside the view: one helper in the matching file with a doc comment saying what it is for, a test in `theme_tests.rs` (or a lint in `design_rules_tests.rs` when the rule is about how views call it), and an example in `crates/desktop/examples/gallery/`.

## Review

- `cargo run --example component_gallery` from `crates/desktop/`: every control in Light and Dark, with hover, press, focus, menus and confirmations.
- `cargo run --features visual-snapshot --example capture_ui -- /tmp/rushdino-review [prefix]` on macOS: screenshots of every scene and a side-by-side `gallery.html`. Use a fresh output folder per run, and check the pictured state when a layout moves a scene's click point.
