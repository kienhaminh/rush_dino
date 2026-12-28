use std::{fs, process::Command};

use super::*;

/// A Space with four seconds of red then blue and a tone, and a project cut from it. Nothing
/// when this machine has no ffmpeg.
pub(in crate::client) fn space() -> Option<(tempfile::TempDir, PathBuf)> {
    let kept = tempfile::Builder::new().prefix("video").tempdir().unwrap();
    // The files of a Space are opened without following links, such as macOS's `/var`.
    let root = kept.path().canonicalize().unwrap();
    let made = Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i"])
        .arg("color=c=red:s=320x180:r=30:d=2")
        .args(["-f", "lavfi", "-i", "color=c=blue:s=320x180:r=30:d=2"])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=4"])
        .args(["-filter_complex", "[0:v][1:v]concat=n=2[v]"])
        .args(["-map", "[v]", "-map", "2:a", "-pix_fmt", "yuv420p"])
        .arg(root.join("talk.mp4"))
        .status()
        .ok()?;
    assert!(made.success());
    let mut project = Project::new("Cut");
    for edit in [
        Edit::Append {
            path: "talk.mp4".into(),
            duration_us: 4_000_000,
        },
        Edit::Split { at: 60 },
    ] {
        project.apply(edit).unwrap();
    }
    fs::write(
        root.join("cut.rdvideo"),
        serde_json::to_string(&project).unwrap(),
    )
    .unwrap();
    Some((kept, root))
}

fn ask(request: Value) -> JobRequest {
    serde_json::from_value(request).unwrap()
}

fn retouch(clip: Option<usize>, levels: Value) -> RetouchAsk {
    RetouchAsk {
        clip,
        levels: levels.as_object().unwrap().clone(),
    }
}

#[test]
fn moments_are_the_ones_asked_for_or_spread_over_the_stretch() {
    let at = |request: Value| moments(&ask(request), 10.0);
    assert_eq!(at(json!({"at":[9.0, 1.0],"frames":6})).unwrap(), [9.0, 1.0]);
    assert_eq!(at(json!({"frames":2})).unwrap(), [2.5, 7.5]);
    assert_eq!(
        at(json!({"frames":2,"from":4.0,"to":99.0})).unwrap(),
        [5.5, 8.5]
    );
    assert_eq!(at(json!({"frames":90})).unwrap().len(), 12);
    for wrong in [
        json!({"at":[10.5]}),
        json!({"at":[-1.0]}),
        json!({"frames":2,"from":11.0}),
        json!({"frames":2,"from":5.0,"to":5.0}),
    ] {
        assert!(at(wrong.clone()).is_err(), "{wrong}");
    }
}

#[test]
fn a_bot_gets_the_frames_and_facts_of_a_video_and_of_a_project() {
    let Some((_kept, root)) = space() else {
        return;
    };
    let go = AtomicBool::new(false);
    let see = |path: &str, request: Value| look(&root, path, &ask(request), &go);
    let film = see("talk.mp4", json!({"at":[3.0, 1.0]})).unwrap();
    assert_eq!(film["times"], json!([3.0, 1.0]));
    assert_eq!(
        (&film["width"], &film["sound"]),
        (&json!(320), &json!(true))
    );
    let jpeg = STANDARD.decode(film["picture"].as_str().unwrap()).unwrap();
    let sheet = image::load_from_memory(&jpeg).unwrap().to_rgb8();
    assert_eq!(film["columns"], 1);
    let (first, second) = (sheet.get_pixel(100, 90), sheet.get_pixel(100, 270));
    assert!(first[2] > 180 && second[0] > 180);

    let cut = see("cut.rdvideo", json!({"frames":4,"from":2.5})).unwrap();
    assert_eq!(
        (&cut["seconds"], &cut["clipCount"]),
        (&json!(4.0), &json!(2))
    );
    let clips = cut["clips"].as_array().unwrap();
    assert_eq!(clips.len(), 1);
    assert_eq!(
        clips[0],
        json!({"clip":2,"path":"talk.mp4","from":2.0,"to":4.0,"sourceFrom":2.0,"sourceTo":4.0,"speed":1.0,"retouch":{},"faceless":false})
    );

    fs::remove_file(root.join("talk.mp4")).unwrap();
    let why = see("cut.rdvideo", json!({"frames":1})).unwrap_err();
    assert_eq!(why, "talk.mp4 is not in My Space");
}

