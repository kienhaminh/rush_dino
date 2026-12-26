//! Measurements on the decoded mono s16le preview. All times use the caller's timeline.
use std::ops::Range;

use serde_json::{json, Value};

const RATE: usize = 24_000;
const FRAME: usize = RATE / 100; // 10 ms
const SIDE: usize = 8 * FRAME;
const MIN_PAUSE: usize = 2 * SIDE;
const NEAR_CLIP: u16 = 32_393; // -0.1 dBFS
const MAX_PAUSES: usize = 100;

fn dbfs(amplitude: f64) -> f64 {
    // Use a finite floor for digital silence, distinct from missing samples.
    (200.0 * (amplitude / 32768.0).max(1e-6).log10()).round() / 10.0
}

fn seconds(from: f64, sample: usize) -> f64 {
    ((from + sample as f64 / RATE as f64) * 1000.0).round() / 1000.0
}

#[derive(Default)]
struct Level {
    energy: u64,
    difference_energy: u64,
    peak: u16,
    near_clip: usize,
}

fn measure(pcm: &[[u8; 2]]) -> Level {
    let mut level = Level::default();
    let mut previous = None;
    for &bytes in pcm {
        let sample = i16::from_le_bytes(bytes);
        let amplitude = sample.unsigned_abs();
        level.peak = level.peak.max(amplitude);
        level.near_clip += usize::from(amplitude >= NEAR_CLIP);
        let x = i64::from(sample);
        level.energy += (x * x) as u64;
        let difference = x - previous.unwrap_or(x);
        level.difference_energy += (difference * difference) as u64;
        previous = Some(x);
    }
    level
}

fn rms(energy: u64, samples: usize) -> f64 {
    dbfs((energy as f64 / samples.max(1) as f64).sqrt())
}

pub(super) fn inspect(pcm: &[u8], from: f64, joins: &[f64]) -> Value {
    let (pcm, _) = pcm.as_chunks::<2>();
    let samples = pcm.len();
    let frame_count = samples.div_ceil(FRAME);
    let mut peaks = vec![0; frame_count.min(120)];
    let mut energy = 0;
    let mut near_clip = 0;
    let mut profile = Vec::with_capacity(frame_count);
    for (index, chunk) in pcm.chunks(FRAME).enumerate() {
        let level = measure(chunk);
        let bin = index * peaks.len() / frame_count;
        peaks[bin] = peaks[bin].max(level.peak);
        energy += level.energy;
        near_clip += level.near_clip;
        // First-difference energy relative to the original approximates spectral brightness.
        let ratio = level.difference_energy as f64 / level.energy.max(1) as f64;
        profile.push([
            rms(level.energy, chunk.len()),
            10.0 * ratio.max(1e-4).log10(),
        ]);
    }

    // Relative to the loudest tenth of frames, limiting the influence of isolated peaks.
    let mut levels: Vec<_> = profile.iter().map(|frame| frame[0]).collect();
    let reference = if levels.is_empty() {
        -120.0
    } else {
        *levels
            .select_nth_unstable_by(frame_count * 9 / 10, f64::total_cmp)
            .1
    };
    let threshold = (reference - 26.0).round().clamp(-68.0, -42.0);
    let pauses = pauses(pcm, &profile, threshold);
    let silences: Vec<_> = pauses
        .iter()
        .take(MAX_PAUSES)
        .map(|range| json!({"from": seconds(from, range.start), "to": seconds(from, range.end)}))
        .collect();
    let joins: Vec<_> = joins
        .iter()
        .map(|&at| join(pcm, from, at, threshold, &pauses))
        .collect();
    let waveform: Vec<_> = peaks
        .iter()
        .map(|&p| dbfs(f64::from(p)).round() as i32)
        .collect();
    json!({
        "from": from, "to": seconds(from, samples),
        "rms_dbfs": rms(energy, samples), "peak_dbfs": dbfs(f64::from(peaks.into_iter().max().unwrap_or(0))),
        "near_clip_dbfs": -0.1, "near_clip_samples": near_clip,
        "waveform_peak_dbfs": waveform,
        "silence_dbfs": threshold, "silences": silences, "silences_omitted": pauses.len().saturating_sub(MAX_PAUSES),
        "similar_audio": similar_audio(&profile, &pauses, from, threshold),
        "join_window_ms": SIDE * 1000 / RATE, "joins": joins
    })
}

fn pauses(pcm: &[[u8; 2]], profile: &[[f64; 2]], threshold: f64) -> Vec<Range<usize>> {
    let limit = (32768.0 * 10_f64.powf(threshold / 20.0)) as u16;
    let quiet = |&&bytes: &&[u8; 2]| i16::from_le_bytes(bytes).unsigned_abs() <= limit;
    let mut pauses = Vec::new();
    let mut start: usize = 0;
    let active = profile
        .iter()
        .enumerate()
        .filter(|(_, f)| f[0] > threshold)
        .map(|(i, _)| i * FRAME);
    for end in active.chain([pcm.len()]) {
        // Count quiet samples in the two adjoining frames so an unaligned 160 ms
        // pause still qualifies. The last frame may be shorter than 10 ms.
        if end >= start + MIN_PAUSE - 2 * FRAME {
            let before = pcm[start.saturating_sub(FRAME)..start]
                .iter()
                .rev()
                .take_while(quiet)
                .count();
            let after = pcm[end..pcm.len().min(end + FRAME)]
                .iter()
                .take_while(quiet)
                .count();
            let range = start - before..end + after;
            if range.len() >= MIN_PAUSE {
                pauses.push(range);
            }
        }
        start = end + FRAME;
    }
    pauses
}

