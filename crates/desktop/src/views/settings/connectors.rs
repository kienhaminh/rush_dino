//! Settings › Connectors: two compact lists of the ready-made connectors, each row the service's
//! logo, its name and one line. Your connectors (`GET /api/mcp/status`, those whose address is a
//! ready-made one's) show their state, a Sign in button when one is needed and a ⋯ menu (Sign
//! out, Remove connector). Available ones (`GET /api/mcp/presets`, grouped into packages such as
//! Gmail) carry a + to add them. A search field shows once the lists grow. Servers added by
//! address are on Settings › MCP servers (`mcp_servers`), which shares this state and actions.
//! Connected tools are available to every bot. A sign-in comes back to a loopback address on
//! this computer, and the desktop passes it on to the server, which may run elsewhere.

use std::time::Duration;

use gpui::{
    Anchor, AnyElement, App, AppContext as _, Context, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement, StatefulInteractiveElement as _, Styled,
    Subscription, Window, div, px,
};
use gpui_component::{
    Disableable as _, Icon, h_flex,
    input::{Input, InputEvent, InputState, TextareaState},
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use reqwest::Method;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::brand_logos::render_provider_logo;
use crate::client::{ApiClient, ApiError, loopback_redirect::LoopbackRedirect};
use crate::state::{NavSection, SettingsSectionKind};
use crate::theme::{
    RADIUS_MD, RADIUS_PILL, RADIUS_SM, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY,
    action_icon, destructive_button, field_control, ghost_button, secondary_button, section_label,
};

use super::components::{DotTone, inline_feedback, page_header, soft_button};
use super::{SettingsView, count_noun};

pub const CONNECTORS_REFRESH: Duration = Duration::from_secs(10);
/// How long the browser has to come back from a sign-in.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(10 * 60);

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

    pub(super) fn tone(&self) -> DotTone {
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
    /// Reached with a fixed header, such as an API key (the server keeps its value).
    pub header: bool,
    pub scopes: Vec<String>,
    /// Tools that appeared or changed since the connector's first listing, until marked
    /// reviewed: a changed description can steer bots somewhere new.
    pub tools_changed: Vec<String>,
}

impl Connector {
    pub fn tools_label(&self) -> String {
        let count = count_noun(self.tool_count as usize, "tool", "tools");
        match self.tools_changed.as_slice() {
            [] => count,
            [one] => format!("{count} · {one} changed"),
            [first, second] => format!("{count} · {first} and {second} changed"),
            [first, rest @ ..] => format!("{count} · {first} and {} more changed", rest.len()),
        }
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
    /// The authorization server that client is for.
    pub client_setup_issuer: Option<String>,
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
                header: item.get("header").and_then(Value::as_bool).unwrap_or(false),
                scopes: strings(item.get("scopes")),
                tools_changed: strings(item.get("tools_changed")),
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
                        client_setup_issuer: setup
                            .and_then(|s| s.get("issuer"))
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

/// What Available offers: the packages without a connector of their name, in the server's
/// order. A server added by its address lives on Settings › MCP servers instead.
pub fn offers(list: &[Connector], packages: &[Package]) -> Vec<String> {
    packages
        .iter()
        .filter(|p| !list.iter().any(|c| c.name == p.name))
        .map(|p| p.name.clone())
        .collect()
}

/// Whether a connector was made from a ready-made one (found by its address), so it shows on
/// Connectors; the rest are the operator's own servers.
pub fn is_ready_made(connector: &Connector, presets: &[Preset]) -> bool {
    package_of(connector, presets).is_some()
}

/// Whether a row passes the search: each word of `query` is in one of `words`, case ignored.
/// An empty query passes everything.
pub fn matches_search(query: &str, words: &[&str]) -> bool {
    let words = words.join(" ").to_lowercase();
    query
        .split_whitespace()
        .all(|word| words.contains(&word.to_lowercase()))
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

/// The line under an added connector's name: [`connector_detail`], else its state.
pub fn row_detail(connector: &Connector, signing_in: bool) -> String {
    connector_detail(connector, signing_in).unwrap_or_else(|| connector.state.label().to_owned())
}

/// The panel under a list: what its chosen row offers. Your connectors get a panel only while
/// a removal waits to be confirmed, an OAuth client is asked for or a key is replaced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Panel {
    /// The ways to add the package of this name.
    Package(String),
    /// The form that adds a server by its address.
    Custom,
    /// The form that changes the address or key of the server of this name.
    Edit(String),
    /// The dialog for the API key saved under this credentials field (a model's or a service's).
    Key(&'static str),
}

/// How a server added by its address signs in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ServerAuth {
    /// It is open, such as one on this computer.
    #[default]
    None,
    /// Through the browser, after it is added.
    OAuth,
    /// With an API key sent as a header.
    Key,
}

/// The `Authorization` value for a pasted API key: a key that already names its scheme
/// (`Bearer …`, `Basic …`, `Token …`) as is, else a Bearer token. `None` when nothing was pasted.
pub fn key_header(key: &str) -> Option<String> {
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    let named = key.split_once(' ').is_some_and(|(scheme, rest)| {
        !rest.trim().is_empty()
            && ["bearer", "basic", "token"].contains(&scheme.to_ascii_lowercase().as_str())
    });
    Some(if named {
        key.to_owned()
    } else {
        format!("Bearer {key}")
    })
}

/// [`display_name`] in sentence case, so a server named `github` in `config.toml` shows as
/// Github.
pub fn shown_name(connector: &Connector, presets: &[Preset]) -> String {
    let name = display_name(connector, presets);
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => name,
    }
}

/// The uppercase first letter or digit of a name, `?` when it has none.
pub(super) fn initial(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "?".to_owned())
}

/// The connector's OAuth client is asked for.
pub struct ClientForm {
    pub connector: String,
    pub setup_url: Option<String>,
    pub issuer: Option<String>,
}

const GOOGLE_ISSUER: &str = "https://accounts.google.com";
const GITHUB_ISSUER: &str = "https://github.com/login/oauth";

/// The client form's line of help and the label of the button that opens the setup page.
pub fn client_form_text(issuer: Option<&str>) -> (&'static str, &'static str) {
    match issuer {
        Some(GOOGLE_ISSUER) => (
            "Google asks for an OAuth client of your own. Make one in Google Cloud (it opens set up for a desktop app), download its JSON file, and paste it here.",
            "Open Google Cloud",
        ),
        Some(GITHUB_ISSUER) => (
            "GitHub asks for an OAuth app of your own. Register one with the callback URL http://127.0.0.1/callback, generate a client secret, and paste the client ID and the secret here, one per line.",
            "Open GitHub",
        ),
        _ => (
            "This server does not register apps by itself. Paste the OAuth client ID (or client file) you made for RushDino there, with its secret on the next line if it has one.",
            "Open setup page",
        ),
    }
}

/// The body that saves a pasted client: a client file (JSON), a client ID, or a client ID and
/// its secret separated by whitespace.
pub fn client_body(pasted: &str) -> Value {
    let pasted = pasted.trim();
    if pasted.starts_with('{') {
        return json!({ "client_json": pasted });
    }
    let mut parts = pasted.split_whitespace();
    match (parts.next(), parts.next(), parts.next()) {
        (Some(id), Some(secret), None) => json!({ "client_id": id, "client_secret": secret }),
        _ => json!({ "client_id": pasted }),
    }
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
    /// `None`: only the lists.
    pub panel: Option<Panel>,
    pub confirm_remove: Option<String>,
    /// How the server being added signs in.
    pub custom_auth: ServerAuth,
    /// The server dialog closed: its fields empty on the next frame.
    pub(super) clear_server_inputs: bool,
    /// Which way of adding the open package is chosen (its index among the variants).
    pub package_choice: usize,
    pub(super) client_input: Entity<TextareaState>,
    pub(super) name_input: Entity<InputState>,
    pub(super) url_input: Entity<InputState>,
    /// A server's API key, sent as a header.
    pub(super) key_input: Entity<InputState>,
    search_input: Entity<InputState>,
    pub(super) server_search_input: Entity<InputState>,
    _search_change: Subscription,
    _server_search_change: Subscription,
}

impl ConnectorsState {
    pub fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Self {
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search connectors"));
        let search_change = cx.subscribe(&search_input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let server_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search servers"));
        let server_search_change =
            cx.subscribe(&server_search_input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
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
            custom_auth: ServerAuth::None,
            clear_server_inputs: false,
            package_choice: 0,
            client_input: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 6)
                    .placeholder("Paste the client file (JSON), or the client ID and secret")
            }),
            name_input: cx.new(|cx| InputState::new(window, cx).placeholder("e.g. wiki")),
            url_input: cx
                .new(|cx| InputState::new(window, cx).placeholder("https://example.com/mcp")),
            key_input: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Paste the key")
            }),
            search_input,
            server_search_input,
            _search_change: search_change,
            _server_search_change: server_search_change,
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

    /// Opens `panel` under its list, or closes it when it is open already.
    pub fn toggle(&mut self, panel: Panel) {
        self.confirm_remove = None;
        self.package_choice = 0;
        self.panel = (self.panel.as_ref() != Some(&panel)).then_some(panel);
    }

    pub(super) fn cancel_sign_in(&mut self) {
        self.signing_in = None;
        if let Some(cancel) = self.sign_in_cancel.take() {
            let _ = cancel.send(());
        }
    }

    pub(super) fn connector(&self, name: &str) -> Option<&Connector> {
        self.list
            .as_ref()
            .and_then(|list| list.as_ref().ok())
            .and_then(|list| list.iter().find(|c| c.name == name))
    }

    /// The client form for `connector`, with the setup page of the preset it was made from.
    pub(super) fn client_form_for(&self, connector: String) -> ClientForm {
        let preset = self
            .connector(&connector)
            .and_then(|found| self.presets.iter().find(|p| p.url == found.url));
        ClientForm {
            setup_url: preset.and_then(|p| p.client_setup_url.clone()),
            issuer: preset.and_then(|p| p.client_setup_issuer.clone()),
            connector,
        }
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

    /// Re-polls connectors every [`CONNECTORS_REFRESH`] while Settings › Connectors or MCP
    /// servers is open.
    pub(crate) fn start_connectors_refresh(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CONNECTORS_REFRESH).await;
                let alive = this.update(cx, |view, cx| {
                    let state = view.app_state.read(cx);
                    let visible = state.server_status.is_ready()
                        && state.active_section == NavSection::Settings
                        && matches!(
                            state.active_settings_section,
                            SettingsSectionKind::Connectors | SettingsSectionKind::McpServers
                        );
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
                        view.hide_note_later(|v| Some(&mut v.connectors.feedback), cx);
                        then(view, cx);
                    }
                    Err(err) => view.connectors.feedback = Some((err.message, true)),
                }
                view.refresh_connectors(cx);
            },
        );
    }

    pub(super) fn add_preset(&mut self, preset: Preset, cx: &mut Context<Self>) {
        let name = preset.name.clone();
        let needs_client = preset.client_setup_url.is_some() && !preset.client_saved;
        let setup_url = preset.client_setup_url.clone();
        let issuer = preset.client_setup_issuer.clone();
        self.connector_action(
            cx,
            Method::POST,
            "/api/mcp/servers".to_owned(),
            json!({ "name": preset.name, "url": preset.url, "oauth": true, "scopes": preset.scopes }),
            None,
            move |view, cx| {
                view.connectors.panel = None;
                if needs_client {
                    view.connectors.client_form = Some(ClientForm {
                        connector: name,
                        setup_url,
                        issuer,
                    });
                    cx.notify();
                } else {
                    view.sign_in_connector(name, cx);
                }
            },
        );
    }

    pub(super) fn add_custom(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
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
        let auth = self.connectors.custom_auth;
        let header = key_header(&self.connectors.key_input.read(cx).value());
        if auth == ServerAuth::Key && header.is_none() {
            self.connectors.feedback = Some(("Paste the key, or choose None.".to_owned(), true));
            cx.notify();
            return;
        }
        let oauth = auth == ServerAuth::OAuth;
        let mut body = json!({ "name": name, "url": url, "oauth": oauth });
        if let (ServerAuth::Key, Some(header)) = (auth, header) {
            body["auth_header"] = Value::String(header);
        }
        self.connector_action(
            cx,
            Method::POST,
            "/api/mcp/servers".to_owned(),
            body,
            (!oauth).then(|| format!("Added {name}.")),
            move |view, cx| {
                view.connectors.panel = None;
                view.connectors.clear_server_inputs = true;
                if oauth {
                    view.sign_in_connector(name, cx);
                }
            },
        );
    }

    /// Opens the browser to sign in to `name`; the answer comes back to this computer.
    pub(super) fn sign_in_connector(&mut self, name: String, cx: &mut Context<Self>) {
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
                        view.connectors.client_form = Some(view.connectors.client_form_for(name));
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
                        view.hide_note_later(|v| Some(&mut v.connectors.feedback), cx);
                    }
                    Err(err) => view.connectors.feedback = Some((err.message, true)),
                }
                view.refresh_connectors(cx);
            },
        );
    }

    pub(super) fn save_client_and_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        let body = client_body(&pasted);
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

    pub(super) fn sign_out_connector(&mut self, name: String, cx: &mut Context<Self>) {
        self.connector_action(
            cx,
            Method::POST,
            format!("/api/mcp/servers/{}/sign-out", segment(&name)),
            json!({}),
            Some("Signed out. The sign-in was revoked.".to_owned()),
            |_, _| {},
        );
    }

    pub(super) fn mark_connector_tools_reviewed(&mut self, name: String, cx: &mut Context<Self>) {
        self.connector_action(
            cx,
            Method::POST,
            format!("/api/mcp/servers/{}/tools-reviewed", segment(&name)),
            json!({}),
            None,
            |_, _| {},
        );
    }

    fn remove_connector(&mut self, name: String, cx: &mut Context<Self>) {
        self.connectors.confirm_remove = None;
        let done = match self.connectors.connector(&name) {
            Some(found) if !is_ready_made(found, &self.connectors.presets) => "Server removed.",
            _ => "Connector removed.",
        };
        let path = format!("/api/mcp/servers/{}", segment(&name));
        self.connector_action(
            cx,
            Method::DELETE,
            path,
            json!({}),
            Some(done.to_owned()),
            |_, _| {},
        );
    }

    /// Opens the dialog that changes server `name`'s address or key, its address filled in.
    pub(super) fn open_edit_server(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(url) = self.connectors.connector(&name).map(|c| c.url.clone()) else {
            return;
        };
        self.connectors.confirm_remove = None;
        self.connectors.feedback = None;
        self.connectors
            .url_input
            .update(cx, |input, cx| input.set_value(url, window, cx));
        self.connectors
            .key_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.connectors.panel = Some(Panel::Edit(name));
        cx.notify();
    }

    /// Saves what the edit dialog changed: a new address, a new key, or (`drop_key`) no key.
    pub(super) fn save_server_edit(
        &mut self,
        name: String,
        drop_key: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(current) = self.connectors.connector(&name).cloned() else {
            return;
        };
        let url = self.connectors.url_input.read(cx).value().trim().to_owned();
        let mut body = serde_json::Map::new();
        if !url.is_empty() && url != current.url {
            body.insert("url".to_owned(), Value::String(url));
        }
        if drop_key {
            body.insert("auth_header".to_owned(), Value::Null);
        } else if let Some(header) = key_header(&self.connectors.key_input.read(cx).value()) {
            body.insert("auth_header".to_owned(), Value::String(header));
        }
        if body.is_empty() {
            self.connectors.panel = None;
            self.connectors.clear_server_inputs = true;
            cx.notify();
            return;
        }
        let done = if drop_key {
            format!("Removed the key of {name}.")
        } else {
            format!("Saved {name}.")
        };
        self.connector_action(
            cx,
            Method::PATCH,
            format!("/api/mcp/servers/{}", segment(&name)),
            Value::Object(body),
            Some(done),
            |view, _| {
                view.connectors.panel = None;
                view.connectors.clear_server_inputs = true;
            },
        );
    }
}

