//! Loads the Design page into `AppState::space_pages.design` and runs the operator's actions.
//! Every answer checks that its file is still the open one.

use std::collections::HashSet;
use std::sync::Arc;

use gpui::Context;

use crate::client::ApiError;
use crate::models::space_build::ThreadMessages;
use crate::models::space_design::{
    DesignFrame, FrameContent, FrameImage, FrameKind, MAX_FRAME_BYTES, frame_key, parse_frame,
};
use crate::models::space_pages::Load;
use crate::state::AppState;

/// How long one frame may take to draw before it shows as failed.
const DRAW_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

fn message(err: ApiError) -> String {
    match err.code.as_deref() {
        Some("space_disabled") => "Design Space is turned off. Turn it on in Spaces to send or open files.".to_owned(),
        _ => err.message,
    }
}

impl AppState {
    /// Rereads the design files, then the open file, its frames and its conversation.
    pub fn load_design(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.design_files().await },
            |s, result, cx| {
                let page = &mut s.space_pages.design;
                page.files_loaded = true;
                match result {
                    Ok(files) => {
                        page.files_error = None;
                        page.files = files;
                        if page.active_file_id().is_some() && matches!(page.detail, Load::Idle) {
                            page.detail = Load::Loading;
                        }
                        s.design_load_detail(cx);
                    }
                    Err(err) => page.files_error = Some(message(err)),
                }
            },
        );
    }

    fn design_load_detail(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let Some(id) = self.space_pages.design.active_file_id() else {
            return;
        };
        let wanted = id.clone();
        self.spawn_tokio(
            cx,
            async move { api.design_file(&id).await },
            move |s, result, cx| {
                let page = &mut s.space_pages.design;
                if page.active_file_id().as_deref() != Some(wanted.as_str()) {
                    return;
                }
                match result {
                    Ok(detail) => {
                        let conversation = detail.file.conversation_id.clone();
                        // Frames no longer listed (or changed on disk) are dropped from the caches.
                        let keys: HashSet<String> = detail.pages.iter().flat_map(|p| p.frames.iter().map(frame_key)).collect();
                        page.frames.retain(|k, _| keys.contains(k));
                        page.images.retain(|k, _| keys.contains(k));
                        page.detail = Load::Ready(detail);
                        if page.thread.conversation_id != conversation {
                            page.thread = ThreadMessages::new(&conversation);
                        }
                        s.design_load_thread(cx);
                        s.design_load_frames(cx);
                    }
                    // A reread that fails keeps the file shown.
                    Err(_) if matches!(page.detail, Load::Ready(_)) => {}
                    Err(err) => page.detail = Load::Failed(message(err)),
                }
            },
        );
    }

    fn design_load_thread(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let thread = &self.space_pages.design.thread;
        if thread.conversation_id.is_empty() {
            return;
        }
        let conversation_id = thread.conversation_id.clone();
        let cursor = thread.cursor.clone();
        let wanted = conversation_id.clone();
        self.spawn_tokio(
            cx,
            async move { api.conversation_updates(&conversation_id, cursor.as_deref()).await },
            move |s, result, _| {
                let thread = &mut s.space_pages.design.thread;
                if thread.conversation_id != wanted {
                    return;
                }
                match result {
                    Ok(updates) => thread.apply(updates),
                    Err(err) if err.is_resync_required() => thread.cursor = None,
                    Err(err) => s.space_pages.design.send_error = Some(message(err)),
                }
            },
        );
    }

    /// Reads the shown page's frames that are not read yet; frames over 2 MB are never read.
    fn design_load_frames(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let page = &self.space_pages.design;
        let Some(file_id) = page.active_file_id() else {
            return;
        };
        let wanted: Vec<DesignFrame> = page
            .page()
            .map(|p| p.frames.iter().filter(|f| f.bytes <= MAX_FRAME_BYTES && !page.frames.contains_key(&frame_key(f))).cloned().collect())
            .unwrap_or_default();
        for frame in wanted {
            let key = frame_key(&frame);
            self.space_pages.design.frames.insert(key.clone(), FrameContent::Loading);
            let (api, id, path, kind) = (api.clone(), file_id.clone(), frame.path.clone(), frame.kind);
            self.spawn_tokio(
                cx,
                async move {
                    let content = api.design_frame(&id, &path).await?;
                    let parsed = parse_frame(&content, kind);
                    Ok::<_, ApiError>((content, parsed))
                },
                move |s, result, cx| {
                    let page = &mut s.space_pages.design;
                    if !page.frames.contains_key(&key) {
                        return;
                    }
                    let content = match result {
                        Ok((content, parsed)) => FrameContent::Ready { content, parsed },
                        Err(_) => FrameContent::Failed,
                    };
                    page.frames.insert(key, content);
                    s.design_draw_next(cx);
                    cx.notify();
                },
            );
        }
        self.design_draw_next(cx);
    }

    /// Draws the shown page's next read frame that has no drawing yet, one at a time.
    fn design_draw_next(&mut self, cx: &mut Context<Self>) {
        let page = &mut self.space_pages.design;
        if page.drawing {
            return;
        }
        let next = page.placed().into_iter().find_map(|placed| {
            let key = frame_key(&placed.frame);
            if page.images.contains_key(&key) {
                return None;
            }
            match page.frames.get(&key) {
                Some(FrameContent::Ready { content, .. }) => Some((key, placed.frame.kind, content.clone(), placed.size)),
                _ => None,
            }
        });
        let Some((key, kind, content, size)) = next else {
            return;
        };
        page.drawing = true;
        page.images.insert(key.clone(), FrameImage::Drawing);
        let html = match kind {
            FrameKind::Html => content,
            FrameKind::Svg => crate::frame_render::svg_page(&content, size.width, size.height),
        };
        let drawn = crate::frame_render::render_html(&html, size.width, size.height);
        cx.spawn(async move |this, cx| {
            // A frame that never finishes drawing must not hold up the others.
            let timeout = cx.background_executor().timer(DRAW_TIMEOUT);
            let result = match futures::future::select(drawn, timeout).await {
                futures::future::Either::Left((Ok(result), _)) => result,
                futures::future::Either::Left((Err(_), _)) => Err("The frame could not be drawn.".to_owned()),
                futures::future::Either::Right(_) => Err("The frame took too long to draw.".to_owned()),
            };
            let _ = this.update(cx, |s, cx| {
                let page = &mut s.space_pages.design;
                page.drawing = false;
                if matches!(page.images.get(&key), Some(FrameImage::Drawing)) {
                    let image = match result {
                        Ok(png) => FrameImage::Ready(Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png))),
                        Err(err) => FrameImage::Failed(err),
                    };
                    page.images.insert(key, image);
                }
                s.design_draw_next(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn design_open_file(&mut self, id: &str, cx: &mut Context<Self>) {
        self.space_pages.design.open_file(id);
        self.design_load_detail(cx);
        cx.notify();
    }

    pub fn design_select_page(&mut self, folder: String, cx: &mut Context<Self>) {
        self.space_pages.design.select_page(Some(folder));
        self.design_load_frames(cx);
        cx.notify();
    }

    /// Registers a folder as a design file and opens it.
    pub fn design_register(&mut self, path: String, name: Option<String>, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let page = &mut self.space_pages.design;
        if page.registering {
            return;
        }
        page.registering = true;
        page.register_error = None;
        cx.notify();
        self.spawn_tokio(
            cx,
            async move { api.design_register(&path, name.as_deref()).await },
            |s, result, cx| {
                let page = &mut s.space_pages.design;
                page.registering = false;
                match result {
                    Ok(file) => {
                        if !page.files.iter().any(|f| f.id == file.id) {
                            page.files.push(file.clone());
                        }
                        s.design_open_file(&file.id, cx);
                        s.load_design(cx);
                    }
                    Err(err) => page.register_error = Some(message(err)),
                }
            },
        );
    }

    /// Sends a message to Main with the shown page and the selected frame, or steers its turn.
    pub fn design_send(&mut self, text: String, cx: &mut Context<Self>) -> bool {
        let text = text.trim().to_owned();
        let page = &self.space_pages.design;
        let Some(id) = page.active_file_id() else {
            return false;
        };
        if text.is_empty() || page.busy || page.detail.ready().is_none() {
            return false;
        }
        let shown = page.page().map(|p| p.name.clone());
        let frame = page.selected_frame.clone().filter(|path| page.placed().iter().any(|p| &p.frame.path == path));
        let run_id = page
            .working()
            .then(|| page.thread.state.as_ref().and_then(|s| s.active_run.as_ref().map(|r| r.id.clone())))
            .flatten();
        let Some(api) = self.api.clone() else {
            return false;
        };
        let page = &mut self.space_pages.design;
        page.busy = true;
        page.send_error = None;
        cx.notify();
        let wanted = id.clone();
        self.spawn_tokio(
            cx,
            async move { api.design_send(&id, &text, shown.as_deref(), frame.as_deref(), run_id.as_deref()).await },
            move |s, result, cx| {
                let page = &mut s.space_pages.design;
                match result {
                    Ok(sent) => {
                        page.send_finished(None);
                        if page.active_file_id().as_deref() == Some(wanted.as_str()) && page.thread.conversation_id != sent.file.conversation_id {
                            page.thread = ThreadMessages::new(&sent.file.conversation_id);
                        }
                        s.design_load_thread(cx);
                    }
                    Err(err) => page.send_finished(Some(message(err))),
                }
            },
        );
        true
    }

    /// Rereads the open file and its conversation (the view calls this on a timer).
    pub fn design_refresh(&mut self, cx: &mut Context<Self>) {
        if self.space_pages.design.files_loaded && self.space_pages.design.files_error.is_none() {
            self.design_load_detail(cx);
        } else {
            self.load_design(cx);
        }
    }

    pub fn design_answer(&mut self, request_id: String, values: Option<serde_json::Value>, command: Option<String>, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.answer_chat_input(&request_id, values, command.as_deref()).await },
            |s, result, cx| match result {
                Ok(_) => s.design_load_thread(cx),
                Err(err) => s.space_pages.design.send_error = Some(message(err)),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_off_space_reads_as_words_not_a_code() {
        let err = ApiError::new("space_disabled", Some(409), Some("space_disabled".to_owned()));
        let text = message(err);
        assert!(text.contains("turned off") && !text.contains("space_disabled"), "{text}");
        assert_eq!(message(ApiError::new("Frame not found", Some(404), None)), "Frame not found");
    }
}
