use super::*;
use crate::project::source_frames;

fn project() -> Project {
    let mut p = Project::new("test");
    p.apply(Edit::Append {
        path: "media/a.mov".into(),
        duration_us: 10_000_000,
    })
    .unwrap();
    p
}

#[test]
fn trim_and_speed_preserve_source_span_at_fractional_rates() {
    let mut p = project();
    p.apply(Edit::Speed {
        index: 0,
        speed: 1.3,
    })
    .unwrap();
    p.apply(Edit::Trim {
        index: 0,
        edge: Edge::End,
        frames: -3,
    })
    .unwrap();
    let before = p.clips[0].clone();
    p.apply(Edit::Trim {
        index: 0,
        edge: Edge::End,
        frames: 3,
    })
    .unwrap();
    let after = &p.clips[0];
    assert_eq!(after.frames - before.frames, 3);
    assert_eq!(
        source_frames(after.frames, after.speed).unwrap()
            - source_frames(before.frames, before.speed).unwrap(),
        130_000
    );

    let mut roundtrip = project();
    for _ in 0..5 {
        roundtrip
            .apply(Edit::Speed {
                index: 0,
                speed: 1.3,
            })
            .unwrap();
        roundtrip
            .apply(Edit::Speed {
                index: 0,
                speed: 1.0,
            })
            .unwrap();
    }
    assert_eq!(roundtrip.frames(), 300);
}

#[test]
fn layers_shift_across_joins_and_respect_clip_boundaries() {
    let mut join = project();
    join.apply(Edit::Split { at: 150 }).unwrap();
    join.apply(Edit::AddCaption {
        start: 140,
        end: 170,
        text: "Hello".into(),
    })
    .unwrap();
    join.apply(Edit::AddOverlay {
        path: "image.png".into(),
        start: 140,
        end: 200,
    })
    .unwrap();
    join.apply(Edit::Trim {
        index: 0,
        edge: Edge::End,
        frames: -3,
    })
    .unwrap();
    assert_eq!((join.captions[0].start, join.captions[0].end), (140, 167));
    assert_eq!((join.overlays[0].start, join.overlays[0].end), (140, 197));

    let mut boundary = project();
    boundary
        .apply(Edit::Trim {
            index: 0,
            edge: Edge::End,
            frames: -30,
        })
        .unwrap();
    boundary.apply(Edit::Split { at: 120 }).unwrap();
    boundary
        .apply(Edit::AddCaption {
            start: 100,
            end: 120,
            text: "before".into(),
        })
        .unwrap();
    boundary
        .apply(Edit::AddCaption {
            start: 120,
            end: 130,
            text: "after".into(),
        })
        .unwrap();
    boundary
        .apply(Edit::Trim {
            index: 0,
            edge: Edge::End,
            frames: 3,
        })
        .unwrap();
    assert_eq!(
        (boundary.captions[0].start, boundary.captions[0].end),
        (100, 120)
    );
    assert_eq!(
        (boundary.captions[1].start, boundary.captions[1].end),
        (123, 133)
    );

    let mut moved = project();
    moved.apply(Edit::Split { at: 120 }).unwrap();
    moved
        .apply(Edit::AddCaption {
            start: 30,
            end: 60,
            text: "a".into(),
        })
        .unwrap();
    moved
        .apply(Edit::AddCaption {
            start: 130,
            end: 150,
            text: "b".into(),
        })
        .unwrap();
    moved.apply(Edit::Move { from: 0, to: 1 }).unwrap();
    assert_eq!((moved.captions[0].start, moved.captions[0].end), (210, 240));
    assert_eq!((moved.captions[1].start, moved.captions[1].end), (10, 30));
}

#[test]
fn locked_and_disappearing_layers_reject_atomically() {
    let mut p = project();
    p.apply(Edit::Split { at: 150 }).unwrap();
    p.apply(Edit::AddCaption {
        start: 160,
        end: 170,
        text: "text".into(),
    })
    .unwrap();
    p.captions[0].locked = true;
    let before = p.clone();
    assert!(p.apply(Edit::Remove { index: 0 }).is_err());
    assert_eq!(p, before);
    p.captions[0].locked = false;
    let before = p.clone();
    assert!(p.apply(Edit::Remove { index: 1 }).is_err());
    assert_eq!(p, before);
}

#[test]
fn caption_import_roundtrip_and_unchanged_tracks() {
    let mut p = project();
    let clips = p.clips.clone();
    p.apply(Edit::ImportCaptions {
        content: "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nXin chào\n".into(),
    })
    .unwrap();
    assert_eq!(p.clips, clips);
    assert_eq!((p.captions[0].start, p.captions[0].end), (30, 60));
    let s = p.srt();
    p.apply(Edit::ImportCaptions { content: s }).unwrap();
    assert_eq!(p.captions[0].text, "Xin chào");
    assert_eq!(
        Project::parse(&serde_json::to_string(&p).unwrap()).unwrap(),
        p
    );
}

#[test]
fn bad_paths_and_out_of_bounds_edits_leave_project_intact() {
    let mut p = project();
    let before = p.clone();
    assert!(
        p.apply(Edit::Append {
            path: "../bad.mov".into(),
            duration_us: 1_000_000
        })
        .is_err()
    );
    assert!(
        p.apply(Edit::Trim {
            index: 0,
            edge: Edge::Start,
            frames: -1
        })
        .is_err()
    );
    assert!(
        p.apply(Edit::Speed {
            index: 0,
            speed: f64::NAN
        })
        .is_err()
    );
    assert_eq!(p, before);
}

#[test]
fn stills_show_what_the_timeline_shows_at_each_frame() {
    let mut p = project();
    p.apply(Edit::Append {
        path: "media/b.mov".into(),
        duration_us: 4_000_000,
    })
    .unwrap();
    p.apply(Edit::Speed {
        index: 0,
        speed: 2.0,
    })
    .unwrap();
    p.apply(Edit::AddCaption {
        start: 30,
        end: 60,
        text: "Hello".into(),
    })
    .unwrap();
    let first = p.clips[0].frames;
    let stills = p.stills(&[45, first + 15, 45, p.frames() - 1]).unwrap();
    assert_eq!(stills.frames(), 4);
    let sources: Vec<_> = stills
        .clips
        .iter()
        .map(|c| (c.path.as_str(), c.source_us))
        .collect();
    assert_eq!(sources[0], ("media/a.mov", 3_000_000));
    assert_eq!(sources[1], ("media/b.mov", 500_000));
    assert_eq!(sources[2], sources[0]);
    assert!(sources[3].1 + 33_333 <= 4_000_000);
    let captions: Vec<_> = stills.captions.iter().map(|c| (c.start, c.end)).collect();
    assert_eq!(captions, [(0, 1), (2, 3)]);
    assert!(p.stills(&[p.frames()]).is_err());
}