fn join(pcm: &[[u8; 2]], from: f64, at: f64, threshold: f64, pauses: &[Range<usize>]) -> Value {
    let samples = pcm.len();
    let offset = ((at - from) * RATE as f64).round();
    if !offset.is_finite() || offset < 0.0 || offset > samples as f64 {
        return json!({"at": at, "flags": ["outside_audio"]});
    }
    let point = offset as usize;
    let left = point.min(SIDE);
    let right = (samples - point).min(SIDE);
    let before = measure(&pcm[point - left..point]);
    let after = measure(&pcm[point..point + right]);
    let a = rms(before.energy, left);
    let b = rms(after.energy, right);
    let mut flags = Vec::new();
    if left < SIDE || right < SIDE {
        flags.push("partial_window");
    } else {
        if a.min(b) >= threshold + 6.0 {
            flags.push("energy_on_both_sides");
        }
        if (a - b).abs() >= 12.0 && a.max(b) >= threshold + 6.0 {
            flags.push("level_change");
        }
    }
    if before.near_clip + after.near_clip > 0 {
        flags.push("near_clip");
    }
    // Keep at least one full window of low energy on each side of a proposed boundary.
    let quiet = pauses
        .iter()
        .map(|range| point.clamp(range.start + SIDE, range.end - SIDE))
        .min_by_key(|&sample| sample.abs_diff(point))
        .filter(|&sample| sample.abs_diff(point) <= 3 * RATE / 4);
    json!({
        "at": at, "before_dbfs": (left > 0).then_some(a), "after_dbfs": (right > 0).then_some(b),
        "quiet_at": quiet.map(|sample| seconds(from, sample)), "flags": flags
    })
}

// Compare nearby onsets after pauses. Contour similarity alone cannot establish a transcript
// match. Require variation in both features to reject steady tones and silence.
fn similar_audio(
    profile: &[[f64; 2]],
    pauses: &[Range<usize>],
    from: f64,
    threshold: f64,
) -> Vec<Value> {
    const MIN_FRAMES: usize = 60;
    let mut spans = Vec::new();
    let mut start = 0;
    for pause in pauses {
        spans.push(start..pause.start / FRAME);
        start = pause.end.div_ceil(FRAME);
    }
    spans.push(start..profile.len());
    spans.retain(|span| span.len() >= MIN_FRAMES);
    if spans.len() < 2 {
        return Vec::new();
    }
    let smooth: Vec<_> = profile
        .windows(4)
        .map(|frames| {
            let level = frames.iter().map(|f| f[0].max(threshold)).sum::<f64>() / 4.0;
            let brightness = frames.iter().map(|f| f[1]).sum::<f64>() / 4.0;
            [level, brightness]
        })
        .collect();
    let mut matches = Vec::new();
    for (index, first) in spans.iter().enumerate() {
        for second in spans[index + 1..].iter().take(4) {
            if second.start - first.start > 3000 {
                break;
            }
            // Allow a small timing offset, without comparing over a following pause.
            let mut best = None;
            for shift in (-8_i32..=8).step_by(2) {
                let a = first.start + shift.max(0) as usize;
                let b = second.start + (-shift).max(0) as usize;
                let n = (first.end - a).min(second.end - b).min(120);
                if n < MIN_FRAMES {
                    continue;
                }
                let x = &smooth[a..a + n - 3];
                let y = &smooth[b..b + n - 3];
                let score = (correlation(x, y, 0, 3.0) + correlation(x, y, 1, 2.0)) / 2.0;
                if score >= 0.76 && best.is_none_or(|(s, _, _, _)| score > s) {
                    best = Some((score, a, b, n));
                }
            }
            if let Some(pair) = best {
                matches.push(pair);
            }
        }
    }
    matches.sort_by(|a, b| b.0.total_cmp(&a.0));
    matches
        .into_iter()
        .take(6)
        .map(|(score, a, b, n)| {
            json!({
                "first": seconds(from, a * FRAME), "second": seconds(from, b * FRAME),
                "seconds": n as f64 / 100.0, "similarity": (score * 100.0).round() / 100.0
            })
        })
        .collect()
}

