//! Shared head proportions and species silhouettes. The crest trails the turn,
//! the face slides over the skull and the muzzle leads the jaw.

use crate::paint::{glow, rgb};
use crate::{
    ExpressionMix, Pose, Species, face,
    render::{Canvas, path},
};
use tiny_skia_path::Transform;

pub(crate) const INK: u32 = 0x262040;
const IVORY: u32 = 0xfff5d1;

pub(crate) fn mix(a: u32, b: u32, t: f32) -> u32 {
    let a = a.to_be_bytes();
    let b = b.to_be_bytes();
    u32::from_be_bytes(std::array::from_fn(|i| {
        (a[i] as f32 * (1. - t) + b[i] as f32 * t).round() as u8
    }))
}

pub(crate) struct Palette {
    pub skin: u32,
    pub dark: u32,
    pub light: u32,
    pub shade: u32,
}

impl Palette {
    fn new(skin: u32) -> Self {
        Self {
            skin,
            dark: mix(skin, 0x211347, 0.44),
            light: mix(skin, 0xfffbd9, 0.21),
            shade: mix(skin, 0x391b70, 0.19),
        }
    }
}

pub(crate) struct Acting {
    pub turn: f32,
    pub nod: f32,
    pub gaze: [f32; 2],
    pub breath: f32,
    pub blink: f32,
    pub wink: f32,
}

pub(crate) fn draw(
    g: &mut Canvas,
    species: Species,
    expression: ExpressionMix,
    skin: u32,
    pose: Pose,
) {
    let decode = |v: u16| f32::from(v) / 4096.;
    let [amount, phase] = pose.props.thought.map(decode);
    let read = pose.props.book.map(decode);
    let write = pose.props.pencil.map(decode);
    let working = (read[0] + write[0]).min(1.);
    // Ease the whole portrait down and left to leave space for the cloud.
    let (dx, dy, shrink) = if matches!(
        species,
        Species::Triceratops
            | Species::Carnotaurus
            | Species::Stegosaurus
            | Species::Rex
            | Species::Raptor
            | Species::Parasaurolophus
    ) {
        (0., 25.7, 0.26)
    } else {
        (2.6, 21.5, 0.22)
    };
    // Keep the portrait dominant. Leave a narrow ledge below the chin and
    // shift only slightly to the left when following the pencil.
    let scale = 1. - shrink * amount - 0.10 * working;
    let chin_lift = match species {
        Species::Rex
        | Species::Oviraptor
        | Species::Parasaurolophus
        | Species::Carnotaurus
        | Species::Triceratops
        | Species::Stegosaurus
        | Species::Corythosaurus => 1.6,
        _ => 0.,
    };
    g.group(
        Transform::from_translate(
            dx * amount + 5. * working - 3. * write[0],
            dy * amount + working - chin_lift * read[0],
        )
        .pre_scale(scale, scale),
        |g| portrait(g, species, expression, skin, pose),
    );
    if amount > 0.01 {
        crate::thought::draw(g, species, amount, phase);
    }
    if working > 0. {
        crate::work::draw(g, read, write);
    }
}

