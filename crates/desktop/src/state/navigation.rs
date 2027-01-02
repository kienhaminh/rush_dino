use gpui::{Context, Window};

use super::app::AppState;
use super::types::{NavSection, ServerStatus, SettingsSectionKind};
use crate::theme::{AppearancePreference, apply_appearance};

impl AppState {
    /// Goes to a section. Space from a file's page there goes back to the folder.
    pub fn navigate(&mut self, section: NavSection, cx: &mut Context<Self>) {
        if !self.plugins.section_enabled(section) {
            return;
        }
        if section == NavSection::Spaces
            && self.active_section == section
            && self.file_page.is_some()
        {
            self.file_request = Some(crate::views::file_page::FileRequest::ShowFolder);
            cx.notify();
            return;
        }
        self.show_section(section, cx);
    }

    /// Direct links and unsaved edits share the file host with the optional folder browser.
    pub(crate) fn file_host_active(&self) -> bool {
        self.active_section == NavSection::Spaces && self.has_file_target()
    }

    fn has_file_target(&self) -> bool {
        self.file_page.is_some()
            || matches!(
                self.file_request,
                Some(crate::views::file_page::FileRequest::Open(_))
            )
    }

    /// Shows a section as it was left.
    pub(crate) fn show_section(&mut self, section: NavSection, cx: &mut Context<Self>) {
        if !(self.plugins.section_enabled(section)
            || (section == NavSection::Spaces && self.has_file_target()))
        {
            return;
        }
        if self.active_section != section {
            #[cfg(target_os = "macos")]
            self.cancel_local_attempt();
            if section == NavSection::Spaces {
                self.spaces.action_error = None;
            }
            if section == NavSection::Settings {
                self.settings_return = self.active_section;
            }
            self.active_section = section;
            self.cover_sidebar(cx);
            #[cfg(target_os = "macos")]
            if section != NavSection::Settings
                && matches!(self.server_status, ServerStatus::Unconfigured)
            {
                self.poll_local_server(cx);
            }
            self.persist_dev_state();
            self.refresh_for_section(section, cx);
            cx.notify();
        }
    }

    fn refresh_for_section(&mut self, section: NavSection, cx: &mut Context<Self>) {
        match section {
            NavSection::Chat => {
                self.refresh_tasks(cx);
                self.refresh_agents(cx);
                self.refresh_conversations(cx);
                self.refresh_setup_catalog(cx);
            }
            NavSection::Spaces => {
                self.refresh_spaces(cx);
            }
            NavSection::Settings => {
                self.refresh_setup_catalog(cx);
            }
            NavSection::Plugins => {
                self.load_plugins(cx);
            }
            NavSection::Tasks => self.refresh_tasks(cx),
            NavSection::Brain => {}
        }
    }

