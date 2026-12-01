//! Settings › General › Connectors: the read-only MCP connector list (`GET /api/mcp/status`),
//! refreshed every 10 s while General is open (web `ConnectorsSection`).

use std::time::Duration;

use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, div};
use serde_json::Value;

use crate::state::{NavSection, SettingsSectionKind};
use crate::theme::{RushTheme, TYPE_MICRO};

use super::components::{DotTone, inline_feedback, settings_group, settings_row, status_line};
use super::{SettingsView, count_noun};

pub const CONNECTORS_REFRESH: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectorState {
    Connecting,
    Connected,
    /// The server's reason, possibly empty.
    Error(String),
}

impl ConnectorState {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Connecting => "Connecting…",
            Self::Connected => "Connected",
            Self::Error(_) => "Unavailable",
        }
    }

    fn tone(&self) -> DotTone {
        match self {
            Self::Connecting => DotTone::Live,
            Self::Connected => DotTone::Ok,
            Self::Error(_) => DotTone::Bad,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connector {
    pub name: String,
    pub state: ConnectorState,
    pub tool_count: u64,
}

impl Connector {
    pub fn tools_label(&self) -> String {
        count_noun(self.tool_count as usize, "tool", "tools")
    }
}

pub fn parse_connectors(value: &Value) -> Result<Vec<Connector>, String> {
    let items = value
        .as_array()
        .ok_or_else(|| "The server sent an unexpected connector list.".to_owned())?;
    Ok(items
        .iter()
        .map(|item| {
            let status = item.get("status");
            let kind = status
                .and_then(|s| s.get("kind"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let message = status
                .and_then(|s| s.get("message"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let state = match kind {
                "connecting" => ConnectorState::Connecting,
                "connected" => ConnectorState::Connected,
                _ => ConnectorState::Error(message),
            };
            Connector {
                name: item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("Unnamed connector")
                    .to_owned(),
                state,
                tool_count: item.get("tool_count").and_then(Value::as_u64).unwrap_or(0),
            }
        })
        .collect())
}

impl SettingsView {
    pub(crate) fn refresh_connectors(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.connectors_loading {
            return;
        }
        self.connectors_loading = true;
        self.spawn_api(
            cx,
            async move { api.get_json("/api/mcp/status").await },
            |view, result, cx| {
                view.connectors_loading = false;
                view.connectors = Some(
                    result
                        .map_err(|err| err.message)
                        .and_then(|value| parse_connectors(&value)),
                );
                cx.notify();
            },
        );
    }

    /// Re-polls connectors every [`CONNECTORS_REFRESH`] while Settings › General is open.
    pub(crate) fn start_connectors_refresh(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CONNECTORS_REFRESH).await;
                let alive = this.update(cx, |view, cx| {
                    let state = view.app_state.read(cx);
                    let visible = state.server_status.is_ready()
                        && state.active_section == NavSection::Settings
                        && state.active_settings_section == SettingsSectionKind::General;
                    if visible {
                        view.refresh_connectors(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
}

pub fn render_connectors_group(view: &SettingsView, rush: &RushTheme) -> AnyElement {
    let rows: Vec<AnyElement> = match view.connectors.as_ref() {
        None => vec![note_row("Loading connectors…", rush)],
        Some(Err(err)) => vec![div().py_3().child(inline_feedback(err, true, rush)).into_any_element()],
        Some(Ok(list)) if list.is_empty() => vec![note_row("No MCP connectors configured.", rush)],
        Some(Ok(list)) => list
            .iter()
            .map(|connector| {
                // An unavailable connector says why; the others say how many tools they offer.
                let detail = match &connector.state {
                    ConnectorState::Error(message) if !message.trim().is_empty() => {
                        message.clone()
                    }
                    _ => connector.tools_label(),
                };
                settings_row(
                    connector.name.clone(),
                    None,
                    Some(detail),
                    [status_line(
                        connector.state.tone(),
                        connector.state.label(),
                        None,
                        false,
                        rush,
                    )],
                    rush,
                )
                .into_any_element()
            })
            .collect(),
    };
    settings_group(Some("Connectors"), None, None, rows, rush).into_any_element()
}

fn note_row(text: &'static str, rush: &RushTheme) -> AnyElement {
    div()
        .py_4()
        .text_size(TYPE_MICRO)
        .text_color(rush.text_muted)
        .child(text)
        .into_any_element()
}