fn portrait(g: &mut Canvas, species: Species, expression: ExpressionMix, skin: u32, pose: Pose) {
    use Species::*;
    let p = Palette::new(skin);
    let [pitch, yaw, roll] = pose.angles.map(|a| f32::from(a) / 128.);
    let a = Acting {
        turn: 0.65 + 0.74 * ((yaw + 5.6) / 11.5).tanh(),
        nod: pitch.clamp(-9., 9.) / 6.,
        breath: f32::from(pose.breath) / 1024.,
        blink: f32::from(pose.blink) / 1024.,
        wink: f32::from(pose.wink) / 1024.,
        gaze: pose.eyes.map(|v| f32::from(v) / 1024.),
    };
    let (w, h, lift) = match species {
        Rex => (0.951, 0.958, 0.),
        Stegosaurus => (0.857, 0.84, 5.2),
        Ankylosaurus => (0.848, 0.83, 5.4),
        Brachiosaurus => (0.839, 0.755, -11.),
        Triceratops => (0.792, 0.80, 6.8),
        Carnotaurus => (0.905, 0.873, 2.),
        Raptor => (0.895, 0.806, 4.7),
        Parasaurolophus => (0.84, 0.837, 5.),
        Spinosaurus => (0.87, 0.84, 4.5),
        Dilophosaurus => (0.85, 0.80, 6.),
        Pachycephalosaurus => (0.85, 0.82, 5.),
        Styracosaurus => (0.77, 0.77, 8.),
        Oviraptor => (0.82, 0.78, 6.),
        Amargasaurus => (0.78, 0.73, 2.),
        Therizinosaurus => (0.85, 0.80, 5.),
        Corythosaurus => (0.82, 0.77, 7.),
    };
    let squash = 0.015 * a.breath - 0.03 * a.nod;
    let angle = roll.to_radians();
    let (s, c) = angle.sin_cos();
    let (w, h) = (w * (1. - squash * 0.55), h * (1. + squash));
    let cx = match species {
        Rex => 49.6,
        Brachiosaurus => 51.,
        Stegosaurus | Carnotaurus | Ankylosaurus => 51.,
        Triceratops => 52.5,
        Raptor => 49.6,
        Parasaurolophus => 47.,
        Spinosaurus | Dilophosaurus | Pachycephalosaurus | Styracosaurus | Oviraptor
        | Amargasaurus | Therizinosaurus | Corythosaurus => 50.,
    };
    // The long neck sweeps with the skull up to its natural range. Beyond
    // that range the head can keep rolling without dragging the neck off-screen.
    let turn_shift = if species == Brachiosaurus { 1.3 } else { 0.38 };
    let neck_sway = if species == Brachiosaurus {
        (s * 29.).clamp(-6., 6.)
    } else {
        0.
    };
    let transform = Transform::from_row(
        c * w,
        s * w,
        -s * h,
        c * h,
        cx + turn_shift * a.turn + neck_sway,
        50. + lift - 0.45 * a.breath,
    )
    .pre_translate(-50., -50.);
    // Outside the normal acting range, leave room for the corners of wide crests.
    let inset = 1. - 0.26 * ((roll.abs() - 13.) / 32.).clamp(0., 1.);
    let transform = Transform::from_translate(50., 50.)
        .pre_scale(inset, inset)
        .pre_translate(-50., -50.)
        .pre_concat(transform);
    if species == Brachiosaurus {
        let x = 43. + (s * 20.).clamp(-4.2, 4.2) + neck_sway;
        g.shade(
            &path(x - 16., 50.)
                .line(x + 19., 50.)
                .line(63., 76.)
                .c(63., 102., 23., 102., 23., 76.)
                .q(23., 60., x - 16., 50.)
                .close(),
            |u, v| {
                rgb(p.skin).tint(
                    0x211341,
                    0.46 - 0.37 * glow((u - 46.) / 29., (v - 85.) / 23.),
                )
            },
        );
        g.shade(
            &path(39., 54.)
                .line(x + 19., 54.)
                .line(63., 76.)
                .q(63., 91., 46., 94.)
                .q(36., 89., 39., 61.)
                .close(),
            |u, v| {
                rgb(0xf4eaff).tint(
                    0x462879,
                    0.63 - 0.61 * glow((u - 52.) / 28., (v - 85.) / 30.),
                )
            },
        );
        g.dot(p.dark, 31., 79., 3., 3.);
        g.dot(p.dark, 34., 85., 1.6, 1.6);
    }
    if species == Amargasaurus {
        // A short neck is visible below the head. Paired spines emerge from
        // behind its sides and follow its small roll-induced sway.
        let sway = (s * 10.).clamp(-2.5, 2.5);
        for (x, y, angle, size) in [
            (36., 81., -68., 0.48),
            (34., 89., -83., 0.42),
            (64., 81., 68., 0.48),
            (66., 89., 83., 0.42),
        ] {
            horn(g, &p, x + sway, y, angle, size, false);
        }
        let neck = path(35. + sway, 70.)
            .c(34. + sway, 79., 32. + sway, 92., 37. + sway, 97.)
            .c(42. + sway, 99., 59. + sway, 99., 64. + sway, 97.)
            .c(68. + sway, 92., 66. + sway, 79., 65. + sway, 70.)
            .close();
        g.shade(&neck, |u, v| {
            rgb(p.skin)
                .tint(
                    p.dark,
                    0.40 - 0.27 * glow((u - 50. - sway) / 20., (v - 90.) / 15.),
                )
                .tint(
                    0xe8fff1,
                    0.20 * glow((u - 52. - sway) / 11., (v - 92.) / 10.),
                )
        });
        g.shade(
            &path(43. + sway, 78.)
                .q(50. + sway, 75., 57. + sway, 78.)
                .c(58. + sway, 84., 59. + sway, 90., 57. + sway, 93.)
                .q(50. + sway, 97., 43. + sway, 93.)
                .c(41. + sway, 90., 42. + sway, 84., 43. + sway, 78.)
                .close(),
            |u, v| {
                rgb(mix(p.skin, 0xe8f5d6, 0.55)).tint(
                    p.dark,
                    0.25 - 0.18 * glow((u - 50. - sway) / 13., (v - 90.) / 12.),
                )
            },
        );
    }
    g.group(transform, |g| {
        // Bone is fixed to the skull; only the soft crest follows with lag.
        side_horns(g, species, &p);
        let lag = -1.5 * (1. - a.turn) - roll * 0.27;
        if matches!(
            species,
            Spinosaurus
                | Dilophosaurus
                | Pachycephalosaurus
                | Styracosaurus
                | Oviraptor
                | Amargasaurus
                | Therizinosaurus
                | Corythosaurus
        ) {
            crown(g, species, &p, a.turn);
        } else {
            g.group(Transform::from_rotate_at(lag, 49., 54.), |g| {
                crown(g, species, &p, a.turn)
            });
        }
        face::draw(g, species, expression, &p, &a);
    });
}