/// An added or offered connector's logo in the list.
pub(super) const ROW_LOGO: f32 = 32.0;
/// Fits the name and one line under it, so every row is the same height.
const ROW_HEIGHT: f32 = 56.0;
/// A row's side padding. The lists sit this far outside the page column, so logos line up
/// with the page title and a hovered row's fill has room around them.
pub(super) const ROW_INSET: f32 = 12.0;
const SEARCH_WIDTH: f32 = 220.0;
/// From this many rows on, a search field sits on the page title's line.
pub const SEARCH_FROM: usize = 9;

/// Whether the page shows its search field: once the list is long, or while a search is typed.
pub fn shows_search(rows: usize, query: &str) -> bool {
    rows >= SEARCH_FROM || !query.trim().is_empty()
}

pub fn render_connectors_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let query = view
        .connectors
        .search_input
        .read(cx)
        .value()
        .trim()
        .to_owned();
    let presets = &view.connectors.presets;
    let rows = match view.connectors.list.as_ref() {
        Some(Ok(list)) => {
            list.iter().filter(|c| is_ready_made(c, presets)).count()
                + offers(list, &packages(presets)).len()
        }
        _ => 0,
    };
    let mut title_line = h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_4()
        .child(page_header("Connectors", rush));
    if shows_search(rows, &query) {
        title_line = title_line.child(
            div().w(px(SEARCH_WIDTH)).flex_shrink_0().child(
                field_control(Input::new(&view.connectors.search_input))
                    .cleanable(true)
                    .prefix(
                        Icon::new(KitIcon::Search)
                            .size(px(14.0))
                            .text_color(rush.icon),
                    ),
            ),
        );
    }
    let header = v_flex().gap_1().child(title_line).child(
        div()
            .text_size(TYPE_SECONDARY)
            .text_color(rush.text_muted)
            .child("Connect your apps. Their tools are available to every bot."),
    );
    let mut root = v_flex().w_full().gap_6().child(header);
    if let Some((message, is_error)) = view.connectors.feedback.as_ref() {
        root = root.child(inline_feedback(message, *is_error, rush));
    }
    root.children(render_lists(view, &query, rush, cx))
        .into_any_element()
}

