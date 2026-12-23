use std::{fs, process::Command};

use super::*;

/// A Space with four seconds of red then blue and a tone, and a project cut from it. Nothing
/// when this machine has no ffmpeg.
fn space() -> Option<(tempfile::TempDir, PathBuf)> {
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
        json!({"clip":2,"path":"talk.mp4","from":2.0,"to":4.0,"retouch":{},"faceless":false})
    );

    fs::remove_file(root.join("talk.mp4")).unwrap();
    let why = see("cut.rdvideo", json!({"frames":1})).unwrap_err();
    assert_eq!(why, "talk.mp4 is not in My Space");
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
