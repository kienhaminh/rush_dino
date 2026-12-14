//! Species-specific accents layered over the shared presence and gaze.
use std::time::Duration;

use super::{AvatarPose, Motion};
use crate::views::chat::avatar::BotAvatarShape as Species;
use std::f32::consts::TAU;

/// An accent in tilt (tenths of a degree), pitch and vertical pixels.
fn gesture(species: Species, t: f32) -> (f32, f32, f32) {
    let (s, c) = (TAU * t).sin_cos();
    let double = (2.0 * TAU * t).sin();
    match species {
        Species::Rex => (13.0 * s + 5.0 * double, -1.2 * c, -0.25 * (1.0 - c)),
        Species::Stegosaurus => (23.0 * s, 0.5 * double, -0.18 * (1.0 - c)),
        Species::Ankylosaurus => (5.0 * s, 2.8 * (1.0 - c), 0.48 * (1.0 - c)),
        Species::Brachiosaurus => (17.0 * s, -2.0 * s, -0.15 * (1.0 - c)),
        Species::Triceratops => (9.0 * s, 3.0 * (1.0 - c) - 0.8 * s, 0.33 * (1.0 - c)),
        Species::Carnotaurus => (8.0 * s, 1.7 * double, -0.35 * (1.0 - (2.0 * TAU * t).cos())),
        Species::Raptor => (24.0 * glance(t), -1.2 * glance(t), 0.0),
        Species::Parasaurolophus => (20.0 * s + 5.0 * double, -1.1 * s, -0.18 * (1.0 - c)),
        Species::Spinosaurus => (16.0 * s, -1.8 * c, -0.28 * (1.0 - c)),
        Species::Dilophosaurus => (18.0 * s + 4.0 * double, 1.0 * c, 0.16 * s),
        Species::Pachycephalosaurus => (6.0 * s, 2.2 * (1.0 - c), 0.30 * (1.0 - c)),
        Species::Styracosaurus => (12.0 * s - 4.0 * double, -1.5 * s, 0.22 * (1.0 - c)),
        Species::Oviraptor => (15.0 * glance(t), 1.0 * s, -0.16 * (1.0 - c)),
        Species::Amargasaurus => (19.0 * s, -1.6 * s - 0.5 * c, -0.20 * (1.0 - c)),
        Species::Therizinosaurus => (10.0 * s + 6.0 * double, 1.3 * c, 0.18 * s),
        Species::Corythosaurus => (17.0 * s - 5.0 * double, -0.8 * c, -0.25 * (1.0 - c)),
    }
}

// Quick look, a held head cock, then a look the other way and return.
fn glance(t: f32) -> f32 {
    fn ease(t: f32, start: f32, end: f32) -> f32 {
        let x = ((t - start) / (end - start)).clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    }
    ease(t, 0.08, 0.20) - 2.0 * ease(t, 0.38, 0.52) + ease(t, 0.72, 0.86)
}

pub(super) fn apply(
    species: Species,
    motion: Motion,
    elapsed: Duration,
    seed: u32,
    pose: &mut AvatarPose,
    y: &mut f32,
) {
    let base = match species {
        Species::Brachiosaurus => 7000,
        Species::Ankylosaurus => 6200,
        Species::Raptor => 3600,
        Species::Carnotaurus => 4100,
        Species::Spinosaurus => 6000,
        Species::Pachycephalosaurus => 5800,
        Species::Amargasaurus => 6800,
        Species::Oviraptor => 4400,
        _ => 5100,
    };
    let period = base + seed.rotate_left(13) % 700;
    let millis = (elapsed.as_millis() + u128::from(seed % period)) % u128::from(period);
    let t = millis as f32 / period as f32;
    let strength = match motion {
        Motion::Rest => 0.7,
        Motion::Still => 0.23,
        Motion::Glance => 0.65,
        _ => 1.0,
    };
    if species == Species::Raptor {
        pose.yaw += 3.0 * glance(t) * strength;
    }
    let (a, b, c) = gesture(species, t);
    let (tilt, pitch, drop) = (a * strength, b * strength, c * strength);
    pose.tilt_tenths += tilt;
    pose.pitch += pitch;
    pose.body_dx_tenths += 160.0 * (tilt / 10.0).to_radians().sin();
    *y += drop;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raptor_glances_and_holds_before_turning_back() {
        assert_eq!(glance(0.0), 0.0);
        assert_eq!(glance(0.24), 1.0);
        assert_eq!(glance(0.35), 1.0);
        assert_eq!(glance(0.58), -1.0);
        assert_eq!(glance(0.68), -1.0);
        assert_eq!(glance(1.0), 0.0);
    }

    #[test]
    fn individual_bots_keep_a_seeded_variation() {
        let at = |seed| {
            let mut pose = AvatarPose::default();
            let mut y = 0.0;
            apply(
                Species::Stegosaurus,
                Motion::Rest,
                Duration::from_millis(700),
                seed,
                &mut pose,
                &mut y,
            );
            (pose, y)
        };
        assert_ne!(at(71), at(1700));
    }

    #[test]
    fn species_have_distinct_smooth_gestures() {
        for motion in [Motion::Rest, Motion::Glance, Motion::Sway, Motion::Still] {
            let sample = |species, ms| {
                let mut p = AvatarPose::default();
                let mut y = 0.0;
                apply(
                    species,
                    motion,
                    Duration::from_millis(ms),
                    71,
                    &mut p,
                    &mut y,
                );
                (p.tilt_tenths, p.pitch, y)
            };
            let signatures: Vec<_> = Species::ALL
                .iter()
                .map(|&s| [sample(s, 300), sample(s, 700), sample(s, 1100)])
                .collect();
            for i in 0..signatures.len() {
                for j in 0..i {
                    assert_ne!(signatures[i], signatures[j], "{motion:?}");
                }
            }
            for species in Species::ALL {
                let mut prev = sample(species, 0);
                for ms in (16..=8000).step_by(16) {
                    let next = sample(species, ms);
                    assert!((next.0 - prev.0).abs() < 8.0, "{species:?} {motion:?} {ms}");
                    assert!((next.1 - prev.1).abs() < 1.0);
                    assert!((next.2 - prev.2).abs() < 0.5);
                    prev = next;
                }
            }
        }
    }
}
