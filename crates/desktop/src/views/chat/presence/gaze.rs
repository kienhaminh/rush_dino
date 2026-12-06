//! Fixations are in tenths of a face unit. Each move ends in a hold before the next one.

use std::time::Duration;

use super::{BotPresence, Motion};

struct Track {
    period_ms: u32,
    // Start time, travel time, landing position (x, y).
    moves: &'static [(u32, u32, i16, i16)],
}

const REST: Track = Track {
    period_ms: 4600,
    moves: &[(0, 540, 0, 0), (920, 600, -27, 6), (2590, 680, 21, -5)],
};
const READ: Track = Track {
    period_ms: 3000,
    moves: &[
        (0, 280, -31, -9),
        (380, 715, 32, -9),
        (1250, 270, -30, 9),
        (1660, 710, 31, 9),
        (2510, 355, 0, 0),
    ],
};
const WORK: Track = Track {
    period_ms: 3100,
    moves: &[
        (0, 460, -29, 6),
        (650, 480, 8, 12),
        (1200, 530, 31, -3),
        (2150, 560, -8, -9),
    ],
};
const WAIT: Track = Track {
    period_ms: 3600,
    moves: &[(0, 360, 0, 2), (920, 460, 25, -12), (2330, 460, -10, 4)],
};
const BLOCKED: Track = Track {
    period_ms: 3800,
    moves: &[
        (0, 390, -20, 15),
        (1190, 470, 17, 12),
        (2220, 380, 3, -4),
        (2910, 420, 0, 10),
    ],
};
const DONE: Track = Track {
    period_ms: 3200,
    moves: &[(0, 400, 0, 0), (740, 390, 21, -12), (1950, 450, -17, -4)],
};

// A minimum-jerk reach arrives with zero velocity and acceleration, so a
// stationary fixation joins the moving part of the curve without a kick.
fn reach(t: f32) -> f32 {
    t * t * t * (10.0 + t * (-15.0 + 6.0 * t))
}

// Travel through a landing when both neighbouring segments move the same way.
// The smaller slope keeps the interpolated pose inside the two target poses.
fn tangent(incoming: f32, outgoing: f32) -> f32 {
    if incoming * outgoing > 0.0 {
        incoming.signum() * incoming.abs().min(outgoing.abs())
    } else {
        0.0
    }
}

impl Track {
    fn position(&self, t: f32) -> (f32, f32, f32) {
        let i = self.moves.partition_point(|m| m.0 as f32 <= t) - 1;
        let (start, travel, x, y) = self.moves[i];
        let (_, _, prev_x, prev_y) = self.moves[(i + self.moves.len() - 1) % self.moves.len()];
        let next = self.moves.get(i + 1).map_or(self.period_ms, |m| m.0);
        if t >= (start + travel) as f32 {
            return (f32::from(x), f32::from(y), next as f32 - t);
        }
        let progress = reach((t - start as f32) / travel as f32);
        let lerp = |a: i16, b: i16| f32::from(a) + f32::from(b - a) * progress;
        (lerp(prev_x, x), lerp(prev_y, y), 0.0)
    }