// Horns share the skull transform. Their broad skin-coloured roots taper into
// ivory, with a small contact shadow where a foreground horn meets the face.
pub(crate) fn horn(
    g: &mut Canvas,
    p: &Palette,
    x: f32,
    y: f32,
    angle: f32,
    size: f32,
    front: bool,
) {
    let t = Transform::from_translate(x, y)
        .pre_rotate(angle)
        .pre_scale(size, size);
    g.group(t, |g| {
        if front {
            g.shade(&crate::render::oval(0., 1.7, 10.4, 4.2), |u, v| {
                rgb(p.skin).tint(p.dark, 0.3 + 0.18 * glow(u / 10., (v - 1.) / 4.))
            });
        }
        let (s, c) = angle.to_radians().sin_cos();
        g.shade(
            &path(-9., 0.)
                .c(-9.5, -5., -6., -15., -2.1, -25.)
                .q(0., -30., 2.2, -25.)
                .c(6., -15., 9.5, -5., 9., 0.)
                .q(8., 4.2, 0., 4.3)
                .q(-8., 4.2, -9., 0.)
                .close(),
            |u, v| {
                // Rotate the light back into skull coordinates, so opposite
                // horns do not mirror the direction of the highlight.
                let world_x = c * u - s * v;
                let d = u / (9.8 + 0.21 * v);
                let lit = glow((world_x - 2.) / 11., (v + 16.) / 19.);
                let root = ((v + 5.) / 9.).clamp(0., 1.);
                rgb(IVORY)
                    .tint(0xad633e, 0.14 + 0.16 * d * d + 0.004 * v)
                    .tint(0xffffff, 0.56 * lit)
                    .tint(p.skin, root * 0.86)
                    .tint(p.dark, root * (0.12 + 0.12 * d.abs()))
            },
        );
    });
}

