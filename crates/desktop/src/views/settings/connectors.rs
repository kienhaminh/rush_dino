//! Settings › Connectors: a grid of connectors with the service's logo. Ready-made ones
//! (`GET /api/mcp/presets`, grouped into packages such as Gmail) carry a + to add them; added
//! ones (`GET /api/mcp/status`) show their state, and choosing one opens its sign-in, the bots
//! besides Main that may use it, and removal under the grid. A sign-in comes back to a loopback
//! address on this computer, and the desktop passes it on to the server, which may run
//! elsewhere.

use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement, StatefulInteractiveElement as _, Styled,
    Window, div, px,
};
use gpui_component::{
    Disableable as _, Icon, Sizable as _, h_flex,
    input::{Input, InputState, TextareaState},
    switch::Switch,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use reqwest::Method;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::brand_logos::render_provider_logo;
use crate::client::{ApiClient, ApiError, loopback_redirect::LoopbackRedirect};
use crate::models::AgentSummary;
use crate::state::{NavSection, SettingsSectionKind};
use crate::theme::{
    RADIUS_LG, RushTheme, TYPE_HEADLINE, TYPE_MICRO, action_icon, destructive_button, field_area,
    field_control_sm, ghost_button,
};

use super::components::{
    DotTone, inline_feedback, page_header, settings_group, settings_row, settings_row_with_leading,
    soft_button, status_line,
};
use super::{SettingsView, count_noun};

pub const CONNECTORS_REFRESH: Duration = Duration::from_secs(10);
/// How long the browser has to come back from a sign-in.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const MAIN_BOT: &str = "main";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectorState {
    Connecting,
    Connected,
    /// Waits for the operator to sign in; the server's reason.
    SignInRequired(String),
    /// The server's reason, possibly empty.
    Error(String),
}

impl ConnectorState {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Connecting => "Connecting…",
            Self::Connected => "Connected",
            Self::SignInRequired(_) => "Sign-in needed",
            Self::Error(_) => "Unavailable",
        }
    }

    fn tone(&self) -> DotTone {
        match self {
            Self::Connecting => DotTone::Live,
            Self::Connected => DotTone::Ok,
            Self::SignInRequired(_) => DotTone::Idle,
            Self::Error(_) => DotTone::Bad,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connector {
    pub name: String,
    pub url: String,
    pub state: ConnectorState,
    pub tool_count: u64,
    pub oauth: bool,
    pub signed_in: bool,
    pub scopes: Vec<String>,
    /// Bots besides Main that may use it; `None`: every bot.
    pub bots: Option<Vec<String>>,
}

impl Connector {
    pub fn tools_label(&self) -> String {
        count_noun(self.tool_count as usize, "tool", "tools")
    }

    /// Whether bot `bot` may use it.
    pub fn open_to(&self, bot: &str) -> bool {
        bot == MAIN_BOT
            || self
                .bots
                .as_ref()
                .is_none_or(|bots| bots.iter().any(|b| b == bot))
    }
}

/// A connector the server offers ready-made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preset {
    pub id: String,
    pub label: String,
    pub description: String,
    pub name: String,
    pub url: String,
    pub scopes: Vec<String>,
    /// Where to make the OAuth client its sign-in needs, unless one is saved already.
    pub client_setup_url: Option<String>,
    pub client_saved: bool,
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn text(item: &Value, key: &str) -> String {
    item.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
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
                "sign_in_required" => ConnectorState::SignInRequired(message),
                _ => ConnectorState::Error(message),
            };
            Connector {
                name: item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("Unnamed connector")
                    .to_owned(),
                url: text(item, "url"),
                state,
                tool_count: item.get("tool_count").and_then(Value::as_u64).unwrap_or(0),
                oauth: item.get("oauth").and_then(Value::as_bool).unwrap_or(false),
                signed_in: item
                    .get("signed_in")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                scopes: strings(item.get("scopes")),
                bots: item
                    .get("bots")
                    .filter(|bots| bots.is_array())
                    .map(|bots| strings(Some(bots))),
            }
        })
        .collect())
}