pub(super) fn note(text: &str, rush: &RushTheme) -> AnyElement {
    div()
        .py_4()
        .text_size(TYPE_MICRO)
        .text_color(rush.text_muted)
        .child(text.to_owned())
        .into_any_element()
}

/// A ready-made connector's logo, else the first letter of its name.
pub(super) fn package_logo(name: &str, size: f32, rush: &RushTheme, cx: &App) -> AnyElement {
    render_provider_logo(name, size, cx)
        .unwrap_or_else(|| text_mark(initial(name), size, 0.45, rush))
}

/// The loaded list, else what stands in for it: a loading line, or the error with Try again.
pub(super) fn loaded_list<'a>(
    view: &'a SettingsView,
    loading: &str,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Result<&'a [Connector], AnyElement> {
    match view.connectors.list.as_ref() {
        None => Err(note(loading, rush)),
        Some(Err(err)) => Err(v_flex()
            .py_3()
            .gap_3()
            .items_start()
            .child(inline_feedback(err, true, rush))
            .child(
                secondary_button("connectors-retry")
                    .label("Try again")
                    .disabled(view.connectors.loading)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_connectors(cx))),
            )
            .into_any_element()),
        Some(Ok(list)) => Ok(list),
    }
}

/// Your connectors, then what can be added, each followed by the panel of its chosen row.
fn render_lists(
    view: &SettingsView,
    query: &str,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Vec<AnyElement> {
    let list = match loaded_list(view, "Loading connectors…", rush, cx) {
        Ok(list) => list,
        Err(stand_in) => return vec![stand_in],
    };
    let state = &view.connectors;
    let packages = packages(&state.presets);
    let mut sections: Vec<AnyElement> = Vec::new();

    let added: Vec<AnyElement> = list
        .iter()
        .enumerate()
        .filter(|(_, c)| is_ready_made(c, &state.presets))
        .filter(|(_, c)| matches_search(query, &[&shown_name(c, &state.presets), &c.name]))
        .map(|(idx, connector)| connector_row(view, idx, connector, rush, cx))
        .collect();
    if !added.is_empty() {
        let panel = render_connector_panel(view, rush, cx);
        sections.push(section("Your connectors", added, panel, rush));
    }

    let mut offered: Vec<AnyElement> = Vec::new();
    for (idx, name) in offers(list, &packages).into_iter().enumerate() {
        let Some(package) = packages.iter().find(|p| p.name == name) else {
            continue;
        };
        if matches_search(query, &[&package.label, &package.description]) {
            offered.push(package_row(view, idx, package, rush, cx));
        }
    }
    if !offered.is_empty() {
        sections.push(section("Available", offered, None, rush));
    }

    if sections.is_empty() {
        sections.push(note("No connectors match your search.", rush));
    }
    sections
}

/// A titled two-column list, and the panel of its chosen row under it.
pub(super) fn section(
    title: &str,
    rows: Vec<AnyElement>,
    panel: Option<AnyElement>,
    rush: &RushTheme,
) -> AnyElement {
    v_flex()
        .w_full()
        .gap_2()
        .child(section_label(title.to_owned(), rush))
        .child(
            div()
                .mx(px(-ROW_INSET))
                .grid()
                .grid_cols(2)
                .gap_x_2()
                .gap_y_1()
                .children(rows),
        )
        .children(panel.map(|panel| div().w_full().pt_2().child(panel)))
        .into_any_element()
}

/// The connector a removal or an OAuth client form is open for.
fn connector_in_panel(state: &ConnectorsState) -> Option<&str> {
    state.confirm_remove.as_deref().or(state
        .client_form
        .as_ref()
        .map(|form| form.connector.as_str()))
}

fn connector_row(
    view: &SettingsView,
    idx: usize,
    connector: &Connector,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let state = &view.connectors;
    let title = shown_name(connector, &state.presets);
    let signing_in = state.signing_in.as_deref() == Some(connector.name.as_str());
    let mut actions: Vec<AnyElement> = Vec::new();
    if signing_in {
        actions.push(
            action_icon(
                ("connector-sign-in-cancel", idx),
                KitIcon::X,
                "Cancel sign-in",
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.connectors.cancel_sign_in();
                cx.notify();
            }))
            .into_any_element(),
        );
    } else if connector.oauth && !connector.signed_in {
        let target = connector.name.clone();
        actions.push(
            soft_button(("connector-sign-in", idx), cx, rush)
                .label("Sign in")
                .disabled(state.busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sign_in_connector(target.clone(), cx);
                }))
                .into_any_element(),
        );
    }
    let view_entity = cx.entity();
    let target = connector.name.clone();
    let can_sign_out = connector.oauth && connector.signed_in;
    let tools_changed = !connector.tools_changed.is_empty();
    let danger = rush.danger;
    actions.push(
        action_icon(
            ("connector-more", idx),
            KitIcon::Ellipsis,
            format!("More for {title}"),
        )
        // Opens leftward from the ⋯, so the menu stays over its own column.
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let mut menu = menu.min_w(px(160.0));
            if tools_changed {
                let (entity, name) = (view_entity.clone(), target.clone());
                menu = menu.item(PopupMenuItem::new("Mark tools reviewed").on_click(
                    move |_, _, cx| {
                        let name = name.clone();
                        entity.update(cx, |this, cx| this.mark_connector_tools_reviewed(name, cx));
                    },
                ));
            }
            if can_sign_out {
                let (entity, name) = (view_entity.clone(), target.clone());
                menu = menu.item(PopupMenuItem::new("Sign out").on_click(move |_, _, cx| {
                    let name = name.clone();
                    entity.update(cx, |this, cx| this.sign_out_connector(name, cx));
                }));
            }
            let (entity, name) = (view_entity.clone(), target.clone());
            menu.item(
                PopupMenuItem::element(move |_, _| {
                    div().text_color(danger).child("Remove connector")
                })
                .on_click(move |_, _, cx| {
                    let name = name.clone();
                    entity.update(cx, |this, cx| {
                        this.connectors.panel = None;
                        this.connectors.confirm_remove = Some(name);
                        cx.notify();
                    });
                }),
            )
        })
        .into_any_element(),
    );
    RowView {
        id: ("connector-row", idx).into(),
        logo: connector_mark(connector, &state.presets, ROW_LOGO, rush, cx),
        tone: Some(connector.state.tone()),
        detail: row_detail(connector, signing_in),
        title,
        actions,
        selected: connector_in_panel(state) == Some(connector.name.as_str()),
    }
    .render(None, rush, cx)
}

