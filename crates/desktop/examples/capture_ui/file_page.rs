//! Opens the app on a file's page, as a click in My Space does, and fills it with a fixture.
use gpui::{AnyWindowHandle, AppContext as _, Entity, VisualTestAppContext, px, size};
use gpui_component::Root;
use rushdino_desktop::{
    models::cursors::{Change, CursorAction, CursorBoard, CursorStep, FileCursor},
    shell::RootShell,
    state::AppState,
    views::file_page::{FilePage, snapshot},
};
use std::{cell::RefCell, rc::Rc};

use super::{click, settle};
use rushdino_desktop::models::spaces::FileDetail;

/// The app's window on the page of `path` in `space`, and that page.
pub fn open(
    cx: &mut VisualTestAppContext,
    app_state: &Entity<AppState>,
    (space, path): (&str, &str),
    (width, height): (f32, f32),
    detail: Option<FileDetail>,
    contents: snapshot::Contents,
) -> (AnyWindowHandle, Entity<FilePage>) {
    cx.update(|app| {
        app_state.update(app, |state, _| snapshot::request(state, space, path));
    });
    let shell: Rc<RefCell<Option<Entity<RootShell>>>> = Rc::new(RefCell::new(None));
    let opened = shell.clone();
    let window: AnyWindowHandle = cx
        .open_offscreen_window(size(px(width), px(height)), |window, app| {
            let shell = app.new(|cx| RootShell::new(app_state.clone(), window, cx));
            *opened.borrow_mut() = Some(shell.clone());
            app.new(|cx| Root::new(shell, window, cx))
        })
        .expect("open the app")
        .into();
    cx.update_window(window, |_, window, app| window.simulate_next_frame(app))
        .expect("initial frame");
    settle(cx);
    let shell = shell.borrow_mut().take().expect("shell");
    let page = cx
        .update(|app| shell.read(app).file_page(app))
        .expect("the file's page is open");
    cx.update_window(window, |_, window, app| {
        snapshot::fill(&page, detail, contents, window, app)
    })
    .expect("fill the page");
    settle(cx);
    // What the page measured in that frame shows in the next one.
    cx.update_window(window, |_, window, app| window.simulate_next_frame(app))
        .expect("next frame");
    settle(cx);
    (window, page)
}

/// Bots at work in the file at `path`, each with the place it took on: the first one just made
/// `changes`, the others have not touched the file yet.
pub fn at_work(path: &str, bots: &[(&str, &str)], changes: Vec<Change>) -> CursorBoard {
    let now = std::time::Instant::now();
    let mut board = CursorBoard::default();
    let cursor = |(ix, (bot, area)): (usize, &(&str, &str))| {
        let wrote = (ix == 0).then(|| CursorStep {
            seq: 1,
            action: CursorAction::Edit,
            path: Some(path.to_owned()),
            ..CursorStep::default()
        });
        FileCursor {
            bot_id: (*bot).to_owned(),
            active: true,
            doing: wrote.clone(),
            at: wrote,
            area: Some((*area).to_owned()),
        }
    };
    board.apply(bots.iter().enumerate().map(cursor).collect(), now);
    board.note_changes(path, changes, now);
    board
}

/// Goes Back with the button in the page's header: the folder returns, with the app sidebar the
/// file had covered.
pub fn back(cx: &mut VisualTestAppContext, app_state: &Entity<AppState>, window: AnyWindowHandle) {
    let sidebar = |cx: &mut VisualTestAppContext| {
        cx.update(|app| {
            let state = app_state.read(app);
            (state.file_page.is_some(), state.sidebar.visible())
        })
    };
    assert_eq!(sidebar(cx), (true, false), "a file has the whole window");
    // Just past the traffic lights, where the sidebar's own button would be.
    click(cx, window, 106.0, 22.0);
    assert_eq!(sidebar(cx), (false, true), "Back brings the sidebar");
}

/// Closes the window and leaves no file open for the next scene.
pub fn close(cx: &mut VisualTestAppContext, app_state: &Entity<AppState>, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, _| window.remove_window())
        .expect("close the app");
    cx.update(|app| {
        app_state.update(app, |state, _| {
            state.file_page = None;
            state.file_request = None;
            state.file_panel = false;
            state.sidebar.cover(false, None);
        });
    });
    cx.run_until_parked();
}