pub fn parse_presets(value: &Value) -> Vec<Preset> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter(|item| item.get("id").and_then(Value::as_str).is_some())
                .map(|item| {
                    let setup = item.get("client_setup").filter(|s| s.is_object());
                    Preset {
                        id: text(item, "id"),
                        label: text(item, "label"),
                        description: text(item, "description"),
                        name: text(item, "name"),
                        url: text(item, "url"),
                        scopes: strings(item.get("scopes")),
                        client_setup_url: setup
                            .and_then(|s| s.get("url"))
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        client_saved: setup
                            .and_then(|s| s.get("client_saved"))
                            .and_then(Value::as_bool)
                            .unwrap_or(true),
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The name people know a connector by: its preset's label, else its own name.
pub fn display_name(connector: &Connector, presets: &[Preset]) -> String {
    presets
        .iter()
        .find(|p| p.url == connector.url && p.scopes == connector.scopes)
        .map(|p| p.label.clone())
        .unwrap_or_else(|| connector.name.clone())
}

/// Who may use a connector: "Main only", "Main and Writer", "Main and 3 bots", "Every bot".
pub fn audience_label(bots: Option<&[String]>, agents: &[AgentSummary]) -> String {
    match bots {
        None => "Every bot".to_owned(),
        Some([]) => "Main only".to_owned(),
        Some([bot]) => {
            let name = agents
                .iter()
                .find(|a| a.id == *bot)
                .map_or(bot.as_str(), |a| a.name.as_str());
            format!("Main and {name}")
        }
        Some(bots) => format!("Main and {} bots", bots.len()),
    }
}

/// A ready-made connector people add as one thing, such as Gmail: the presets that share a
/// connector name (Gmail and Gmail (read only)), in the order the server lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// The connector name it is added under; also picks its logo.
    pub name: String,
    pub label: String,
    pub description: String,
    pub variants: Vec<Preset>,
}

pub fn packages(presets: &[Preset]) -> Vec<Package> {
    let mut packages: Vec<Package> = Vec::new();
    for preset in presets {
        match packages.iter_mut().find(|p| p.name == preset.name) {
            Some(package) => package.variants.push(preset.clone()),
            None => packages.push(Package {
                name: preset.name.clone(),
                label: preset.label.clone(),
                description: preset.description.clone(),
                variants: vec![preset.clone()],
            }),
        }
    }
    packages
}

/// One tile in the Connectors grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tile {
    /// The connector of this name, already added.
    Added(String),
    /// The package of this name, not added yet.
    Package(String),
    /// Adds a server by its address.
    Custom,
}

/// Packages keep their place whether added or not; connectors added by hand follow, then the
/// tile that adds one by its address.
pub fn tiles(list: &[Connector], packages: &[Package]) -> Vec<Tile> {
    let added = |name: &str| list.iter().any(|c| c.name == name);
    let mut tiles: Vec<Tile> = packages
        .iter()
        .map(|p| {
            if added(&p.name) {
                Tile::Added(p.name.clone())
            } else {
                Tile::Package(p.name.clone())
            }
        })
        .collect();
    tiles.extend(
        list.iter()
            .filter(|c| !packages.iter().any(|p| p.name == c.name))
            .map(|c| Tile::Added(c.name.clone())),
    );
    tiles.push(Tile::Custom);
    tiles
}

/// The package a connector was made from, found by its address; picks its logo.
pub fn package_of<'a>(connector: &Connector, presets: &'a [Preset]) -> Option<&'a str> {
    presets
        .iter()
        .find(|p| p.url == connector.url)
        .map(|p| p.name.as_str())
}

/// What a connector waits for or what went wrong; for a working one, how many tools it brings.
pub fn connector_detail(connector: &Connector, signing_in: bool) -> Option<String> {
    if signing_in {
        return Some("Finish signing in in your browser.".to_owned());
    }
    match &connector.state {
        ConnectorState::Error(message) if !message.trim().is_empty() => Some(message.clone()),
        ConnectorState::SignInRequired(_) => Some("Sign in to use it.".to_owned()),
        ConnectorState::Connected => Some(connector.tools_label()),
        _ => None,
    }
}

/// The line under a connector's tile: [`connector_detail`], and who may use a working one.
pub fn tile_detail(connector: &Connector, signing_in: bool, agents: &[AgentSummary]) -> String {
    let audience = audience_label(connector.bots.as_deref(), agents);
    match connector_detail(connector, signing_in) {
        Some(tools) if connector.state == ConnectorState::Connected && !signing_in => {
            format!("{tools} · {audience}")
        }
        Some(detail) => detail,
        None => audience,
    }
}

/// What the area under the grid shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Panel {
    /// Sign-in, bots and removal of the added connector of this name.
    Connector(String),
    /// The ways to add the package of this name.
    Package(String),
    /// The form that adds a server by its address.
    Custom,
}

