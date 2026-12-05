//! The page body: blocks edited in place, the `/` block menu, and inline tables
//! (docs/features/office.md, The editor). Edits go through the rules in `models::space_office`.

use gpui::{
    AnyElement, AppContext as _, Context, ElementId, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, IconName, Sizable as _, checkbox::Checkbox, h_flex,
    input::{Input, InputEvent, InputState, Position, Textarea, TextareaState},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use super::editor::PageEditorHost;
use crate::models::space_office::{
    Block, Focus, MAX_COLUMNS, MAX_ROWS, Page, PagePatch, TableBlock, add_column, add_row,
    backspace_empty, board_groups, choose_kind, group_column, insert_after, remove_block,
    slash_matches, split_block,
};
use crate::theme::{RADIUS_MD, RADIUS_SM, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY};

fn placeholder(kind: &str) -> &'static str {
    match kind {
        "heading" => "Heading",
        "todo" => "To-do",
        "callout" => "Callout",
        _ => "Type '/' for blocks",
    }
}

fn slash_icon(kind: &str) -> KitIcon {
    match kind {
        "heading" => KitIcon::Heading2,
        "todo" => KitIcon::SquareCheck,
        "callout" => KitIcon::Lightbulb,
        "table" => KitIcon::Table2,
        _ => KitIcon::ALargeSmall,
    }
}

/// Replaces the open page's blocks and moves the caret.
fn set_blocks<V: PageEditorHost>(
    host: &mut V,
    blocks: Vec<Block>,
    focus: Option<Focus>,
    cx: &mut Context<V>,
) {
    host.editor_mut().pending_focus = focus;
    host.editor_edit_if_changed(
        |page| {
            (page.blocks != blocks).then(|| PagePatch {
                blocks: Some(blocks.clone()),
                ..Default::default()
            })
        },
        cx,
    );
    cx.notify();
}

fn shown_blocks<V: PageEditorHost>(host: &V, cx: &Context<V>) -> Vec<Block> {
    host.editor_shown_page(cx)
        .map(|p| p.blocks)
        .unwrap_or_default()
}

fn block_input<V: PageEditorHost>(
    host: &mut V,
    block: &Block,
    window: &mut Window,
    cx: &mut Context<V>,
) -> gpui::Entity<TextareaState> {
    if let Some(input) = host.editor().block_inputs.get(&block.id) {
        let input = input.clone();
        if !input.read(cx).focus_handle(cx).is_focused(window)
            && input.read(cx).value() != block.text
        {
            let text = block.text.clone();
            input.update(cx, |i, cx| i.set_value(text, window, cx));
        }
        return input;
    }
    let kind = block.kind.clone();
    let text = block.text.clone();
    let input = cx.new(|cx| {
        let mut state = TextareaState::new(window, cx)
            .placeholder(placeholder(&kind))
            .submit_on_enter(true);
        state.set_value(text, window, cx);
        state
    });
    let id = block.id.clone();
    let sub = cx.subscribe_in(&input, window, move |this, input, event: &InputEvent, window, cx| {
        match event {
            InputEvent::Change => {
                let text = input.read(cx).value().to_string();
                let open = slash_matches(&text)
                    .filter(|o| !o.is_empty())
                    .map(|_| (id.clone(), 0))
                    .or_else(|| this.editor_slash(cx).filter(|(s, _)| *s != id));
                this.editor_set_slash(open, cx);
                let blocks = shown_blocks(this, cx);
                if let Some(at) = blocks.iter().position(|b| b.id == id)
                    && blocks[at].text != text
                {
                    let mut next = blocks;
                    next[at].text = text;
                    set_blocks(this, next, None, cx);
                }
            }
            InputEvent::PressEnter { shift: false, .. } => press_enter(this, &id, input, window, cx),
            InputEvent::Blur if this.editor_slash(cx).is_some_and(|(s, _)| s == id) => {
                this.editor_set_slash(None, cx)
            }
            _ => {}
        }
    });
    let ed = host.editor_mut();
    ed.input_subs.insert(format!("block/{}", block.id), sub);
    ed.block_inputs.insert(block.id.clone(), input.clone());
    input
}

