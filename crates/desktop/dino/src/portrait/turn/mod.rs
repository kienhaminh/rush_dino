//! A single look around. Geometry is in the 314-unit model sheet; an
//! additional 17 units of air accommodate the moving silhouette.
mod contours;
mod face;
mod features;
mod model;
mod motion;
mod plumes;
mod shells;
mod svg;

use super::{Appearance, artwork};
use crate::Species;
pub use model::Pose;
pub use motion::SECONDS;
use svg::Art;
use tiny_skia::{PixmapMut, Transform};

/// Shape the tempo without changing the beginning, end or total travel.
/// All parts (including delayed crest motion and gaze) run on that clock.
pub fn performance(species: Species, seconds: f64) -> Pose {
    use Species::*;
    let (lead, settle, roll, spring, direction) = match species {
        Rex => return motion::performance(seconds),
        Stegosaurus => (-0.13, 0.17, 1.25, 0.68, -1.),
        Ankylosaurus => (-0.22, 0.05, 0.51, 0.59, 1.),
        Brachiosaurus => (0.08, -0.18, 1.16, 1.42, -1.),
        Triceratops => (-0.23, -0.05, 0.66, 0.82, 1.),
        Carnotaurus => (0.14, 0.16, 1.22, 1.48, 1.),
        Raptor => (0.23, -0.11, 1.31, 0.85, -1.),
        Parasaurolophus => (-0.07, 0.14, 1.38, 0.76, 1.),
        Spinosaurus => (0.17, 0.09, 0.73, 1.14, -1.),
        Dilophosaurus => (0.13, -0.14, 1.48, 0.91, 1.),
        Pachycephalosaurus => (-0.15, 0.11, 0.68, 1.33, -1.),
        Styracosaurus => (-0.2, -0.08, 0.91, 0.68, -1.),
        Oviraptor => (0.09, 0.17, 1.33, 1.21, 1.),
        Amargasaurus => (-0.18, -0.12, 0.62, 0.88, 1.),
        Therizinosaurus => (0.22, -0.09, 1.12, 1.19, 1.),
        Corythosaurus => (0.01, -0.22, 1.27, 0.88, -1.),
    };
    let phase = std::f64::consts::TAU * seconds.rem_euclid(SECONDS) / SECONDS;
    let local = seconds + lead * phase.sin() + settle * (phase * 2.).sin();
    let mut p = motion::performance(local);
    // The clock changes between species. Keep blinks at a readable
    // duration even when a quick turn compresses the anticipation.
    let mut blink = 0.;
    for (at, duration) in [(1.34, 0.25), (6.45, 0.23), (9.27, 0.24)] {
        let u = (local.rem_euclid(SECONDS) - at) / duration;
        blink += svg::ease(u, -0.46, -0.03) * (1. - svg::ease(u, 0.04, 0.6));
    }
    p.blink = blink;
    p.yaw *= direction;
    p.gaze *= direction;
    p.roll *= direction * roll;
    p.lift *= spring;
    p.nod *= spring;
    p
}

/// Standalone vector export for model sheets and turn reviews.
pub fn render(species: Species, pose: Pose) -> String {
    vector(Appearance::new(species), pose)
}

fn vector(appearance: Appearance, pose: Pose) -> String {
    let tint = appearance.skin.map(|target| artwork::Tint {
        source: artwork::BASE[appearance.species as usize],
        target,
    });
    let mut art = Art::new(tint);
    if appearance.species == Species::Rex {
        model::draw(&mut art, pose);
    } else {
        face::draw(&mut art, appearance, pose);
    }
    art.end()
}

/// Rasterize a model study for the offline reel.
pub fn draw(appearance: Appearance, seconds: f32, pixels: &mut [u8], side: u32) {
    let mut canvas = PixmapMut::from_bytes(pixels, side, side).expect("square RGBA canvas");
    let pose = performance(appearance.species, f64::from(seconds));
    let svg = vector(appearance, pose);
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).expect("valid turnaround");
    let scale = canvas.width() as f32 / tree.size().width();
    resvg::render(&tree, Transform::from_scale(scale, scale), &mut canvas);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_species_completes_a_continuous_full_turn() {
        for species in Species::ALL {
            let mut last = performance(species, 0.).yaw;
            let mut travel = 0.;
            for frame in 1..=600 {
                let current = performance(species, f64::from(frame) / 60.).yaw;
                let step = (current - last + 180.).rem_euclid(360.) - 180.;
                assert!(step.abs() < 2., "{species:?} skipped at frame {frame}");
                travel += step;
                last = current;
            }
            assert!((travel.abs() - 360.).abs() < 1e-6, "{species:?}");
            assert!(
                render(species, performance(species, 0.))
                    == render(species, performance(species, SECONDS))
            );
        }
    }

    #[test]
    fn study_frames_preserve_color_and_bounds() {
        let render = |appearance, seconds| {
            let mut pixels = vec![0; 80 * 80 * 4];
            draw(appearance, seconds, &mut pixels, 80);
            pixels
        };
        for species in Species::ALL {
            let base = Appearance::new(species);
            let custom = Appearance {
                skin: Some(0x38ab84),
                ..base
            };
            let mut views = std::collections::HashSet::new();
            for i in 0..24 {
                let seconds = i as f32 * 0.4;
                let rgba = render(base, seconds);
                let pixels = rgba.as_chunks::<4>().0;
                assert!(
                    pixels.iter().filter(|p| p[3] > 128).count() > 1250,
                    "{species:?} missing at {i}"
                );
                assert!(
                    pixels.iter().enumerate().all(|(k, p)| p[3] < 64
                        || (1..79).contains(&(k / 80)) && (1..79).contains(&(k % 80))),
                    "{species:?} clipped at {i}"
                );
                if i % 4 == 0 {
                    assert!(
                        rgba != render(custom, seconds),
                        "{species:?} lost its tint at {i}"
                    );
                }
                views.insert(rgba);
            }
            assert!(views.len() >= 22, "{species:?} stalled");
        }
    }
}