/// Bots besides Main, in the order the server lists them.
fn other_bots(agents: &[AgentSummary]) -> Vec<&AgentSummary> {
    agents.iter().filter(|a| a.id != MAIN_BOT).collect()
}

/// The connector's OAuth client is asked for.
pub struct ClientForm {
    pub connector: String,
    pub setup_url: Option<String>,
}

pub struct ConnectorsState {
    /// `None` until the first load.
    pub list: Option<Result<Vec<Connector>, String>>,
    pub presets: Vec<Preset>,
    pub loading: bool,
    pub busy: bool,
    pub feedback: Option<(String, bool)>,
    /// The connector whose sign-in waits for the browser.
    pub signing_in: Option<String>,
    sign_in_cancel: Option<oneshot::Sender<()>>,
    pub client_form: Option<ClientForm>,
    /// `None`: only the grid.
    pub panel: Option<Panel>,
    pub confirm_remove: Option<String>,
    pub custom_oauth: bool,
    client_input: Entity<TextareaState>,
    name_input: Entity<InputState>,
    url_input: Entity<InputState>,
}

impl ConnectorsState {
    pub fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Self {
        Self {
            list: None,
            presets: Vec::new(),
            loading: false,
            busy: false,
            feedback: None,
            signing_in: None,
            sign_in_cancel: None,
            client_form: None,
            panel: None,
            confirm_remove: None,
            custom_oauth: false,
            client_input: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 6)
                    .placeholder("Paste the client file (JSON) or the client ID")
            }),
            name_input: cx.new(|cx| InputState::new(window, cx).placeholder("Name, such as wiki")),
            url_input: cx
                .new(|cx| InputState::new(window, cx).placeholder("https://example.com/mcp")),
        }
    }

    /// Forgets what the last server said, keeping the inputs.
    pub fn reset(&mut self) {
        self.cancel_sign_in();
        self.list = None;
        self.presets.clear();
        self.loading = false;
        self.busy = false;
        self.feedback = None;
        self.client_form = None;
        self.panel = None;
        self.confirm_remove = None;
    }

    /// Opens `panel` under the grid, or closes it when it is open already.
    pub fn toggle(&mut self, panel: Panel) {
        self.confirm_remove = None;
        self.panel = (self.panel.as_ref() != Some(&panel)).then_some(panel);
    }

    fn cancel_sign_in(&mut self) {
        self.signing_in = None;
        if let Some(cancel) = self.sign_in_cancel.take() {
            let _ = cancel.send(());
        }
    }

    fn connector(&self, name: &str) -> Option<&Connector> {
        self.list
            .as_ref()
            .and_then(|list| list.as_ref().ok())
            .and_then(|list| list.iter().find(|c| c.name == name))
    }

    fn setup_url_for(&self, connector: &str) -> Option<String> {
        let found = self.connector(connector)?;
        self.presets
            .iter()
            .find(|p| p.url == found.url)
            .and_then(|p| p.client_setup_url.clone())
    }
}

fn segment(name: &str) -> String {
    ApiClient::path_segment(name)
}

impl SettingsView {
    pub(crate) fn refresh_connectors(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.connectors.loading {
            return;
        }
        self.connectors.loading = true;
        self.spawn_api(
            cx,
            async move {
                tokio::join!(
                    api.get_json("/api/mcp/status"),
                    api.get_json("/api/mcp/presets")
                )
            },
            |view, (status, presets), _| {
                view.connectors.loading = false;
                view.connectors.list = Some(
                    status
                        .map_err(|err| err.message)
                        .and_then(|value| parse_connectors(&value)),
                );
                if let Ok(presets) = presets {
                    view.connectors.presets = parse_presets(&presets);
                }
            },
        );
    }

