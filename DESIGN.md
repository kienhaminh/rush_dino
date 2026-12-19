# Desktop components

Every desktop screen is built from the shared components in `crates/desktop/src/theme/`. Before writing or changing a view, find the component that already does the job and use it. [DESIGN_RULES.md](DESIGN_RULES.md) says how to use them.

## Find a component

1. Pick the family in the map below.
2. Read the helper's or token's doc comment in its file (it says what it is for and holds its values), or try it live: `cargo run --example component_gallery` from `crates/desktop/`.
3. Copy how a screen already calls it: `rg -n "helper_name\(" crates/desktop/src/views/`.

Done when every control, colour, size, corner, text size, icon size and state on the screen comes from a helper or token below.

## Add a missing component

When nothing in the map fits, add it to the theme, never inside the view:

1. One helper in the matching file under `crates/desktop/src/theme/`, built from the tokens.
2. A test in `theme_tests.rs`, or a lint in `design_rules_tests.rs` when the rule is about how views call it.
3. Its name in the map below (`design_docs_map_every_theme_helper` fails until it is there).
4. An example in the gallery, `crates/desktop/examples/gallery/`.

## Map

| Family | Helpers | File |
|---|---|---|
| Buttons | `primary_button()` `secondary_button()` `ghost_button()` `destructive_button()` `removal_button()` `retry_button()` `icon_button()` `action_icon()` `icon_button_xs()` | `theme/mod.rs`, `theme/states.rs` |
| Fields | `field_control()` `field_area()` `field_area_invalid()` `embedded_search()` `select_button()` `field_invalid()` `field_disabled()` | `theme/mod.rs` |
| Choices | `segmented()` `segmented_control()` `segmented_labeled()` `choice_grid()` | `theme/mod.rs`, `theme/dialogs.rs` |
| Forms and dialogs | `form_field()` `form_label()` `command_field()` `dialog_frame()` `dialog_title()` `dialog_footer()` `dialog_surface()` `confirm_dialog()` | `theme/dialogs.rs`, `theme/mod.rs` |
| Lists and rows | `list_row()` `row_body()` `kv_row()` `sidebar_row()` `section_label()` `detail_list()` `detail_heading()` `disclosure_row()` `disclosure_icon()` | `theme/mod.rs` |
| Page | `page_title()` `toolbar_title()` `section_heading()` `page_content_padding()` `work_panel()` `floating_surface()` | `theme/mod.rs` |
| States | `loading_line()` `notice()` `load_failed()` `section_error()` `error_line()` `note()` `plain_reason()` `status_dot()` `tag()` `truncating_tag()` | `theme/states.rs` |
| Tokens | colours on `RushTheme` (`cx.rush_theme()`), `type_size()` with `TYPE_*`, `ICON_*`, `RADIUS_*`, `CONTROL_HEIGHT`, `MOTION_*` | `theme/mod.rs` |
| Motion | `transition_color()` `hover_scope()` `motion_allowed()` | `theme/motion.rs`, `theme/mod.rs` |
| Avatars and logos | `resolve_shown_avatar()` `render_provider_logo()` | `views/chat/avatar.rs`, `brand_logos.rs` |
| Rich content | Markdown, Mermaid, data and tree renderers; charts and diagrams | `content_render/`, `native_ui/` |

gpui-component widgets the theme does not wrap (`Input`, popovers, menus) are used directly, styled only with the tokens above.

## Review

- `cargo run --example component_gallery` from `crates/desktop/`: every control in Light and Dark, with hover, press, focus, menus and confirmations.
- `cargo run --features visual-snapshot --example capture_ui -- /tmp/rushdino-review [prefix]` on macOS: screenshots of every scene and a side-by-side `gallery.html`. Use a fresh output folder per run, and check the pictured state when a layout moves a scene's click point.