fn package_row(
    view: &SettingsView,
    idx: usize,
    package: &Package,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let state = &view.connectors;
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
                this.connectors.package_choice = 0;
                this.connectors.panel = Some(Panel::Package(chosen.name.clone()));
                cx.notify();
            }
        }),
    );
    let panel = Panel::Package(package.name.clone());
    RowView {
        id: ("connector-offer", idx).into(),
        logo: package_logo(&package.name, ROW_LOGO, rush, cx),
        tone: None,
        detail: package.description.clone(),
        title: package.label.clone(),
        actions: vec![add.into_any_element()],
        selected: state.panel.as_ref() == Some(&panel),
    }
    .render(Some(panel), rush, cx)
}

/// The logo of the service a connector was made from, else the first letter of its name.
fn connector_mark(
    connector: &Connector,
    presets: &[Preset],
    size: f32,
    rush: &RushTheme,
    cx: &App,
) -> AnyElement {
    if let Some(logo) =
        package_of(connector, presets).and_then(|name| render_provider_logo(name, size, cx))
    {
        return logo;
    }
    text_mark(initial(&connector.name), size, 0.45, rush)
}

/// A logo-sized tinted square with a few letters on it, for servers without a logo of their
/// own. The tint darkens whatever is under it, so the square shows on a plain, hovered or
/// chosen row alike.
pub(super) fn text_mark(text: String, size: f32, scale: f32, rush: &RushTheme) -> AnyElement {
    div()
        .size(px(size))
        .flex_shrink_0()
        .rounded(if size >= ROW_LOGO {
            RADIUS_MD
        } else {
            RADIUS_SM
        })
        .bg(rush.hair)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px((size * scale).round()))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rush.text)
        .child(text)
        .into_any_element()
}

