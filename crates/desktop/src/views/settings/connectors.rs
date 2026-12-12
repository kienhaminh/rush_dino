//! Settings › Connectors: two compact lists, each row the service's logo, its name and one line.
//! Your connectors (`GET /api/mcp/status`) show their state, a Sign in button when one is
//! needed and a ⋯ menu (Sign out, Remove connector). Available ones (`GET /api/mcp/presets`, grouped into
//! packages such as Gmail) carry a + to add them. A search field shows once the lists grow.
//! Connected tools are available to every bot. A sign-in comes back to a loopback address on
//! this computer, and the desktop passes it on to the server, which may run elsewhere.

use std::time::Duration;

use gpui::{
    Anchor, AnyElement, App, AppContext as _, Context, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement, StatefulInteractiveElement as _, Styled,
    Subscription, Window, div, px,
};
use gpui_component::{
    Disableable as _, Icon, Sizable as _, h_flex,
    input::{Input, InputEvent, InputState, TextareaState},
    menu::{DropdownMenu as _, PopupMenuItem},
    switch::Switch,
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
    action_icon, destructive_button, field_area, field_control, field_control_sm, ghost_button,
    secondary_button, section_label,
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

/// Something the Available list offers to add.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offer {
    /// The package of this name, not added yet.
    Package(String),
    /// Adds a server by its address.
    Custom,
}

/// What can still be added: the packages without a connector of their name, in the server's
/// order, then a server by its address.
pub fn offers(list: &[Connector], packages: &[Package]) -> Vec<Offer> {
    packages
        .iter()
        .filter(|p| !list.iter().any(|c| c.name == p.name))
        .map(|p| Offer::Package(p.name.clone()))
        .chain(std::iter::once(Offer::Custom))
        .collect()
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
    /// The field for the API key saved under this credentials field (on Models too).
    Key(&'static str),
}

/// Tools that take an API key rather than a sign-in, named by what they let bots do: the
/// credentials field, the row's title, the service that issues the key, and the line that
/// says what the key is for.
pub const TOOL_KEYS: [(&str, &str, &str, &str); 3] = [
    (
        "tinyfish_api_key",
        "Web search",
        "TinyFish",
        "Paste a TinyFish API key. Bots use it to search and read the web.",
    ),
    (
        "gemini_api_key",
        "Image generation",
        "Gemini",
        "Paste a Gemini API key. Bots use it to make and edit images.",
    ),
    (
        "typesafe_api_key",
        "Memory review",
        "TypeSafe",
        "Paste a TypeSafe API key. Dreaming uses it to review what bots remember.",
    ),
];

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
fn initial(name: &str) -> String {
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
    pub custom_oauth: bool,
    client_input: Entity<TextareaState>,
    name_input: Entity<InputState>,
    url_input: Entity<InputState>,
    search_input: Entity<InputState>,
    _search_change: Subscription,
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
                    .placeholder("Paste the client file (JSON), or the client ID and secret")
            }),
            name_input: cx.new(|cx| InputState::new(window, cx).placeholder("Name, such as wiki")),
            url_input: cx
                .new(|cx| InputState::new(window, cx).placeholder("https://example.com/mcp")),
            search_input,
            _search_change: search_change,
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
                        view.hide_note_later(|v| Some(&mut v.connectors.feedback), cx);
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
                view.connectors.panel = None;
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

    fn mark_connector_tools_reviewed(&mut self, name: String, cx: &mut Context<Self>) {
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
        let path = format!("/api/mcp/servers/{}", segment(&name));
        self.connector_action(
            cx,
            Method::DELETE,
            path,
            json!({}),
            Some("Connector removed.".to_owned()),
            |_, _| {},
        );
    }
}

