//! The viewers on files made here: a painted landscape, a tone that swells and fades (with and
//! without a cover), a short film of the landscape, and a PDF.
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use gpui::{Entity, VisualTestAppContext};
use image::{Rgba, RgbaImage};
use rushdino_desktop::{
    models::{
        cursors::{Change, ChangeVerb},
        spaces::{FileDetail, FolderSpace, Load, SpaceTree},
    },
    state::AppState,
    theme::AppearancePreference,
    views::file_page::snapshot::{self, Contents},
};
use rushdino_retouch::sample::{Pose, paint};
use rushdino_video::{Aspect, Edit, Project, Retouch, RetouchTool};
use serde_json::json;

use super::{apply_base_fixture, file_page, settle};

const SPACE: &str = "space-film";

/// (scene, file, how long its reading may take).
const SCENES: [(&str, &str); 9] = [
    ("file_picture", "Campaign/dunes.png"),
    ("file_picture_cutout", "Campaign/logo.svg"),
    ("file_sound", "Campaign/voice-over.wav"),
    ("file_sound_cover", "Campaign/theme.mp3"),
    ("file_footage", "Campaign/teaser.mp4"),
    ("file_pdf", "Campaign/brief.pdf"),
    ("file_edit", "Campaign/launch.rdvideo"),
    ("file_edit_cursors", "Campaign/launch.rdvideo"),
    ("file_edit_retouch", "Campaign/interview.rdvideo"),
];

/// What the server says a file is, by its extension.
fn kind_of(path: &str) -> &'static str {
    match path.rsplit('.').next() {
        Some("png" | "svg") => "image",
        Some("wav" | "mp3") => "audio",
        Some("mp4") => "footage",
        Some("rdvideo") => "video",
        _ => "pdf",
    }
}

pub fn capture(
    cx: &mut VisualTestAppContext,
    app_state: &Entity<AppState>,
    pref: AppearancePreference,
    mode: &str,
    dir: &Path,
    only: Option<&str>,
) -> Vec<String> {
    let wanted = SCENES
        .iter()
        .filter(|(scene, _)| only.is_none_or(|only| scene.starts_with(only)))
        .collect::<Vec<_>>();
    if wanted.is_empty() {
        return Vec::new();
    }
    let files = make_files();
    let mut saved = Vec::new();
    for (scene, path) in wanted {
        let file = files.path().join(path.rsplit('/').next().unwrap());
        if !file.exists() && kind_of(path) != "video" {
            println!("skipped {scene}: ffmpeg is needed to make its file");
            continue;
        }
        // Tall enough for every tool under the clip's other settings.
        let retouch = *scene == "file_edit_retouch";
        let tall = if retouch { 1100.0 } else { 820.0 };
        for (size, suffix) in [((1280.0, tall), ""), ((860.0, 560.0), "_small")] {
            cx.update(|app| {
                app.set_reduce_motion(true);
                app_state.update(app, |state, cx| {
                    apply_base_fixture(state);
                    state.api = None;
                    state.set_appearance(pref, None, cx);
                    state.spaces.list = vec![FolderSpace {
                        id: SPACE.into(),
                        name: "My Space".into(),
                        path: "/tmp/space".into(),
                        managed: true,
                        created_at: String::new(),
                        updated_at: String::new(),
                    }];
                    state.spaces.trees.insert(SPACE.into(), Load::Ready(tree()));
                });
            });
            let detail: FileDetail = serde_json::from_value(json!({
                "file": {"id": "media", "spaceId": SPACE, "path": path, "kind": kind_of(path), "conversationId": "chat", "groupId": "group"}
            }))
            .expect("file detail");
            let (window, page) = file_page::open(
                cx,
                app_state,
                (SPACE, path),
                size,
                Some(detail),
                if retouch {
                    interview(files.path())
                } else if kind_of(path) == "video" {
                    edit(files.path())
                } else {
                    Contents::File(file.clone())
                },
            );
            if *scene == "file_edit_cursors" {
                let cut = Change {
                    verb: ChangeVerb::Editing,
                    what: Some("clip 2".into()),
                    about: "clip 2".into(),
                    spots: vec!["clip-1".into()],
                };
                let bots = [("builder", "clip 2"), ("linh-nguyen", "captions")];
                let cursors = file_page::at_work(path, &bots, vec![cut]);
                cx.update(|app| snapshot::cursors(&page, cursors, app));
            }
            // Decoding runs on real threads, outside the test clock.
            let since = Instant::now();
            while since.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(100));
                cx.advance_clock(Duration::from_millis(40));
                settle(cx);
            }
            let name = format!("{scene}_{mode}{suffix}.png");
            cx.capture_screenshot(window)
                .expect("capture the viewer")
                .save(dir.join(&name))
                .expect("save the viewer");
            println!("captured {name}");
            saved.push(name);
            if *scene == "file_picture" && suffix.is_empty() {
                file_page::back(cx, app_state, window);
            }
            file_page::close(cx, app_state, window);
        }
    }
    saved
}