    /// Re-polls connectors every [`CONNECTORS_REFRESH`] while Settings › Connectors is open.
    pub(crate) fn start_connectors_refresh(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CONNECTORS_REFRESH).await;
                let alive = this.update(cx, |view, cx| {
                    let state = view.app_state.read(cx);
                    let visible = state.server_status.is_ready()
                        && state.active_section == NavSection::Settings
                        && state.active_settings_section == SettingsSectionKind::Connectors;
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

    /// Runs one connector change, then re-reads the list. `then` runs after a success.
    fn connector_action(
        &mut self,
        cx: &mut Context<Self>,
        method: Method,
        path: String,
        body: Value,
        done: Option<String>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.connectors.busy {
            return;
        }
        self.connectors.busy = true;
        self.connectors.feedback = None;
        self.spawn_api(
            cx,
            async move { api.send_json::<Value>(method, &path, Some(&body)).await },
            move |view, result, cx| {
                view.connectors.busy = false;
                match result {
                    Ok(_) => {
                        view.connectors.feedback = done.map(|done| (done, false));
                        then(view, cx);
                    }
                    Err(err) => view.connectors.feedback = Some((err.message, true)),
                }
                view.refresh_connectors(cx);
            },
        );
    }

    fn add_preset(&mut self, preset: Preset, cx: &mut Context<Self>) {
        let name = preset.name.clone();
        let needs_client = preset.client_setup_url.is_some() && !preset.client_saved;
        let setup_url = preset.client_setup_url.clone();
        self.connector_action(
            cx,
            Method::POST,
            "/api/mcp/servers".to_owned(),
            json!({ "name": preset.name, "url": preset.url, "oauth": true, "scopes": preset.scopes }),
            None,
            move |view, cx| {
                view.connectors.panel = Some(Panel::Connector(name.clone()));
                if needs_client {
                    view.connectors.client_form = Some(ClientForm {
                        connector: name,
                        setup_url,
                    });
                    cx.notify();
                } else {
                    view.sign_in_connector(name, cx);
                }
            },
        );
    }

    fn add_custom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .connectors
            .name_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        let url = self.connectors.url_input.read(cx).value().trim().to_owned();
        if name.is_empty() || url.is_empty() {
            self.connectors.feedback = Some(("Enter a name and an address.".to_owned(), true));
            cx.notify();
            return;
        }
        let oauth = self.connectors.custom_oauth;
        let inputs = [
            self.connectors.name_input.clone(),
            self.connectors.url_input.clone(),
        ];
        let window = window.window_handle();
        self.connector_action(
            cx,
            Method::POST,
            "/api/mcp/servers".to_owned(),
            json!({ "name": name, "url": url, "oauth": oauth }),
            (!oauth).then(|| format!("Added {name}.")),
            move |view, cx| {
                view.connectors.panel = Some(Panel::Connector(name.clone()));
                let _ = window.update(cx, |_, window, cx| {
                    for input in inputs {
                        input.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                });
                if oauth {
                    view.sign_in_connector(name, cx);
                }
            },
        );
    }

    /// Opens the browser to sign in to `name`; the answer comes back to this computer.
    fn sign_in_connector(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        self.connectors.cancel_sign_in();
        self.connectors.busy = true;
        self.connectors.feedback = None;
        let path = format!("/api/mcp/servers/{}/sign-in", segment(&name));
        self.spawn_api(
            cx,
            async move {
                let listener = LoopbackRedirect::bind().await?;
                let started: Value = api
                    .post_json(
                        &path,
                        Some(&json!({ "redirect_uri": listener.redirect_uri() })),
                    )
                    .await?;
                Ok::<_, ApiError>((listener, started))
            },
            move |view, result, cx| {
                view.connectors.busy = false;
                match result {
                    Ok((listener, started)) => {
                        let session = started.get("session_id").and_then(Value::as_str);
                        let url = started.get("auth_url").and_then(Value::as_str);
                        let (Some(session), Some(url)) = (session, url) else {
                            view.connectors.feedback =
                                Some(("The server sent no sign-in address.".to_owned(), true));
                            return;
                        };
                        view.app_state.update(cx, |s, _| s.open_external_url(url));
                        view.connectors.client_form = None;
                        view.connectors.signing_in = Some(name.clone());
                        view.wait_for_sign_in(name, listener, session.to_owned(), cx);
                    }
                    Err(err) if err.code.as_deref() == Some("oauth_client_required") => {
                        let setup_url = view.connectors.setup_url_for(&name);
                        view.connectors.panel = Some(Panel::Connector(name.clone()));
                        view.connectors.client_form = Some(ClientForm {
                            connector: name,
                            setup_url,
                        });
                    }
                    Err(err) => view.connectors.feedback = Some((err.message, true)),
                }
            },
        );
    }

    fn wait_for_sign_in(
        &mut self,
        name: String,
        listener: LoopbackRedirect,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let (cancel_tx, cancel_rx) = oneshot::channel();
        self.connectors.sign_in_cancel = Some(cancel_tx);
        let path = format!("/api/mcp/servers/{}/sign-in/complete", segment(&name));
        self.spawn_api(
            cx,
            async move {
                let Some(redirect_url) = listener.wait(cancel_rx, SIGN_IN_TIMEOUT).await? else {
                    return Ok(None);
                };
                let status: Value = api
                    .post_json(
                        &path,
                        Some(&json!({ "session_id": session_id, "redirect_url": redirect_url })),
                    )
                    .await?;
                Ok::<_, ApiError>(Some(status))
            },
            move |view, result, cx| {
                if view.connectors.signing_in.as_deref() == Some(name.as_str()) {
                    view.connectors.signing_in = None;
                    view.connectors.sign_in_cancel = None;
                }
                match result {
                    Ok(None) => {}
                    Ok(Some(_)) => {
                        let label = view
                            .connectors
                            .connector(&name)
                            .map(|c| display_name(c, &view.connectors.presets))
                            .unwrap_or_else(|| name.clone());
                        view.connectors.feedback = Some((format!("Signed in to {label}."), false));
                    }
                    Err(err) => view.connectors.feedback = Some((err.message, true)),
                }
                view.refresh_connectors(cx);
            },
        );
    }

    fn save_client_and_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.connectors.client_form.as_ref() else {
            return;
        };
        let name = form.connector.clone();
        let pasted = self
            .connectors
            .client_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        if pasted.is_empty() {
            self.connectors.feedback = Some((
                "Paste the client file or the client ID first.".to_owned(),
                true,
            ));
            cx.notify();
            return;
        }
        let body = if pasted.starts_with('{') {
            json!({ "client_json": pasted })
        } else {
            json!({ "client_id": pasted })
        };
        let input = self.connectors.client_input.clone();
        let window = window.window_handle();
        self.connector_action(
            cx,
            Method::PUT,
            format!("/api/mcp/servers/{}/oauth-client", segment(&name)),
            body,
            None,
            move |view, cx| {
                let _ = window.update(cx, |_, window, cx| {
                    input.update(cx, |input, cx| input.set_value("", window, cx));
                });
                view.connectors.client_form = None;
                view.sign_in_connector(name, cx);
            },
        );
    }

    fn sign_out_connector(&mut self, name: String, cx: &mut Context<Self>) {
        self.connector_action(
            cx,
            Method::POST,
            format!("/api/mcp/servers/{}/sign-out", segment(&name)),
            json!({}),
            Some("Signed out. The sign-in was revoked.".to_owned()),
            |_, _| {},
        );
    }

    fn remove_connector(&mut self, name: String, cx: &mut Context<Self>) {
        self.connectors.confirm_remove = None;
        let path = format!("/api/mcp/servers/{}", segment(&name));
        self.connector_action(
            cx,
            Method::DELETE,
            path,
            json!({}),
            Some("Connector removed.".to_owned()),
            move |view, _| {
                if view.connectors.panel == Some(Panel::Connector(name)) {
                    view.connectors.panel = None;
                }
            },
        );
    }

    fn set_connector_bot(&mut self, name: String, bot: String, on: bool, cx: &mut Context<Self>) {
        let agents = self.app_state.read(cx).agents.clone();
        let Some(connector) = self.connectors.connector(&name) else {
            return;
        };
        let mut bots: Vec<String> = match &connector.bots {
            Some(bots) => bots.clone(),
            None => other_bots(&agents).iter().map(|a| a.id.clone()).collect(),
        };
        bots.retain(|b| *b != bot);
        if on {
            bots.push(bot);
        }
        self.connector_action(
            cx,
            Method::PATCH,
            format!("/api/mcp/servers/{}", segment(&name)),
            json!({ "bots": bots }),
            None,
            |_, _| {},
        );
    }
}

const TILE_LOGO: f32 = 28.0;
const ROW_LOGO: f32 = 20.0;

pub fn render_connectors_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let mut root = v_flex()
        .w_full()
        .gap_6()
        .child(page_header("Connectors", rush));
    if let Some((message, is_error)) = view.connectors.feedback.as_ref() {
        root = root.child(inline_feedback(message, *is_error, rush));
    }
    root = root.child(render_grid(view, rush, cx));
    if let Some(panel) = render_panel(view, rush, cx) {
        root = root.child(panel);
    }
    root.into_any_element()
}

