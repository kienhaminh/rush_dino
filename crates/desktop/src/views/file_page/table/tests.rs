//! A table in the app: what keys, the pointer and other hands do to its cells and to the file.
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{
    AppContext as _, ClipboardItem, Entity, EntityInputHandler as _, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, TestAppContext, VisualTestContext,
    point, px,
};

use super::super::FilePage;
use super::grid::WRITE_WIDTH;
use super::layout::ROW;
use super::{Held, Place, tools::Act};
use crate::client::ApiClient;
use crate::models::spaces::{FileKind, NewFileKind};
use crate::state::AppState;

const SHOP: &str = "Item,Kind,Price,Count,Total\n\
Desk,Room,120,2,=C2*D2\n\
Lamp,Light,35.5,4,=C3*D3\n\
Bulb,Light,4,10,=C4*D4\n\
All,,,,=SUM(E2:E4)\n";

struct Table {
    page: Entity<FilePage>,
    file: PathBuf,
    _runtime: tokio::runtime::Runtime,
}

impl Table {
    fn open<'a>(
        cx: &'a mut TestAppContext,
        name: &str,
        text: &str,
    ) -> (Self, &'a mut VisualTestContext) {
        // Nothing listens there: My Space needs no server.
        let api = ApiClient::new("http://127.0.0.1:1", &"66".repeat(32)).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let space = runtime.block_on(async { api.personal_space().await.unwrap().id });
        let file = api.local_space_path(&space, "").unwrap().join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, text).unwrap();
        cx.executor().allow_parking();
        let state = cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::init_theme(cx);
            cx.new(|_| {
                let mut state = AppState::new_idle();
                state.api = Some(std::sync::Arc::new(api));
                state
            })
        });
        let path = name.to_owned();
        let (page, cx) = cx.add_window_view(|window, cx| {
            let kind = FileKind::from_name(&path);
            assert_eq!(kind, FileKind::Table);
            FilePage::new(state, space, path, kind, window, cx)
        });
        let table = Self {
            page,
            file,
            _runtime: runtime,
        };
        table.wait(cx, "the file", |page| page.document.is_loaded());
        table
            .page
            .update_in(cx, |page, window, cx| page.focus_table(window, cx));
        cx.run_until_parked();
        (table, cx)
    }

    fn wait(&self, cx: &mut VisualTestContext, what: &str, ready: impl Fn(&FilePage) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            if self.page.read_with(cx, |page, _| ready(page)) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// What the cells show, from the first to the last there is.
    fn shown(&self, cx: &VisualTestContext) -> Vec<String> {
        self.page.read_with(cx, |page, _| {
            let held = page.table().unwrap().held();
            let (rows, cols) = held.size();
            let rows = (0..rows).map(|row| {
                let cells = (0..cols).map(|col| held.shown(Place::new(row, col)));
                cells.collect::<Vec<_>>().join("|")
            });
            rows.collect()
        })
    }

    /// The text the page would save.
    fn text(&self, cx: &VisualTestContext) -> String {
        self.page
            .read_with(cx, |page, cx| page.document.text(cx).unwrap().to_string())
    }

    fn picked(&self, cx: &VisualTestContext) -> String {
        self.page
            .read_with(cx, |page, _| page.table().unwrap().selection.area().name())
    }

    /// Where the middle of a cell is in the window.
    fn at(&self, cx: &mut VisualTestContext, name: &str) -> Point<Pixels> {
        cx.run_until_parked();
        let area = super::cells_of(&format!("cells-{name}")).unwrap();
        self.page.read_with(cx, |page, _| {
            let table = page.table().unwrap();
            table.layout().bounds(area).center() + table.scroll.bounds().origin
        })
    }

    fn click(&self, cx: &mut VisualTestContext, name: &str, modifiers: Modifiers) {
        let at = self.at(cx, name);
        cx.simulate_click(at, modifiers);
    }

    fn act(&self, cx: &mut VisualTestContext, act: Act) {
        self.page.update(cx, |page, cx| page.act_on_table(act, cx));
        cx.run_until_parked();
    }

    fn save(&self, cx: &mut VisualTestContext) -> String {
        self.page.update(cx, |page, cx| page.save_document(cx));
        cx.run_until_parked();
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.page.read_with(cx, |page, cx| page.document.dirty(cx)) {
            assert!(Instant::now() < deadline, "timed out waiting for the save");
            std::thread::sleep(Duration::from_millis(5));
            cx.run_until_parked();
        }
        std::fs::read_to_string(&self.file).unwrap()
    }
}

