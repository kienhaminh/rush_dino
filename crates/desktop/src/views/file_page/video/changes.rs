//! Timeline comparison and playhead tracking across reloads of a video project.

use rushdino_video::Project;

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