fn note(text: &str, rush: &RushTheme) -> AnyElement {
    div()
        .py_4()
        .text_size(TYPE_MICRO)
        .text_color(rush.text_muted)
        .child(text.to_owned())
        .into_any_element()
}

/// The service's logo, or a plug for a server added by hand.
fn connector_logo(package: Option<&str>, size: f32, rush: &RushTheme, cx: &App) -> AnyElement {
    package
        .and_then(|name| render_provider_logo(name, size, cx))
        .unwrap_or_else(|| {
            Icon::new(KitIcon::Plug)
                .size(px(size - 4.0))
                .text_color(rush.icon)
                .into_any_element()
        })
}

fn render_grid(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let list = match view.connectors.list.as_ref() {
        None => return note("Loading connectors…", rush),
        Some(Err(err)) => {
            return div()
                .py_3()
                .child(inline_feedback(err, true, rush))
                .into_any_element();
        }
        Some(Ok(list)) => list,
    };
    let state = &view.connectors;
    let agents = view.app_state.read(cx).agents.clone();
    let packages = packages(&state.presets);
    let mut cells: Vec<AnyElement> = Vec::new();
    for (idx, tile) in tiles(list, &packages).into_iter().enumerate() {
        let cell = match tile {
            Tile::Added(name) => {
                let Some(connector) = list.iter().find(|c| c.name == name) else {
                    continue;
                };
                let signing_in = state.signing_in.as_deref() == Some(name.as_str());
                let panel = Panel::Connector(name);
                TileView {
                    id: ("connector-tile", idx).into(),
                    logo: connector_logo(
                        package_of(connector, &state.presets),
                        TILE_LOGO,
                        rush,
                        cx,
                    ),
                    corner: Some(status_line(
                        connector.state.tone(),
                        connector.state.label(),
                        None,
                        false,
                        rush,
                    )),
                    title: display_name(connector, &state.presets),
                    detail: tile_detail(connector, signing_in, &agents),
                    selected: state.panel.as_ref() == Some(&panel),
                }
                .render(panel, rush, cx)
            }
            Tile::Package(name) => {
                let Some(package) = packages.iter().find(|p| p.name == name) else {
                    continue;
                };
                let chosen = package.clone();
                let add = action_icon(
                    ("connector-add", idx),
                    KitIcon::Plus,
                    format!("Add {}", package.label),
                )
                .disabled(state.busy)
                .on_click(
                    cx.listener(move |this, _, _, cx| match chosen.variants.as_slice() {
                        [only] => this.add_preset(only.clone(), cx),
                        _ => {
                            this.connectors.panel = Some(Panel::Package(chosen.name.clone()));
                            cx.notify();
                        }
                    }),
                );
                let panel = Panel::Package(name);
                TileView {
                    id: ("connector-tile", idx).into(),
                    logo: connector_logo(Some(&package.name), TILE_LOGO, rush, cx),
                    corner: Some(add.into_any_element()),
                    title: package.label.clone(),
                    detail: package.description.clone(),
                    selected: state.panel.as_ref() == Some(&panel),
                }
                .render(panel, rush, cx)
            }
            Tile::Custom => {
                let add = action_icon("connector-add-custom", KitIcon::Plus, "Add an MCP server")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.connectors.panel = Some(Panel::Custom);
                        cx.notify();
                    }));
                TileView {
                    id: "connector-tile-custom".into(),
                    logo: connector_logo(None, TILE_LOGO, rush, cx),
                    corner: Some(add.into_any_element()),
                    title: "Other MCP server".to_owned(),
                    detail: "Any server that speaks MCP over HTTP.".to_owned(),
                    selected: state.panel == Some(Panel::Custom),
                }
                .render(Panel::Custom, rush, cx)
            }
        };
        cells.push(cell);
    }
    div()
        .w_full()
        .grid()
        .grid_cols(3)
        .gap_3()
        .children(cells)
        .into_any_element()
}