// Failure cases: the first letter of a word is lost, or the last word typed is not in the file; a
// row someone else wrote comes out in another form.
#[gpui::test]
fn table_typing_navigates_rows_and_preserves_untouched_csv_formatting(cx: &mut TestAppContext) {
    let text = SHOP.replace("Lamp,Light", "\"Lamp\", Light");
    let (table, cx) = Table::open(cx, "typing.csv", &text);
    table.click(cx, "A6", Modifiers::none());
    cx.simulate_input("Chair");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("Room");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("80");
    // A row filled with Tab goes on under its first cell.
    cx.simulate_keystrokes("enter");
    assert_eq!(table.picked(cx), "A7");
    cx.simulate_input("not yet closed");
    assert_eq!(
        table.save(cx),
        text + "Chair,Room,80,,\nnot yet closed,,,,\n"
    );
}

// Failure case: an input method writes "tiếng" letter by letter, and each step starts a new cell.
#[gpui::test]
fn table_ime_composition_commits_whole_word_to_cell(cx: &mut TestAppContext) {
    let (table, cx) = Table::open(cx, "ime.csv", "a,b\n");
    table.click(cx, "B1", Modifiers::none());
    let field = table
        .page
        .read_with(cx, |page, _| page.table().unwrap().field.clone());
    for step in ["t", "ti", "tiê", "tiế"] {
        field.update_in(cx, |field, window, cx| {
            field.replace_and_mark_text_in_range(None, step, None, window, cx);
        });
        cx.run_until_parked();
    }
    field.update_in(cx, |field, window, cx| {
        field.replace_text_in_range(None, "tiếng", window, cx);
    });
    cx.simulate_keystrokes("enter");
    assert_eq!(table.text(cx), "a,tiếng\n");
}

// Failure cases: Escape writes what was typed; deleting in an open cell empties the cell; an
// arrow in an opened cell leaves it.
#[gpui::test]
fn table_cell_edit_supports_cursor_navigation_escape_cancel_and_undo(cx: &mut TestAppContext) {
    let (table, cx) = Table::open(cx, "opened.csv", SHOP);
    table.click(cx, "A2", Modifiers::none());
    cx.simulate_keystrokes("f2 left left");
    cx.simulate_input("X");
    cx.simulate_keystrokes("backspace backspace");
    cx.simulate_input("i");
    cx.simulate_keystrokes("enter");
    assert_eq!(table.shown(cx)[1], "Disk|Room|120|2|240");
    cx.simulate_input("gone");
    cx.simulate_keystrokes("escape");
    assert_eq!(table.shown(cx)[2], "Lamp|Light|35.5|4|142");
    cx.simulate_keystrokes("backspace");
    assert_eq!(table.shown(cx)[2], "|Light|35.5|4|142");
    cx.simulate_keystrokes("secondary-z secondary-z");
    assert_eq!(table.text(cx), SHOP);
    assert!(!table.page.read_with(cx, |page, cx| page.document.dirty(cx)));
}

// Failure case: the field broke its text by the width it had while no cell was open, and covered
// the rows below.
#[gpui::test]
fn table_open_cell_editor_matches_row_height_and_expands_on_wrap(cx: &mut TestAppContext) {
    let (table, cx) = Table::open(cx, "height.csv", SHOP);
    for cell in ["E2", "B2"] {
        table.click(cx, cell, Modifiers::none());
        cx.simulate_keystrokes("f2");
        let open = cx.debug_bounds("open-cell").unwrap();
        assert_eq!(open.size.height, px(ROW + 1.0), "{cell}");
        cx.simulate_keystrokes("escape");
    }
    table.click(cx, "B2", Modifiers::none());
    cx.simulate_input(&"many words ".repeat(20));
    let open = cx.debug_bounds("open-cell").unwrap();
    assert!(open.size.width == px(WRITE_WIDTH + 1.0) && open.size.height > px(ROW * 2.0));
}

// Failure cases: a click while a formula is written closes the cell; a drag names one cell; the
// open bracket makes the sum a fault.
#[gpui::test]
fn table_formula_editing_inserts_dragged_range_reference(cx: &mut TestAppContext) {
    let (table, cx) = Table::open(cx, "formula.csv", SHOP);
    table.click(cx, "D5", Modifiers::none());
    cx.simulate_input("=sum(");
    let (from, to) = (table.at(cx, "D2"), table.at(cx, "D4"));
    cx.simulate_event(MouseDownEvent {
        position: from,
        button: MouseButton::Left,
        click_count: 1,
        ..Default::default()
    });
    cx.simulate_event(MouseMoveEvent {
        position: to,
        pressed_button: Some(MouseButton::Left),
        ..Default::default()
    });
    cx.simulate_event(MouseUpEvent {
        position: to,
        button: MouseButton::Left,
        click_count: 1,
        ..Default::default()
    });
    cx.simulate_keystrokes("enter");
    assert_eq!(table.shown(cx)[4], "All|||16|422");
    assert!(table.text(cx).contains("All,,,=sum(D2:D4),=SUM(E2:E4)"));
    // Any other text ends with the click.
    cx.simulate_input("a word");
    table.click(cx, "A2", Modifiers::none());
    assert_eq!(table.shown(cx)[5], "|||a word|");
}

