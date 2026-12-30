//! Links clicked in chat and feed messages: a Space file link opens that file's window, a web
//! link opens in the system browser.

use std::{collections::HashMap, path::PathBuf};

use gpui::{
    App, Global, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, RenderOnce,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _, WeakEntity,
    Window, div, img, prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, tooltip::Tooltip, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::spaces::{MessageLink, message_link};
use crate::state::AppState;
use crate::theme::{ICON_LG, RADIUS_LG, RADIUS_MD, RushTheme, TYPE_MICRO, TypeScale as _};

struct LinkTarget(WeakEntity<AppState>);
impl Global for LinkTarget {}

/// Tracks the `http(s)://` URL currently under the pointer inside rendered Markdown so
/// right-click menus can offer "Open in" (Built-in / External) and "Copy Link".
#[derive(Default)]
struct HoveredWebLink(Option<String>);
impl Global for HoveredWebLink {}

pub fn is_web_url(href: &str) -> bool {
    let lower = href.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

pub fn set_hovered_web_link(url: &str, cx: &mut App) {
    if !is_web_url(url) {
        return;
    }
    if cx.try_global::<HoveredWebLink>().is_none() {
        cx.set_global(HoveredWebLink::default());
    }
    cx.global_mut::<HoveredWebLink>().0 = Some(url.trim().to_owned());
}

pub fn clear_hovered_web_link(url: &str, cx: &mut App) {
    if let Some(state) = cx.try_global::<HoveredWebLink>()
        && state.0.as_deref() == Some(url.trim())
    {
        cx.global_mut::<HoveredWebLink>().0 = None;
    }
}

pub fn hovered_web_link(cx: &App) -> Option<String> {
    cx.try_global::<HoveredWebLink>().and_then(|s| s.0.clone())
}

fn browser_enabled(cx: &App) -> bool {
    crate::browser::AVAILABLE
        && cx
            .try_global::<LinkTarget>()
            .and_then(|target| target.0.upgrade())
            .is_some_and(|state| state.read(cx).plugins.view_enabled("browser"))
}

pub fn open_in_built_in_browser(href: &str, cx: &mut App) {
    if !browser_enabled(cx) {
        let _ = open::that(href);
        return;
    }
    let Some(target) = cx.try_global::<LinkTarget>().map(|t| t.0.clone()) else {
        let _ = open::that(href);
        return;
    };
    let url = href.trim().to_owned();
    let _ = target.update(cx, |state, cx| state.open_browser(Some(url), None, cx));
}

pub fn open_external_link(href: &str) {
    let _ = open::that(href.trim());
}

/// Shared right-click menu items for any `http(s)://` link: "Open in" submenu (Built-in /
/// External) and "Copy Link".
pub fn web_link_context_menu(
    menu: crate::theme::menu::Menu,
    href: String,
    cx: &App,
) -> crate::theme::menu::Menu {
    use crate::theme::menu::{Menu, MenuItem};
    let built_in_url = href.clone();
    let external_url = href.clone();
    let copy_url = href;
    let external = MenuItem::new("External Browser").on_click(move |_, _, _| {
        open_external_link(&external_url);
    });
    let menu = if browser_enabled(cx) {
        let open_in = Menu::default()
            .item(
                MenuItem::new("Built-in Browser")
                    .on_click(move |_, _, cx| open_in_built_in_browser(&built_in_url, cx)),
            )
            .item(external);
        menu.submenu("Open in", open_in)
    } else {
        menu.item(external)
    };
    menu.item(MenuItem::new("Copy Link").on_click(move |_, _, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_url.clone()));
    }))
}

#[derive(Clone)]
enum SourceImageState {
    Loading,
    Ready(PathBuf),
    Failed,
}

#[derive(Default)]
struct SourceImageCache(HashMap<String, SourceImageState>);
impl Global for SourceImageCache {}

