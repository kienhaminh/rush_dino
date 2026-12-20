//! Fixture seam for `capture_ui`: settings data normally comes from the server, so a
//! snapshot run seeds it here before the window (and its `SettingsView`) is built.

use std::cell::RefCell;

use serde_json::Value;

use crate::client::state_transfer::{LinkedSpace, MoveFailure, MoveReport, Progress};
use crate::models::{CliProviderStatus, ProviderProfileSummary, UpdateStatusSnapshot};
use crate::state::TransferServer;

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
    /// Seeded `/api/providers/clis` result for `capture_ui`.
    pub cli_providers: Option<Result<Vec<CliProviderStatus>, String>>,
    /// A CLI install: the CLI's id, `running` or `failed`, and the server's message.
    pub cli_install: Option<(&'static str, &'static str, &'static str)>,
    /// A CLI row's dialog open: the CLI's id, and Install (true) or Sign in (false).
    pub cli_dialog: Option<(&'static str, bool)>,
    /// A CLI's sign-in under way in its dialog: what the server says about it.
    pub cli_sign_in: Option<crate::models::CliSignInSession>,
    /// Seeded `/api/credentials` body (secrets masked) for `capture_ui`.
    pub credentials: Option<Value>,
    /// Seeded `/api/providers` profiles, which hold the model keys.
    pub profiles: Option<Vec<ProviderProfileSummary>>,
    /// Providers rows opened to every quota window, by profile id.
    pub expanded_accounts: Vec<String>,
    /// Provider kind and the name entered in Add account.
    pub add_subscription: Option<(&'static str, &'static str)>,
    /// A ChatGPT or Claude sign-in waiting in the browser, and whether the server catches its
    /// redirect itself.
    pub subscription_sign_in: Option<(&'static str, bool)>,
    /// Seeded `/api/version/status` snapshot for `capture_ui`.
    pub update_status: Option<UpdateStatusSnapshot>,
    /// Keep the page scrolled to its end, to capture what lies below the fold.
    pub scroll_to_bottom: bool,
    /// Raw `/api/devices` and `/api/pair/requests` bodies, and a connect code just made.
    pub devices: Option<Value>,
    pub pair_requests: Option<Value>,
    pub connect_code: Option<String>,
    /// Raw `/api/security/checkpoints` and `/api/security/grants` bodies, and the checkpoint
    /// whose undo waits to be confirmed.
    pub checkpoints: Option<Value>,
    pub grants: Option<Value>,
    pub checkpoint_undoing: Option<String>,
    /// The Move data dialog, open.
    pub move_data: Option<MoveDataFixture>,
    /// The Export chats dialog, open.
    pub export_chats: Option<ExportChatsShown>,
}

/// The Export chats dialog at one of its steps.
#[derive(Debug, Clone)]
pub enum ExportChatsShown {
    /// Choosing, with this bot picked and the last try's error.
    Choosing {
        bot: Option<String>,
        error: Option<String>,
    },
    /// Writing the file, this many bytes in.
    Saving(u64),
    /// Saved this many chats to this file (none: nothing matched).
    Saved { chats: u64, file: Option<String> },
}

/// The Move data dialog from its first server to its second, at `shown`.
#[derive(Debug, Clone)]
pub struct MoveDataFixture {
    pub servers: Vec<TransferServer>,
    pub linked: Vec<LinkedSpace>,
    pub hand_over: bool,
    pub merge: bool,
    pub shown: MoveDataShown,
    pub background: bool,
}

#[derive(Debug, Clone)]
pub enum MoveDataShown {
    Choosing,
    Running(Progress),
    Done(MoveReport),
    Failed(MoveFailure),
}

thread_local! {
    static FIXTURE: RefCell<Option<SettingsFixture>> = const { RefCell::new(None) };
}

/// Seeds every `SettingsView` built on this thread from now on; `None` clears it.
pub fn set(fixture: Option<SettingsFixture>) {
    FIXTURE.with(|f| *f.borrow_mut() = fixture);
}

pub fn background_move() {
    FIXTURE.with(|f| {
        if let Some(data) = f
            .borrow_mut()
            .as_mut()
            .and_then(|fixture| fixture.move_data.as_mut())
        {
            data.background = true;
        }
    });
}

pub(super) fn current() -> Option<SettingsFixture> {
    FIXTURE.with(|f| f.borrow().clone())
}