// Failure cases: a formula copied down still reads the first row; another program gets the
// formulas; cells from a spreadsheet land in one cell.
#[gpui::test]
fn cells_are_copied_with_their_formulas_and_pasted_from_other_programs(cx: &mut TestAppContext) {
    let (table, cx) = Table::open(cx, "paste.csv", "n,twice\n1,=A2*2\n5,\n7,\n");
    table.click(cx, "B2", Modifiers::none());
    cx.simulate_keystrokes("secondary-c");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("2"));
    table.click(cx, "B3", Modifiers::none());
    table.click(cx, "B4", Modifiers::shift());
    cx.simulate_keystrokes("secondary-v");
    assert_eq!(table.shown(cx), ["n|twice", "1|2", "5|10", "7|14"]);
    cx.write_to_clipboard(ClipboardItem::new_string(
        "8\tx\n9\t\"two\nlines\"\n".into(),
    ));
    table.click(cx, "A5", Modifiers::none());
    cx.simulate_keystrokes("secondary-v");
    assert_eq!(table.picked(cx), "A5:B6");
    assert_eq!(
        table.text(cx),
        "n,twice\n1,=A2*2\n5,=A3*2\n7,=A4*2\n8,x\n9,\"two\nlines\"\n"
    );
}

// Failure cases: sorting while rows are hidden, or a paste over them, changes rows out of sight
// without a word; a deleted range takes the hidden rows in it along.
#[gpui::test]
fn table_filtered_paste_and_delete_skip_hidden_rows(cx: &mut TestAppContext) {
    let text = "Item,Kind\nDesk,Room\nLamp,Light\nRug,Room\nBulb,Light\n";
    let (table, cx) = Table::open(cx, "hidden.csv", text);
    table.click(cx, "B3", Modifiers::none());
    table.act(cx, Act::ShowOnly);
    let lines = |cx: &VisualTestContext| {
        table.page.read_with(cx, |page, _| {
            let lines = page.table().unwrap().lines();
            (0..lines.len())
                .filter_map(|at| lines.row(at))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(lines(cx), [0, 2, 4]);
    table.click(cx, "A3", Modifiers::none());
    cx.simulate_keystrokes("shift-down");
    assert_eq!(table.picked(cx), "A3:A5");
    cx.write_to_clipboard(ClipboardItem::new_string("one\ntwo".into()));
    cx.simulate_keystrokes("secondary-v");
    assert_eq!(
        table.text(cx),
        "Item,Kind\nDesk,Room\none,Light\nRug,Room\ntwo,Light\n"
    );
    table.act(cx, Act::RowsOut);
    assert_eq!(table.text(cx), "Item,Kind\nDesk,Room\nRug,Room\n");
    cx.simulate_keystrokes("escape");
    assert_eq!(lines(cx)[..4], [0, 1, 2, 3]);
}

// Failure cases: the names are sorted into the rows; undo brings the rows back but not the sums.
#[gpui::test]
fn sorting_keeps_the_names_and_the_total_and_can_be_undone(cx: &mut TestAppContext) {
    let (table, cx) = Table::open(cx, "sort.csv", SHOP);
    table.click(cx, "C3", Modifiers::none());
    table.act(cx, Act::Sort { down: false });
    let sorted = [
        "Item|Kind|Price|Count|Total",
        "Bulb|Light|4|10|40",
        "Lamp|Light|35.5|4|142",
        "Desk|Room|120|2|240",
        "All||||422",
    ];
    assert_eq!(table.shown(cx), sorted);
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(table.text(cx), SHOP);
}

// Failure cases: what a formula fills cannot be seen, picked, found or copied, because no cell of
// the file is there; it is written into the file; what is typed there is lost without a word.
#[gpui::test]
fn table_spill_formula_cells_support_selection_copy_find_and_spill_error(cx: &mut TestAppContext) {
    let text = "Item,Kind,Price,Found\n\
        Desk,Room,120,\"=FILTER(A2:C4,B2:B4=\"\"Light\"\")\"\n\
        Lamp,Light,35.5,\nBulb,Light,4,\n";
    let (table, cx) = Table::open(cx, "filled.csv", text);
    let filled = [
        "Item|Kind|Price|Found||",
        "Desk|Room|120|Lamp|Light|35.5",
        "Lamp|Light|35.5|Bulb|Light|4",
        "Bulb|Light|4|||",
    ];
    assert_eq!(table.shown(cx), filled);
    let said = |cx: &VisualTestContext| {
        table
            .page
            .read_with(cx, |page, _| page.table_selection().map(|said| said.label))
    };
    table.click(cx, "F3", Modifiers::none());
    assert_eq!(said(cx).as_deref(), Some("F3"));
    table.click(cx, "F4", Modifiers::none());
    assert_eq!(said(cx), None);
    cx.simulate_keystrokes("secondary-a");
    assert_eq!(table.picked(cx), "A1:F4");

    table.click(cx, "E3", Modifiers::none());
    table.click(cx, "F3", Modifiers::shift());
    cx.simulate_keystrokes("secondary-c");
    table.click(cx, "A6", Modifiers::none());
    cx.simulate_keystrokes("secondary-v");
    assert_eq!(table.text(cx), format!("{text},,,\nLight,4,,\n"));
    cx.simulate_keystrokes("secondary-z secondary-f");
    cx.simulate_input("35.5");
    assert_eq!(table.picked(cx), "F2");
    cx.simulate_keystrokes("escape");

    table.click(cx, "E3", Modifiers::none());
    cx.simulate_input("mine");
    cx.simulate_keystrokes("enter");
    assert_eq!(table.shown(cx)[1], "Desk|Room|120|#SPILL!|");
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(
        (table.shown(cx), table.text(cx)),
        (filled.map(String::from).into(), text.into())
    );
}

// Failure case: rows are sorted by a column that stays as it is, and nothing happens.
#[gpui::test]
fn table_sort_detects_spill_column_and_updates_formula_output(cx: &mut TestAppContext) {
    let (table, cx) = Table::open(cx, "still.csv", "n,s\nb,=SORT(A2:A3)\na,\n");
    let still = |cx: &VisualTestContext| {
        table.page.read_with(cx, |page, _| {
            let table = page.table().unwrap();
            [0, 1].map(|col| table.held().is_still(col, table.has_names()))
        })
    };
    assert_eq!(still(cx), [false, true]);
    table.click(cx, "A2", Modifiers::none());
    table.act(cx, Act::Sort { down: false });
    assert_eq!(table.shown(cx), ["n|s", "a|a", "b|b"]);
}

// Failure case: rows and columns that come in between leave formulas on the old cells.
#[gpui::test]
fn table_row_and_column_edits_rewrite_formulas_and_mark_deleted_refs(cx: &mut TestAppContext) {
    let (table, cx) = Table::open(cx, "follow.csv", SHOP);
    table.click(cx, "B3", Modifiers::none());
    table.act(cx, Act::ColsIn { right: false });
    table.act(cx, Act::RowsIn { below: false });
    assert_eq!(table.shown(cx).last().unwrap(), "All|||||422");
    assert!(table.text(cx).ends_with("All,,,,,=SUM(F2:F5)\n"));
    table.click(cx, "D2", Modifiers::none());
    table.act(cx, Act::ColsOut);
    assert!(table.shown(cx)[1].ends_with("#REF!"));
}

// Failure cases: a change on disk is lost to what is open here, or the user's own is; the cursor
// of the bot that made it rests nowhere.
#[gpui::test]
fn table_external_reload_updates_clean_sheet_and_flags_conflict_when_dirty(
    cx: &mut TestAppContext,
) {
    let (table, cx) = Table::open(cx, "outside.csv", SHOP);
    std::fs::write(
        &table.file,
        SHOP.replace("Lamp,Light,35.5", "Lamp,Light,40"),
    )
    .unwrap();
    table.page.update(cx, |page, cx| page.load_document(cx));
    table.wait(cx, "the change", |page| {
        page.table().unwrap().now.text.contains("Light,40")
    });
    assert_eq!(table.shown(cx)[4], "All||||440");
    let change = table.page.read_with(cx, |page, _| {
        let table = page.table().unwrap();
        table.change(SHOP, &table.now).unwrap()
    });
    assert_eq!(change.what.as_deref(), Some("C3"));
    assert_eq!(super::cells_of(&change.spots[0]).unwrap().name(), "C3");

    table.click(cx, "A2", Modifiers::none());
    cx.simulate_input("Mine");
    std::fs::write(&table.file, SHOP).unwrap();
    table.page.update(cx, |page, cx| page.load_document(cx));
    table.wait(cx, "the conflict", |page| page.document.buffer.conflict);
    cx.simulate_keystrokes("enter");
    assert_eq!(table.shown(cx)[1], "Mine|Room|120|2|240");
}

// Failure cases: what was typed in the cells is missing from the source, or the other way round;
// a new table cannot be written in.
#[gpui::test]
fn table_grid_and_source_view_stay_synchronized(cx: &mut TestAppContext) {
    let name = NewFileKind::Table.default_name();
    let (table, cx) = Table::open(cx, name, "");
    assert_eq!(table.shown(cx), [""; 0]);
    cx.simulate_input("a;b");
    let switch = |cx: &mut VisualTestContext| {
        table
            .page
            .update_in(cx, |page, window, cx| page.switch_table_source(window, cx));
        cx.run_until_parked();
    };
    switch(cx);
    let input = table
        .page
        .read_with(cx, |page, _| page.document.input.clone().unwrap());
    assert_eq!(input.read_with(cx, |input, _| input.value()), "a;b\n");
    input.update_in(cx, |input, window, cx| {
        input.set_value("x,y\n1,=A2+1\n", window, cx);
    });
    switch(cx);
    assert_eq!(table.shown(cx), ["x|y", "1|2"]);
    assert_eq!(table.save(cx), "x,y\n1,=A2+1\n");
}

// Failure cases: the search looks at formulas, not at what is seen; the last find has no next;
// "mau" finds no "Màu", or "màu" finds "Mẫu".
#[gpui::test]
fn table_find_searches_displayed_values_wraps_and_handles_diacritics(cx: &mut TestAppContext) {
    let (table, cx) = Table::open(cx, "find.csv", SHOP);
    cx.simulate_keystrokes("secondary-f");
    cx.simulate_input("light");
    assert_eq!(table.picked(cx), "B3");
    cx.simulate_keystrokes("enter");
    assert_eq!(table.picked(cx), "B4");
    cx.simulate_keystrokes("enter");
    assert_eq!(table.picked(cx), "B3");
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_input("422");
    assert_eq!(table.picked(cx), "E5");
    cx.simulate_keystrokes("escape");
    cx.simulate_input("7");
    cx.simulate_keystrokes("enter");
    assert_eq!(table.shown(cx)[4], "All||||7");
    let hits = |text: &str| {
        table
            .page
            .update(cx, |page, cx| page.load_table(Held::read("Màu,Mẫu\n"), cx));
        table
            .page
            .read_with(cx, |page, _| page.table().unwrap().hits(text).len())
    };
    assert_eq!(["mau", "Màu", "ma"].map(hits), [2, 1, 2]);
}

// Failure cases: a click on the empty page under the last row picks that row; a dragged edge
// starts a selection.
#[gpui::test]
fn table_pointer_selects_headers_resizes_columns_and_ignores_empty_space(cx: &mut TestAppContext) {
    let (table, cx) = Table::open(cx, "pointer.csv", SHOP);
    let origin = table
        .page
        .read_with(cx, |page, _| page.table().unwrap().scroll.bounds().origin);
    let cell = table.at(cx, "C3");
    cx.simulate_click(point(cell.x, origin.y + px(10.0)), Modifiers::none());
    assert_eq!(table.picked(cx), "C1:C5");
    let next = table.at(cx, "D3");
    cx.simulate_click(point(next.x, origin.y + px(10.0)), Modifiers::shift());
    assert_eq!(table.picked(cx), "C1:D5");
    cx.simulate_click(point(origin.x + px(10.0), cell.y), Modifiers::none());
    assert_eq!(table.picked(cx), "A3:E3");
    let width = |cx: &VisualTestContext| {
        table
            .page
            .read_with(cx, |page, _| page.table().unwrap().width(2))
    };
    let before = width(cx);
    let edge = table.page.read_with(cx, |page, _| {
        let area = super::cells_of("cells-C1").unwrap();
        page.table().unwrap().layout().bounds(area).right()
    });
    let edge = origin + point(edge, px(10.0));
    cx.simulate_mouse_down(edge, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(
        edge + point(px(40.0), px(0.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_up(
        edge + point(px(40.0), px(0.0)),
        MouseButton::Left,
        Modifiers::none(),
    );
    assert_eq!(width(cx), before + 40.0);
    assert_eq!(table.picked(cx), "A3:E3");

    table.click(cx, "B3", Modifiers::none());
    table.act(cx, Act::ShowOnly);
    let last = table.at(cx, "B4");
    cx.simulate_click(last + point(px(0.0), px(200.0)), Modifiers::none());
    assert_eq!(table.picked(cx), "B3");
}