/// One grid tile: logo with its state or a + on top, then the name and one line about it.
/// Choosing the tile opens its panel under the grid.
struct TileView {
    id: ElementId,
    logo: AnyElement,
    corner: Option<AnyElement>,
    title: String,
    detail: String,
    selected: bool,
}

impl TileView {
    fn render(self, panel: Panel, rush: &RushTheme, cx: &mut Context<SettingsView>) -> AnyElement {
        let accent = rush.accent;
        let hover = rush.item_raised;
        v_flex()
            .id(self.id)
            .tab_index(0)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(accent))
            .min_w_0()
            .p_4()
            .gap_3()
            .rounded(RADIUS_LG)
            .bg(if self.selected {
                rush.item_raised
            } else {
                rush.item
            })
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.connectors.toggle(panel.clone());
                cx.notify();
            }))
            .child(
                h_flex()
                    .h(px(TILE_LOGO))
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(self.logo)
                    .children(self.corner),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .truncate()
                            .text_size(TYPE_HEADLINE)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child(self.title),
                    )
                    .child(
                        div()
                            .text_size(TYPE_MICRO)
                            .line_height(px(16.0))
                            .text_color(rush.text_subtle)
                            .child(self.detail),
                    ),
            )
            .into_any_element()
    }
}

fn render_panel(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Option<AnyElement> {
    match view.connectors.panel.as_ref()? {
        Panel::Connector(name) => {
            let list = view.connectors.list.as_ref()?.as_ref().ok()?;
            let (idx, connector) = list.iter().enumerate().find(|(_, c)| c.name == *name)?;
            Some(render_manage(view, idx, connector, rush, cx))
        }
        Panel::Package(name) => {
            let package = packages(&view.connectors.presets)
                .into_iter()
                .find(|p| p.name == *name)?;
            Some(render_package(view, &package, rush, cx))
        }
        Panel::Custom => Some(
            settings_group(None, None, None, [render_custom_form(view, rush, cx)], rush)
                .into_any_element(),
        ),
    }
}

/// The ways to add a package, such as Gmail and Gmail (read only).
fn render_package(
    view: &SettingsView,
    package: &Package,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.connectors.busy;
    let rows: Vec<AnyElement> = package
        .variants
        .iter()
        .enumerate()
        .map(|(idx, preset)| {
            let chosen = preset.clone();
            settings_row_with_leading(
                Some(connector_logo(Some(&package.name), ROW_LOGO, rush, cx)),
                preset.label.clone(),
                None,
                Some(preset.description.clone()),
                [soft_button(("connector-add-preset", idx), cx, rush)
                    .label(format!("Add {}", preset.label))
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.add_preset(chosen.clone(), cx);
                    }))
                    .into_any_element()],
                rush,
            )
            .into_any_element()
        })
        .collect();
    settings_group(None, None, None, rows, rush).into_any_element()
}

