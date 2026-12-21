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
    if let Some(rest) = href.strip_prefix("rushdino://knowledge/") {
        let Some((identity, query)) = rest.split_once("?path=") else {
            return;
        };
        let Some((space_id, revision)) = identity.split_once('/') else {
            return;
        };
        let Some(path) = crate::models::spaces::percent_decode(query) else {
            return;
        };
        if space_id.is_empty()
            || revision.len() != 64
            || !revision
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return;
        }
        let Some(target) = cx.try_global::<LinkTarget>().map(|t| t.0.clone()) else {
            return;
        };
        let id = space_id.to_owned();
        let revision = revision.to_owned();
        let _ = target.update(cx, |state, cx| {
            state.open_knowledge_revision(id, path, revision, cx)
        });
        return;
    }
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
            let _ = target.update(cx, |state, cx| state.open_file_window(&space_id, &path, cx));
        }
        MessageLink::External => {
            let _ = open::that(href);
        }
        MessageLink::Ignored => {}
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
                    Ok(content) if content.file.truncated => Err("is larger than 1 MB".to_owned()),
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
                        super::file_window::document::revision::open_markdown(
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

pub(crate) fn historical_reference(
    space: String,
    page: String,
    revision: String,
    target: String,
    release: Option<String>,
    cx: &mut App,
) {
    let Some(app) = cx.try_global::<LinkTarget>().map(|x| x.0.clone()) else {
        return;
    };
    let _ = app.update(cx, |state, cx| {
        let Some(api) = state.api.clone() else { return };
        let scope = space.clone();
        state.spawn_tokio(
            cx,
            async move {
                api.knowledge_reference(&space, &page, &revision, &target, release.as_deref())
                    .await
            },
            move |state, result, cx| {
                match result {
                    Ok(found) => {
                        if let (Some(path), Some(rev), Some(id)) = (
                            found["path"].as_str(),
                            found["revision"].as_str(),
                            found["release"].as_str(),
                        ) {
                            state.open_knowledge_in_release(
                                scope,
                                path.into(),
                                rev.into(),
                                Some(id.into()),
                                cx,
                            );
                        } else if let Some(url) = found["url"]
                            .as_str()
                            .and_then(|url| url.strip_prefix("rushdino://source/"))
                        {
                            open_context_source(state, url.to_owned(), cx);
                        }
                    }
                    Err(e) => {
                        state.last_error = Some(e.message.clone());
                        state.spaces.action_error = Some(e.message);
                    }
                }
                cx.notify();
            },
        );
    });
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