fn press_enter<V: PageEditorHost>(
    host: &mut V,
    id: &str,
    input: &gpui::Entity<TextareaState>,
    _window: &mut Window,
    cx: &mut Context<V>,
) {
    if let Some((open, index)) = host.editor_slash(cx)
        && open == id
    {
        let text = input.read(cx).value().to_string();
        if let Some(option) =
            slash_matches(&text).and_then(|o| o.get(index.min(o.len().saturating_sub(1))).copied())
        {
            choose(host, id, option.kind, cx);
        }
        return;
    }
    let range = input.read(cx).selected_range();
    let blocks = shown_blocks(host, cx);
    if let Some((next, focus)) = split_block(&blocks, id, range.start, range.end) {
        host.editor_mut().block_inputs.remove(id);
        set_blocks(host, next, Some(focus), cx);
    }
}

fn choose<V: PageEditorHost>(host: &mut V, id: &str, kind: &str, cx: &mut Context<V>) {
    host.editor_set_slash(None, cx);
    let blocks = shown_blocks(host, cx);
    if let Some((next, focus)) = choose_kind(&blocks, id, kind) {
        host.editor_mut().block_inputs.remove(id);
        set_blocks(host, next, Some(focus), cx);
    }
}

/// Backspace in an empty block and the `/` menu's arrows and Escape, before the input sees them.
fn block_key<V: PageEditorHost>(
    host: &mut V,
    id: &str,
    event: &KeyDownEvent,
    cx: &mut Context<V>,
) {
    let key = event.keystroke.key.as_str();
    if let Some((open, index)) = host.editor_slash(cx)
        && open == id
    {
        let count = host
            .editor()
            .block_inputs
            .get(id)
            .and_then(|i| slash_matches(&i.read(cx).value()))
            .map_or(0, |o| o.len());
        match key {
            "up" | "down" if count > 0 => {
                let step = if key == "down" { 1 } else { count - 1 };
                host.editor_set_slash(Some((open, (index + step) % count)), cx);
                cx.stop_propagation();
                return;
            }
            "escape" => {
                host.editor_set_slash(None, cx);
                cx.stop_propagation();
                return;
            }
            _ => {}
        }
    }
    if key == "backspace" {
        let blocks = shown_blocks(host, cx);
        if let Some((next, focus)) = backspace_empty(&blocks, id) {
            cx.stop_propagation();
            host.editor_mut().block_inputs.remove(id);
            set_blocks(host, next, focus, cx);
        }
    }
}

/// Puts the caret where the last edit asked, once that block's input exists.
fn apply_focus<V: PageEditorHost>(host: &mut V, window: &mut Window, cx: &mut Context<V>) {
    let Some(focus) = host.editor().pending_focus.clone() else {
        return;
    };
    let Some(input) = host.editor().block_inputs.get(&focus.id).cloned() else {
        return;
    };
    host.editor_mut().pending_focus = None;
    input.update(cx, |i, cx| {
        let text = i.value().to_string();
        let position = if focus.at_end {
            let line = text.split('\n').count().saturating_sub(1) as u32;
            Position::new(
                line,
                text.rsplit('\n').next().map_or(0, |l| l.chars().count()) as u32,
            )
        } else {
            Position::new(0, 0)
        };
        i.set_cursor_position(position, window, cx);
    });
}

