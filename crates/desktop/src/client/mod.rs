pub mod api;
pub mod backend;
pub mod brain;
pub mod dictation;
pub mod feed;
pub mod keychain;
pub mod openrouter_oauth;
pub mod pairing;
pub mod profiles;
pub mod signer;
pub mod spaces;

pub use api::{ApiClient, ApiError, ConversationSseEvent, LiveStreamDeltaEvent};
pub use backend::BackendProcess;
pub use feed::{ConversationFeed, FeedSnapshot, LiveStreamDraft};
pub use keychain::{SecretStore, default_secret_store};
pub use pairing::{ActivePairing, PairingPollResult};
pub use profiles::{SavedServers, ServerKind, ServerProfile};
pub use signer::Signer;
