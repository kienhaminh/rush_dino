//! Export: a file of My Space as one that others can open. Each kind has the types that fit it, in
//! one menu of the header. The file is written while the user picks where it goes.
use futures::future::BoxFuture;
use gpui::{AnyElement, Context, IntoElement as _, Window};
use gpui_component::Disableable as _;
use gpui_component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit_assets::IconName as KitIcon;

use super::header::notice_line;
use super::{FileKind, FilePage, spawn_api};
use crate::theme::{RushTheme, action_icon};

/// What a file is exported as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Format {
    Excel,
    /// A table with what its formulas give in their place.
    Results,
    Word,
    PowerPoint,
    /// A page with all it loads in one file.
    Page,
    Pdf,
    /// The picked frame or slide as a picture.
    Picture,
    /// The picked frame as the drawing it is.
    Drawing,
}

/// A written file, and what there is to say about it.
pub(super) struct Exported {
    pub bytes: Vec<u8>,
    pub note: Option<String>,
}

impl From<Vec<u8>> for Exported {
    fn from(bytes: Vec<u8>) -> Self {
        Self { bytes, note: None }
    }
}

pub(super) type Written = Result<Exported, String>;

/// A file being written under the name it is offered with.
pub(super) struct Export {
    pub name: String,
    pub written: BoxFuture<'static, Written>,
}

#[derive(Default)]
pub(super) struct ExportState {
    running: bool,
    /// What to say about the last one, and whether it failed.
    said: Option<(String, bool)>,
}

impl ExportState {
    pub(super) fn is_running(&self) -> bool {
        self.running
    }
}

/// Does what takes a while off the threads that wait for others.
pub(super) async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|error| error.to_string())?
}

/// Says which files an export goes without.
pub(super) fn without(missing: &[String]) -> Option<String> {
    const NAMED: usize = 3;
    let more = match missing.len().saturating_sub(NAMED) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    let named = missing[..missing.len().min(NAMED)].join(", ");
    (!missing.is_empty())
        .then(|| format!("Exported without {named}{more}, which could not be read."))
}

impl FilePage {
    /// The types the file can be exported as now, as the menu names them.
    fn export_formats(&self) -> Vec<(Format, &'static str)> {
        match self.kind {
            FileKind::Doc | FileKind::Text | FileKind::Table => self.document_formats(),
            FileKind::Canvas | FileKind::Slides => self.canvas_formats(),
            _ => Vec::new(),
        }
    }

    pub(super) fn export_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let formats = self.export_formats();
        if formats.is_empty() {
            return None;
        }
        let page = cx.entity().downgrade();
        let running = self.export.running;
        let button = action_icon("file-export", KitIcon::Download, "Export")
            .loading(running)
            .disabled(running)
            .dropdown_menu(move |menu: PopupMenu, _, _| {
                formats.iter().fold(menu, |menu, &(format, label)| {
                    let page = page.clone();
                    menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let _ = page.update(cx, |this, cx| this.export(format, window, cx));
                    }))
                })
            });
        Some(button.into_any_element())
    }

    fn start_export(
        &mut self,
        format: Format,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<Export, String> {
        if self.kind.holds_frames() {
            self.export_canvas(format, window, cx)
        } else {
            self.export_document(format, cx)
        }
    }

    /// Writes the type the menu calls `label`, for tests on a real web view.
    #[cfg(feature = "visual-snapshot")]
    pub(super) fn write_as(
        &mut self,
        label: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<BoxFuture<'static, Written>, String> {
        let formats = self.export_formats();
        let format = formats.iter().find(|(_, name)| *name == label);
        let (format, _) = format.ok_or_else(|| format!("{label} is not among {formats:?}"))?;
        Ok(self.start_export(*format, window, cx)?.written)
    }

    pub(super) fn export(&mut self, format: Format, window: &Window, cx: &mut Context<Self>) {
        if self.export.running {
            return;
        }
        match self.start_export(format, window, cx) {
            Ok(export) => self.save_export(export, cx),
            Err(error) => {
                self.export.said = Some((error, true));
                cx.notify();
            }
        }
    }

    /// Asks where the file goes while it is written.
    fn save_export(&mut self, Export { name, written }: Export, cx: &mut Context<Self>) {
        self.export = ExportState {
            running: true,
            said: None,
        };
        let folder = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
        let choice = cx.prompt_for_new_path(&folder, Some(&name));
        let (send, ready) = futures::channel::oneshot::channel();
        spawn_api(&self.app_state, cx, written, move |_, written, _| {
            let _ = send.send(written);
        });
        cx.spawn(async move |this, cx| {
            let saved: Result<Option<String>, String> = async {
                let Ok(Ok(Some(file))) = choice.await else {
                    return Ok(None);
                };
                let Exported { bytes, note } = ready
                    .await
                    .map_err(|_| "The app is closing.".to_owned())??;
                cx.background_executor()
                    .spawn(async move { std::fs::write(file, bytes) })
                    .await
                    .map_err(|error| error.to_string())?;
                Ok(note)
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                this.export.running = false;
                this.export.said = match saved {
                    Ok(note) => note.map(|note| (note, false)),
                    Err(error) => Some((format!("Could not export {name}: {error}"), true)),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn export_notice(
        &self,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (said, wrong) = self.export.said.as_ref()?;
        let hide = action_icon("file-export-hide", KitIcon::X, "Hide")
            .on_click(cx.listener(|this, _, _, cx| {
                this.export.said = None;
                cx.notify();
            }))
            .into_any_element();
        Some(notice_line(said.clone(), *wrong, vec![hide], rush))
    }
}

#[cfg(all(test, feature = "visual-snapshot"))]
mod tests;