pub(crate) fn render_blocks<V: PageEditorHost>(
    host: &mut V,
    page: &Page,
    rush: RushTheme,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    if page.blocks.is_empty() {
        return div()
            .id("office-start")
            .py_1()
            .text_size(TYPE_BODY)
            .text_color(rush.text_subtle)
            .cursor_text()
            .on_click(cx.listener(|this, _, _, cx| {
                let (next, focus) = insert_after(&[], None);
                set_blocks(this, next, Some(focus), cx);
            }))
            .child("Click to start writing, or type '/' for blocks")
            .into_any_element();
    }
    // Inputs of blocks that are gone are dropped.
    let live: std::collections::HashSet<&str> =
        page.blocks.iter().map(|b| b.id.as_str()).collect();
    {
        let ed = host.editor_mut();
        ed.block_inputs.retain(|id, _| live.contains(id.as_str()));
        ed.input_subs
            .retain(|key, _| key.strip_prefix("block/").is_none_or(|id| live.contains(id)));
    }

    let mut rows = Vec::new();
    for block in &page.blocks {
        let element = if block.kind == "table" {
            let table = block.table.clone().unwrap_or_default();
            render_table(host, &block.id, &table, rush, window, cx)
        } else {
            render_text_block(host, block, rush, window, cx)
        };
        let (add, remove) = (block.id.clone(), block.id.clone());
        rows.push(
            h_flex()
                .id(ElementId::Name(format!("office-block-{}", block.id).into()))
                .group("office-block")
                .relative()
                .items_start()
                .child(
                    h_flex()
                        .absolute()
                        .left(px(-48.0))
                        .top(px(4.0))
                        .gap_0p5()
                        .invisible()
                        .group_hover("office-block", |s| s.visible())
                        .child(
                            gutter_button(format!("office-add-{}", block.id), Icon::new(IconName::Plus), rush)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let blocks = shown_blocks(this, cx);
                                    let (next, focus) = insert_after(&blocks, Some(&add));
                                    set_blocks(this, next, Some(focus), cx);
                                })),
                        )
                        .child(
                            gutter_button(
                                format!("office-remove-{}", block.id),
                                Icon::new(KitIcon::Trash),
                                rush,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let blocks = shown_blocks(this, cx);
                                if let Some((next, focus)) = remove_block(&blocks, &remove) {
                                    set_blocks(this, next, focus, cx);
                                }
                            })),
                        ),
                )
                .child(div().flex_1().min_w_0().child(element))
                .into_any_element(),
        );
    }
    apply_focus(host, window, cx);
    v_flex().children(rows).into_any_element()
}