#[test]
fn a_bot_cannot_use_frames_from_an_outdated_or_cancelled_inspection() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let cancel = AtomicBool::new(false);
    let revisions = || {
        ["cut.rdvideo", "take.mp4"].map(|name| (name, local_disk::inspect(&root, name).unwrap()))
    };
    for name in ["cut.rdvideo", "take.mp4"] {
        fs::write(root.join(name), "first").unwrap();
    }
    check_inspection(&root, revisions(), &cancel).unwrap();
    for name in ["cut.rdvideo", "take.mp4"] {
        let before = revisions();
        fs::write(root.join(name), "second version").unwrap();
        let error = check_inspection(&root, before, &cancel).unwrap_err();
        assert!(error.contains(name));
    }
    cancel.store(true, Ordering::Relaxed);
    assert!(check_inspection(&root, revisions(), &cancel).is_err());
    assert!(
        look(&root, "cut.rdvideo", &ask(json!({})), &cancel)
            .unwrap_err()
            .contains("cancelled")
    );
}

#[test]
fn sound_is_sent_in_stretches_and_saved_only_as_a_new_file() {
    let Some((_kept, root)) = space() else {
        return;
    };
    let go = AtomicBool::new(false);
    let sound = hear(&root, "talk.mp4", &ask(json!({"from":1.0})), &go).unwrap();
    assert_eq!((&sound["from"], &sound["to"]), (&json!(1.0), &json!(4.0)));
    assert!(sound["audio"].as_str().unwrap().len() > 1000);
    assert!(hear(&root, "talk.mp4", &ask(json!({"from":5.0})), &go).is_err());

    let take = || extract(&root, "talk.mp4", "talk.m4a", &go);
    take().unwrap();
    let saved = root.join("talk.m4a");
    assert!(excerpt::sound_length(&saved).unwrap().unwrap() > 3.8);
    fs::write(&saved, "mine").unwrap();
    assert!(take().is_err());
    assert_eq!(fs::read_to_string(&saved).unwrap(), "mine");
}

#[test]
fn timeline_sound_trims_to_samples_and_keeps_both_joins_in_order() {
    let kept = tempfile::tempdir().unwrap();
    let root = kept.path().canonicalize().unwrap();
    // One recording with three distinct pitches. The cuts play the middle, end, then start.
    let Ok(status) = Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i", "color=s=64x64:r=30:d=6"])
        .args([
            "-f",
            "lavfi",
            "-i",
            r"aevalsrc=0.12*sin(2*PI*if(lt(t\,2)\,300\,if(lt(t\,4)\,600\,1200))*t):s=48000:d=6",
        ])
        .arg(root.join("tones.mp4"))
        .status()
    else {
        return;
    };
    assert!(status.success());
    let segments = json!({"segments":[
        {"path":"tones.mp4", "from":0.85, "to":3.899},
        {"path":"tones.mp4", "from":4.08, "to":5.351},
        {"path":"tones.mp4", "from":0.10, "to":1.10}
    ]});
    let cut = cut::compose(
        &root,
        "edit.rdvideo",
        &serde_json::from_value(segments).unwrap(),
    )
    .unwrap();
    fs::write(root.join("edit.rdvideo"), cut).unwrap();
    let request = ask(json!({"from":2.7,"to":4.75}));
    let heard = hear(&root, "edit.rdvideo", &request, &AtomicBool::new(false)).unwrap();
    assert_eq!(heard["from"], 2.7);
    assert_eq!(heard["to"], 4.75);
    assert_eq!(heard["seconds"], 5.3); // 91 + 38 + 30 frames at 30 fps
    let mp3 = root.join("heard.mp3");
    fs::write(
        &mp3,
        STANDARD.decode(heard["audio"].as_str().unwrap()).unwrap(),
    )
    .unwrap();
    let decoded = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(mp3)
        .args(["-f", "f32le", "pipe:1"])
        .output()
        .unwrap();
    assert!(decoded.status.success());
    let (samples, remainder) = decoded.stdout.as_chunks::<4>();
    assert!(remainder.is_empty());
    let waves: Vec<_> = samples.iter().copied().map(f32::from_le_bytes).collect();
    assert_eq!(waves.len(), 2_050 * 24);
    for (ms, expected) in [(50, 60), (800, 120), (1800, 30)] {
        let cycles = waves[ms * 24..(ms + 100) * 24]
            .windows(2)
            .filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0)
            .count();
        assert!(cycles.abs_diff(expected) <= 1, "{ms} ms: {cycles} cycles");
    }
    // The real fades meet at 10 and 48 frames in this excerpt, never at its own edges.
    let peak = |at: usize| waves[at..at + 240].iter().fold(0f32, |v, s| v.max(s.abs()));
    assert!(peak(0) > 0.08 && peak(waves.len() - 240) > 0.08);
    for join in [10 * 800, 48 * 800] {
        assert!(peak(join - 120) < 0.02);
        assert!(peak(join - 720) < 0.05 && peak(join + 480) < 0.05);
    }
    assert!(hear(&root, "edit.rdvideo", &request, &AtomicBool::new(true)).is_err());
}

