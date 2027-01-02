//! Fixture seam for `capture_ui`: settings data normally comes from the server, so a
//! snapshot run seeds it here before the window (and its `SettingsView`) is built.

use std::cell::RefCell;

use serde_json::Value;

use crate::models::ProviderProfileSummary;

pub use super::connectors::{Panel as ConnectorPanel, ServerAuth};
pub use super::usage::snapshot as usage;

#[derive(Debug, Clone, Default)]
pub struct SettingsFixture {
    pub config: Option<Value>,
    pub config_error: Option<String>,
    /// Raw `/api/mcp/status` body; `Err` stands for a failed load.
    pub connectors: Option<Result<Value, String>>,
    /// Raw `/api/mcp/presets` body.
    pub connector_presets: Option<Value>,
    /// The dialog Settings › Connectors has open.
    pub connector_panel: Option<ConnectorPanel>,
    /// The connector whose removal waits to be confirmed.
    pub connector_removing: Option<String>,
    /// The connector whose OAuth client is asked for.
    pub connector_client_form: Option<String>,
    /// How the server being added signs in.
    pub server_auth: Option<ServerAuth>,
    /// Seeded `/api/credentials` body (secrets masked) for `capture_ui`.
    pub credentials: Option<Value>,
    /// Seeded `/api/profiles` profiles, which hold the model keys.
    pub profiles: Option<Vec<ProviderProfileSummary>>,
    /// Provider kind and the name entered in Add account.
    pub add_subscription: Option<(&'static str, &'static str)>,
    /// A ChatGPT or Claude sign-in waiting in the browser, and whether the server catches its
    /// redirect itself.
    pub subscription_sign_in: Option<(&'static str, bool)>,
    /// Keep the page scrolled to its end, to capture what lies below the fold.
    pub scroll_to_bottom: bool,
    /// Raw `/api/security/checkpoints`, `/api/security/grants`, and `/api/security/pending`
    /// bodies, and the checkpoint whose undo waits to be confirmed.
    pub checkpoints: Option<Value>,
    pub grants: Option<Value>,
    pub pending: Option<Value>,
    pub checkpoint_undoing: Option<String>,
}

thread_local! {
    static FIXTURE: RefCell<Option<SettingsFixture>> = const { RefCell::new(None) };
}

/// Seeds every `SettingsView` built on this thread from now on; `None` clears it.
pub fn set(fixture: Option<SettingsFixture>) {
    FIXTURE.with(|f| *f.borrow_mut() = fixture);
}

pub(super) fn current() -> Option<SettingsFixture> {
    FIXTURE.with(|f| f.borrow().clone())
}
