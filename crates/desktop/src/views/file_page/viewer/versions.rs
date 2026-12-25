//! What an Office file held after each save: looked at as its pages, and put back.
use std::path::PathBuf;

use gpui::{AnyElement, Context, IntoElement as _};

use super::{FileKind, FilePage};
use crate::models::spaces::{PageVersion, file_name, has_versions};
use crate::theme::{RushTheme, ghost_button};
use crate::views::file_page::document::{history_menu, version_label};
use crate::views::file_page::header::{KindActions, notice_line};
use crate::views::file_page::spawn_api;

/// A copy of what the file held, under the file's name.
struct Earlier {
    version: PageVersion,
    file: PathBuf,
    _made_in: tempfile::TempDir,
}

#[derive(Default)]
pub(super) struct Versions {
    /// What the file held after each save, newest first.
    kept: Vec<PageVersion>,
    asked: u64,
    /// The version on screen in place of the file.
    earlier: Option<Earlier>,
    /// Why a version could not be shown or put back.
    problem: Option<String>,
}

impl Versions {
    pub(super) fn earlier_file(&self) -> Option<&PathBuf> {
        self.earlier.as_ref().map(|earlier| &earlier.file)
    }
}

impl FilePage {
    /// Reads what versions there are, after the file was read.
    pub(super) fn load_office_versions(&mut self, cx: &mut Context<Self>) {
        if self.kind != FileKind::Office || !has_versions(&self.path) {
            return;
        }
        let Some(api) = self.api(cx) else { return };
        let state = &mut self.viewer.versions;
        state.asked += 1;
        let (asked, epoch) = (state.asked, self.path_epoch);
        let (space, path) = (self.space_id.clone(), self.path.clone());
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_versions(&space, &path).await },
            move |this, result, _| {
                let state = &mut this.viewer.versions;
                if this.path_epoch == epoch
                    && state.asked == asked
                    && let Ok(versions) = result
                {
                    state.kept = versions;
                }
            },
        );
    }

    /// Puts a version on screen; the newest one is the file itself.
    fn look_at_office_version(&mut self, id: &str, cx: &mut Context<Self>) {
        let state = &mut self.viewer.versions;
        state.problem = None;
        let place = state.kept.iter().position(|version| version.id == id);
        let Some(version) = place.filter(|at| *at > 0).map(|at| state.kept[at].clone()) else {
            return self.close_office_version(cx);
        };
        let Some(api) = self.api(cx) else { return };
        let epoch = self.path_epoch;
        let (space, path) = (self.space_id.clone(), self.path.clone());
        spawn_api(
            &self.app_state,
            cx,
            async move {
                let folder = tempfile::tempdir().map_err(|error| error.to_string())?;
                let file = folder.path().join(file_name(&path));
                let copied = api.space_version_copy(&space, &path, &version.id, file.clone());
                copied.await.map_err(|error| error.message)?;
                Ok::<_, String>(Earlier {
                    version,
                    file,
                    _made_in: folder,
                })
            },
            move |this, result, cx| {
                if this.path_epoch != epoch {
                    return;
                }
                match result {
                    Ok(earlier) => {
                        this.viewer.versions.earlier = Some(earlier);
                        this.load_viewer(cx);
                    }
                    Err(error) => this.viewer.versions.problem = Some(error),
                }
            },
        );
    }

    fn close_office_version(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.viewer.versions;
        (state.earlier, state.problem) = (None, None);
        self.load_viewer(cx);
        cx.notify();
    }

    /// Gives the file what is on screen. What it holds now stays among the versions.
    fn restore_office_version(&mut self, cx: &mut Context<Self>) {
        let (Some(earlier), Some(api)) = (&self.viewer.versions.earlier, self.api(cx)) else {
            return;
        };
        let (epoch, id) = (self.path_epoch, earlier.version.id.clone());
        let (space, path) = (self.space_id.clone(), self.path.clone());
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_restore_version(&space, &path, &id).await },
            move |this, result, cx| {
                if this.path_epoch != epoch {
                    return;
                }
                match result {
                    Ok(()) => this.close_office_version(cx),
                    Err(error) => this.viewer.versions.problem = Some(error.message),
                }
            },
        );
    }

    /// The History button, once there is a version to go back to.
    pub(in super::super) fn office_actions(&self, cx: &mut Context<Self>) -> KindActions {
        let state = &self.viewer.versions;
        let menu = (state.kept.len() > 1).then(|| {
            history_menu(
                state.earlier.is_some(),
                |this| {
                    let state = &this.viewer.versions;
                    let earlier = state.earlier.as_ref();
                    (&state.kept, earlier.map(|earlier| &earlier.version))
                },
                Self::look_at_office_version,
                cx,
            )
        });
        KindActions {
            tools: menu.into_iter().collect(),
            named: Vec::new(),
        }
    }

    pub(super) fn office_version_notice(
        &self,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = &self.viewer.versions;
        let Some(earlier) = &state.earlier else {
            let problem = state.problem.clone()?;
            return Some(notice_line(problem, true, Vec::new(), rush));
        };
        let actions = vec![
            ghost_button("file-version-close")
                .label("Back to Now")
                .on_click(cx.listener(|this, _, _, cx| this.close_office_version(cx)))
                .into_any_element(),
            ghost_button("file-version-restore")
                .label("Restore This Version")
                .on_click(cx.listener(|this, _, _, cx| this.restore_office_version(cx)))
                .into_any_element(),
        ];
        let said = state.problem.clone().unwrap_or_else(|| {
            let label = version_label(&earlier.version, self, cx);
            format!("Earlier version: {label}")
        });
        Some(notice_line(said, state.problem.is_some(), actions, rush))
    }
}