#[test]
fn timeline_sound_checks_limits_and_only_opens_requested_clips() {
    let kept = tempfile::tempdir().unwrap();
    let root = kept.path().canonicalize().unwrap();
    let mut project = Project::new("Cut");
    for _ in 0..51 {
        project
            .apply(Edit::Append {
                path: "missing.mp4".into(),
                duration_us: 1_000_000,
            })
            .unwrap();
    }
    let why = |project: &Project, request: Value| {
        fs::write(
            root.join("a.rdvideo"),
            serde_json::to_string(project).unwrap(),
        )
        .unwrap();
        hear(&root, "a.rdvideo", &ask(request), &AtomicBool::new(false)).unwrap_err()
    };
    assert_eq!(
        sound_span(&ask(json!({"from":15.})), 300.).unwrap(),
        (15., 195.)
    );
    assert!(why(&project, json!({})).contains("50 clips"));
    for request in [
        json!({"from":-1.}),
        json!({"to":0.}),
        json!({"from":51.}),
        json!({"from":2.,"to":1.}),
    ] {
        assert!(why(&project, request).contains("seconds long"));
    }
    project.clips[0].path = ".private/talk.mp4".into();
    project.clips[1].speed = 0.5;
    project.clips[2].volume = 0.;
    project.clips[3].denoise = true;
    assert!(why(&project, json!({"to":1.})).contains("private"));
    for from in 1..4 {
        assert!(why(&project, json!({"from":from,"to":from+1})).contains("rendered video"));
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("a.rdvideo"), root.join("link.mp4")).unwrap();
        project.clips[0].path = "link.mp4".into();
        assert!(why(&project, json!({"to":1.})).contains("link"));
    }
}

#[test]
fn retouch_changes_one_clip_or_all_and_keeps_the_rest_of_the_project() {
    let mut project = Project::new("Cut");
    for _ in 0..2 {
        project
            .apply(Edit::Append {
                path: "talk.mp4".into(),
                duration_us: 4_000_000,
            })
            .unwrap();
    }
    let text = serde_json::to_string(&project).unwrap();
    let smooth = |project: &Project| -> Vec<f64> {
        project.clips.iter().map(|c| c.retouch.smooth).collect()
    };
    let one = retouched(&text, retouch(Some(1), json!({"smooth":40}))).unwrap();
    let one_project = Project::parse(&one).unwrap();
    assert_eq!(smooth(&one_project), [0.0, 40.0]);
    let all = retouched(&one, retouch(None, json!({"brighten":10}))).unwrap();
    let all = Project::parse(&all).unwrap();
    assert_eq!(smooth(&all), [0.0, 40.0]);
    assert!(all.clips.iter().all(|c| c.retouch.brighten == 10.0));
    let mut plain = all.clone();
    for clip in &mut plain.clips {
        clip.retouch = Default::default();
    }
    assert_eq!(plain, project);
    for wrong in [
        retouch(Some(2), json!({"smooth":40})),
        retouch(None, json!({"smooth":400})),
        retouch(None, json!({"glow":4})),
    ] {
        assert!(retouched(&text, wrong).is_err());
    }
    assert!(retouched(&text[1..], retouch(None, json!({"smooth":4}))).is_err());
}

#[tokio::test]
async fn work_stops_when_access_to_the_space_does() {
    let revoked = Arc::new(AtomicBool::new(false));
    let stop = revoked.clone();
    let work = bounded(revoked, move |cancel| {
        stop.store(true, Ordering::Release);
        while !cancel.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Err::<(), _>("stopped".to_owned())
    });
    assert_eq!(work.await.unwrap_err(), "stopped");
}