fn tree() -> SpaceTree {
    let image = |path: &str| json!({"path": path, "kind": "image"});
    serde_json::from_value(json!({
        "root": "/tmp/space",
        "entries": [
            {"path": "Campaign", "kind": "folder"},
            image("Campaign/beach.png"),
            image("Campaign/dunes.png"),
            image("Campaign/logo.svg"),
            image("Campaign/night.png"),
            {"path": "Campaign/teaser.mp4", "kind": "footage"},
            {"path": "Campaign/captions.srt", "kind": "text"},
        ]
    }))
    .expect("space tree")
}

/// A short cut of the film with a title, captions and a logo over it.
fn edit(files: &Path) -> Contents {
    let mut project = Project::new("Launch");
    let film = "Campaign/teaser.mp4".to_owned();
    let logo = "Campaign/dunes.png".to_owned();
    for op in [
        Edit::SetAspect {
            aspect: Aspect::Landscape,
        },
        Edit::Append {
            path: film.clone(),
            duration_us: 14_000_000,
        },
        Edit::Split { at: 150 },
        Edit::Split { at: 300 },
        Edit::AddTitle {
            text: "One evening in the dunes".into(),
            start: 12,
            end: 130,
        },
        Edit::AddOverlay {
            path: logo.clone(),
            start: 320,
            end: 400,
        },
        Edit::AddCaption {
            start: 20,
            end: 110,
            text: "We left the city before noon.".into(),
        },
        Edit::AddCaption {
            start: 118,
            end: 240,
            text: "By six the light had turned the sand red.".into(),
        },
    ] {
        project.apply(op).expect("edit the fixture");
    }
    let sources = vec![
        (film, files.join("teaser.mp4")),
        (logo, files.join("dunes.png")),
    ];
    let preview = files.join("preview.mp4");
    if !preview.exists() {
        rushdino_desktop::models::video_media::render(
            &project,
            &sources.iter().cloned().collect(),
            &preview,
            true,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .expect("render the preview");
    }
    Contents::Edit {
        project: Box::new(project),
        sources,
        preview,
    }
}

/// Two clips of a painted face, the second one retouched.
fn interview(files: &Path) -> Contents {
    let mut project = Project::new("Interview");
    let film = "Campaign/interview.mp4".to_owned();
    let retouch = Retouch::NATURAL.with(RetouchTool::Slim, 20.0);
    for op in [
        Edit::Append {
            path: film.clone(),
            duration_us: 3_000_000,
        },
        Edit::Split { at: 20 },
        Edit::SetRetouch { index: 1, retouch },
    ] {
        project.apply(op).expect("edit the fixture");
    }
    let file = files.join("interview.mp4");
    if !file.exists() {
        let (width, height) = (540, 960);
        let frame = image::RgbImage::from_raw(
            width,
            height,
            paint(width as usize, height as usize, Pose::default()),
        );
        frame.unwrap().save(files.join("face.png")).unwrap();
        let status = Command::new("ffmpeg")
            .args(["-v", "error", "-loop", "1", "-framerate", "30"])
            .args(["-i", "face.png", "-t", "3", "-pix_fmt", "yuv420p"])
            .arg("interview.mp4")
            .current_dir(files)
            .status();
        assert!(status.is_ok_and(|status| status.success()), "film the face");
    }
    let sources = vec![(film, file)];
    let preview = files.join("interview-preview.mp4");
    if !preview.exists() {
        rushdino_desktop::models::video_media::render(
            &project,
            &sources.iter().cloned().collect(),
            &preview,
            true,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .expect("render the preview");
    }
    Contents::Edit {
        project: Box::new(project),
        sources,
        preview,
    }
}

fn make_files() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("fixture folder");
    let at = |name: &str| dir.path().join(name);
    dunes(2400, 1600).save(at("dunes.png")).unwrap();
    std::fs::write(at("logo.svg"), LOGO).unwrap();
    std::fs::write(at("voice-over.wav"), tone(74)).unwrap();
    std::fs::write(at("brief.pdf"), brief()).unwrap();
    dunes(900, 900).save(at("cover.png")).unwrap();
    let ffmpeg = |args: &[&str], out: PathBuf| {
        let _ = Command::new("ffmpeg")
            .args(["-v", "error", "-y"])
            .args(args)
            .arg(out)
            .current_dir(dir.path())
            .status();
    };
    ffmpeg(
        &[
            "-i",
            "voice-over.wav",
            "-i",
            "cover.png",
            "-map",
            "0",
            "-map",
            "1",
            "-disposition:v",
            "attached_pic",
        ],
        at("theme.mp3"),
    );
    ffmpeg(
        &[
            "-loop",
            "1",
            "-framerate",
            "30",
            "-i",
            "dunes.png",
            "-i",
            "voice-over.wav",
            "-t",
            "14",
            "-vf",
            "crop=1440:810:(in_w-1440)*t/14:300,scale=1280:720,format=yuv420p",
            "-preset",
            "ultrafast",
        ],
        at("teaser.mp4"),
    );
    dir
}

/// Dunes under an evening sky.
fn dunes(width: u32, height: u32) -> RgbaImage {
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| {
        let t = t.clamp(0.0, 1.0);
        [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
    };
    let (w, h) = (width as f32, height as f32);
    let ridges = [
        (0.56, 0.05, 3.1, 0.3, [196.0, 108.0, 92.0]),
        (0.66, 0.07, 2.2, 1.7, [150.0, 70.0, 82.0]),
        (0.79, 0.09, 1.6, 3.9, [84.0, 40.0, 66.0]),
        (0.92, 0.06, 2.7, 5.2, [38.0, 22.0, 46.0]),
    ];
    RgbaImage::from_fn(width, height, |px, py| {
        let (x, y) = (px as f32 / w, py as f32 / h);
        let mut color = mix([52.0, 58.0, 128.0], [250.0, 170.0, 116.0], y / 0.6);
        let sun = (((x - 0.68) * w / h).powi(2) + (y - 0.40).powi(2)).sqrt();
        color = mix(color, [255.0, 224.0, 170.0], (0.34 - sun) / 0.34 * 0.7);
        if sun < 0.075 {
            color = [255.0, 243.0, 214.0];
        }
        for (base, swell, waves, shift, ink) in ridges {
            let edge = base + swell * (x * waves * 3.1 + shift).sin() * (x * 1.7 + shift).cos();
            if y > edge {
                color = mix(ink, ink.map(|c| c * 0.62), (y - edge) / 0.2);
            }
        }
        Rgba([color[0] as u8, color[1] as u8, color[2] as u8, 255])
    })
}

const LOGO: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="240" height="160" viewBox="0 0 240 160">
<circle cx="86" cy="80" r="52" fill="#4f46e5"/><circle cx="154" cy="80" r="52" fill="#f59e0b" opacity="0.82"/></svg>"##;

/// `seconds` of a low tone that swells like speech, as a mono WAV.
fn tone(seconds: u32) -> Vec<u8> {
    let rate = 11_025_u32;
    let samples = (0..rate * seconds).map(|n| {
        let t = n as f32 / rate as f32;
        let phrase = (t * 0.42).sin().abs().powf(0.6);
        let word = ((t * 5.3).sin() * (t * 2.1 + 0.6).cos()).abs();
        let level = phrase * (0.15 + 0.85 * word) * if t % 11.0 > 9.6 { 0.05 } else { 1.0 };
        ((t * 180.0 * std::f32::consts::TAU).sin() * level * 24_000.0) as i16
    });
    let data: Vec<u8> = samples.flat_map(i16::to_le_bytes).collect();
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + data.len() as u32).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00");
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 2).to_le_bytes());
    wav.extend(b"\x02\x00\x10\x00data");
    wav.extend((data.len() as u32).to_le_bytes());
    wav.extend(data);
    wav
}

