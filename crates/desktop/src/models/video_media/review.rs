//! Decode a stretch of a local video and report intervals worth watching or listening to.
//! Only filter measurements reach the bot. Container tags and FFmpeg diagnostics stay local.
use std::{
    fs::{self, File},
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

use serde_json::{Value, json};

use super::{VIDEO_FORMATS, shown_size, tool, video_seconds};

const MAX_SECONDS: f64 = 180.0;
const MAX_EVENTS: usize = 32;
const STOPPED: &str = "Video check cancelled or timed out";

/// Both the initial probe and the decode must stop when the job times out or loses access.
fn run(command: &mut Command, cancel: &AtomicBool, failure: &str) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    let mut child = command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(
            |_| "Could not start the video check. Check that FFmpeg and ffprobe are installed",
        )?;
    let error = loop {
        if cancel.load(Ordering::Relaxed) {
            break STOPPED;
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => return Err(failure.into()),
            Ok(None) => thread::sleep(Duration::from_millis(25)),
            Err(_) => break failure,
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    Err(error.into())
}

fn read(path: &Path) -> Result<String, String> {
    const FAILED: &str = "Could not read the video check results";
    if fs::metadata(path).map_err(|_| FAILED)?.len() > 8 * 1024 * 1024 {
        return Err("Too many frames to check at once. Ask for a shorter interval".into());
    }
    fs::read_to_string(path).map_err(|_| FAILED.into())
}

fn probe(path: &Path, dir: &Path, cancel: &AtomicBool) -> Result<Value, String> {
    let output = dir.join("probe.json");
    let mut command = tool("ffprobe");
    command
        .args(["-v", "error", "-protocol_whitelist", "file"])
        .args(["-format_whitelist", VIDEO_FORMATS, "-show_entries"])
        .arg(
            "format=duration,start_time:\
              stream=codec_type,codec_name,width,height,sample_aspect_ratio,\
              avg_frame_rate,nb_frames,duration,start_time:\
              stream_side_data=rotation:stream_disposition=attached_pic",
        )
        .args(["-of", "json", "-i"])
        .arg(path)
        .stdout(File::create(&output).map_err(|_| "Could not start the video check")?);
    run(&mut command, cancel, "Could not inspect this video file")?;
    let mut info: Value =
        serde_json::from_str(&read(&output)?).map_err(|_| "Invalid video information")?;
    // Match FFmpeg's 0:V:0 mapping, skipping embedded cover art.
    info["streams"]
        .as_array_mut()
        .ok_or("This file has no streams")?
        .retain(|s| s["disposition"]["attached_pic"] != 1);
    Ok(info)
}

fn number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Each decoded frame gets one marker, even when no detector fires. A successful process
/// alone doesn't imply that FFmpeg actually reached the requested end of either stream.
fn frames(log: &str, start: f64, end: Option<f64>, tolerance: f64) -> Result<u64, String> {
    let mut times = log.lines().filter_map(|line| {
        let (_, time) = line.strip_prefix("frame:")?.split_once("pts_time:")?;
        number(time)
    });
    let first = times
        .next()
        .ok_or("No frames decoded in the requested interval")?;
    let mut count = 1;
    let mut last = first;
    for time in times {
        count += 1;
        last = time;
    }
    if first > start + tolerance || end.is_some_and(|end| last + tolerance < end) {
        return Err("The decoded frames do not cover the requested interval".into());
    }
    Ok(count)
}

#[derive(serde::Serialize)]
struct Event {
    kind: &'static str,
    from: f64,
    to: f64,
}

/// A detector may still be active when the last frame passes through the filter.
fn intervals(log: &str, kind: &'static str, from: f64, to: f64, min: f64) -> Vec<Event> {
    let prefix = match kind {
        "freeze" => "lavfi.freezedetect.freeze_",
        "black" => "lavfi.black_",
        _ => "lavfi.silence_",
    };
    let mut start = None;
    let mut events = Vec::new();
    let mut finish = |begin: f64, end: f64| {
        if end - begin >= min - 0.000_1 {
            events.push(Event {
                kind,
                from: begin,
                to: end,
            });
        }
    };
    for line in log.lines() {
        let Some((key, value)) = line.strip_prefix(prefix).and_then(|v| v.split_once('=')) else {
            continue;
        };
        let Some(at) = number(value).map(|t| (from + t).clamp(from, to)) else {
            continue;
        };
        match key {
            "start" => start = Some(at),
            "end" => {
                if let Some(begin) = start.take() {
                    finish(begin, at);
                }
            }
            _ => {}
        }
    }
    if let Some(begin) = start {
        finish(begin, to);
    }
    events
}

pub(crate) fn scan(
    path: &Path,
    from: Option<f64>,
    to: Option<f64>,
    cancel: &AtomicBool,
) -> Result<Value, String> {
    let dir = tempfile::tempdir().map_err(|_| "Could not start the video check")?;
    let path = std::path::absolute(path).map_err(|_| "Could not locate the video")?;
    if !path.is_file() {
        return Err("Choose a local video file to check".into());
    }
    let info = probe(&path, dir.path(), cancel)?;
    let seconds = video_seconds(&info)?;
    let (width, height) = shown_size(&info).ok_or("Video has no usable size")?;
    let from = from.unwrap_or(0.0);
    let to = to.unwrap_or(seconds);
    if !(0.0..seconds).contains(&from) || !to.is_finite() || to <= from {
        return Err(format!(
            "Choose an interval within the {seconds:.3} second video"
        ));
    }
    let to = to.min(seconds).min(from + MAX_SECONDS);
    let duration = to - from;
    let streams = info["streams"]
        .as_array()
        .ok_or("This file has no streams")?;
    let video = streams
        .iter()
        .find(|s| s["codec_type"] == "video")
        .ok_or("No video stream")?;
    let audio = streams.iter().find(|s| s["codec_type"] == "audio");
    let audio_seconds = audio
        .and_then(|s| number(s["duration"].as_str()?))
        .filter(|n| *n > 0.0);
    let fps = video["avg_frame_rate"]
        .as_str()
        .and_then(|rate| {
            let (n, d) = rate.split_once('/')?;
            Some(number(n)? / number(d)?)
        })
        .filter(|n| n.is_finite() && *n > 0.0);

    // Seek on input, then trim again because reordered frames can extend past the stop
    // time. Clear any source frame metadata before collecting measurements.
    let mut command = tool("ffmpeg");
    command.current_dir(dir.path()).args([
        "-v",
        "error",
        "-nostdin",
        "-xerror",
        "-threads",
        "2",
        "-filter_threads",
        "2",
    ]);
    if from > 0.0 {
        command.args(["-ss", &format!("{from:.6}")]);
    }
    command
        .args(["-t", &format!("{duration:.6}"), "-protocol_whitelist", "file"])
        .args(["-format_whitelist", VIDEO_FORMATS, "-i"])
        .arg(&path)
        .args(["-map", "0:V:0", "-vf"])
        .arg(format!(
            "trim=end={duration:.6},\
             scale='min(640,iw)':'min(640,ih)':force_original_aspect_ratio=decrease:force_divisible_by=2,\
             metadata=mode=delete,metadata=mode=add:key=decoded:value=1,\
             blackdetect=pic_th=0.98:pix_th=0.10,freezedetect=n=-60dB:d=1,\
             metadata=mode=print:file=video"
        ));
    if audio.is_some() {
        command.args(["-map", "0:a:0", "-af"]).arg(format!(
            "atrim=end={duration:.6},\
             ametadata=mode=delete,ametadata=mode=add:key=decoded:value=1,\
             silencedetect=n=-50dB:d=0.5,ametadata=mode=print:file=audio"
        ));
    }
    command.args(["-f", "null", "-"]).stdout(Stdio::null());
    run(
        &mut command,
        cancel,
        "FFmpeg could not decode the requested video or audio",
    )?;

    let picture = read(&dir.path().join("video"))?;
    let tolerance = fps.map_or(0.25, |fps| (2.0 / fps).max(0.1));
    let count = frames(&picture, 0.0, Some(duration), tolerance)?;
    if from == 0.0
        && to == seconds
        && video["nb_frames"]
            .as_str()
            .and_then(|n| n.parse::<u64>().ok())
            .is_some_and(|n| count + 1 < n)
    {
        return Err("Fewer video frames decoded than the file declares".into());
    }
    // blackdetect sets frame metadata even for flashes shorter than its log threshold.
    let mut events = intervals(&picture, "black", from, to, 0.25);
    events.extend(intervals(&picture, "freeze", from, to, 1.0));
    if let Some(audio) = audio {
        let start = |s: &Value| s["start_time"].as_str().and_then(number).unwrap_or(0.0);
        let offset = start(audio) - start(&info["format"]);
        let end = audio_seconds.map(|s| (offset + s).min(to));
        if offset < to && end.is_none_or(|end| end > from) {
            let sound = read(&dir.path().join("audio"))?;
            frames(
                &sound,
                (offset - from).max(0.0),
                end.map(|t| t - from),
                0.25,
            )
            .map_err(|_| "Could not decode the expected sound in this interval")?;
            events.extend(intervals(&sound, "silence", from, end.unwrap_or(to), 0.5));
        }
    }
    events.sort_by(|a, b| a.from.total_cmp(&b.from));
    let truncated = events.len() > MAX_EVENTS;
    events.truncate(MAX_EVENTS);
    if cancel.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    Ok(json!({
        "seconds": seconds,
        "width": width,
        "height": height,
        "sound": audio.is_some(),
        "from": from,
        "to": to,
        "framesDecoded": count,
        "videoCodec": video["codec_name"].as_str().ok_or("Unknown video codec")?,
        "audioCodec": audio.and_then(|s| s["codec_name"].as_str()),
        "fps": fps,
        "audioSeconds": audio_seconds,
        "events": events,
        "truncated": truncated,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make(path: &Path, args: &[&str]) -> bool {
        if ["ffprobe", "ffmpeg"].iter().any(|name| {
            tool(name)
                .arg("-version")
                .stdout(Stdio::null())
                .status()
                .is_err()
        }) {
            return false;
        }
        assert!(
            tool("ffmpeg")
                .args(["-v", "error", "-nostdin"])
                .args(args)
                .arg(path)
                .status()
                .unwrap()
                .success()
        );
        true
    }

    #[test]
    fn checks_motion_black_freeze_and_silence_on_the_file_clock() {
        let work = tempfile::tempdir().unwrap();
        let file = work.path().join("source's clip.mp4");
        if !make(
            &file,
            &[
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=160x90:r=10:d=6",
                "-f",
                "lavfi",
                "-i",
                "sine=d=6",
                "-vf",
                "drawbox=enable='between(t,1,1.79)':color=black:t=fill,drawbox=enable='gte(t,3)':color=red:t=fill",
                "-af",
                "volume=enable='between(t,2,3.5)':volume=0",
                "-metadata",
                "comment=lavfi.black_start=0",
                "-movflags",
                "+faststart",
                "-c:v",
                "libx264",
                "-c:a",
                "aac",
            ],
        ) {
            return;
        }
        let cancel = AtomicBool::new(false);
        let check = |from, to| scan(&file, from, to, &cancel);
        let all = check(None, None).unwrap();
        assert_eq!(all.as_object().unwrap().len(), 13);
        assert_eq!(all["width"], 160);
        assert_eq!(all["height"], 90);
        assert_eq!(all["seconds"], 6.0);
        assert_eq!(all["fps"], 10.0);
        assert_eq!(all["framesDecoded"], 60);
        assert_eq!(all["videoCodec"], "h264");
        assert_eq!(all["audioCodec"], "aac");
        assert_eq!(all["audioSeconds"], 6.0);
        assert_eq!(all["sound"], true);
        assert_eq!(all["truncated"], false);
        let window = check(Some(0.63), Some(5.44)).unwrap();
        assert_eq!(window["framesDecoded"], 48);
        assert_eq!(window["from"], 0.63);
        assert_eq!(window["to"], 5.44);
        for report in [&all, &window] {
            let events = report["events"].as_array().unwrap();
            assert_eq!(events.len(), 3, "{report}");
            for (event, (kind, from, to)) in events.iter().zip([
                ("black", 1.0, 1.8),
                ("silence", 2.0, 3.5),
                ("freeze", 3.0, report["to"].as_f64().unwrap()),
            ]) {
                assert_eq!(event["kind"], kind, "{event}");
                assert!(
                    (event["from"].as_f64().unwrap() - from).abs() < 0.05,
                    "{event}"
                );
                assert!((event["to"].as_f64().unwrap() - to).abs() < 0.05, "{event}");
            }
        }
        assert_eq!(check(None, Some(0.9)).unwrap()["events"], json!([]));
        for (from, to) in [
            (-1.0, 1.0),
            (1.0, 1.0),
            (1.0, f64::NAN),
            (0.01, 0.02),
            (6.1, 7.0),
        ] {
            assert!(check(Some(from), Some(to)).is_err());
        }
        let bytes = fs::read(&file).unwrap();
        fs::write(&file, &bytes[..bytes.len() / 2]).unwrap();
        assert!(check(None, None).is_err());
        fs::write(&file, "#EXTM3U\n#EXTINF:1,\nfile:///not-a-video\n").unwrap();
        let error = check(None, None).unwrap_err();
        assert!(!error.contains("source") && !error.contains("not-a-video"));
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(check(None, None).unwrap_err(), STOPPED);
    }

    #[test]
    fn limits_the_window_and_events_separately_and_handles_no_audio() {
        let work = tempfile::tempdir().unwrap();
        let file = work.path().join("long.mp4");
        if !make(
            &file,
            &[
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=64x64:r=4:d=182",
                "-vf",
                "drawbox=enable='lt(mod(t,1),0.5)':color=black:t=fill",
            ],
        ) {
            return;
        }
        let cancel = AtomicBool::new(false);
        let result = scan(&file, None, None, &cancel).unwrap();
        assert_eq!(result["seconds"], 182.0);
        assert_eq!(result["to"], 180.0);
        assert_eq!(result["framesDecoded"], 720);
        assert_eq!(result["sound"], false);
        assert!(result["audioCodec"].is_null() && result["audioSeconds"].is_null());
        assert_eq!(result["truncated"], true);
        assert_eq!(result["events"].as_array().unwrap().len(), 32);
        let tail = scan(&file, Some(180.0), Some(200.0), &cancel).unwrap();
        assert_eq!(tail["to"], 182.0);
        assert_eq!(tail["framesDecoded"], 8);
        assert_eq!(tail["events"][0]["from"], 180.0);
        assert_eq!(tail["truncated"], false);
    }

    #[test]
    fn fractional_frame_rate_and_subwindows_stay_inside_the_exact_bounds() {
        let work = tempfile::tempdir().unwrap();
        let file = work.path().join("fractional.mp4");
        if !make(
            &file,
            &[
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=160x90:r=30000/1001:d=4",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=mono:d=3.35",
                "-c:v",
                "libx264",
                "-c:a",
                "aac",
            ],
        ) {
            return;
        }
        let cancel = AtomicBool::new(false);
        let (from, to) = (0.718638123, 3.353361456);
        let result = scan(&file, Some(from), Some(to), &cancel).unwrap();
        assert_eq!(result["fps"], 30000.0 / 1001.0);
        assert_eq!(result["framesDecoded"], 79);
        assert_eq!(result["from"], from);
        assert_eq!(result["to"], to);
        let events = result["events"].as_array().unwrap();
        assert_eq!(events.len(), 3, "{result}");
        for event in events {
            let at = event["from"].as_f64().unwrap();
            assert!((from..from + 1001.0 / 30000.0).contains(&at), "{event}");
            assert_eq!(
                event["to"],
                if event["kind"] == "silence" { 3.35 } else { to }
            );
        }
        // A picture-only tail needn't produce any audio frames.
        let tail = scan(&file, Some(3.5), None, &cancel).unwrap();
        assert_eq!(tail["framesDecoded"], 15);
        assert_eq!(tail["events"].as_array().unwrap().len(), 1);
        assert_eq!(tail["events"][0]["kind"], "black");
    }

    #[test]
    fn rejects_audio_only_and_stops_a_running_decoder() {
        let work = tempfile::tempdir().unwrap();
        let file = work.path().join("sound.m4a");
        if !make(&file, &["-f", "lavfi", "-i", "sine=d=5"]) {
            return;
        }
        let cancel = AtomicBool::new(false);
        assert!(scan(&file, None, None, &cancel).is_err());
        let mut command = tool("ffmpeg");
        command
            .args(["-nostdin", "-re", "-i"])
            .arg(file)
            .args(["-f", "null", "-"]);
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(100));
                cancel.store(true, Ordering::Relaxed);
            });
            assert_eq!(run(&mut command, &cancel, "failed").unwrap_err(), STOPPED);
        });
    }

    #[test]
    fn rejects_missing_or_incomplete_frames_and_ignores_short_flashes() {
        for log in [
            "",
            "frame:0 pts_time:0",
            "frame:0 pts_time:1\nframe:1 pts_time:1.99",
        ] {
            assert!(frames(log, 0.0, Some(2.0), 0.1).is_err());
        }
        let log = "lavfi.black_start=0\nlavfi.black_end=0.15\nlavfi.black_start=0.4";
        let events = intervals(log, "black", 12.0, 13.0, 0.25);
        assert_eq!(
            json!(events),
            json!([{"kind":"black","from":12.4,"to":13.0}])
        );
    }
}
