//! Version 1 video timeline. Project and source paths are Space-relative; timeline
//! intervals use 30 fps output frames and are half-open. Source positions are in
//! microseconds. Edits are applied to a clone and committed only after validation.
mod captions;
mod project;
mod retouch;
mod timed_text;
mod types;
pub use timed_text::TimedText;

pub use project::output_frames;
pub use retouch::{Retouch, RetouchTool};
pub use types::{
    Aspect, CaptionStyle, Clip, Cue, Edge, Edit, Overlay, Project, Title, Transcript,
    TranscriptSegment,
};

/// Where the sound taken out of the video at `video` is saved: beside it, under the same name.
pub fn sound_path(video: &str) -> String {
    let leaf = video.rfind('/').map_or(0, |at| at + 1);
    let stem = video[leaf..]
        .rfind('.')
        .map_or(video, |at| &video[..leaf + at]);
    format!("{stem}.m4a")
}

#[cfg(test)]
mod tests;