#[cfg(all(test, feature = "visual-snapshot"))]
mod tests {
    use std::time::{Duration, Instant};

    use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};

    use super::*;
    use crate::client::ApiClient;
    use crate::state::AppState;

    /// Runs the page until `ready`: files are read and written on the app's own threads.
    fn wait(
        page: &Entity<FilePage>,
        cx: &mut VisualTestContext,
        what: &str,
        ready: impl Fn(&FilePage) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            if page.read_with(cx, |page, _| ready(page)) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    // Failure case: a bot spoils a contract in Word and there is no way back to what it was.
    #[gpui::test]
    fn an_office_file_goes_back_to_what_it_held_before(cx: &mut TestAppContext) {
        // Nothing listens there: My Space needs no server.
        let api = ApiClient::new("http://127.0.0.1:1", &"68".repeat(32)).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let space = runtime.block_on(async { api.personal_space().await.unwrap().id });
        let file = api.local_space_path(&space, "").unwrap().join("Deal.docx");
        std::fs::write(&file, "as signed").unwrap();
        runtime
            .block_on(api.space_write_file_force(&space, "Deal.docx", "spoiled".into()))
            .unwrap();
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
            FilePage::new(
                state,
                space,
                "Deal.docx".into(),
                FileKind::Office,
                window,
                cx,
            )
        });
        wait(&page, cx, "the versions", |page| {
            page.viewer.versions.kept.len() == 2
        });
        let oldest = page.read_with(cx, |page, _| page.viewer.versions.kept[1].id.clone());

        page.update(cx, |page, cx| page.look_at_office_version(&oldest, cx));
        wait(&page, cx, "the earlier version", |page| {
            page.viewer.versions.earlier.is_some()
        });
        page.read_with(cx, |page, cx| {
            let shown = page.viewed_file(cx).unwrap().unwrap();
            assert_eq!(shown.file_name().unwrap(), "Deal.docx");
            assert_eq!(std::fs::read(shown).unwrap(), b"as signed");
        });
        assert_eq!(std::fs::read(&file).unwrap(), b"spoiled", "only shown");

        page.update(cx, |page, cx| page.restore_office_version(cx));
        wait(&page, cx, "the file as it was", |page| {
            page.viewer.versions.earlier.is_none() && page.viewer.versions.kept.len() == 3
        });
        assert_eq!(std::fs::read(&file).unwrap(), b"as signed");
        page.read_with(cx, |page, _| {
            assert_eq!(page.viewer.versions.problem, None);
        });
    }
}