fn render_text_block<V: PageEditorHost>(
    host: &mut V,
    block: &Block,
    rush: RushTheme,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let input = block_input(host, block, window, cx);
    let done = block.kind == "todo" && block.checked == Some(true);
    let (size, weight, line) = match block.kind.as_str() {
        "heading" => (px(20.0), FontWeight::SEMIBOLD, px(28.0)),
        _ => (TYPE_BODY, FontWeight::NORMAL, px(24.0)),
    };
    let wrapped = input.read(cx).display_map().wrap_row_count();
    if wrapped == 0 {
        cx.defer_in(window, |_, _, cx| cx.notify());
    }
    let rows = wrapped.max(1);
    let id = block.id.clone();
    let text = div()
        .flex_1()
        .min_w_0()
        .py_0p5()
        .text_size(size)
        .font_weight(weight)
        .text_color(if done { rush.text_subtle } else { rush.text })
        .when(done, |d| d.line_through())
        .capture_key_down(
            cx.listener(move |this, event: &KeyDownEvent, _, cx| block_key(this, &id, event, cx)),
        )
        .child(
            Textarea::new(&input)
                .appearance(false)
                .bordered(false)
                .line_height(line)
                .h(line * rows as f32 + px(6.0))
                .text_size(size)
                .font_weight(weight),
        );
    let body = match block.kind.as_str() {
        "todo" => {
            let id = block.id.clone();
            h_flex()
                .items_start()
                .gap_2p5()
                .child(
                    div().mt(px(6.0)).child(
                        Checkbox::new(SharedString::from(format!("office-check-{}", block.id)))
                            .checked(block.checked == Some(true))
                            .on_change(cx.listener(move |this, checked: &bool, _, cx| {
                                let mut blocks = shown_blocks(this, cx);
                                if let Some(b) = blocks.iter_mut().find(|b| b.id == id) {
                                    b.checked = Some(*checked);
                                }
                                set_blocks(this, blocks, None, cx);
                            })),
                    ),
                )
                .child(text)
                .into_any_element()
        }
        "callout" => h_flex()
            .my_2()
            .items_start()
            .gap_3()
            .px(px(14.0))
            .py(px(10.0))
            .rounded(RADIUS_MD)
            .bg(rush.item)
            .child(
                Icon::new(KitIcon::Lightbulb)
                    .size(px(18.0))
                    .mt_0p5()
                    .text_color(rush.attention),
            )
            .child(text)
            .into_any_element(),
        "heading" => div().mt_3().child(text).into_any_element(),
        _ => text.into_any_element(),
    };
    let menu = host
        .editor_slash(cx)
        .filter(|(open, _)| *open == block.id)
        .and_then(|(_, index)| {
            let options = slash_matches(&block.text).filter(|o| !o.is_empty())?;
            let rows = options.into_iter().enumerate().map(|(i, option)| {
                let (id, kind) = (block.id.clone(), option.kind);
                h_flex()
                    .id(ElementId::Name(
                        format!("office-slash-{}-{}", block.id, option.kind).into(),
                    ))
                    .h(px(40.0))
                    .px_2()
                    .gap_2p5()
                    .rounded(RADIUS_SM)
                    .cursor_pointer()
                    .when(i == index, |d| d.bg(rush.fill))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            choose(this, &id, kind, cx);
                        }),
                    )
                    .child(
                        Icon::new(slash_icon(option.kind))
                            .size(px(16.0))
                            .flex_shrink_0()
                            .text_color(rush.icon),
                    )
                    .child(
                        v_flex()
                            .child(
                                div()
                                    .text_size(TYPE_SECONDARY)
                                    .text_color(rush.text)
                                    .child(option.label),
                            )
                            .child(
                                div()
                                    .text_size(TYPE_MICRO)
                                    .text_color(rush.text_subtle)
                                    .child(option.hint),
                            ),
                    )
            });
            Some(
                v_flex()
                    .occlude()
                    .w(px(260.0))
                    .border_1()
                    .border_color(rush.hair)
                    .p_1p5()
                    .rounded(RADIUS_MD)
                    .bg(rush.raised)
                    .shadow(rush.shadow_float())
                    .child(
                        div()
                            .px_2()
                            .pt_1p5()
                            .pb_1()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child("Basic blocks"),
                    )
                    .children(rows),
            )
        });
    let menu = menu.map(|m| {
        div().absolute().top(px(30.0)).left_0().child(
            gpui::deferred(gpui::anchored().snap_to_window_with_margin(px(8.0)).child(m))
                .with_priority(1),
        )
    });
    div()
        .relative()
        .child(body)
        .children(menu)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn cell_input<V: PageEditorHost>(
    host: &mut V,
    key: String,
    value: &str,
    placeholder: &'static str,
    block_id: &str,
    apply: fn(&mut TableBlock, &str, String),
    window: &mut Window,
    cx: &mut Context<V>,
) -> gpui::Entity<InputState> {
    if let Some(input) = host.editor().cell_inputs.get(&key) {
        let input = input.clone();
        if !input.read(cx).focus_handle(cx).is_focused(window) && input.read(cx).value() != value {
            let v = value.to_owned();
            input.update(cx, |i, cx| i.set_value(v, window, cx));
        }
        return input;
    }
    let v = value.to_owned();
    let input = cx.new(|cx| {
        let mut state = InputState::new(window, cx).placeholder(placeholder);
        state.set_value(v, window, cx);
        state
    });
    let (block_id, part) = (block_id.to_owned(), key.clone());
    let sub = cx.subscribe_in(&input, window, move |this, input, event: &InputEvent, _, cx| {
        if matches!(event, InputEvent::Change) {
            let text = input.read(cx).value().to_string();
            let mut blocks = shown_blocks(this, cx);
            if let Some(table) = blocks
                .iter_mut()
                .find(|b| b.id == block_id)
                .and_then(|b| b.table.as_mut())
            {
                let before = table.clone();
                apply(table, &part, text);
                if *table != before {
                    set_blocks(this, blocks, None, cx);
                }
            }
        }
    });
    let ed = host.editor_mut();
    ed.input_subs.insert(format!("cell/{key}"), sub);
    ed.cell_inputs.insert(key, input.clone());
    input
}

fn update_table<V: PageEditorHost>(
    host: &mut V,
    block_id: &str,
    change: impl FnOnce(&mut TableBlock),
    cx: &mut Context<V>,
) {
    let mut blocks = shown_blocks(host, cx);
    if let Some(table) = blocks
        .iter_mut()
        .find(|b| b.id == block_id)
        .and_then(|b| b.table.as_mut())
    {
        change(table);
        set_blocks(host, blocks, None, cx);
    }
}

