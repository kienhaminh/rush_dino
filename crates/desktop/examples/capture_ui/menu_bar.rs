//! The panel under RushDino's icon in the menu bar, as tall as its content makes it.
use std::path::Path;
use std::sync::Arc;

use gpui::{
    AnyView, AnyWindowHandle, AppContext as _, Context, Entity, IntoElement, ParentElement as _,
    Pixels, Render, Styled as _, VisualTestAppContext, Window, div, linear_color_stop,
    linear_gradient, px, size,
};
use rushdino_desktop::{
    menu_bar::{PANEL_WIDTH, PanelView, SHEET_RADIUS},
    models::{AgentActivity, AgentMood, ChatRole},
    state::{AppState, ServerStatus},
    theme::{ActiveRushTheme as _, AppearancePreference},
};
use serde_json::json;

use super::{
    apply_base_fixture, clear_server_data, fixture_agent, message, run, set_run, settle,
    setup_home_empty, setup_home_failed, setup_home_needs_provider, setup_home_needs_you,
    setup_home_table,
};

pub const SCENE: &str = "menu_bar";
/// A display's height, so the panel is as tall as it likes.
const TALL: Pixels = px(900.0);

/// A state of the panel, and what is typed in its box.
type Shown = (&'static str, fn(&mut AppState), &'static str);

const SCENES: [Shown; 18] = [
    ("resting", resting, ""),
    ("asked", asked, ""),
    ("working", working, ""),
    (
        "typing",
        working,
        "Nhắc Builder chạy lại test cho PR 482 rồi gửi mình bản tóm tắt trước giờ họp chiều nay",
    ),
    ("mention", working, "@"),
    ("needs_you", needs_you, ""),
    ("long", long, ""),
    ("table", table, ""),
    ("widget", widget, ""),
    ("failed", setup_home_failed, ""),
    ("first", first, ""),
    ("loading", loading, ""),
    ("connecting", connecting, ""),
    ("unconfigured", unconfigured, ""),
    ("unreachable", unreachable, ""),
    ("stopped", stopped, ""),
    ("no_model", setup_home_needs_provider, ""),
    ("no_model_team", no_model, ""),
];

/// The states that say most about reading on glass.
const ON_GLASS: [&str; 6] = ["resting", "working", "typing", "needs_you", "long", "table"];
/// How much of the desktop shows around the sheet.
const AROUND: Pixels = px(28.0);

/// Stands in for the system's glass, which no capture has: what lies behind in strong colours,
/// under as thin a veil as the system leaves over it.
struct Sheet(Entity<PanelView>);

impl Render for Sheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let (veil, series) = (if rush.is_dark { 0.68 } else { 0.72 }, rush.series);
        div()
            .size_full()
            .p(AROUND)
            .bg(linear_gradient(
                160.0,
                linear_color_stop(series.indigo, 0.1),
                linear_color_stop(series.amber, 0.9),
            ))
            .child(
                div()
                    .size_full()
                    .rounded(SHEET_RADIUS)
                    .bg(rush.canvas.alpha(veil))
                    .child(self.0.clone()),
            )
    }
}

pub fn capture(
    cx: &mut VisualTestAppContext,
    app_state: &Entity<AppState>,
    pref: AppearancePreference,
    mode: &str,
    dir: &Path,
) -> Vec<String> {
    let on_glass = SCENES
        .into_iter()
        .filter(|(name, ..)| ON_GLASS.contains(name))
        .map(|scene| (scene, true));
    SCENES
        .into_iter()
        .map(|scene| (scene, false))
        .chain(on_glass)
        .map(|((name, setup, text), glass)| {
            cx.update(|app| {
                app.set_reduce_motion(true);
                app_state.update(app, |state, cx| {
                    apply_base_fixture(state);
                    setup(state);
                    state.needs_you_open = false;
                    state.set_appearance(pref, None, cx);
                    cx.notify();
                });
            });
            // The app gives the window its content's height; here it is measured in a tall one.
            let (tall, view) = open(cx, app_state, TALL, text, glass);
            let height = cx.update(|app| view.read(app).height());
            close(cx, tall);
            let (window, _) = open(cx, app_state, height, text, glass);
            let kind = if glass { "glass_" } else { "" };
            let file = format!("{SCENE}_{kind}{name}_{mode}.png");
            cx.capture_screenshot(window)
                .expect("capture the menu bar panel")
                .save(dir.join(&file))
                .expect("save the menu bar panel");
            close(cx, window);
            file
        })
        .collect()
}

fn open(
    cx: &mut VisualTestAppContext,
    app_state: &Entity<AppState>,
    height: Pixels,
    text: &str,
    glass: bool,
) -> (AnyWindowHandle, Entity<PanelView>) {
    let mut view = None;
    let around = if glass { AROUND * 2.0 } else { px(0.0) };
    let window: AnyWindowHandle = cx
        .open_offscreen_window(
            size(PANEL_WIDTH + around, height + around),
            |window, app| {
                let panel = app.new(|cx| PanelView::new(app_state.clone(), glass, window, cx));
                panel.update(app, |panel, cx| panel.focus(window, cx));
                view = Some(panel.clone());
                let sheet: AnyView = if glass {
                    app.new(|_| Sheet(panel)).into()
                } else {
                    panel.into()
                };
                app.new(|cx| gpui_component::Root::new(sheet, window, cx))
            },
        )
        .expect("open the menu bar panel")
        .into();
    settle(cx);
    if !text.is_empty() {
        cx.simulate_input(window, text);
        settle(cx);
    }
    (window, view.expect("the panel is made with its window"))
}

