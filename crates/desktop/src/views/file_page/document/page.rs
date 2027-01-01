//! A page (`.html`) of My Space: it opens running where this computer can run it, with its source
//! one click behind, and what it held after each save can be looked at and put back.

use gpui::{AnyElement, App, AppContext as _, Context, Entity, IntoElement as _, Window, px};
use gpui_component::{Selectable as _, input::TextareaState};
use gpui_kit_assets::IconName as KitIcon;

use super::super::header::notice_line;
use super::super::table::Held;
use super::super::{FilePage, spawn_api};
use crate::models::spaces::{
    PageVersion, SavedBy, ago, has_versions, is_page, join_path, parent_path,
};
use crate::runtime::sandbox::RUNS;
use crate::theme::menu::{DropdownMenu as _, Menu, MenuItem};
use crate::theme::{RushTheme, action_icon, ghost_button};

#[cfg(target_os = "macos")]
use super::running::Running;

/// What the file page keeps for a page beside its text.
#[derive(Default)]
pub(super) struct PageState {
    /// The source is on screen instead of the running page.
    source: bool,
    /// What the page held after each save, newest first.
    versions: Vec<PageVersion>,
    versions_asked: u64,
    /// The version on screen in place of the file.
    pub(super) earlier: Option<Earlier>,
    /// What went wrong in the page as it runs now.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) problems: Vec<String>,
    pub(super) problems_hidden: bool,
    /// Why the page is not running, when it should be.
    pub(super) failed: Option<String>,
    #[cfg(target_os = "macos")]
    pub(super) running: Option<Running>,
    #[cfg(target_os = "macos")]
    pub(super) starting: bool,
}

pub(super) struct Earlier {
    expected: Option<String>,
    pub(super) version: PageVersion,
    pub(super) text: String,
    /// Its source, once it is on screen.
    input: Option<Entity<TextareaState>>,
}

impl PageState {
    pub(super) fn shows_running(&self) -> bool {
        RUNS && !self.source && self.failed.is_none()
    }

    /// Keeps what went wrong, once.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn told(&mut self, problem: String) {
        if !self.problems.contains(&problem) {
            self.problems.push(problem);
        }
    }

    #[cfg(feature = "visual-snapshot")]
    pub(super) fn fill(&mut self, versions: Vec<PageVersion>, earlier: Option<String>) {
        self.earlier = earlier.map(|text| Earlier {
            expected: None,
            version: versions[1].clone(),
            text,
            input: None,
        });
        self.versions = versions;
    }

    #[cfg(feature = "visual-snapshot")]
    pub(super) fn snapshot(&self) -> Result<(Option<String>, Vec<String>), String> {
        if let Some(failed) = &self.failed {
            return Err(failed.clone());
        }
        #[cfg(target_os = "macos")]
        let shown = self.running.as_ref().and_then(Running::shown);
        #[cfg(not(target_os = "macos"))]
        let shown = None;
        Ok((shown, self.problems.clone()))
    }

    /// The page left the screen: it goes on, without a sound.
    pub(super) fn hidden(&self) {
        #[cfg(target_os = "macos")]
        if let Some(running) = &self.running {
            running.quiet(true);
        }
    }
}

/// Who made a version, as the user knows them.
fn who(by: &SavedBy, page: &FilePage, cx: &App) -> String {
    match by {
        SavedBy::You => "You".to_owned(),
        SavedBy::Bot(id) => page
            .app_state
            .read(cx)
            .agents
            .iter()
            .find(|agent| &agent.id == id)
            .map_or_else(|| "A bot".to_owned(), |agent| agent.name.clone()),
        SavedBy::Elsewhere => "Outside RushDino".to_owned(),
    }
}

/// "Mira, 5m ago"
pub(in super::super) fn version_label(version: &PageVersion, page: &FilePage, cx: &App) -> String {
    let who = who(&version.by, page, cx);
    let when = ago(&version.saved_at, chrono::Utc::now());
    match when.as_str() {
        "" => who,
        "now" => format!("{who}, just now"),
        "yesterday" => format!("{who}, yesterday"),
        _ => format!("{who}, {when} ago"),
    }
}

/// The versions a menu lists, newest first, and the earlier one on screen.
type Versions = fn(&FilePage) -> (&[PageVersion], Option<&PageVersion>);