/// A brief of three pages.
fn brief() -> Vec<u8> {
    let page = |title: &str, lines: &[&str]| {
        let mut ink = format!("BT /F2 26 Tf 72 700 Td ({title}) Tj ET\n");
        for (ix, line) in lines.iter().enumerate() {
            let y = 656 - ix * 22;
            ink += &format!("BT /F1 12 Tf 72 {y} Td ({line}) Tj ET\n");
        }
        ink
    };
    let pages = [
        page(
            "Dunes campaign",
            &[
                "The film opens at dusk, before the first line of the voice-over.",
                "One landscape, one voice, fourteen seconds.",
                "",
                "Deliver a wide cut for the site and a tall cut for phones.",
                "Keep the last two seconds free of text so the logo can land.",
            ],
        ),
        page(
            "Shots",
            &[
                "Wide: the ridge line, moving slowly from left to right.",
                "Close: sand over the edge, with the sun behind it.",
            ],
        ),
        page("Dates", &["First cut on Thursday. Final files on Monday."]),
    ];
    let kids: Vec<String> = (0..pages.len())
        .map(|n| format!("{} 0 R", 5 + n * 2))
        .collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>".to_owned(),
    ];
    for (n, ink) in pages.iter().enumerate() {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {} 0 R /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> >>",
            6 + n * 2
        ));
        objects.push(format!(
            "<< /Length {} >>\nstream\n{ink}\nendstream",
            ink.len()
        ));
    }
    let mut pdf = "%PDF-1.4\n".to_owned();
    let mut offsets = Vec::new();
    for (ix, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf += &format!("{} 0 obj\n{object}\nendobj\n", ix + 1);
    }
    let start = pdf.len();
    pdf += &format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for offset in offsets {
        pdf += &format!("{offset:010} 00000 n \n");
    }
    pdf += &format!(
        "trailer << /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF",
        objects.len() + 1
    );
    pdf.into_bytes()
}