/// Sign-in and removal of an added connector, then the bots that may use it.
fn render_manage(
    view: &SettingsView,
    idx: usize,
    connector: &Connector,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let agents = view.app_state.read(cx).agents.clone();
    let mut rows = vec![render_manage_row(view, idx, connector, rush, cx)];
    if view
        .connectors
        .client_form
        .as_ref()
        .is_some_and(|form| form.connector == connector.name)
    {
        rows.push(render_client_form(view, rush, cx));
    }
    v_flex()
        .w_full()
        .gap_4()
        .child(settings_group(None, None, None, rows, rush))
        .child(settings_group(
            Some("Who may use it"),
            None,
            None,
            render_bot_rows(view, idx, connector, &agents, rush, cx),
            rush,
        ))
        .into_any_element()
}

fn render_manage_row(
    view: &SettingsView,
    idx: usize,
    connector: &Connector,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let state = &view.connectors;
    let busy = state.busy;
    let name = connector.name.clone();
    let signing_in = state.signing_in.as_deref() == Some(connector.name.as_str());
    let confirming = state.confirm_remove.as_deref() == Some(connector.name.as_str());
    let mut trailing: Vec<AnyElement> = Vec::new();
    if signing_in {
        trailing.push(
            ghost_button(("connector-sign-in-cancel", idx))
                .label("Cancel")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.connectors.cancel_sign_in();
                    cx.notify();
                }))
                .into_any_element(),
        );
    } else if confirming {
        trailing.push(
            ghost_button(("connector-remove-cancel", idx))
                .label("Cancel")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.connectors.confirm_remove = None;
                    cx.notify();
                }))
                .into_any_element(),
        );
        let target = name.clone();
        trailing.push(
            destructive_button(("connector-remove-confirm", idx))
                .label("Remove connector")
                .disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.remove_connector(target.clone(), cx);
                }))
                .into_any_element(),
        );
    } else {
        if connector.oauth && !connector.signed_in {
            let target = name.clone();
            trailing.push(
                soft_button(("connector-sign-in", idx), cx, rush)
                    .label("Sign in")
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sign_in_connector(target.clone(), cx);
                    }))
                    .into_any_element(),
            );
        }
        if connector.oauth && connector.signed_in {
            let target = name.clone();
            trailing.push(
                action_icon(("connector-sign-out", idx), KitIcon::LogOut, "Sign out")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sign_out_connector(target.clone(), cx);
                    }))
                    .into_any_element(),
            );
        }
        let target = name.clone();
        trailing.push(
            action_icon(
                ("connector-remove", idx),
                KitIcon::Trash,
                "Remove connector",
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.connectors.confirm_remove = Some(target.clone());
                cx.notify();
            }))
            .into_any_element(),
        );
    }
    let detail = if confirming {
        Some(if connector.signed_in {
            "Remove? Its sign-in is revoked and its tools go away.".to_owned()
        } else {
            "Remove? Its tools go away.".to_owned()
        })
    } else {
        connector_detail(connector, signing_in)
    };
    settings_row_with_leading(
        Some(connector_logo(
            package_of(connector, &state.presets),
            ROW_LOGO,
            rush,
            cx,
        )),
        display_name(connector, &state.presets),
        None,
        detail,
        trailing,
        rush,
    )
    .into_any_element()
}