/// The header's History button. `pick` hears the id of the version to put on screen.
pub(in super::super) fn history_menu(
    earlier: bool,
    versions: Versions,
    pick: fn(&mut FilePage, &str, &mut Context<FilePage>),
    cx: &mut Context<FilePage>,
) -> AnyElement {
    let page = cx.entity().downgrade();
    action_icon("file-history", KitIcon::RotateCcwClock, "History")
        .selected(earlier)
        .dropdown_menu(move |menu: Menu, _, cx| {
            let rows = page
                .read_with(cx, |this, cx| {
                    let (versions, earlier) = versions(this);
                    let shown = earlier.or(versions.first()).map(|v| &v.id);
                    versions
                        .iter()
                        .map(|version| {
                            let label = version_label(version, this, cx);
                            (version.id.clone(), label, shown == Some(&version.id))
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            rows.into_iter()
                .fold(menu.scrolls_past(px(360.0)), |menu, (id, label, shown)| {
                    let page = page.clone();
                    menu.item(
                        MenuItem::new(label)
                            .checked(shown)
                            .on_click(move |_, _, cx| {
                                let _ = page.update(cx, |this, cx| pick(this, &id, cx));
                            }),
                    )
                })
        })
        .into_any_element()
}

impl FilePage {
    /// All of the file is here, not only its beginning.
    fn has_whole_text(&self) -> bool {
        self.document.is_loaded() && !self.document.is_partial()
    }

    /// Reads what versions there are, after the page was read or saved.
    pub(super) fn load_versions(&mut self, cx: &mut Context<Self>) {
        if !has_versions(&self.path) {
            return;
        }
        let Some(api) = self.api(cx) else { return };
        let state = &mut self.document.page;
        state.versions_asked += 1;
        let asked = state.versions_asked;
        let path_epoch = self.path_epoch;
        let (id, path) = (self.space_id.clone(), self.path.clone());
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_versions(&id, &path).await },
            move |this, result, _| {
                let state = &mut this.document.page;
                if this.path_epoch == path_epoch
                    && state.versions_asked == asked
                    && let Ok(versions) = result
                {
                    state.versions = versions;
                }
            },
        );
    }

    /// Puts a version on screen; the newest one is the file itself.
    pub(in crate::views::file_page) fn artifact_versions(&self) -> (&[PageVersion], Option<&str>) {
        let state = &self.document.page;
        (
            &state.versions,
            state.earlier.as_ref().map(|e| e.version.id.as_str()),
        )
    }

    pub(in crate::views::file_page) fn look_at_version(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.document.page;
        let place = state.versions.iter().position(|version| version.id == id);
        let Some(version) = place.filter(|at| *at > 0).map(|at| &state.versions[at]) else {
            state.earlier = None;
            cx.notify();
            return;
        };
        let version = version.clone();
        let expected = self.document.buffer.modified_at.clone();
        let Some(api) = self.api(cx) else { return };
        let path_epoch = self.path_epoch;
        let (space, path, id) = (self.space_id.clone(), self.path.clone(), id.to_owned());
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_version_text(&space, &path, &id).await },
            move |this, result, _| {
                if this.path_epoch != path_epoch {
                    return;
                }
                match result {
                    Ok(text) => {
                        this.document.page.earlier = Some(Earlier {
                            expected,
                            version,
                            text,
                            input: None,
                        });
                    }
                    Err(err) => this.document.buffer.error = Some(err.message),
                }
            },
        );
    }

    /// Saves the version on screen as the page, which keeps the versions after it too.
    fn restore_version(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.dirty(cx) || self.document.is_saving() {
            return;
        }
        let Some(earlier) = self.document.page.earlier.take() else {
            return;
        };
        if earlier.expected != self.document.buffer.modified_at {
            self.document.buffer.error =
                Some("The file changed. Review the latest version before restoring.".into());
            cx.notify();
            return;
        }
        if self.document.cells().is_some() {
            self.load_table(Held::open(&earlier.text, false), cx);
        } else if let Some(input) = self.document.input.clone() {
            input.update(cx, |input, cx| {
                input.set_value(earlier.text.clone(), window, cx)
            });
            if let Some(rich) = self.document.rich.clone() {
                self.set_rich_text(&rich, &earlier.text, cx);
                self.track_markdown_draft(cx);
            }
        }
        self.save_document(cx);
        cx.notify();
    }

    /// History, once there is a version to go back to, and the switch between the running page
    /// and its source.
    pub(super) fn page_actions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut actions = Vec::new();
        if !has_versions(&self.path) || !self.has_whole_text() {
            return actions;
        }
        let state = &self.document.page;
        if state.versions.len() > 1 && !self.has_thread_history() {
            actions.push(history_menu(
                state.earlier.is_some(),
                |this| {
                    let state = &this.document.page;
                    let earlier = state.earlier.as_ref().map(|e| &e.version);
                    (&state.versions, earlier)
                },
                Self::look_at_version,
                cx,
            ));
        }
        if RUNS && is_page(&self.path) && state.failed.is_none() {
            let source = state.source;
            actions.push(
                action_icon(
                    "file-page-source",
                    KitIcon::CodeXml,
                    if source { "Show page" } else { "Show source" },
                )
                .selected(source)
                .toggled(source)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.document.page.source = !source;
                    this.document.page.hidden();
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        actions
    }

    /// What there is to say about the page on screen: that it is an earlier version, or what
    /// went wrong in it.
    pub(super) fn page_notice(
        &self,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !has_versions(&self.path) {
            return None;
        }
        let state = &self.document.page;
        if let Some(earlier) = &state.earlier {
            let label = version_label(&earlier.version, self, cx);
            let edited = self.document.dirty(cx);
            let mut actions = vec![
                ghost_button("file-version-close")
                    .label("Back to Now")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.document.page.earlier = None;
                        cx.notify();
                    }))
                    .into_any_element(),
            ];
            if !edited {
                actions.push(
                    ghost_button("file-version-restore")
                        .label("Restore This Version")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.restore_version(window, cx)),
                        )
                        .into_any_element(),
                );
            }
            let said = if edited {
                format!("Earlier version: {label}. Save your edits before restoring it.")
            } else {
                format!("Earlier version: {label}")
            };
            return Some(notice_line(said, false, actions, rush));
        }
        if let Some(failed) = &state.failed {
            let again = ghost_button("file-page-again")
                .label("Run Again")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.document.page.failed = None;
                    cx.notify();
                }))
                .into_any_element();
            return Some(notice_line(failed.clone(), true, vec![again], rush));
        }
        if !state.shows_running() || state.problems_hidden {
            return None;
        }
        let first = state.problems.first()?;
        let said = match state.problems.len() {
            1 => format!("Something in this page failed: {first}"),
            count => format!("{count} things in this page failed. First: {first}"),
        };
        let actions = vec![
            ghost_button("file-page-ask")
                .label("Ask the Team to Fix It")
                .on_click(cx.listener(|this, _, window, cx| this.ask_for_a_fix(window, cx)))
                .into_any_element(),
            action_icon("file-page-problems-hide", KitIcon::X, "Hide")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.document.page.problems_hidden = true;
                    cx.notify();
                }))
                .into_any_element(),
        ];
        Some(notice_line(said, false, actions, rush))
    }

    /// Opens the file a link of an Office file leads to; `path` starts at the file's folder.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(in crate::views::file_page) fn open_beside(&mut self, path: &str, cx: &mut Context<Self>) {
        let full = join_path(parent_path(&self.path), path);
        self.open_linked(&full, &format!("./{path}"), cx);
    }

    /// Opens the file at `path`, or says that a link leads to `shown`, which is not there.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn open_linked(&mut self, path: &str, shown: &str, cx: &mut Context<Self>) {
        let there = self
            .api(cx)
            .and_then(|api| api.local_space_path(&self.space_id, path).ok())
            .is_some_and(|file| file.is_file());
        if there {
            let space_id = self.space_id.clone();
            self.app_state
                .update(cx, |state, cx| state.open_file(&space_id, path, cx));
        } else {
            let problem = format!("A link leads to {shown}, which is not there");
            self.document.page.told(problem);
            cx.notify();
        }
    }

    /// Opens the team chat with the problems written out, for the user to send.
    fn ask_for_a_fix(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let problems = &self.document.page.problems;
        let text = format!("Fix what fails in this page:\n{}", problems.join("\n"));
        self.team
            .update(cx, |team, cx| team.suggest(text, window, cx));
        self.app_state.update(cx, |state, cx| {
            state.file_panel = true;
            cx.notify();
        });
    }

    /// The running page. `None` leaves the file to its source.
    pub(super) fn render_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        #[cfg(target_os = "macos")]
        if is_page(&self.path) && self.has_whole_text() && self.document.page.shows_running() {
            return self.render_running(window, cx);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (window, cx);
        None
    }

    /// The source of the earlier version on screen.
    pub(super) fn earlier_source(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TextareaState>> {
        let earlier = self.document.page.earlier.as_mut()?;
        let text = &earlier.text;
        let input = earlier.input.get_or_insert_with(|| {
            cx.new(|cx| {
                let mut input = TextareaState::new(window, cx);
                input.set_value(text.clone(), window, cx);
                input
            })
        });
        Some(input.clone())
    }
}

