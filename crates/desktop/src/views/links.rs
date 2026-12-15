//! Links clicked in chat and feed messages: a Space file link opens that file's window, a web
//! link opens in the system browser.

use gpui::{App, Global, WeakEntity};

use crate::models::spaces::{MessageLink, message_link};
use crate::state::AppState;

struct LinkTarget(WeakEntity<AppState>);
impl Global for LinkTarget {}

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

/// Render operator text with source references as clickable lines.
pub fn operator_source_text(content: &str) -> gpui::AnyElement {
    use gpui::{
        InteractiveElement as _, IntoElement as _, ParentElement as _,
        StatefulInteractiveElement as _, Styled as _,
    };
    if !content
        .lines()
        .any(|line| line.starts_with("rushdino://source/"))
    {
        return gpui::div().child(content.to_owned()).into_any_element();
    }
    let mut lines = gpui::div().flex().flex_col();
    for (index, line) in content.split('\n').enumerate() {
        if let Some(id) = line.strip_prefix("rushdino://source/")
            && id.len() == 64
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            let href = line.to_owned();
            lines = lines.child(
                gpui::div()
                    .id(gpui::SharedString::from(format!("source-{index}-{id}")))
                    .cursor_pointer()
                    .underline()
                    .child("Open attachment")
                    .on_click(move |_, _, cx| open_message_link(&href, cx)),
            );
        } else {
            lines = lines.child(gpui::div().child(if line.is_empty() {
                " ".to_owned()
            } else {
                line.to_owned()
            }));
        }
    }
    lines.into_any_element()
}