    // Periodic quintic Hermite interpolation. Neighbouring segments share a
    // tangent and zero acceleration, including where the last meets the first.
    fn posture(&self, t: f32, lag: f32) -> (f32, f32) {
        let period = self.period_ms as f32;
        let time_since = |a: f32, b: f32| (b - a).rem_euclid(period);
        let t = time_since(lag, t);
        let len = self.moves.len();
        let next = self.moves.partition_point(|m| (m.0 + m.1) as f32 <= t);
        let landing = |i: usize| {
            let (start, travel, x, y) = self.moves[i % len];
            ((start + travel) as f32, f32::from(x), f32::from(y))
        };
        let (t0, x0, y0) = landing(next + len - 2);
        let (t1, x1, y1) = landing(next + len - 1);
        let (t2, x2, y2) = landing(next);
        let (t3, x3, y3) = landing(next + 1);
        let span = time_since(t1, t2);
        let u = time_since(t1, t) / span;
        let v = 1.0 - u;
        let blend = reach(u);
        let from_weight = u * v.powi(3) * (1.0 + 3.0 * u);
        let to_weight = -v * u.powi(3) * (1.0 + 3.0 * v);
        let sample_axis = |before: f32, from: f32, to: f32, after: f32| {
            let slope = (to - from) / span;
            let enter = tangent((from - before) / time_since(t0, t1), slope);
            let leave = tangent(slope, (after - to) / time_since(t2, t3));
            from + (to - from) * blend + span * (enter * from_weight + leave * to_weight)
        };
        (sample_axis(x0, x1, x2, x3), sample_axis(y0, y1, y2, y3))
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct Lean {
    pub tilt_tenths: f32,
    pub drop_px: f32,
}

pub(super) struct Gaze {
    pub x: f32,
    pub y: f32,
    pub closure: f32, // 0 (open) to 100 (closed)
    pub lean: Option<Lean>,
    /// Zero while moving. During a hold the view can sleep until the next movement.
    pub hold: Duration,
}

pub(super) fn sample(presence: BotPresence, motion: Motion, elapsed: Duration, seed: u32) -> Gaze {
    let track = match presence {
        BotPresence::Working if motion == Motion::Glance => &READ,
        BotPresence::Working => &WORK,
        BotPresence::Waiting => &WAIT,
        BotPresence::Blocked => &BLOCKED,
        BotPresence::Done => &DONE,
        BotPresence::Idle => &REST,
        BotPresence::Thinking => unreachable!("thinking dots have no eyes"),
    };
    let period = track.period_ms;
    let period_us = u128::from(period) * 1000;
    let phase_us = (elapsed.as_micros() + u128::from(seed % period) * 1000) % period_us;
    let t = phase_us as f32 / 1000.0;
    let (x, y, mut hold) = track.position(t);
    // The seeded clock staggers bots while posture follows the gaze without holding still.
    let lean = match motion {
        Motion::Rest | Motion::Sway => {
            let (lag, tilt, dip) = if motion == Motion::Rest {
                (200.0, 2.3, 0.055)
            } else {
                (120.0, 3.0, 0.17)
            };
            let (side, height) = track.posture(t, lag);
            hold = 0.0;
            Some(Lean {
                tilt_tenths: side * tilt,
                drop_px: height * dip,
            })
        }
        _ => None,
    };

    // Close quickly, hold for a beat, then open more slowly. Offset the blink from the scan.
    let blink_t = (t + (seed.rotate_left(13) % period) as f32) % period as f32;
    let closure = if blink_t < 100.0 {
        reach(blink_t / 100.0)
    } else if blink_t < 125.0 {
        1.0
    } else if blink_t < 295.0 {
        1.0 - reach((blink_t - 125.0) / 170.0)
    } else {
        0.0
    };
    let blink_hold = if blink_t < 295.0 {
        0.0
    } else {
        period as f32 - blink_t
    };
    Gaze {
        x,
        y,
        lean,
        closure: 100.0 * closure,
        hold: Duration::from_secs_f32(hold.min(blink_hold) / 1000.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_faces_fixate_blink_and_hold_with_a_continuous_loop() {
        for (presence, motion) in [
            (BotPresence::Idle, Motion::Rest),
            (BotPresence::Working, Motion::Glance),
            (BotPresence::Working, Motion::Sway),
            (BotPresence::Waiting, Motion::Still),
            (BotPresence::Blocked, Motion::Still),
            (BotPresence::Done, Motion::Celebrate),
        ] {
            let mut last = sample(presence, motion, Duration::ZERO, 1121);
            let (mut left, mut right, mut shut, mut longest_hold) =
                (0.0_f32, 0.0_f32, 0.0_f32, Duration::ZERO);
            for ms in (16..=9200).step_by(16) {
                let at = Duration::from_millis(ms);
                let g = sample(presence, motion, at, 1121);
                assert!((g.x - last.x).abs() <= 9.0 && (g.y - last.y).abs() <= 9.0);
                assert!((g.closure - last.closure).abs() < 40.0);
                if g.hold > Duration::from_millis(16) {
                    let still = sample(presence, motion, at + g.hold / 2, 1121);
                    assert_eq!((still.x, still.y, still.closure), (g.x, g.y, g.closure));
                    assert_eq!(still.lean, g.lean);
                }
                left = left.min(g.x);
                right = right.max(g.x);
                shut = shut.max(g.closure);
                longest_hold = longest_hold.max(g.hold);
                last = g;
            }
            assert!(
                right - left >= 35.0
                    && shut >= 99.9
                    && (matches!(motion, Motion::Rest | Motion::Sway)
                        || longest_hold > Duration::from_millis(120)),
                "{presence:?}/{motion:?}: {left}..{right}, max closure {shut}, longest hold {longest_hold:?}"
            );
        }
    }

    #[test]
    fn posture_drifts_through_eye_fixations_and_wraps_smoothly() {
        for (presence, motion, period) in [
            (BotPresence::Idle, Motion::Rest, 4600),
            (BotPresence::Working, Motion::Sway, 3100),
        ] {
            let at = |ms| sample(presence, motion, Duration::from_millis(ms), 0);
            let before = at(period - 1);
            let after = at(period + 1);
            assert!(
                (before.lean.unwrap().tilt_tenths - after.lean.unwrap().tilt_tenths).abs() < 0.3
            );
            let mut drift_during_fixation = false;
            for ms in (0..period - 100).step_by(100) {
                let a = at(ms);
                let b = at(ms + 100);
                assert_eq!(a.hold, Duration::ZERO);
                if (a.x, a.y) == (b.x, b.y)
                    && (a.lean.unwrap().tilt_tenths - b.lean.unwrap().tilt_tenths).abs() > 0.1
                {
                    drift_during_fixation = true;
                }
            }
            assert!(
                drift_during_fixation,
                "{presence:?} should drift during a fixation"
            );
        }
    }

    #[test]
    fn working_posture_follows_held_gaze_with_full_lean_and_dip() {
        let at = |ms| {
            sample(
                BotPresence::Working,
                Motion::Sway,
                Duration::from_millis(ms),
                0,
            )
        };
        let left = at(580);
        assert!(left.x < -25.0 && left.lean.unwrap().tilt_tenths < -80.0);
        let right = at(1850);
        assert!(right.x > 25.0 && right.lean.unwrap().tilt_tenths > 90.0);
        assert!(at(1250).lean.unwrap().drop_px > 2.0);
    }

    #[test]
    fn leaning_passes_an_intermediate_gaze_target_without_stopping() {
        // At the second work landing, the gaze is already on its middle target;
        // horizontal weight continues toward the right, while height reverses.
        let landing = 650.0 + 480.0;
        let a = WORK.posture(landing - 1.0, 0.0);
        let b = WORK.posture(landing, 0.0);
        let c = WORK.posture(landing + 1.0, 0.0);
        assert_eq!(b, (8.0, 12.0));
        assert!(b.0 - a.0 > 0.02 && c.0 - b.0 > 0.02);
        assert!(((b.0 - a.0) - (c.0 - b.0)).abs() < 0.001);
        assert!(a.1 <= b.1 + 1e-5 && c.1 <= b.1 + 1e-5);
    }

    #[test]
    fn bot_identity_staggers_gaze_during_the_same_assignment() {
        let signature = |id: &str| {
            let seed = crate::views::chat::avatar::hash_seed(id);
            (0..30)
                .map(|i| {
                    let g = sample(
                        BotPresence::Working,
                        Motion::Sway,
                        Duration::from_millis(i * 100),
                        seed,
                    );
                    (g.x, g.y, g.closure)
                })
                .collect::<Vec<_>>()
        };
        assert_ne!(signature("linh-writer"), signature("build-engineer"));
    }
}