fn side_horns(g: &mut Canvas, species: Species, p: &Palette) {
    if species == Species::Ankylosaurus {
        for (x, y, angle, size) in [
            (18., 38., -55., 0.79),
            (18., 63., -105., 0.73),
            (78., 35., 56., 0.78),
            (85., 60., 100., 0.63),
        ] {
            horn(g, p, x, y, angle, size, false);
        }
    }
}

fn plate(g: &mut Canvas, x: f32, y: f32, angle: f32, scale: f32, color: u32, accent: u32) {
    g.group(
        Transform::from_translate(x, y)
            .pre_rotate(angle)
            .pre_scale(scale, scale),
        |g| {
            g.shade(
                &path(-10., 2.)
                    .q(-17., -7., -5., -24.)
                    .q(0., -31., 5., -24.)
                    .q(18., -7., 10., 2.)
                    .q(0., 10., -10., 2.)
                    .close(),
                |u, v| {
                    rgb(color)
                        .tint(0x441a5d, 0.42 + 0.011 * v)
                        .tint(0xffbdcb, 0.6 * glow((u - 2.) / 10., (v + 20.) / 10.))
                },
            );
            g.shade(
                &path(-5., 0.)
                    .q(-6., -7., -2., -15.)
                    .q(0., -19., 2., -15.)
                    .q(7., -6., 5., 1.)
                    .close(),
                |u, v| rgb(accent).tint(0xe43737, 0.68 - 0.61 * glow(u / 8., (v + 12.) / 12.)),
            );
        },
    );
}

fn crown(g: &mut Canvas, species: Species, p: &Palette, turn: f32) {
    use Species::*;
    match species {
        Rex => {
            // Four round indigo lobes, successively smaller towards the neck.
            let shade = mix(p.skin, 0x181357, 0.59);
            let slide = 2.3 + (1. - turn) * 5.;
            for (x, y, rx, ry) in [
                (86.8, 61., 10.1, 9.3),
                (84., 43., 10.2, 10.2),
                (73., 27., 10.4, 9.9),
                (55., 19.5, 14.2, 14.6),
            ] {
                g.pearl(shade, x - slide, y, rx, ry);
            }
        }
        Stegosaurus => {
            for (x, y, angle, size) in [
                (28., 37., -49., 0.85),
                (51., 27., -7., 1.24),
                (72., 31., 36., 1.10),
                (80., 49., 72., 0.77),
            ] {
                plate(g, x, y, angle, size, mix(p.skin, 0xbc1d4a, 0.55), 0xffb047);
            }
        }
        Ankylosaurus => {
            g.pearl(p.dark, 48., 38., 41., 29.);
        }
        Brachiosaurus => {}
        Triceratops => {
            g.pearl(p.dark, 47., 35., 50., 44.);
            for i in -3..=3 {
                let angle = i as f32 * 33.;
                let (s, c) = angle.to_radians().sin_cos();
                let (x, y) = (47. + s * 41., 39. - c * 38.);
                g.pearl(p.shade, x, y, 14.8, 14.8);
                g.group(Transform::from_rotate_at(angle, x, y), |g| {
                    g.pearl(p.light, x, y - 3., 5.8, 7.5)
                });
            }
        }
        Carnotaurus => {}
        Raptor => {
            // A swept pair of plumes on the back of the skull.
            for (x, y, angle, scale) in [
                (66., 52., 25., 0.69),
                (62., 34., 14., 0.93),
                (51., 28., -5., 1.08),
            ] {
                g.group(
                    Transform::from_translate(x, y)
                        .pre_rotate(angle)
                        .pre_scale(scale, scale),
                    |g| {
                        let plume = path(-17., 2.)
                            .q(-4., -19., 29., -22.)
                            .c(47., -24., 28., 0., 11., 5.)
                            .q(-11., 15., -17., 2.)
                            .close();
                        g.shade(&plume, |u, v| {
                            rgb(p.dark)
                                .tint(
                                    p.skin,
                                    0.91 * glow((u - 12.) / 24., (v + 8. + u * 0.21) / 12.),
                                )
                                .tint(
                                    0xffd4de,
                                    0.62 * glow((u - 22.) / 14., (v + 13. + u * 0.25) / 4.),
                                )
                        });
                    },
                );
            }
        }
        Spinosaurus | Dilophosaurus | Pachycephalosaurus | Styracosaurus | Oviraptor
        | Amargasaurus | Therizinosaurus | Corythosaurus => {
            crate::species_art::crown(g, species, p);
        }
        Parasaurolophus => {
            let crest = path(25., 38.)
                .c(30., 9., 68., -6., 92., 2.)
                .c(106., 6., 102., 25., 88., 23.)
                .q(65., 18., 68., 41.)
                .close();
            g.shade(&crest, |u, v| {
                let y = v - 0.008 * (u - 78.).powi(2);
                rgb(p.skin)
                    .tint(p.dark, 0.11 + (y - 7.) * 0.048)
                    .tint(0xffefd8, 0.65 * glow((u - 78.) / 24., (y - 5.5) / 7.))
                    .tint(p.dark, 0.53 * glow((u - 99.) / 16., (v - 14.) / 19.))
            });
            for i in 0..3 {
                let i = i as f32;
                g.slanted(
                    p.dark,
                    [88. - i * 9.1, 14.7 + i * i * 0.62],
                    [2.1, 5.4 - i * 0.41],
                    21. + i * 13.,
                );
            }
        }
    }
}