/// An added or offered connector's logo in the list.
pub(super) const ROW_LOGO: f32 = 32.0;
/// Fits the name and one line under it, so every row is the same height.
const ROW_HEIGHT: f32 = 56.0;
/// A row's side padding. The lists sit this far outside the page column, so logos line up
/// with the page title and a hovered row's fill has room around them.
const ROW_INSET: f32 = 12.0;
const SEARCH_WIDTH: f32 = 220.0;
/// From this many rows on, a search field sits on the page title's line.
pub const SEARCH_FROM: usize = 9;
const CUSTOM_TITLE: &str = "Other MCP server";
const CUSTOM_DETAIL: &str = "Any MCP server over HTTP.";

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
    let rows = match view.connectors.list.as_ref() {
        Some(Ok(list)) => {
            list.len() + offers(list, &packages(&view.connectors.presets)).len() + TOOL_KEYS.len()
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
    if let Some((message, is_error)) = view.credentials_feedback.as_ref() {
        root = root.child(inline_feedback(message, *is_error, rush));
    }
    root.children(render_lists(view, &query, rush, cx))
        .into_any_element()
}

fn note(text: &str, rush: &RushTheme) -> AnyElement {
    div()
        .py_4()
        .text_size(TYPE_MICRO)
        .text_color(rush.text_muted)
        .child(text.to_owned())
        .into_any_element()
}

/// A ready-made connector's logo, else the first letter of its name.
fn package_logo(name: &str, size: f32, rush: &RushTheme, cx: &App) -> AnyElement {
    render_provider_logo(name, size, cx)
        .unwrap_or_else(|| text_mark(initial(name), size, 0.45, rush))
}

/// Your connectors, then what can be added, each followed by the panel of its chosen row.
fn render_lists(
    view: &SettingsView,
    query: &str,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Vec<AnyElement> {
    let list = match view.connectors.list.as_ref() {
        None => return vec![note("Loading connectors…", rush)],
        Some(Err(err)) => {
            return vec![
                v_flex()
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
                    .into_any_element(),
            ];
        }
        Some(Ok(list)) => list,
    };
    let state = &view.connectors;
    let packages = packages(&state.presets);
    let mut sections: Vec<AnyElement> = Vec::new();

    let mut added: Vec<AnyElement> = list
        .iter()
        .enumerate()
        .filter(|(_, c)| matches_search(query, &[&shown_name(c, &state.presets), &c.name]))
        .map(|(idx, connector)| connector_row(view, idx, connector, rush, cx))
        .collect();
    let tool_keys: Vec<_> = TOOL_KEYS
        .into_iter()
        .enumerate()
        .filter(|(_, (_, title, service, _))| matches_search(query, &[title, service]))
        .map(|(idx, tool)| (idx, tool, view.key_saved(tool.0)))
        .collect();
    for (idx, tool, _) in tool_keys.iter().filter(|(_, _, saved)| *saved) {
        added.push(saved_tool_row(view, *idx, *tool, rush, cx));
    }
    if !added.is_empty() {
        let panel = render_connector_panel(view, rush, cx);
        sections.push(section("Your connectors", added, panel, rush));
    }

    let mut offered: Vec<AnyElement> = Vec::new();
    for (idx, tool, _) in tool_keys.iter().filter(|(_, _, saved)| !*saved) {
        offered.push(tool_offer_row(view, *idx, *tool, rush, cx));
    }
    for (idx, offer) in offers(list, &packages).into_iter().enumerate() {
        match offer {
            Offer::Package(name) => {
                let Some(package) = packages.iter().find(|p| p.name == name) else {
                    continue;
                };
                if matches_search(query, &[&package.label, &package.description]) {
                    offered.push(package_row(view, idx, package, rush, cx));
                }
            }
            Offer::Custom => {
                if matches_search(query, &[CUSTOM_TITLE, CUSTOM_DETAIL]) {
                    offered.push(custom_row(view, rush, cx));
                }
            }
        }
    }
    if !offered.is_empty() {
        let unsaved_key = matches!(state.panel, Some(Panel::Key(field)) if !view.key_saved(field));
        let panel = (matches!(state.panel, Some(Panel::Package(_) | Panel::Custom)) || unsaved_key)
            .then(|| render_panel(view, rush, cx))
            .flatten();
        sections.push(section("Available", offered, panel, rush));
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

fn custom_row(view: &SettingsView, rush: &RushTheme, cx: &mut Context<SettingsView>) -> AnyElement {
    let add = action_icon("connector-add-custom", KitIcon::Plus, "Add an MCP server").on_click(
        cx.listener(|this, _, _, cx| {
            this.connectors.panel = Some(Panel::Custom);
            cx.notify();
        }),
    );
    RowView {
        id: "connector-offer-custom".into(),
        logo: text_mark("MCP".to_owned(), ROW_LOGO, 0.3, rush),
        tone: None,
        detail: CUSTOM_DETAIL.to_owned(),
        title: CUSTOM_TITLE.to_owned(),
        actions: vec![add.into_any_element()],
        selected: view.connectors.panel == Some(Panel::Custom),
    }
    .render(Some(Panel::Custom), rush, cx)
}

/// A tool whose key is saved: its state, and a ⋯ menu to replace or remove the key.
fn saved_tool_row(
    view: &SettingsView,
    idx: usize,
    (field, title, service, _): (&'static str, &'static str, &'static str, &'static str),
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let view_entity = cx.entity();
    let busy = view.saving_credentials;
    let danger = rush.danger;
    let more = action_icon(
        ("tool-key-more", idx),
        KitIcon::Ellipsis,
        format!("More for {title}"),
    )
    .disabled(busy)
    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
        let entity = view_entity.clone();
        let menu = menu
            .min_w(px(160.0))
            .item(PopupMenuItem::new("Replace key").on_click(move |_, _, cx| {
                entity.update(cx, |this, cx| {
                    this.connectors.confirm_remove = None;
                    this.connectors.panel = Some(Panel::Key(field));
                    cx.notify();
                });
            }));
        let entity = view_entity.clone();
        menu.item(
            PopupMenuItem::element(move |_, _| div().text_color(danger).child("Remove key"))
                .on_click(move |_, window, cx| {
                    entity.update(cx, |this, cx| {
                        this.save_credential_field(field, true, Some(window), cx);
                    });
                }),
        )
    });
    RowView {
        id: ("tool-key-row", idx).into(),
        logo: package_logo(field, ROW_LOGO, rush, cx),
        tone: Some(DotTone::Ok),
        detail: format!("{service} · key saved"),
        title: title.to_owned(),
        actions: vec![more.into_any_element()],
        selected: view.connectors.panel == Some(Panel::Key(field)),
    }
    .render(None, rush, cx)
}

/// A tool that waits for its key: + (or the row) opens the field under the list.
fn tool_offer_row(
    view: &SettingsView,
    idx: usize,
    (field, title, service, _): (&'static str, &'static str, &'static str, &'static str),
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let add = action_icon(("tool-key-add", idx), KitIcon::Plus, format!("Add {title}")).on_click(
        cx.listener(move |this, _, _, cx| {
            this.connectors.toggle(Panel::Key(field));
            cx.notify();
        }),
    );
    RowView {
        id: ("tool-key-offer", idx).into(),
        logo: package_logo(field, ROW_LOGO, rush, cx),
        tone: None,
        detail: format!("{service} · needs an API key"),
        title: title.to_owned(),
        actions: vec![add.into_any_element()],
        selected: view.connectors.panel == Some(Panel::Key(field)),
    }
    .render(Some(Panel::Key(field)), rush, cx)
}

/// What a key is for, said once above its field.
fn key_caption(field: &str, replacing: bool) -> &'static str {
    if replacing {
        return "Paste the new key. It replaces the saved one.";
    }
    match field {
        "openrouter_api_key" => "Or paste an OpenRouter API key.",
        "vercel_api_key" => "Paste a Vercel AI Gateway API key. Its models join the model list.",
        other => TOOL_KEYS
            .iter()
            .find(|tool| tool.0 == other)
            .map_or("Paste the API key.", |tool| tool.3),
    }
}

/// The field for one API key, with Cancel and Save: under Available to add a key, under Your
/// connectors (or Your accounts) to replace one. Save shows once something is typed.
pub(super) fn key_form(
    view: &SettingsView,
    field: &'static str,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let Some(input) = view.credential_inputs.get(field) else {
        return div().into_any_element();
    };
    let typed = !input.read(cx).value().trim().is_empty();
    let server_ready = view.app_state.read(cx).server_status.is_ready();
    v_flex()
        .w_full()
        .py_2p5()
        .gap_2()
        .child(
            div()
                .text_size(TYPE_MICRO)
                .line_height(px(16.0))
                .text_color(rush.text_subtle)
                .child(key_caption(field, view.key_saved(field))),
        )
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(field_control_sm(Input::new(input)).mask_toggle()),
                )
                .child(
                    ghost_button(gpui::SharedString::from(format!("key-cancel-{field}")))
                        .label("Cancel")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.connectors.panel = None;
                            this.pending_clear_credential_inputs.push(field.to_owned());
                            cx.notify();
                        })),
                )
                .child(
                    soft_button(
                        gpui::SharedString::from(format!("key-save-{field}")),
                        cx,
                        rush,
                    )
                    .label("Save")
                    .disabled(!typed || view.saving_credentials || !server_ready)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.save_credential_field(field, false, Some(window), cx);
                    })),
                ),
        )
        .into_any_element()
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
fn text_mark(text: String, size: f32, scale: f32, rush: &RushTheme) -> AnyElement {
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

fn render_panel(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Option<AnyElement> {
    let parts = match view.connectors.panel.as_ref()? {
        Panel::Package(name) => {
            let package = packages(&view.connectors.presets)
                .into_iter()
                .find(|p| p.name == *name)?;
            render_package(view, &package, rush, cx)
        }
        Panel::Custom => vec![render_custom_form(view, rush, cx)],
        Panel::Key(field) => vec![key_form(view, field, rush, cx)],
    };
    Some(panel_box(parts, rush))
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

/// The ways to add a package, such as Gmail and Gmail (read only), each in full.
fn render_package(
    view: &SettingsView,
    package: &Package,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Vec<AnyElement> {
    let busy = view.connectors.busy;
    package
        .variants
        .iter()
        .enumerate()
        .map(|(idx, preset)| {
            let chosen = preset.clone();
            let add = action_icon(
                ("connector-add-preset", idx),
                KitIcon::Plus,
                format!("Add {}", preset.label),
            )
            .disabled(busy)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.add_preset(chosen.clone(), cx);
            }));
            panel_line(
                preset.label.clone(),
                Some(preset.description.clone()),
                vec![add.into_any_element()],
                rush,
            )
        })
        .collect()
}

/// The panel under Your connectors: the confirmation of a removal, or the OAuth client a
/// sign-in asks for.
fn render_connector_panel(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Option<AnyElement> {
    let state = &view.connectors;
    let list = state.list.as_ref()?.as_ref().ok()?;
    let mut parts = Vec::new();
    if let Some(connector) = state
        .confirm_remove
        .as_deref()
        .and_then(|name| list.iter().find(|c| c.name == name))
    {
        parts.push(render_remove_confirm(view, connector, rush, cx));
    }
    if state
        .client_form
        .as_ref()
        .is_some_and(|form| list.iter().any(|c| c.name == form.connector))
    {
        parts.push(render_client_form(view, rush, cx));
    }
    if let Some(Panel::Key(field)) = state.panel
        && TOOL_KEYS.iter().any(|tool| tool.0 == field)
        && view.key_saved(field)
    {
        parts.push(key_form(view, field, rush, cx));
    }
    (!parts.is_empty()).then(|| panel_box(parts, rush))
}

fn render_remove_confirm(
    view: &SettingsView,
    connector: &Connector,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let target = connector.name.clone();
    let cancel = ghost_button("connector-remove-cancel")
        .label("Cancel")
        .on_click(cx.listener(|this, _, _, cx| {
            this.connectors.confirm_remove = None;
            cx.notify();
        }));
    let remove = destructive_button("connector-remove-confirm")
        .label("Remove connector")
        .disabled(view.connectors.busy)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.remove_connector(target.clone(), cx);
        }));
    panel_line(
        format!(
            "Remove {}?",
            shown_name(connector, &view.connectors.presets)
        ),
        Some(if connector.signed_in {
            "Its sign-in is revoked and its tools go away.".to_owned()
        } else {
            "Its tools go away.".to_owned()
        }),
        vec![cancel.into_any_element(), remove.into_any_element()],
        rush,
    )
}

fn render_client_form(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.connectors.busy;
    let form = view.connectors.client_form.as_ref();
    let setup_url = form.and_then(|form| form.setup_url.clone());
    let (explain, setup_label) = client_form_text(form.and_then(|form| form.issuer.as_deref()));
    let mut actions = h_flex().w_full().items_center().justify_end().gap_2();
    if let Some(url) = setup_url {
        actions = actions.child(
            ghost_button("connector-client-setup")
                .label(setup_label)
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
