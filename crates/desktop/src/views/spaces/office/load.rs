//! Loads the Office page into `AppState::space_pages.office` and runs the operator's actions.
//! Every answer checks that its page is still the open one; saves follow `PageDrafts`.

use gpui::Context;

use crate::client::ApiError;
use crate::models::space_build::ThreadMessages;
use crate::models::space_office::{OfficeView, Page, PagePatch};
use crate::models::space_pages::Load;
use crate::state::AppState;

fn message(err: ApiError) -> String {
    err.message
}

impl AppState {
    /// Rereads the page list, then the open page and its conversation.
    pub fn load_office(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.office_pages().await },
            |s, result, cx| {
                let page = &mut s.space_pages.office;
                page.loaded = true;
                match result {
                    Ok(pages) => {
                        page.error = None;
                        page.pages = pages;
                        s.office_load_page(cx);
                    }
                    Err(err) => page.error = Some(message(err)),
                }
            },
        );
    }

    fn office_load_page(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let Some(id) = self.space_pages.office.open_id.clone() else {
            return;
        };
        let wanted = id.clone();
        self.spawn_tokio(
            cx,
            async move { api.office_page(&id).await },
            move |s, result, cx| {
                let page = &mut s.space_pages.office;
                if page.open_id.as_deref() != Some(wanted.as_str()) {
                    return;
                }
                match result {
                    Ok(loaded) => {
                        let conversation = loaded.conversation_id.clone().unwrap_or_default();
                        page.page = Load::Ready(loaded);
                        if page.thread.conversation_id != conversation {
                            page.thread = ThreadMessages::new(&conversation);
                        }
                        s.office_load_thread(cx);
                    }
                    // A refetch that fails keeps the page shown.
                    Err(err) if matches!(page.page, Load::Ready(_)) => page.action_error = Some(message(err)),
                    Err(err) => page.page = Load::Failed(message(err)),
                }
            },
        );
    }

    fn office_load_thread(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let thread = &self.space_pages.office.thread;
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
                let thread = &mut s.space_pages.office.thread;
                if thread.conversation_id != wanted {
                    return;
                }
                match result {
                    Ok(updates) => thread.apply(updates),
                    Err(err) if err.is_resync_required() => thread.cursor = None,
                    Err(err) => s.space_pages.office.action_error = Some(message(err)),
                }
            },
        );
    }

    /// Opens a page, saving what was typed first.
    pub fn office_open(&mut self, id: &str, cx: &mut Context<Self>) {
        self.office_flush(cx);
        self.space_pages.office.open_page(id);
        self.office_load_page(cx);
        cx.notify();
    }

    /// Shows Home or Trash, saving what was typed first.
    pub fn office_show(&mut self, view: OfficeView, cx: &mut Context<Self>) {
        self.office_flush(cx);
        self.space_pages.office.show(view);
        cx.notify();
    }

    /// Records an edit to a page; the view schedules the save.
    pub fn office_edit(&mut self, id: &str, patch: PagePatch, cx: &mut Context<Self>) {
        self.space_pages.office.drafts.edit(id, patch);
        cx.notify();
    }

    /// Sends the next waiting draft, one save at a time; after a good save the next one goes.
    pub fn office_flush(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let Some((id, patch, ticket)) = self.space_pages.office.drafts.next_to_send() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.office_update_page(&id, &patch).await },
            move |s, result, cx| {
                let page = &mut s.space_pages.office;
                match result {
                    Ok(saved) => {
                        page.drafts.saved(ticket);
                        page.save_error = None;
                        s.office_apply_saved(saved);
                        s.office_flush(cx);
                    }
                    Err(err) => {
                        page.drafts.failed(ticket);
                        page.save_error = Some(message(err));
                    }
                }
            },
        );
    }

    /// Puts a page the server returned into the list and, when open, the editor.
    fn office_apply_saved(&mut self, saved: Page) {
        let page = &mut self.space_pages.office;
        if let Some(item) = page.pages.iter_mut().find(|p| p.id == saved.summary.id) {
            *item = saved.summary.clone();
        }
        if page.open_id.as_deref() == Some(saved.summary.id.as_str()) {
            page.page = Load::Ready(saved);
        }
    }

    /// A new empty page at the top of `section` or under `parent_id`, opened.
    pub fn office_create(&mut self, section: String, parent_id: Option<String>, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let page = &mut self.space_pages.office;
        if page.busy {
            return;
        }
        page.busy = true;
        page.action_error = None;
        self.office_flush(cx);
        cx.notify();
        self.spawn_tokio(
            cx,
            async move { api.office_create_page(&section, parent_id.as_deref()).await },
            |s, result, cx| {
                let page = &mut s.space_pages.office;
                page.busy = false;
                match result {
                    Ok(created) => {
                        let id = created.summary.id.clone();
                        page.pages.push(created.summary.clone());
                        page.open_page(&id);
                        page.page = Load::Ready(created);
                        s.load_office(cx);
                    }
                    Err(err) => page.action_error = Some(message(err)),
                }
            },
        );
    }

    /// Moves a page to Trash, or restores it.
    pub fn office_set_trashed(&mut self, id: String, trashed: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.office_flush(cx);
        let page = &mut self.space_pages.office;
        page.busy = true;
        page.action_error = None;
        cx.notify();
        let patch = PagePatch { trashed: Some(trashed), ..Default::default() };
        self.spawn_tokio(
            cx,
            async move { api.office_update_page(&id, &patch).await },
            |s, result, cx| {
                s.space_pages.office.busy = false;
                match result {
                    Ok(saved) => {
                        s.office_apply_saved(saved);
                        s.load_office(cx);
                    }
                    Err(err) => s.space_pages.office.action_error = Some(message(err)),
                }
            },
        );
    }

    /// Deletes a page in Trash for good; the view has asked the operator first.
    pub fn office_delete(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let page = &mut self.space_pages.office;
        page.busy = true;
        page.action_error = None;
        cx.notify();
        self.spawn_tokio(
            cx,
            async move { api.office_delete_page(&id).await },
            |s, result, cx| {
                s.space_pages.office.busy = false;
                match result {
                    Ok(_) => s.load_office(cx),
                    Err(err) => s.space_pages.office.action_error = Some(message(err)),
                }
            },
        );
    }

    /// Asks Main about the open page, or steers its running turn.
    pub fn office_ask(&mut self, text: String, cx: &mut Context<Self>) -> bool {
        let text = text.trim().to_owned();
        let page = &self.space_pages.office;
        let Some(id) = page.open_id.clone() else {
            return false;
        };
        if text.is_empty() || page.busy {
            return false;
        }
        let run_id = page
            .working()
            .then(|| page.thread.state.as_ref().and_then(|s| s.active_run.as_ref().map(|r| r.id.clone())))
            .flatten();
        let Some(api) = self.api.clone() else {
            return false;
        };
        let page = &mut self.space_pages.office;
        page.busy = true;
        page.ask_error = None;
        cx.notify();
        self.spawn_tokio(
            cx,
            async move { api.office_ask(&id, &text, run_id.as_deref()).await },
            |s, result, cx| {
                let page = &mut s.space_pages.office;
                page.busy = false;
                match result {
                    Ok(asked) => {
                        page.sent.accepted();
                        let conversation = asked.page.conversation_id.clone().unwrap_or_default();
                        if let Load::Ready(open) = &mut page.page
                            && open.summary.id == asked.page.summary.id
                        {
                            open.conversation_id = asked.page.conversation_id.clone();
                        }
                        if page.thread.conversation_id != conversation {
                            page.thread = ThreadMessages::new(&conversation);
                        }
                        s.office_load_thread(cx);
                    }
                    Err(err) => page.send_finished(Some(message(err))),
                }
            },
        );
        true
    }

    /// Rereads the open page's conversation while Main may be working.
    pub fn office_refresh_thread(&mut self, cx: &mut Context<Self>) {
        self.office_load_thread(cx);
    }

    pub fn office_answer(
        &mut self,
        request_id: String,
        values: Option<serde_json::Value>,
        command: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.answer_chat_input(&request_id, values, command.as_deref()).await },
            |s, result, cx| match result {
                Ok(_) => s.office_load_thread(cx),
                Err(err) => s.space_pages.office.action_error = Some(message(err)),
            },
        );
    }
}