fn render_table<V: PageEditorHost>(
    host: &mut V,
    block_id: &str,
    table: &TableBlock,
    rush: RushTheme,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let name = cell_input(
        host,
        format!("{block_id}/name"),
        &table.name,
        "Untitled",
        block_id,
        |t, _, v| t.name = v,
        window,
        cx,
    );
    let tabs = ["table", "board"].map(|view| {
        let id = block_id.to_owned();
        div()
            .id(ElementId::Name(
                format!("office-view-{block_id}-{view}").into(),
            ))
            .h(px(24.0))
            .px_2()
            .flex()
            .items_center()
            .rounded(RADIUS_SM)
            .text_size(TYPE_MICRO)
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .text_color(if table.view == view {
                rush.text
            } else {
                rush.text_subtle
            })
            .when(table.view == view, |d| d.bg(rush.fill))
            .on_click(cx.listener(move |this, _, _, cx| {
                update_table(this, &id, |t| t.view = view.to_owned(), cx)
            }))
            .child(if view == "table" { "Table" } else { "Board" })
    });
    let head = h_flex()
        .mb_1p5()
        .gap_2()
        .child(Icon::new(KitIcon::Table2).size(px(16.0)).text_color(rush.icon))
        .child(
            div()
                .w(px(220.0))
                .text_size(TYPE_BODY)
                .font_weight(FontWeight::SEMIBOLD)
                .child(Input::new(&name).appearance(false)),
        )
        .child(h_flex().ml_auto().gap_0p5().children(tabs));
    let body = if table.view == "board" {
        render_board::<V>(block_id, table, rush, cx)
    } else {
        render_grid(host, block_id, table, rush, window, cx)
    };
    v_flex()
        .my(px(14.0))
        .child(head)
        .child(body)
        .into_any_element()
}

fn render_grid<V: PageEditorHost>(
    host: &mut V,
    block_id: &str,
    table: &TableBlock,
    rush: RushTheme,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let mut header = h_flex()
        .h(px(32.0))
        .border_y_1()
        .border_color(rush.hair)
        .text_size(TYPE_SECONDARY)
        .text_color(rush.text_subtle);
    for (i, column) in table.columns.iter().enumerate() {
        let input = cell_input(
            host,
            format!("{block_id}/col/{}", column.id),
            &column.name,
            "",
            block_id,
            |t, key, v| {
                let id = key.rsplit('/').next().unwrap_or_default().to_owned();
                if let Some(c) = t.columns.iter_mut().find(|c| c.id == id) {
                    c.name = v;
                }
            },
            window,
            cx,
        );
        header = header.child(cell(i > 0, rush).child(Input::new(&input).small().appearance(false)));
    }
    let id = block_id.to_owned();
    header = header.child(
        div()
            .id(ElementId::Name(format!("office-addcol-{block_id}").into()))
            .w(px(32.0))
            .h_full()
            .border_l_1()
            .border_color(rush.hair)
            .flex()
            .items_center()
            .justify_center()
            .when(table.columns.len() < MAX_COLUMNS, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(rush.fill))
                    .on_click(cx.listener(move |this, _, _, cx| update_table(this, &id, add_column, cx)))
            })
            .child(Icon::new(IconName::Plus).size(px(14.0)).text_color(rush.icon)),
    );
    let mut rows = vec![header.into_any_element()];
    for row in &table.rows {
        let mut line = h_flex()
            .h(px(34.0))
            .border_b_1()
            .border_color(rush.hair)
            .text_size(TYPE_SECONDARY);
        for (i, column) in table.columns.iter().enumerate() {
            let value = row.cells.get(&column.id).cloned().unwrap_or_default();
            let input = cell_input(
                host,
                format!("{block_id}/cell/{}/{}", row.id, column.id),
                &value,
                "",
                block_id,
                |t, key, v| {
                    let mut parts = key.rsplit('/');
                    let (col, row) = (
                        parts.next().unwrap_or_default().to_owned(),
                        parts.next().unwrap_or_default().to_owned(),
                    );
                    if let Some(r) = t.rows.iter_mut().find(|r| r.id == row) {
                        r.cells.insert(col, v);
                    }
                },
                window,
                cx,
            );
            line = line.child(
                cell(i > 0, rush)
                    .when(i == 0, |d| d.font_weight(FontWeight::MEDIUM))
                    .child(Input::new(&input).small().appearance(false)),
            );
        }
        let (id, row_id) = (block_id.to_owned(), row.id.clone());
        line = line.child(
            div()
                .id(ElementId::Name(format!("office-delrow-{}", row.id).into()))
                .w(px(32.0))
                .h_full()
                .border_l_1()
                .border_color(rush.hair)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.bg(rush.fill))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let row_id = row_id.clone();
                    update_table(this, &id, move |t| t.rows.retain(|r| r.id != row_id), cx);
                }))
                .child(Icon::new(IconName::Close).size(px(13.0)).text_color(rush.icon)),
        );
        rows.push(line.into_any_element());
    }
    let id = block_id.to_owned();
    rows.push(
        new_button(format!("office-newrow-{block_id}"), table.rows.len() >= MAX_ROWS, rush)
            .on_click(cx.listener(move |this, _, _, cx| {
                update_table(this, &id, |t| add_row(t, None), cx)
            }))
            .into_any_element(),
    );
    v_flex().children(rows).into_any_element()
}