/// Resolves and caches a local file path for a `rushdino://source/<id>` image attachment.
pub fn ensure_source_image_preview(id: &str, cx: &mut App) -> Option<PathBuf> {
    if id.len() != 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    if let Some(cache) = cx.try_global::<SourceImageCache>()
        && let Some(entry) = cache.0.get(id)
    {
        return match entry {
            SourceImageState::Ready(path) => Some(path.clone()),
            SourceImageState::Loading | SourceImageState::Failed => None,
        };
    }
    let target = cx.try_global::<LinkTarget>().map(|t| t.0.clone())?;
    let source_id = id.to_owned();
    let api = target
        .read_with(cx, |state, _| state.api.clone())
        .ok()
        .flatten()?;
    if cx.try_global::<SourceImageCache>().is_none() {
        cx.set_global(SourceImageCache::default());
    }
    cx.global_mut::<SourceImageCache>()
        .0
        .insert(source_id.clone(), SourceImageState::Loading);
    let _ = target.update(cx, |state, cx| {
        let key = source_id.clone();
        state.spawn_tokio(
            cx,
            async move { api.download_context_source(&source_id).await },
            move |_, result, cx| {
                if cx.try_global::<SourceImageCache>().is_none() {
                    cx.set_global(SourceImageCache::default());
                }
                let next = match result {
                    Ok(path) => SourceImageState::Ready(path),
                    Err(_) => SourceImageState::Failed,
                };
                cx.global_mut::<SourceImageCache>().0.insert(key, next);
                cx.notify();
                cx.refresh_windows();
            },
        );
    });
    None
}

/// Clickable thumbnail/image preview for an uploaded `rushdino://source/` image attachment.
#[derive(IntoElement)]
pub struct SourceImagePreview {
    pub element_id: SharedString,
    pub source_id: String,
    pub href: String,
    pub name: String,
    pub rush: RushTheme,
    pub multi_tile: bool,
}

impl RenderOnce for SourceImagePreview {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let local_path = ensure_source_image_preview(&self.source_id, cx);
        let href = self.href.clone();
        let tooltip_name = self.name.clone();
        let fallback_name = self.name.clone();
        let rush = self.rush;
        let multi_tile = self.multi_tile;

        let placeholder = move || {
            v_flex()
                .when(multi_tile, |el| el.size(px(120.0)).p_2())
                .when(!multi_tile, |el| el.w(px(200.0)).h(px(120.0)).p_3())
                .gap_1p5()
                .items_center()
                .justify_center()
                .child(
                    Icon::new(KitIcon::Image)
                        .size(ICON_LG)
                        .text_color(rush.icon),
                )
                .child(
                    div()
                        .max_w_full()
                        .truncate()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(fallback_name.clone()),
                )
                .into_any_element()
        };

        let radius = if multi_tile { RADIUS_MD } else { RADIUS_LG };
        let content = if let Some(path) = local_path {
            let media = if multi_tile {
                img(path)
                    .size(px(120.0))
                    .rounded(radius)
                    .object_fit(ObjectFit::Cover)
                    .with_fallback(placeholder)
            } else {
                img(path)
                    .max_w(px(280.0))
                    .max_h(px(220.0))
                    .rounded(radius)
                    .object_fit(ObjectFit::Contain)
                    .with_fallback(placeholder)
            };
            div()
                .flex()
                .items_center()
                .justify_center()
                .child(media)
                .into_any_element()
        } else {
            placeholder()
        };

        div()
            .id(self.element_id)
            .rounded(if multi_tile { RADIUS_MD } else { RADIUS_LG })
            .bg(rush.sunken)
            .border_1()
            .border_color(rush.hair)
            .overflow_hidden()
            .cursor_pointer()
            .tooltip(move |window, cx| Tooltip::new(tooltip_name.clone()).build(window, cx))
            .on_click(move |_, _, cx| open_message_link(&href, cx))
            .child(content)
    }
}

/// Lets message links reach the app state; called once at startup.
pub fn init(app_state: WeakEntity<AppState>, cx: &mut App) {
    cx.set_global(LinkTarget(app_state));
}

/// Opens a link clicked in a message.
pub fn open_message_link(href: &str, cx: &mut App) {
    if let Some(id) = href.strip_prefix("rushdino://source/") {
        if id.len() != 64
            || !id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return;
        }
        let Some(target) = cx.try_global::<LinkTarget>().map(|t| t.0.clone()) else {
            return;
        };
        let id = id.to_owned();
        let _ = target.update(cx, |state, cx| {
            open_context_source(state, id, cx);
        });
        return;
    }
    match message_link(href) {
        MessageLink::SpaceFile { space_id, path } => {
            let Some(target) = cx.try_global::<LinkTarget>().map(|t| t.0.clone()) else {
                return;
            };
            if let Some(state) = target.upgrade()
                && super::file_page::open_artifact(state, &space_id, &path, cx)
            {
                return;
            }
            let _ = target.update(cx, |state, cx| state.open_file(&space_id, &path, cx));
        }
        MessageLink::LocalFile(path) => {
            let Some(target) = cx.try_global::<LinkTarget>().map(|t| t.0.clone()) else {
                return;
            };
            let _ = target.update(cx, |state, cx| open_local_file_link(state, path, cx));
        }
        MessageLink::External => {
            if is_web_url(href) && crate::browser::AVAILABLE {
                open_in_built_in_browser(href, cx);
            } else {
                let _ = open::that(href);
            }
        }
        MessageLink::Ignored => {}
    }
}

