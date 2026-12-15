pub mod api;
pub mod backend;
pub mod brain;
pub mod computer;
pub mod connect_code;
pub mod credential;
pub mod dictation;
pub mod discovery;
pub mod feed;
pub mod keychain;
mod local_disk;
pub mod local_gateway;
mod local_jobs;
mod local_render;
mod local_spaces;
pub mod loopback_redirect;
pub mod openrouter_oauth;
pub mod pairing;
pub mod profiles;
pub mod signer;
pub mod spaces;
pub mod state_transfer;
pub mod tls;
pub mod uploads;

pub use api::{ApiClient, ApiError, ConversationSseEvent, LiveStreamDeltaEvent};
pub use backend::BackendProcess;
pub use credential::Credential;
pub use feed::{ConversationFeed, FeedSnapshot, LiveStreamDraft};
pub use keychain::{SecretStore, default_secret_store};
pub use pairing::{ActivePairing, PairingPollResult};
pub use profiles::{SavedServers, ServerKind, ServerProfile};
pub use signer::Signer;

pub mod context_sources;

pub mod composer_drafts;
pub mod source_drafts;
pub mod staging;