    /// Hides or shows the app sidebar (⌘\, the sidebar and notch buttons, View menu). It slides
    /// unless motion is off (Reduce Motion, screenshots).
    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        let slide_from = crate::theme::motion_allowed(cx).then(std::time::Instant::now);
        self.sidebar.toggle(slide_from);
        cx.notify();
    }

    /// An open file's page has the whole window, without the app sidebar. Called wherever a
    /// file opens or closes, or the section changes.
    pub(crate) fn cover_sidebar(&mut self, cx: &mut Context<Self>) {
        let covered = self.active_section == NavSection::Spaces && self.file_page.is_some();
        let slide_from = crate::theme::motion_allowed(cx).then(std::time::Instant::now);
        if self.sidebar.cover(covered, slide_from) {
            cx.notify();
        }
    }

    /// The window's width changed: the sidebar hides itself in a narrow window.
    pub fn set_window_width(&mut self, width: gpui::Pixels, cx: &mut Context<Self>) {
        if self.sidebar.set_window_width(width) {
            cx.notify();
        }
    }

    pub(crate) fn open_bot_chat(&mut self, bot_id: String, cx: &mut Context<Self>) {
        self.select_bot(Some(bot_id), cx);
        self.navigate(NavSection::Chat, cx);
    }

    /// Opens the Built-in Browser globally. When `expanded` is `None`, keeps the current mode
    /// (defaults to Split side-by-side).
    pub fn open_browser(
        &mut self,
        url: Option<String>,
        expanded: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        if !self.plugins.view_enabled("browser") {
            return;
        }
        self.browser_open = true;
        if let Some(expanded) = expanded {
            self.browser_expanded = expanded;
        }
        if let Some(url) = url.filter(|u| !u.trim().is_empty()) {
            self.browser_pending_url = Some(url);
        }
        cx.notify();
    }

    pub fn toggle_browser(&mut self, cx: &mut Context<Self>) {
        if !self.plugins.view_enabled("browser") {
            return;
        }
        self.browser_open = !self.browser_open;
        cx.notify();
    }

    pub fn close_browser(&mut self, cx: &mut Context<Self>) {
        self.browser_open = false;
        self.browser_expanded = false;
        cx.notify();
    }

    pub fn set_browser_expanded(&mut self, expanded: bool, cx: &mut Context<Self>) {
        if self.browser_expanded != expanded {
            self.browser_expanded = expanded;
            cx.notify();
        }
    }

    pub fn set_browser_width_ratio(&mut self, ratio: f32, cx: &mut Context<Self>) {
        let clamped = ratio.clamp(0.3, 0.75);
        if (self.browser_width_ratio - clamped).abs() > 0.001 {
            self.browser_width_ratio = clamped;
            cx.notify();
        }
    }

    /// The API base URL of the currently connected server, if any.
    pub fn active_server_api_url(&self) -> Option<String> {
        self.active_server
            .as_ref()
            .and_then(|info| info.api_url.clone())
    }

    /// Default feedback destination inferred from the screen currently visible beside the browser.
    pub fn current_feedback_target(&self) -> crate::runtime::browser::pins::PinTarget {
        if let Some(bot_id) = self.active_peer_bot_id() {
            let name = self
                .agents
                .iter()
                .find(|a| a.matches_id(&bot_id))
                .map_or_else(|| bot_id.clone(), |a| a.name.clone());
            return crate::runtime::browser::pins::PinTarget::Peer { bot_id, name };
        }
        crate::runtime::browser::pins::PinTarget::Main
    }

    /// Switches to Split mode and opens the target bot chat beside the browser.
    pub fn jump_to_feedback_target(
        &mut self,
        target: &crate::runtime::browser::pins::PinTarget,
        cx: &mut Context<Self>,
    ) {
        if !self.plugins.view_enabled("browser") {
            return;
        }
        self.browser_open = true;
        self.browser_expanded = false;
        match target {
            crate::runtime::browser::pins::PinTarget::Main => {
                self.select_bot(None, cx);
                self.navigate(NavSection::Chat, cx);
            }
            crate::runtime::browser::pins::PinTarget::Peer { bot_id, .. } => {
                self.open_bot_chat(bot_id.clone(), cx);
            }
        }
    }

    /// Settings' "Back to app": the page shown before Settings opened.
    pub fn leave_settings(&mut self, cx: &mut Context<Self>) {
        let back = match self.settings_return {
            section
                if section == NavSection::Settings || !self.plugins.section_enabled(section) =>
            {
                NavSection::Chat
            }
            other => other,
        };
        self.navigate(back, cx);
    }

    pub fn navigate_settings(&mut self, section: SettingsSectionKind, cx: &mut Context<Self>) {
        let section_changed = self.active_settings_section != section;
        self.active_settings_section = section;
        if self.active_section != NavSection::Settings {
            self.navigate(NavSection::Settings, cx);
        } else if section_changed {
            self.persist_dev_state();
            cx.notify();
        }
    }

    pub fn set_appearance(
        &mut self,
        preference: AppearancePreference,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.appearance = preference;
        apply_appearance(preference, window, cx);
        self.persist_dev_state();
        cx.notify();
    }

    pub fn set_developer_mode(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.developer_mode != on {
            self.developer_mode = on;
            self.persist_dev_state();
            cx.notify();
        }
    }

    pub fn upload_operator_avatar(&mut self, source: std::path::PathBuf, cx: &mut Context<Self>) {
        match crate::theme::avatar::save_operator_avatar(&source) {
            Ok(dest) => {
                self.operator_avatar_path = Some(dest.clone());
                self.operator_avatar_error = None;
                crate::theme::avatar::sync_operator_avatar_global(Some(dest), cx);
                cx.notify();
            }
            Err(err) => {
                self.operator_avatar_error = Some(err);
                cx.notify();
            }
        }
    }

    pub fn remove_operator_avatar(&mut self, cx: &mut Context<Self>) {
        match crate::theme::avatar::remove_operator_avatar() {
            Ok(()) => {
                self.operator_avatar_path = None;
                self.operator_avatar_error = None;
                crate::theme::avatar::sync_operator_avatar_global(None, cx);
                cx.notify();
            }
            Err(err) => {
                self.operator_avatar_error = Some(err);
                cx.notify();
            }
        }
    }

    /// What a new connection loads: what the app sidebar shows on every page (bots and their
    /// last messages, chats for search) and the open page's own data. Other pages load when
    /// they open ([`Self::navigate`]); Spaces and their file trees when Spaces opens or
    /// something asks for them ([`Self::ensure_spaces`]).
    pub(super) fn load_visible(&mut self, cx: &mut Context<Self>) {
        self.load_plugins(cx);
        self.refresh_tasks(cx);
        self.refresh_agents(cx);
        self.refresh_conversations(cx);
        self.refresh_capabilities(cx);
        match self.active_section {
            NavSection::Chat => {
                if let Some(bot_id) = self.active_peer_bot_id() {
                    self.refresh_direct_bot_messages(bot_id, cx);
                }
                self.refresh_setup_catalog(cx);
            }
            NavSection::Spaces => self.refresh_spaces(cx),
            NavSection::Plugins | NavSection::Tasks => {}
            NavSection::Settings => self.refresh_setup_catalog(cx),
            NavSection::Brain => self.load_brain(cx),
        }
    }

    /// Loads Spaces once for a part outside the Spaces page that needs them (@ in the chat box).
    /// The Spaces page reloads them each time it opens.
    pub fn ensure_spaces(&mut self, cx: &mut Context<Self>) {
        if self.spaces_requested || self.api.is_none() {
            return;
        }
        self.spaces_requested = true;
        self.refresh_spaces(cx);
    }
}