fn open_local_file_link(state: &mut AppState, path: PathBuf, cx: &mut gpui::Context<AppState>) {
    let personal_id = crate::models::spaces::FolderSpace::PERSONAL_ID;
    if let Some(rel) = state
        .api
        .as_ref()
        .and_then(|api| api.local_space_relative_path(personal_id, &path))
    {
        state.open_file(personal_id, &rel, cx);
        return;
    }
    if !path.exists() {
        state.last_error = Some(format!("File not found: {}", path.display()));
        cx.notify();
        return;
    }
    let result = if path.is_file() && crate::models::spaces::is_safe_openable_local_file(&path) {
        open::that(&path).map_err(|err| format!("Could not open file: {err}"))
    } else {
        reveal_source(&path).map_err(|err| format!("Could not reveal file: {err}"))
    };
    if let Err(err) = result {
        state.last_error = Some(err);
        cx.notify();
    }
}

/// Reads a Space file's text for a widget that shows it, then hands the text (or why it
/// could not be read) to `done`.
pub(crate) fn read_space_text(
    space_id: String,
    path: String,
    cx: &mut App,
    done: impl FnOnce(Result<String, String>, &mut App) + 'static,
) {
    if !crate::models::spaces::space_relative_path(&path) {
        done(Err("invalid path".to_owned()), cx);
        return;
    }
    let space_id = crate::models::spaces::canonical_space_id(&space_id).to_owned();
    let Some(target) = cx
        .try_global::<LinkTarget>()
        .and_then(|target| target.0.upgrade())
    else {
        done(Err("the app is still starting".to_owned()), cx);
        return;
    };
    let Some(api) = target.read(cx).api.clone() else {
        done(Err("the server is not connected".to_owned()), cx);
        return;
    };
    target.update(cx, |state, cx| {
        state.spawn_tokio(
            cx,
            async move { api.space_read_file(&space_id, &path).await },
            move |_, result, cx| {
                let text = match result {
                    Ok(content) if content.file.truncated => Err("it is too large".to_owned()),
                    Ok(content) => content
                        .file
                        .content
                        .ok_or_else(|| "is not a text file".to_owned()),
                    Err(err) => Err(err.message),
                };
                done(text, cx);
            },
        );
    });
}

pub(super) fn link_state(cx: &App) -> Option<gpui::Entity<AppState>> {
    cx.try_global::<LinkTarget>()?.0.upgrade()
}

fn open_context_source(state: &mut AppState, id: String, cx: &mut gpui::Context<AppState>) {
    let Some(api) = state.api.clone() else {
        return;
    };
    state.spawn_tokio(
        cx,
        async move { api.download_context_source(&id).await },
        |state, result, cx| {
            match result {
                Ok(path) => {
                    let is_doc =
                        crate::models::spaces::FileKind::from_name(&path.to_string_lossy())
                            == crate::models::spaces::FileKind::Doc;
                    let content = is_doc
                        .then(|| {
                            std::fs::metadata(&path)
                                .ok()
                                .filter(|m| m.len() <= 1_048_576)
                                .and_then(|_| std::fs::read_to_string(&path).ok())
                        })
                        .flatten();
                    if let Some(content) = content {
                        let title = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("Document.md")
                            .to_owned();
                        super::file_page::document::readonly::open_markdown(
                            title,
                            content,
                            Some(path),
                            cx,
                        );
                    } else if let Err(err) = reveal_source(&path) {
                        state.last_error = Some(format!("Could not open source: {err}"));
                    }
                }
                Err(err) => {
                    state.last_error = Some(format!("Could not open source: {}", err.message))
                }
            }
            cx.notify();
        },
    );
}

/// Reveal an untrusted download without asking the OS to execute it.
pub(crate) fn reveal_source(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let status = std::process::Command::new("/usr/bin/open")
            .arg("-R")
            .arg(path)
            .status()?;
        if !status.success() {
            return Err(std::io::Error::other("Could not reveal the file"));
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        open::that(path.parent().unwrap_or(path)).map_err(std::io::Error::other)
    }
}