/// A connector's state as a small dot: filled, or a ring while it waits for a sign-in.
fn state_dot(tone: DotTone, rush: &RushTheme) -> AnyElement {
    let dot = div().size(px(6.0)).flex_shrink_0().rounded(RADIUS_PILL);
    if tone == DotTone::Idle {
        dot.border_1().border_color(rush.text_subtle)
    } else {
        dot.bg(tone.color(rush))
    }
    .into_any_element()
}

/// One row of a list: the logo, the name with one line under it (an added connector's state,
/// else what it does), and actions at the end. Choosing an Available row opens its panel
/// under the list; an added connector's row is only its actions.
pub(super) struct RowView {
    pub id: ElementId,
    pub logo: AnyElement,
    pub title: String,
    /// The dot before the line, for an added connector.
    pub tone: Option<DotTone>,
    pub detail: String,
    pub actions: Vec<AnyElement>,
    pub selected: bool,
}

impl RowView {
    pub(super) fn render(
        self,
        panel: Option<Panel>,
        rush: &RushTheme,
        cx: &mut Context<SettingsView>,
    ) -> AnyElement {
        let accent = rush.accent;
        let rest = if self.selected {
            rush.selection
        } else {
            gpui::transparent_black()
        };
        let mut row = h_flex()
            .id(self.id)
            .min_w_0()
            .h(px(ROW_HEIGHT))
            .px(px(ROW_INSET))
            .gap_3()
            .items_center()
            .rounded(RADIUS_MD)
            .border_1()
            .border_color(gpui::transparent_black())
            .bg(rest);
        if let Some(panel) = panel {
            let hover = if self.selected {
                rush.selection
            } else {
                rush.item
            };
            row = row
                .tab_index(0)
                .focus_visible(move |s| s.border_color(accent))
                .hover(move |s| s.bg(hover))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.connectors.toggle(panel.clone());
                    cx.notify();
                }));
        }
        row.child(self.logo)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(TYPE_BODY)
                            .line_height(px(20.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child(self.title),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap_1p5()
                            .children(self.tone.map(|tone| state_dot(tone, rush)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(TYPE_MICRO)
                                    .line_height(px(16.0))
                                    .text_color(rush.text_muted)
                                    .child(self.detail),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_1()
                    .children(self.actions),
            )
            .into_any_element()
    }
}

/// The panel under a list: an `item` fill as wide as the rows, with their inset, so its text
/// lines up with the rows' logos. Parts are split by a hairline.
pub(super) fn panel_box(parts: Vec<AnyElement>, rush: &RushTheme) -> AnyElement {
    let mut panel = v_flex()
        .mx(px(-ROW_INSET))
        .px(px(ROW_INSET + 1.0))
        .rounded(RADIUS_MD)
        .bg(rush.item);
    for (idx, part) in parts.into_iter().enumerate() {
        if idx > 0 {
            panel = panel.child(div().w_full().h(px(1.0)).bg(rush.hair));
        }
        panel = panel.child(part);
    }
    panel.into_any_element()
}

/// One line of a panel: a title, a line under it, and controls at the end.
pub(super) fn panel_line(
    title: String,
    detail: Option<String>,
    trailing: Vec<AnyElement>,
    rush: &RushTheme,
) -> AnyElement {
    h_flex()
        .w_full()
        .min_h(px(52.0))
        .py_2p5()
        .gap_3()
        .items_center()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .truncate()
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(18.0))
                        .text_color(rush.text)
                        .child(title),
                )
                .children(detail.map(|detail| {
                    div()
                        .text_size(TYPE_MICRO)
                        .line_height(px(16.0))
                        .text_color(rush.text_muted)
                        .child(detail)
                })),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_1()
                .children(trailing),
        )
        .into_any_element()
}

