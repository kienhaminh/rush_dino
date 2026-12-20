//! Settings › Server › Export chats: saves the server's chats as JSON Lines to read or score
//! them elsewhere (`ApiClient::export_chats`), for every bot or one, over a recent period or
//! all time. The CLI's `rushdino sessions export` writes the same file.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, div, px};
use gpui_component::{
    Disableable as _, WindowExt as _,
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};

use crate::models::spaces::human_size;
use crate::theme::TypeScale as _;
use crate::theme::{
    RushTheme, TYPE_SECONDARY, dialog_footer, error_line, form_field, ghost_button, loading_line,
    plain_reason, primary_button, secondary_button, segmented_control, select_button,
};
use crate::views::settings::SettingsView;

/// How often the byte count redraws while a file is written.
const PROGRESS_REDRAW: Duration = Duration::from_millis(250);

/// How far back an export reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Period {
    Week,
    Month,
    Quarter,
    All,
}

impl Period {
    pub(crate) const CHOICES: [(Period, &'static str); 4] = [
        (Period::Week, "7 days"),
        (Period::Month, "30 days"),
        (Period::Quarter, "90 days"),
        (Period::All, "All time"),
    ];

    fn days(self) -> Option<i64> {
        match self {
            Period::Week => Some(7),
            Period::Month => Some(30),
            Period::Quarter => Some(90),
            Period::All => None,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Phase {
    /// The bot and period are being chosen; `error` says why the last try failed.
    Choosing { error: Option<String> },
    /// The save panel is open.
    Picking,
    /// The file is being written; the bytes written so far.
    Saving(Arc<AtomicU64>),
    /// Done: how many chats the file holds, and where it is (`None` when no chat matched, so
    /// nothing was written).
    Saved { chats: u64, path: Option<PathBuf> },
}

/// The Export chats dialog while it is open.
#[derive(Debug, Clone)]
pub(crate) struct ExportChats {
    /// A bot's id, or every bot.
    pub bot: Option<String>,
    pub period: Period,
    pub phase: Phase,
}

impl Default for ExportChats {
    fn default() -> Self {
        Self {
            bot: None,
            period: Period::Month,
            phase: Phase::Choosing { error: None },
        }
    }
}

impl ExportChats {
    pub(crate) fn saving(&self) -> bool {
        matches!(self.phase, Phase::Saving(_))
    }

    /// Whether the bot and period can change and Export… starts (not while the save panel is
    /// open or the file is written).
    pub(crate) fn idle(&self) -> bool {
        matches!(self.phase, Phase::Choosing { .. })
    }
}

/// The `?…` of the export request (empty when nothing narrows it): the bot, and the start of
/// the period counted back from `now`.
pub(crate) fn export_query(bot: Option<&str>, period: Period, now: DateTime<Utc>) -> String {
    let mut url = reqwest::Url::parse("http://localhost/").expect("static URL");
    {
        let mut pairs = url.query_pairs_mut();
        if let Some(bot) = bot {
            pairs.append_pair("bot", bot);
        }
        if let Some(days) = period.days() {
            let since = now - chrono::Duration::days(days);
            pairs.append_pair(
                "since",
                &since.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            );
        }
    }
    match url.query() {
        Some(query) if !query.is_empty() => format!("?{query}"),
        _ => String::new(),
    }
}

/// The file name the save panel suggests.
pub(crate) fn default_file_name(today: NaiveDate) -> String {
    format!("rushdino-chats-{today}.jsonl")
}

/// What the dialog says once the export ends.
pub(crate) fn saved_line(chats: u64, file: Option<&str>) -> String {
    match file {
        Some(file) if chats > 0 => format!(
            "Saved {chats} {} to {file}.",
            if chats == 1 { "chat" } else { "chats" }
        ),
        _ => "No chats matched, so no file was saved.".to_owned(),
    }
}

impl SettingsView {
    pub(crate) fn open_export_chats(&mut self, cx: &mut Context<Self>) {
        if self.export_chats.as_ref().is_none_or(|e| !e.saving()) {
            self.export_chats = Some(ExportChats::default());
        }
        cx.notify();
    }

    pub(crate) fn pick_export_bot(&mut self, bot: Option<String>, cx: &mut Context<Self>) {
        if let Some(export) = self.export_chats.as_mut()
            && export.idle()
        {
            export.bot = bot;
            export.phase = Phase::Choosing { error: None };
        }
        cx.notify();
    }

    pub(crate) fn pick_export_period(&mut self, period: Period, cx: &mut Context<Self>) {
        if let Some(export) = self.export_chats.as_mut()
            && export.idle()
        {
            export.period = period;
            export.phase = Phase::Choosing { error: None };
        }
        cx.notify();
    }

    /// Asks where to save, then writes the file.
    pub(crate) fn start_export_chats(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let Some(export) = self.export_chats.as_mut() else {
            return;
        };
        if !export.idle() {
            return;
        }
        export.phase = Phase::Picking;
        let query = export_query(export.bot.as_deref(), export.period, Utc::now());
        let dir = dirs::download_dir()
            .or_else(dirs::document_dir)
            .unwrap_or_else(std::env::temp_dir);
        let name = default_file_name(chrono::Local::now().date_naive());
        let choice = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let path = choice.await.ok().and_then(Result::ok).flatten();
            let _ = this.update(cx, |view, cx| match path {
                Some(path) => view.save_chats(api, query, path, cx),
                None => {
                    if let Some(export) = view.export_chats.as_mut()
                        && matches!(export.phase, Phase::Picking)
                    {
                        export.phase = Phase::Choosing { error: None };
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn save_chats(
        &mut self,
        api: Arc<crate::client::ApiClient>,
        query: String,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(export) = self
            .export_chats
            .as_mut()
            .filter(|export| matches!(export.phase, Phase::Picking))
        else {
            return;
        };
        let written = Arc::new(AtomicU64::new(0));
        export.phase = Phase::Saving(written.clone());
        let dest = path.clone();
        self.spawn_api(
            cx,
            async move {
                let progress = move |bytes| written.store(bytes, Ordering::Relaxed);
                api.export_chats(&query, &dest, &progress).await
            },
            move |view, result, _| {
                if let Some(export) = view.export_chats.as_mut() {
                    export.phase = match result {
                        Ok(chats) => Phase::Saved {
                            chats,
                            path: (chats > 0).then_some(path),
                        },
                        Err(error) => Phase::Choosing {
                            error: Some(plain_reason(&error.message)),
                        },
                    };
                }
            },
        );
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROGRESS_REDRAW).await;
                let saving = this.update(cx, |view, cx| {
                    let saving = view.export_chats.as_ref().is_some_and(|e| e.saving());
                    if saving {
                        cx.notify();
                    }
                    saving
                });
                if !matches!(saving, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn close_export_chats(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.dialog_closed(cx);
        window.close_dialog(cx);
    }
}

/// The dialog's body and footer, and whether it is writing the file.
pub(in crate::views::settings) fn export_dialog_content(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Option<(AnyElement, AnyElement, bool)> {
    let export = view.export_chats.as_ref()?;
    let busy = export.saving();
    let idle = export.idle();
    // One main button: Export… while choosing, Done once the file is saved.
    let saved = matches!(export.phase, Phase::Saved { .. });
    let footer = match &export.phase {
        Phase::Saved {
            path: Some(path), ..
        } => {
            let path = path.clone();
            dialog_footer().child(
                secondary_button("export-chats-reveal")
                    .label("Show in Finder")
                    .on_click(move |_, _, _| {
                        let _ = crate::views::links::reveal_source(&path);
                    }),
            )
        }
        Phase::Saved { path: None, .. } => dialog_footer(),
        _ => dialog_footer().child(
            ghost_button("export-chats-cancel")
                .label("Cancel")
                .disabled(busy)
                .on_click(cx.listener(|this, _, window, cx| this.close_export_chats(window, cx))),
        ),
    }
    .child(
        primary_button("export-chats-main")
            .label(if saved { "Done" } else { "Export…" })
            .disabled(!saved && !idle)
            .on_click(cx.listener(move |this, _, window, cx| {
                if saved {
                    this.close_export_chats(window, cx);
                } else {
                    this.start_export_chats(cx);
                }
            })),
    );
    if let Phase::Saved { chats, path } = &export.phase {
        let file = path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned());
        let body = div()
            .prose_size(TYPE_SECONDARY)
            .child(saved_line(*chats, file.as_deref()));
        return Some((body.into_any_element(), footer.into_any_element(), busy));
    }

    let bots: Vec<(String, String)> = view
        .app_state
        .read(cx)
        .agents
        .iter()
        .map(|bot| (bot.id.clone(), bot.name.clone()))
        .collect();
    let chosen = export
        .bot
        .as_ref()
        .and_then(|id| bots.iter().find(|(bot, _)| bot == id))
        .map(|(_, name)| name.clone())
        .unwrap_or_else(|| "All bots".to_owned());
    let entity = cx.entity();
    let picked = export.bot.clone();
    let bot_picker = select_button("export-chats-bot", chosen, rush)
        .disabled(!idle)
        .dropdown_menu(move |menu, _, _| {
            let all = entity.clone();
            let menu = menu.min_w(px(220.0)).item(
                PopupMenuItem::new("All bots")
                    .checked(picked.is_none())
                    .on_click(move |_, _, cx| {
                        all.update(cx, |this, cx| this.pick_export_bot(None, cx));
                    }),
            );
            bots.iter().fold(menu, |menu, (id, name)| {
                let entity = entity.clone();
                let id = id.clone();
                menu.item(
                    PopupMenuItem::new(name.clone())
                        .checked(picked.as_ref() == Some(&id))
                        .on_click(move |_, _, cx| {
                            let id = id.clone();
                            entity.update(cx, |this, cx| this.pick_export_bot(Some(id), cx));
                        }),
                )
            })
        });
    let settings = cx.entity();
    let period = segmented_control(
        "export-chats-period",
        &Period::CHOICES,
        export.period,
        rush,
        move |period, _, cx| {
            settings.update(cx, |this, cx| this.pick_export_period(period, cx));
        },
    );
    let status = match &export.phase {
        Phase::Saving(written) => Some(
            loading_line(
                format!("Exporting… {}", human_size(written.load(Ordering::Relaxed))),
                rush,
            )
            .into_any_element(),
        ),
        Phase::Choosing { error: Some(error) } => Some(error_line(error, rush).into_any_element()),
        _ => None,
    };
    let body = v_flex()
        .w_full()
        .gap_3()
        .child(
            div()
                .prose_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child(
                    "Each chat becomes one line of JSON with its messages, tool calls and results, \
             runs, and Jev's scores for each tool call.",
                ),
        )
        .child(form_field("Bot", bot_picker, rush))
        .child(form_field("Period", period, rush))
        .children(status);
    Some((body.into_any_element(), footer.into_any_element(), busy))
}

/// The dialog as `capture_ui` shows it.
#[cfg(feature = "visual-snapshot")]
pub(in crate::views::settings) fn from_fixture(
    shown: crate::views::settings::snapshot::ExportChatsShown,
) -> ExportChats {
    use crate::views::settings::snapshot::ExportChatsShown;
    match shown {
        ExportChatsShown::Choosing { bot, error } => ExportChats {
            bot,
            phase: Phase::Choosing { error },
            ..ExportChats::default()
        },
        ExportChatsShown::Saving(bytes) => ExportChats {
            phase: Phase::Saving(Arc::new(AtomicU64::new(bytes))),
            ..ExportChats::default()
        },
        ExportChatsShown::Saved { chats, file } => ExportChats {
            phase: Phase::Saved {
                chats,
                path: file.map(|file| PathBuf::from("/Users/operator/Downloads").join(file)),
            },
            ..ExportChats::default()
        },
    }
}

#[cfg(test)]
#[path = "export_chats_tests.rs"]
mod tests;