fn render_board<V: PageEditorHost>(
    block_id: &str,
    table: &TableBlock,
    rush: RushTheme,
    cx: &mut Context<V>,
) -> AnyElement {
    let group = group_column(table);
    let name = table.columns.first().map(|c| c.id.clone());
    let full = table.rows.len() >= MAX_ROWS;
    let columns = board_groups(table).into_iter().map(|g| {
        let cards = g.rows.iter().map(|row| {
            let title = name
                .as_ref()
                .and_then(|n| row.cells.get(n))
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "Untitled".to_owned());
            let details = table
                .columns
                .iter()
                .skip(1)
                .filter(|c| Some(&c.id) != group.as_ref())
                .filter_map(|c| row.cells.get(&c.id).filter(|v| !v.is_empty()).cloned());
            v_flex()
                .p_2()
                .gap_0p5()
                .rounded(RADIUS_SM)
                .bg(rush.raised)
                .text_size(TYPE_SECONDARY)
                .child(div().font_weight(FontWeight::MEDIUM).text_color(rush.text).child(title))
                .children(details.map(|d| div().text_size(TYPE_MICRO).text_color(rush.text_muted).child(d)))
        });
        let (id, value) = (block_id.to_owned(), g.key.clone());
        v_flex()
            .w(px(220.0))
            .flex_shrink_0()
            .gap_1p5()
            .p_2()
            .rounded(RADIUS_MD)
            .bg(rush.item)
            .child(
                h_flex()
                    .gap_2()
                    .px_1()
                    .text_size(TYPE_MICRO)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rush.text_muted)
                    .child(g.label.clone())
                    .child(div().text_color(rush.text_subtle).child(g.rows.len().to_string())),
            )
            .children(cards)
            .child(
                new_button(format!("office-boardnew-{block_id}-{}", g.key), full, rush).on_click(
                    cx.listener(move |this, _, _, cx| {
                        let value = value.clone();
                        update_table(this, &id, move |t| add_row(t, Some(&value)), cx);
                    }),
                ),
            )
    });
    h_flex()
        .id(ElementId::Name(format!("office-board-{block_id}").into()))
        .items_start()
        .gap_3()
        .pb_1()
        .overflow_x_scroll()
        .children(columns)
        .into_any_element()
}

/// A table cell; the first column (the row's name) takes twice the share of the others.
fn cell(left_border: bool, rush: RushTheme) -> gpui::Div {
    let mut cell = div().flex_1().min_w(px(80.0)).h_full().px_1().flex().items_center().when(left_border, |d| d.border_l_1().border_color(rush.hair));
    if !left_border {
        cell.style().flex_grow = Some(2.0);
    }
    cell
}

fn new_button(id: String, disabled: bool, rush: RushTheme) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(ElementId::Name(id.into()))
        .h(px(30.0))
        .px_2()
        .gap_1p5()
        .text_size(TYPE_SECONDARY)
        .text_color(rush.text_subtle)
        .rounded(RADIUS_SM)
        .when(!disabled, |d| d.cursor_pointer().hover(|s| s.bg(rush.fill).text_color(rush.text)))
        .when(disabled, |d| d.opacity(0.5))
        .child(Icon::new(IconName::Plus).size(px(14.0)))
        .child("New")
}

fn gutter_button(id: String, icon: Icon, rush: RushTheme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(ElementId::Name(id.into()))
        .w(px(20.0))
        .h(px(22.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .cursor_pointer()
        .text_color(rush.text_subtle)
        .hover(|s| s.bg(rush.fill))
        .child(icon.size(px(14.0)))
}