fn render_bot_rows(
    view: &SettingsView,
    idx: usize,
    connector: &Connector,
    agents: &[AgentSummary],
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Vec<AnyElement> {
    let busy = view.connectors.busy;
    let mut rows = vec![
        settings_row(
            "Main",
            None,
            Some("Main can always use it.".to_owned()),
            [Switch::new(("connector-bot-main", idx))
                .checked(true)
                .small()
                .color(rush.accent)
                .disabled(true)
                .into_any_element()],
            rush,
        )
        .into_any_element(),
    ];
    for (bot_idx, agent) in other_bots(agents).into_iter().enumerate() {
        let (name, bot) = (connector.name.clone(), agent.id.clone());
        rows.push(
            settings_row(
                agent.name.clone(),
                None,
                None,
                [Switch::new(("connector-bot", idx * 1000 + bot_idx))
                    .checked(connector.open_to(&agent.id))
                    .small()
                    .color(rush.accent)
                    .disabled(busy)
                    .on_change(cx.listener(move |this, checked: &bool, _, cx| {
                        this.set_connector_bot(name.clone(), bot.clone(), *checked, cx);
                    }))
                    .into_any_element()],
                rush,
            )
            .into_any_element(),
        );
    }
    rows
}

fn render_client_form(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.connectors.busy;
    let setup_url = view
        .connectors
        .client_form
        .as_ref()
        .and_then(|form| form.setup_url.clone());
    let explain = if setup_url.is_some() {
        "Google asks for an OAuth client of your own. Make one in Google Cloud (it opens set up for a desktop app), download its JSON file, and paste it here."
    } else {
        "This server does not register apps by itself. Paste the OAuth client ID (or client file) you made for RushDino there."
    };
    let mut actions = h_flex().w_full().items_center().justify_end().gap_2();
    if let Some(url) = setup_url {
        actions = actions.child(
            ghost_button("connector-client-setup")
                .label("Open Google Cloud")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.app_state.update(cx, |s, _| s.open_external_url(&url));
                })),
        );
    }
    actions = actions
        .child(
            ghost_button("connector-client-cancel")
                .label("Cancel")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.connectors.client_form = None;
                    cx.notify();
                })),
        )
        .child(
            soft_button("connector-client-save", cx, rush)
                .label("Save and sign in")
                .disabled(busy)
                .on_click(
                    cx.listener(|this, _, window, cx| this.save_client_and_sign_in(window, cx)),
                ),
        );
    v_flex()
        .w_full()
        .py_2p5()
        .gap_2()
        .child(
            div()
                .text_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child(explain),
        )
        .child(field_area(&view.connectors.client_input))
        .child(actions)
        .into_any_element()
}

fn render_custom_form(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.connectors.busy;
    v_flex()
        .w_full()
        .py_2p5()
        .gap_2()
        .child(field_control_sm(Input::new(&view.connectors.name_input)))
        .child(field_control_sm(Input::new(&view.connectors.url_input)))
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Switch::new("connector-custom-oauth")
                                .checked(view.connectors.custom_oauth)
                                .small()
                                .color(rush.accent)
                                .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                    this.connectors.custom_oauth = *checked;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text_muted)
                                .child("Sign in with OAuth"),
                        ),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            ghost_button("connector-custom-cancel")
                                .label("Cancel")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.connectors.panel = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            soft_button("connector-custom-add", cx, rush)
                                .label("Add server")
                                .disabled(busy)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.add_custom(window, cx)),
                                ),
                        ),
                ),
        )
        .into_any_element()
}