fn close(cx: &mut VisualTestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, _| window.remove_window())
        .expect("close the menu bar panel");
    cx.run_until_parked();
}

fn resting(state: &mut AppState) {
    // Up to the answer.
    Arc::make_mut(&mut state.messages).truncate(3);
}

/// Asked, and Dino has only just begun.
fn asked(state: &mut AppState) {
    set_run(state, run("running", None, None));
}

fn working(state: &mut AppState) {
    set_run(state, run("running", None, Some("web_search")));
    busy(
        state,
        "architect",
        AgentMood::Focused,
        Some("Rà lại thứ tự khóa trong migration"),
    );
    busy(state, "builder", AgentMood::Focused, None);
    let done = chrono::Utc::now() - chrono::Duration::minutes(4);
    let reviewer = state.agents.iter_mut().find(|agent| agent.id == "reviewer");
    reviewer.expect("reviewer").last_completed_at = Some(done.to_rfc3339());
}

fn busy(state: &mut AppState, id: &str, mood: AgentMood, step: Option<&str>) {
    let agent = state
        .agents
        .iter_mut()
        .find(|agent| agent.id == id)
        .expect("a bot of the fixture");
    agent.mood = mood;
    agent.current_step = step.map(str::to_owned);
    if step.is_none() {
        agent.activity = Some(AgentActivity::Writing);
    }
}

fn needs_you(state: &mut AppState) {
    setup_home_needs_you(state);
    resting(state);
    busy(
        state,
        "builder",
        AgentMood::Focused,
        Some("Run web tests for PR #482"),
    );
    busy(state, "architect", AgentMood::Blocked, None);
}

/// Long names, a long answer, and more bots than fit on a line.
fn long(state: &mut AppState) {
    working(state);
    state.agents[0].name = "Dino Trợ Lý Điều Phối Công Việc Của Cả Nhóm Sản Phẩm".to_owned();
    state.agents[1].name = "Chuyên viên phân tích dữ liệu khách hàng".to_owned();
    for n in 0..16 {
        let (id, name) = (format!("bot-{n}"), format!("Bot {n}"));
        state.agents.push(fixture_agent(&id, &name, "", None, None));
    }
    state.messages = Arc::new(vec![
        message(
            "l1",
            ChatRole::User,
            "Tổng hợp giúp mình tình hình tuần này của cả nhóm: việc nào xong, việc nào kẹt, ai đang chờ ai, và những gì mình cần quyết trước cuộc họp sáng thứ Hai với bên khách hàng. Nhớ ghi cả các con số chi phí model của từng bot nữa nhé, càng gọn càng tốt.",
            "2026-11-29T18:03:00Z",
        ),
        message(
            "l2",
            ChatRole::Assistant,
            "Tuần này nhóm xong **9 việc**, còn **3 việc** đang làm.\n\n- PR #482 đã qua test web, đang chờ Reviewer xem lần cuối.\n- Migration khóa bảng bị kẹt vì chưa chốt thứ tự khóa.\n- Bản ghi chú 0.9.2 còn thiếu phần cài đặt trên Windows.\n\nBạn cần quyết hai chuyện trước sáng thứ Hai: có gộp PR #482 trước khi migration xong không, và có dời bản 0.9.2 sang thứ Tư không.\n\n```sh\nrushdino db status --locks\n```\n\nChi phí model tuần này thấp hơn tuần trước 12%.",
            "2026-11-29T18:05:00Z",
        ),
    ]);
}

fn table(state: &mut AppState) {
    setup_home_table(state);
}

fn widget(state: &mut AppState) {
    resting(state);
    let last = Arc::make_mut(&mut state.messages)
        .last_mut()
        .expect("an answer");
    last.content = "Mình làm sẵn một bảng tính nhỏ, bạn mở ra kéo thử nhé.".to_owned();
    last.rich_content = serde_json::from_value(json!({"blocks": [{
        "type": "ui_widget", "id": "w1", "title": "Model cost calculator",
        "spec": {}, "summary": ""
    }]}))
    .ok();
}

/// A fresh install that has its model: Dino alone, and nothing said yet.
fn first(state: &mut AppState) {
    setup_home_empty(state);
    state.agents.retain(|agent| agent.id == "main");
}

fn loading(state: &mut AppState) {
    state.messages_loaded = false;
}

fn connecting(state: &mut AppState) {
    clear_server_data(state);
    state.server_status = ServerStatus::Starting;
}

fn unconfigured(state: &mut AppState) {
    clear_server_data(state);
    state.server_status = ServerStatus::Unconfigured;
}

fn unreachable(state: &mut AppState) {
    clear_server_data(state);
    state.server_status = ServerStatus::Error(
        "error sending request for url (http://studio-mac:4100/healthz)".to_owned(),
    );
}

fn stopped(state: &mut AppState) {
    clear_server_data(state);
    state.server_status = ServerStatus::Stopped;
}

/// The last subscription signed out while the team stands.
fn no_model(state: &mut AppState) {
    let team = state.agents.clone();
    setup_home_needs_provider(state);
    state.agents = team;
}
