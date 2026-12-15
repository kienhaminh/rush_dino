use crate::types::{id, Cue, FPS};

pub(crate) fn timestamp(frame: u64) -> String {
    let ms = (frame as u128 * 1000 / 30) as u64;
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1000) % 60,
        ms % 1000
    )
}
fn parse_time(s: &str) -> Result<u64, String> {
    let s = s.trim().replace(',', ".");
    let parts: Vec<_> = s.split(':').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return Err("invalid caption timestamp".into());
    }
    let sec: f64 = parts[parts.len() - 1]
        .parse()
        .map_err(|_| "invalid caption seconds")?;
    let min: u64 = parts[parts.len() - 2]
        .parse()
        .map_err(|_| "invalid caption minutes")?;
    let hour: u64 = if parts.len() == 3 {
        parts[0].parse().map_err(|_| "invalid caption hours")?
    } else {
        0
    };
    if !sec.is_finite() || !(0.0..60.0).contains(&sec) || min >= 60 {
        return Err("invalid caption timestamp".into());
    }
    let frames = ((hour as f64 * 3600.0 + min as f64 * 60.0 + sec) * FPS).round();
    if frames > u64::MAX as f64 {
        return Err("caption timestamp overflow".into());
    }
    Ok(frames as u64)
}
pub(crate) fn parse_captions(content: &str) -> Result<Vec<Cue>, String> {
    let normalized = content
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut cues = Vec::new();
    for block in normalized.split("\n\n") {
        let mut lines = block.lines().filter(|l| !l.trim().is_empty());
        let Some(first) = lines.next() else { continue };
        if first.trim().starts_with("WEBVTT") || first.trim().starts_with("NOTE") {
            continue;
        }
        let timing = if first.contains("-->") {
            first
        } else {
            lines.next().ok_or("missing caption timing")?
        };
        let (a, b) = timing.split_once("-->").ok_or("missing caption timing")?;
        let end = b.split_whitespace().next().ok_or("missing caption end")?;
        let start = parse_time(a)?;
        let end = parse_time(end)?;
        let text = lines.collect::<Vec<_>>().join("\n");
        if start >= end || text.is_empty() {
            return Err("empty caption or interval".into());
        }
        cues.push(Cue {
            id: id(),
            start,
            end,
            text,
            locked: false,
        });
    }
    if cues.is_empty() {
        return Err("no captions found".into());
    }
    Ok(cues)
}
