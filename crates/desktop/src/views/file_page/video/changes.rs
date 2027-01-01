//! What changed between two reads of a video project, for the cursor of the bot that changed it.

use rushdino_video::Project;

use crate::models::cursors::{Change, ChangeVerb};

/// The parts of a video on its page, as the page marks them.
pub(super) const PREVIEW: &str = "preview";
pub(super) fn clip(ix: usize) -> String {
    format!("clip-{ix}")
}
pub(super) fn caption(ix: usize) -> String {
    format!("caption-{ix}")
}
pub(super) fn title(ix: usize) -> String {
    format!("title-{ix}")
}
pub(super) fn picture(ix: usize) -> String {
    format!("picture-{ix}")
}

/// Every part of the video that `new` changed.
pub(super) fn changes(old: &Project, new: &Project) -> Vec<Change> {
    let mut out = Vec::new();
    if let Some((ix, verb)) = first(&old.clips, &new.clips, |c| &c.id) {
        let name = format!("clip {}", ix + 1);
        out.push(change(verb, &name, &name, clip(ix)));
    }
    if let Some((ix, verb)) = first(&old.titles, &new.titles, |t| &t.id) {
        let what = format!("“{}”", new.titles[ix].text);
        out.push(change(typed(verb), &what, "title text", title(ix)));
    }
    if let Some((ix, verb)) = first(&old.captions, &new.captions, |c| &c.id) {
        let what = format!("“{}”", new.captions[ix].text);
        out.push(change(typed(verb), &what, "caption subtitle", caption(ix)));
    }
    if let Some((ix, verb)) = first(&old.overlays, &new.overlays, |o| &o.id) {
        out.push(change(verb, "a picture", "picture overlay", picture(ix)));
    }
    let look = |p: &Project| (p.aspect.clone(), p.fill_frame, p.caption_style.clone());
    if look(old) != look(new) {
        let what = "the look of the video";
        out.push(change(
            ChangeVerb::Editing,
            what,
            "preview look",
            PREVIEW.into(),
        ));
    }
    out
}

fn change(verb: ChangeVerb, what: &str, about: &str, spot: String) -> Change {
    Change {
        verb,
        what: Some(what.to_owned()),
        about: about.to_owned(),
        spots: vec![spot],
    }
}

/// Words are typed in, not edited.
fn typed(verb: ChangeVerb) -> ChangeVerb {
    match verb {
        ChangeVerb::Editing => ChangeVerb::Typing,
        other => other,
    }
}

/// The first of `new` that is new, moved or different; one after a cut, where only pieces went.
fn first<T: PartialEq>(
    old: &[T],
    new: &[T],
    id: impl Fn(&T) -> &String,
) -> Option<(usize, ChangeVerb)> {
    let same = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    if same == old.len() && same == new.len() {
        return None;
    }
    let ix = same.min(new.len().checked_sub(1)?);
    let known = old.iter().any(|piece| id(piece) == id(&new[ix]));
    let verb = if known {
        ChangeVerb::Editing
    } else {
        ChangeVerb::Adding
    };
    Some((ix, verb))
}

/// The project title and source transcripts are editorial notes. Neither is
/// composited into the movie. A title *on* the timeline is different.
pub(super) fn same_movie(a: &Project, b: &Project) -> bool {
    a.aspect == b.aspect
        && a.fill_frame == b.fill_frame
        && a.clips == b.clips
        && a.captions == b.captions
        && a.caption_style == b.caption_style
        && a.titles == b.titles
        && a.overlays == b.overlays
}

/// Follow the exact source moment selected by the user through another
/// editor's reorder, trim, split or speed change. Do not silently select
/// a different take if the selected moment was cut.
pub(super) fn follow(old: &Project, new: &Project, at: u64) -> Option<u64> {
    let (index, start) = old.clip_at(at)?;
    let before = &old.clips[index];
    let source = source_us(before, at - start);
    let mut offset = 0;
    let mut candidate = None;
    let mut ambiguous = false;
    for clip in &new.clips {
        if clip.path == before.path
            && (clip.source_us..source_us(clip, clip.frames)).contains(&source)
        {
            let local =
                ((source - clip.source_us) as f64 * 30.0 / (1e6 * clip.speed)).round() as u64;
            let position = offset + local.min(clip.frames - 1);
            if clip.id == before.id {
                return Some(position);
            }
            ambiguous |= candidate.replace(position).is_some();
        }
        offset += clip.frames;
    }
    if ambiguous { None } else { candidate }
}

pub(super) fn source_us(clip: &rushdino_video::Clip, frame: u64) -> u64 {
    clip.source_us
        .saturating_add((frame as f64 * clip.speed * 1e6 / 30.0).round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_video::Edit;

    fn project() -> Project {
        let clip = |id: &str| {
            serde_json::json!({"id": id, "path": format!("{id}.mp4"), "sourceUs": 0,
                "sourceDurationUs": 4_000_000u64, "frames": 90})
        };
        let text = serde_json::json!({"format": "rushdino.video", "version": 1, "title": "T",
            "clips": [clip("a"), clip("b")],
            "captions": [{"id": "c", "start": 0, "end": 30, "text": "Hello"}]});
        Project::parse(&text.to_string()).unwrap()
    }

    // Failure cases: a bot that captions while another cuts gets the other's place, or a
    // project that was only saved again moves a cursor.
    #[test]
    fn video_changes_identifies_modified_clips_and_captions() {
        let old = project();
        assert!(changes(&old, &old).is_empty());
        let mut new = old.clone();
        new.apply(Edit::Speed {
            index: 1,
            speed: 2.0,
        })
        .unwrap();
        new.captions[0].text = "Hello there".into();
        let found = changes(&old, &new);
        let spots: Vec<_> = found.iter().map(|c| c.spots[0].as_str()).collect();
        assert_eq!(spots, ["clip-1", "caption-0"]);
        assert_eq!(found[0].what.as_deref(), Some("clip 2"));
        assert_eq!(found[1].verb, ChangeVerb::Typing);
    }

    #[test]
    fn same_movie_ignores_metadata_and_detects_audio_or_caption_edits() {
        let old = project();
        let mut next = old.clone();
        next.title = "Another title".into();
        next.transcripts.push(
            serde_json::from_value(serde_json::json!({"path": "a.mp4", "segments": []})).unwrap(),
        );
        assert!(same_movie(&old, &next));
        next.clips[0].volume = 0.;
        assert!(!same_movie(&old, &next));
        next.clips[0].volume = 1.;
        next.captions[0].text = "Edited".into();
        assert!(!same_movie(&old, &next));
    }

    #[test]
    fn follow_playhead_tracks_source_frame_across_reorder_speed_and_split() {
        let old = project();
        let mut next = old.clone();
        next.clips.swap(0, 1);
        assert_eq!(follow(&old, &next, 120), Some(30));
        next.apply(Edit::Speed {
            index: 0,
            speed: 2.,
        })
        .unwrap();
        assert_eq!(follow(&old, &next, 120), Some(15));
        next.apply(Edit::Split { at: 10 }).unwrap();
        assert_eq!(follow(&old, &next, 120), Some(15));
        next.clips.remove(1);
        assert_eq!(follow(&old, &next, 120), None);
    }
}
