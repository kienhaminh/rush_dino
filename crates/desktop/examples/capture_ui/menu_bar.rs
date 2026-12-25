//! The panel under RushDino's icon in the menu bar, as tall as its content makes it.
use std::path::Path;
use std::sync::Arc;

use super::{
    apply_base_fixture, clear_server_data, fixture_agent, message, run, set_run, settle,
    setup_home_empty, setup_home_failed, setup_home_needs_provider, setup_home_needs_you,
};
use gpui::{
    AnyWindowHandle, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Pixels,
    Render, Styled as _, VisualTestAppContext, Window, div, linear_color_stop, linear_gradient,
    prelude::FluentBuilder as _, px,
};
use rushdino_desktop::{
    menu_bar::{PANEL_WIDTH, PanelView, ground, window_size},
    models::{AgentActivity, AgentMood, AgentSummary, BotTask, BotTaskWait, ChatRole},
    state::{AppState, ServerStatus},
    theme::{ActiveRushTheme as _, AppearancePreference},
};

pub const SCENE: &str = "menu_bar";
/// A display's height, so the panel is as tall as it likes.
const TALL: Pixels = px(900.0);

/// A state of the panel, and what is typed in its box.
type Shown = (&'static str, fn(&mut AppState), &'static str);

const SCENES: [Shown; 18] = [
    ("resting", resting, ""),
    ("working", working, ""),
    ("stuck", stuck, ""),
    ("needs_you", needs_you, ""),
    ("asked", asked, ""),
    ("answered", answered, ""),
    (
        "typing",
        working,
        "Nhắc Builder chạy lại test cho PR 482 rồi gửi mình bản tóm tắt trước giờ họp chiều nay",
    ),
    ("long", long, ""),
    ("many", many, ""),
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
const ON_GLASS: [&str; 6] = [
    "resting",
    "working",
    "stuck",
    "needs_you",
    "answered",
    "long",
];
/// What lies behind the panel. For a panel on glass it stands in for the glass too, which no
/// capture has: strong colours under as thin a veil as the system leaves over them.
struct Desktop {
    panel: Entity<PanelView>,
    glass: bool,
}

impl Render for Desktop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let (veil, series) = (if rush.is_dark { 0.68 } else { 0.72 }, rush.series);
        let outline = self.panel.read(cx).outline();
        div()
            .size_full()
            .bg(rush.chrome)
            .when(self.glass, |desktop| {
                desktop
                    .bg(linear_gradient(
                        160.0,
                        linear_color_stop(series.indigo, 0.1),
                        linear_color_stop(series.amber, 0.9),
                    ))
                    .child(ground(
                        outline,
                        rush.canvas.alpha(veil),
                        rush.canvas.alpha(0.0),
                        Vec::new(),
                    ))
            })
            .child(self.panel.clone())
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
                    state.runs_since.clear();
                    setup(state);
                    state.needs_you_open = false;
                    state.set_appearance(pref, None, cx);
                    cx.notify();
                });
            });
            // The app gives the window its content's height; here it is measured in a tall one.
            let (tall, view) = open(cx, app_state, TALL, text, glass);
            let height = cx.update(|app| view.read(app).fits());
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
    let (mut view, mut behind) = (None, None);
    let window: AnyWindowHandle = cx
        .open_offscreen_window(window_size(height), |window, app| {
            let panel = app.new(|cx| PanelView::new(app_state.clone(), glass, window, cx));
            panel.update(app, |panel, cx| {
                panel.point_at(PANEL_WIDTH / 2.0, cx);
                panel.unfold(cx);
                panel.focus(window, cx);
            });
            view = Some(panel.clone());
            let desktop = app.new(|_| Desktop { panel, glass });
            behind = Some(desktop.clone());
            app.new(|cx| gpui_component::Root::new(desktop, window, cx))
        })
        .expect("open the menu bar panel")
        .into();
    settle(cx);
    if !text.is_empty() {
        cx.simulate_input(window, text);
        settle(cx);
    }
    // The stand-in for the glass takes the outline that the panel drew last.
    if let Some(desktop) = behind {
        cx.update(|app| desktop.update(app, |_, cx| cx.notify()));
        settle(cx);
    }
    (window, view.expect("the panel is made with its window"))
}