pub(crate) fn forehead(g: &mut Canvas, species: Species, p: &Palette, x: f32, y: f32) {
    use Species::*;
    match species {
        Triceratops => {
            horn(g, p, 21. + x, 30. + y, -16., 1.04, true);
            horn(g, p, 77. + x, 30. + y, 15., 1.04, true);
        }
        Ankylosaurus => {
            for (u, v, r) in [
                (17., 26., 6.),
                (30., 18., 8.),
                (47., 13., 9.),
                (64., 17., 8.),
                (77., 26., 6.),
            ] {
                g.pearl(p.shade, u + x, v + y + 4., r, r * 0.9);
            }
        }
        Brachiosaurus => {
            for (u, v, r) in [(35., 21., 2.1), (44., 17., 3.2), (53., 20., 1.6)] {
                g.dot(p.shade, u + x, v + y, r, r * 1.14);
            }
        }
        Raptor => {
            for (u, v, s) in [(43., 31., 0.86), (52., 29., 1.17), (61., 29.5, 0.76)] {
                g.slanted(p.shade, [u + x, v + y], [1.75 * s, 4.25 * s], 32.);
            }
        }
        Stegosaurus => {
            for (u, v, r) in [(39., 31., 1.4), (46., 29.5, 2.6), (53., 31., 1.4)] {
                g.dot(mix(p.light, 0xffc772, 0.66), u + x, v + y, r, r);
            }
        }
        Carnotaurus => {
            horn(g, p, 25. + x, 27. + y, -29., 0.76, true);
            horn(g, p, 72. + x, 27. + y, 29., 0.76, true);
            for (u, v, r) in [(41., 28.6, 1.6), (47., 30.4, 1.4), (52., 27., 1.8)] {
                g.pearl(mix(p.light, p.skin, 0.6), x + u, v + y, r, r);
            }
        }
        Spinosaurus | Dilophosaurus | Pachycephalosaurus | Styracosaurus | Oviraptor
        | Amargasaurus | Therizinosaurus | Corythosaurus => {
            crate::species_art::forehead(g, species, p, x, y);
        }
        _ => {}
    }
}

pub(crate) fn nose_horn(g: &mut Canvas, p: &Palette, x: f32, y: f32) {
    horn(g, p, x, y, 6., 0.425, true);
}