fn correlation(x: &[[f64; 2]], y: &[[f64; 2]], feature: usize, min_std: f64) -> f64 {
    let n = x.len() as f64;
    let mean = |frames: &[[f64; 2]]| frames.iter().map(|f| f[feature]).sum::<f64>() / n;
    let (mx, my) = (mean(x), mean(y));
    let (mut xx, mut yy, mut xy) = (0.0, 0.0, 0.0);
    for (a, b) in x.iter().zip(y) {
        let (u, v) = (a[feature] - mx, b[feature] - my);
        xx += u * u;
        yy += v * v;
        xy += u * v;
    }
    if xx.min(yy) < n * min_std.powi(2) {
        return 0.0;
    }
    xy / (xx * yy).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn constant(ms: usize, sample: i16) -> Vec<u8> {
        sample.to_le_bytes().repeat(ms * RATE / 1000)
    }

    #[test]
    fn counts_both_polarities_and_ignores_incomplete_samples() {
        let mut pcm = [i16::MIN, i16::MAX, 32_392, -32_393]
            .map(i16::to_le_bytes)
            .concat();
        pcm.push(0);
        let result = inspect(&pcm, 0.0, &[0.0]);
        assert_eq!(result["near_clip_samples"], 3);
        assert_eq!(result["peak_dbfs"], 0.0);
        assert_eq!(result["waveform_peak_dbfs"], json!([0]));
        assert_eq!(
            result["joins"][0]["flags"],
            json!(["partial_window", "near_clip"])
        );
        assert!(result["joins"][0]["before_dbfs"].is_null());
    }

    #[test]
    fn reports_absolute_pauses_including_partial_frames_and_omits_short_gaps() {
        let pcm = [
            constant(160, 0),
            constant(123, 8000),
            constant(160, 0),
            constant(100, 8000),
            constant(159, 0),
            constant(100, 8000),
            constant(165, 0),
        ]
        .concat();
        let result = inspect(&pcm, 41.0, &[]);
        assert_eq!(
            result["silences"],
            json!([
                {"from":41.0,"to":41.16}, {"from":41.283,"to":41.443}, {"from":41.802,"to":41.967}
            ])
        );
        assert_eq!(result["to"], 41.967);
    }

    #[test]
    fn separates_a_quiet_recording_from_its_noise_floor() {
        let pcm = [constant(450, 180), constant(200, 4), constant(450, 180)].concat();
        let result = inspect(&pcm, 0.0, &[]);
        assert_eq!(result["silences"], json!([{"from":0.45,"to":0.65}]));
        assert_eq!(result["peak_dbfs"], -45.2);
        assert_eq!(result["rms_dbfs"], -46.1);
    }

    #[test]
    fn joins_use_each_side_of_the_requested_sample_and_suggest_only_nearby_pauses() {
        let pcm = [constant(1000, 16384), constant(320, 0), constant(200, 8192)].concat();
        let result = inspect(&pcm, 5.0, &[4.9, 5.2, 6.0, 6.16, 6.52]);
        let joins = &result["joins"];
        assert_eq!(joins[0]["flags"], json!(["outside_audio"]));
        assert_eq!(joins[1]["flags"], json!(["energy_on_both_sides"]));
        assert!(joins[1]["quiet_at"].is_null());
        assert_eq!(joins[2]["before_dbfs"], -6.0);
        assert_eq!(joins[2]["after_dbfs"], -120.0);
        assert_eq!(joins[2]["flags"], json!(["level_change"]));
        assert_eq!(joins[2]["quiet_at"], 6.08);
        assert_eq!(joins[3]["quiet_at"], 6.16);
        assert!(joins[4]["after_dbfs"].is_null());
    }

    #[test]
    fn similar_contours_survive_gain_changes_but_steady_signals_do_not_match() {
        let phrase = |gain: i16| {
            let mut pcm = Vec::new();
            for (n, period) in [(1, 20), (6, 80), (4, 8), (2, 24), (7, 6), (1, 60)] {
                for i in 0..RATE / 8 {
                    let sign = if i % period < period / 2 { 1 } else { -1 };
                    pcm.extend_from_slice(&(gain * n * sign).to_le_bytes());
                }
            }
            pcm
        };
        let pcm = [phrase(2000), constant(250, 0), phrase(1000)].concat();
        let result = inspect(&pcm, 10.0, &[]);
        let pair = &result["similar_audio"][0];
        assert_eq!(pair["first"], 10.0);
        assert_eq!(pair["second"], 11.0);
        assert_eq!(pair["similarity"], 1.0);
        let steady = [constant(800, 7000), constant(300, 0), constant(800, 7000)].concat();
        assert_eq!(inspect(&steady, 0.0, &[])["similar_audio"], json!([]));
    }

    #[test]
    fn bounds_output_without_dropping_requested_joins_or_hiding_omissions() {
        let pcm = [constant(200, 0), constant(200, 8192)].concat().repeat(110);
        let result = inspect(&pcm, 0.0, &[40.2; 12]);
        assert!(result.to_string().len() < 6_000);
        assert_eq!(result["joins"].as_array().unwrap().len(), 12);
        assert_eq!(result["joins"][11]["quiet_at"], 40.12);
        assert_eq!(result["silences_omitted"], 10);
        assert_eq!(result["waveform_peak_dbfs"].as_array().unwrap().len(), 120);
    }
}