fn close(cx: &mut VisualTestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, _| window.remove_window())
        .expect("close the menu bar panel");
    cx.run_until_parked();
}

/// Nothing begun, nothing asked, and the last words of a day ago.
fn resting(state: &mut AppState) {
    Arc::make_mut(&mut state.messages).truncate(3);
    state.bot_tasks.clear();
}

fn minutes_ago(minutes: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::minutes(minutes)).to_rfc3339()
}

fn task(id: &str, title: &str, status: &str, bot: &str, touched: i64) -> BotTask {
    BotTask {
        id: id.to_owned(),
        title: title.to_owned(),
        status: status.to_owned(),
        assigned_agent: Some(bot.to_owned()),
        updated_at: minutes_ago(touched),
        completed_at: (status == "completed").then(|| minutes_ago(touched)),
        ..Default::default()
    }
}

/// A bot at work since `minutes` ago.
fn busy(state: &mut AppState, id: &str, step: Option<&str>, minutes: i64) {
    let agent = agent(state, id);
    agent.mood = AgentMood::Focused;
    agent.current_step = step.map(str::to_owned);
    if step.is_none() {
        agent.activity = Some(AgentActivity::Writing);
    }
    state
        .runs_since
        .insert(format!("agent:{id}"), minutes_ago(minutes));
}

fn agent<'a>(state: &'a mut AppState, id: &str) -> &'a mut AgentSummary {
    state
        .agents
        .iter_mut()
        .find(|agent| agent.id == id)
        .expect("a bot of the fixture")
}

fn working(state: &mut AppState) {
    resting(state);
    busy(
        state,
        "linh-nguyen",
        Some("Đối chiếu số liệu từ ba kho"),
        12,
    );
    busy(state, "builder", None, 4);
    state.bot_tasks = vec![
        task(
            "w1",
            "Soạn báo cáo doanh thu quý 4",
            "in_progress",
            "linh-nguyen",
            12,
        ),
        task(
            "w2",
            "Sửa lỗi đăng nhập bằng Google",
            "in_progress",
            "builder",
            4,
        ),
        BotTask {
            wait: Some(BotTaskWait {
                state: "waiting".to_owned(),
                waiting_for: "builder".to_owned(),
                reason: "cần bản sửa đăng nhập".to_owned(),
                ..Default::default()
            }),
            ..task(
                "w3",
                "Chạy lại toàn bộ test web",
                "in_progress",
                "reviewer",
                26,
            )
        },
        task(
            "t1",
            "Viết hướng dẫn cài trên Windows",
            "todo",
            "linh-nguyen",
            200,
        ),
        task("t2", "Dọn các nhánh đã gộp", "todo", "builder", 210),
        task("t3", "Kế hoạch quý 1", "todo", "architect", 220),
        task(
            "d1",
            "Vá mất kết nối luồng sự kiện",
            "completed",
            "builder",
            18,
        ),
        task(
            "d2",
            "Tóm tắt phản hồi của khách tuần này",
            "completed",
            "linh-nguyen",
            95,
        ),
    ];
}

