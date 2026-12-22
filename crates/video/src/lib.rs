//! Version 1 video timeline. Project and source paths are Space-relative; timeline
//! intervals use 30 fps output frames and are half-open. Source positions are in
//! microseconds. Edits are applied to a clone and committed only after validation.
mod captions;
mod project;
mod retouch;
mod types;

pub use retouch::{Retouch, RetouchTool};
pub use types::{
    Aspect, CaptionStyle, Clip, Cue, Edge, Edit, Overlay, Project, Title, Transcript,
    TranscriptSegment,
};

#[cfg(test)]
mod tests;