/// The panel under Your connectors: the confirmation of a removal.
pub(super) fn render_connector_panel(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Option<AnyElement> {
    let state = &view.connectors;
    let list = state.list.as_ref()?.as_ref().ok()?;
    let connector = state
        .confirm_remove
        .as_deref()
        .and_then(|name| list.iter().find(|c| c.name == name))?;
    Some(panel_box(
        vec![render_remove_confirm(view, connector, rush, cx)],
        rush,
    ))
}

fn render_remove_confirm(
    view: &SettingsView,
    connector: &Connector,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let target = connector.name.clone();
    let (what, name) = if is_ready_made(connector, &view.connectors.presets) {
        (
            "Remove connector",
            shown_name(connector, &view.connectors.presets),
        )
    } else {
        ("Remove server", connector.name.clone())
    };
    let cancel = ghost_button("connector-remove-cancel")
        .label("Cancel")
        .on_click(cx.listener(|this, _, _, cx| {
            this.connectors.confirm_remove = None;
            cx.notify();
        }));
    let remove = destructive_button("connector-remove-confirm")
        .label(what)
        .disabled(view.connectors.busy)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.remove_connector(target.clone(), cx);
        }));
    panel_line(
        format!("Remove {name}?"),
        Some(if connector.signed_in {
            "Its sign-in is revoked and its tools go away.".to_owned()
        } else {
            "Its tools go away.".to_owned()
        }),
        vec![cancel.into_any_element(), remove.into_any_element()],
        rush,
    )
}