/// Every way for work to stop, beside work that goes on.
fn stuck(state: &mut AppState) {
    working(state);
    let paused = agent(state, "architect");
    paused.mood = AgentMood::Blocked;
    paused.active_task = Some("auto_paused_failures".to_owned());
    state.bot_tasks.extend([
        task(
            "s1",
            "Chuyển dữ liệu bot sang SQLite",
            "in_progress",
            "architect",
            70,
        ),
        BotTask {
            wait: Some(BotTaskWait {
                state: "overdue".to_owned(),
                waiting_for: "linh-nguyen".to_owned(),
                reason: "chờ bảng giá mới".to_owned(),
                due_at: Some(minutes_ago(135)),
                ..Default::default()
            }),
            ..task(
                "s2",
                "Gửi báo giá cho Minh Long",
                "in_progress",
                "build-lead",
                400,
            )
        },
        task(
            "s3",
            "Rà soát hợp đồng thuê kho",
            "in_progress",
            "reviewer",
            190,
        ),
        task(
            "n1",
            "Bản nháp thông cáo ra mắt 0.9.2",
            "needs_you",
            "linh-nguyen",
            35,
        ),
    ]);
}

fn needs_you(state: &mut AppState) {
    working(state);
    setup_home_needs_you(state);
    state.bot_tasks.push(task(
        "n1",
        "Bản nháp thông cáo ra mắt 0.9.2",
        "needs_you",
        "linh-nguyen",
        35,
    ));
}

/// Asked, and Dino has only just begun.
fn asked(state: &mut AppState) {
    working(state);
    let words = "Tuần này nhóm mình còn việc nào chưa xong?";
    let sent = message("a1", ChatRole::User, words, &minutes_ago(0));
    Arc::make_mut(&mut state.messages).push(sent);
    set_run(state, run("running", None, None));
}

fn answered(state: &mut AppState) {
    working(state);
    Arc::make_mut(&mut state.messages).extend([
        message(
            "a1",
            ChatRole::User,
            "Tuần này nhóm mình còn việc nào chưa xong?",
            &minutes_ago(3),
        ),
        message(
            "a2",
            ChatRole::Assistant,
            "Còn **3 việc** đang làm, không việc nào kẹt:\n\n- Báo cáo quý 4 xong trong chiều nay.\n- Lỗi đăng nhập Google đã có bản sửa, đang chờ Reviewer chạy test.\n- Sáng mai mình gửi bạn bản tổng hợp để xem trước cuộc họp.",
            &minutes_ago(2),
        ),
    ]);
}

/// Long names and titles in every place that takes them.
fn long(state: &mut AppState) {
    stuck(state);
    state.agents[0].name = "Dino Trợ Lý Điều Phối Công Việc Của Cả Nhóm Sản Phẩm".to_owned();
    agent(state, "linh-nguyen").name = "Chuyên viên phân tích dữ liệu khách hàng".to_owned();
    for task in &mut state.bot_tasks {
        task.title = format!(
            "{} và gửi bản tổng hợp cho cả nhóm trước cuộc họp sáng thứ Hai",
            task.title
        );
    }
    answered_long(state);
}

fn answered_long(state: &mut AppState) {
    let words = "Tổng hợp giúp mình tình hình tuần này của cả nhóm: việc nào xong, việc nào kẹt, ai đang chờ ai, và những gì mình cần quyết trước cuộc họp sáng thứ Hai với bên khách hàng.";
    let sent = message("a1", ChatRole::User, words, &minutes_ago(1));
    Arc::make_mut(&mut state.messages).push(sent);
    set_run(state, run("running", None, Some("web_search")));
}

/// More of everything than the panel has room for.
fn many(state: &mut AppState) {
    stuck(state);
    for n in 0..16 {
        let (id, name) = (format!("bot-{n}"), format!("Bot {n}"));
        state.agents.push(fixture_agent(&id, &name, "", None, None));
        if n < 5 {
            busy(state, &id, None, 30 + n);
        }
        let (stage, touched) =
            [("in_progress", 300), ("needs_you", 50), ("completed", 40)][n as usize % 3];
        let title = format!("Việc số {n} của tuần này");
        state
            .bot_tasks
            .push(task(&format!("m{n}"), &title, stage, &id, touched + n));
    }
}

/// A fresh install that has its model: Dino alone, and nothing said yet.
fn first(state: &mut AppState) {
    setup_home_empty(state);
    state.bot_tasks.clear();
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
