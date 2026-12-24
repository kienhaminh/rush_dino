pub mod agents;
pub mod board;
pub mod brain;
pub mod canvas;
pub mod chat;
pub mod cursors;
pub mod evals;
pub mod export;
pub mod markdown;
pub mod media;
pub mod pull_request;
pub mod settings;
pub mod setup;
pub mod sheet;
pub mod song;
pub mod spaces;
pub mod video_media;

pub use agents::*;
pub use board::*;
pub use chat::*;
pub use pull_request::*;
pub use settings::*;
pub use setup::*;
pub use spaces::*;

/// Keeps a previously loaded `Ok(T)` value when a transient refresh returns `Err`, replacing
/// only an empty or failed slot with the new error.
pub fn keep_loaded<T>(
    previous: Option<Result<T, String>>,
    read: Result<T, String>,
) -> Option<Result<T, String>> {
    match (previous, read) {
        (_, Ok(value)) => Some(Ok(value)),
        (Some(Ok(value)), Err(_)) => Some(Ok(value)),
        (_, Err(err)) => Some(Err(err)),
    }
}