#[cfg(all(test, feature = "visual-snapshot"))]
mod tests {
    use super::*;
    use crate::client::ApiClient;
    use crate::models::spaces::FileKind;
    use crate::state::AppState;
    use crate::views::file_page::FileRequest;
    use std::time::{Duration, Instant};

    /// Runs the page until `ready`: its reads and saves happen on the app's own threads.
    fn wait_for(
        cx: &mut gpui::VisualTestContext,
        page: &Entity<FilePage>,
        what: &str,
        ready: impl Fn(&FilePage, &App) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            if page.read_with(cx, &ready) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[gpui::test]
    fn open_beside_reports_missing_link_and_opens_existing_relative_file(
        cx: &mut gpui::TestAppContext,
    ) {
        let api = ApiClient::new("http://127.0.0.1:1", &"55".repeat(32)).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let space = runtime.block_on(async {
            let space = api.personal_space().await.unwrap().id;
            let folder = api.local_space_path(&space, "").unwrap().join("handbook");
            std::fs::create_dir_all(folder.join("docs")).unwrap();
            std::fs::write(folder.join("index.html"), "<a href=docs/setup.md>").unwrap();
            std::fs::write(folder.join("docs/setup.md"), "# Setup").unwrap();
            space
        });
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
        let (page, cx) = cx.add_window_view(|window, cx| {
            let path = "handbook/index.html".into();
            FilePage::new(state.clone(), space, path, FileKind::Text, window, cx)
        });
        page.update(cx, |page, cx| page.open_beside("docs/gone.md", cx));
        page.read_with(cx, |page, _| {
            let problems = &page.document.page.problems;
            assert_eq!(
                problems,
                &["A link leads to ./docs/gone.md, which is not there"]
            );
        });
        assert!(state.read_with(cx, |state, _| state.file_request.is_none()));

        page.update(cx, |page, cx| page.open_beside("docs/setup.md", cx));
        state.read_with(cx, |state, _| match &state.file_request {
            Some(FileRequest::Open(place)) => assert_eq!(place.path, "handbook/docs/setup.md"),
            other => panic!("{other:?}"),
        });
    }

    #[gpui::test]
    fn document_version_preview_and_restore_round_trip(cx: &mut gpui::TestAppContext) {
        // Nothing listens there: My Space needs no server.
        let api = ApiClient::new("http://127.0.0.1:1", &"55".repeat(32)).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (space, file) = runtime.block_on(async {
            let space = api.personal_space().await.unwrap().id;
            let file = api.local_space_path(&space, "").unwrap().join("plan.html");
            std::fs::write(&file, "<p>first").unwrap();
            api.space_write_file_force(&space, "plan.html", "<p>second".into())
                .await
                .unwrap();
            (space, file)
        });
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
        let (page, cx) = cx.add_window_view(|window, cx| {
            let path = "plan.html".into();
            FilePage::new(state, space, path, FileKind::Text, window, cx)
        });
        let versions = |page: &FilePage| page.document.page.versions.clone();
        wait_for(cx, &page, "the versions", |page, _| {
            versions(page).len() == 2
        });
        let first = page.read_with(cx, |page, _| versions(page)[1].id.clone());

        page.update(cx, |page, cx| page.look_at_version(&first, cx));
        wait_for(cx, &page, "the first version", |page, _| {
            page.document.page.earlier.is_some()
        });
        let source = page.update_in(cx, |page, window, cx| {
            page.earlier_source(window, cx).unwrap()
        });
        source.read_with(cx, |source, _| assert_eq!(source.value(), "<p>first"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "<p>second");

        // As a click does it: while the window is being updated.
        page.update_in(cx, |page, window, cx| page.restore_version(window, cx));
        wait_for(cx, &page, "the saved version", |page, _| {
            versions(page).len() == 3
        });
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "<p>first");
        page.read_with(cx, |page, cx| {
            assert!(page.document.page.earlier.is_none());
            assert_eq!(versions(page)[0].by, SavedBy::You);
            assert!(!page.document.dirty(cx));
        });

        // The newest version is the file, not an earlier one of it.
        let newest = page.read_with(cx, |page, _| versions(page)[0].id.clone());
        page.update(cx, |page, cx| page.look_at_version(&newest, cx));
        assert!(page.read_with(cx, |page, _| page.document.page.earlier.is_none()));
    }
}
