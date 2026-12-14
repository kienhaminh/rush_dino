//! A common cloud keeps the state legible. Its ink echoes each character.
use crate::{
    Species,
    render::{Canvas, path},
};
use tiny_skia_path::Transform;

const PAPER: u32 = 0xf9f7ff;
const INK: u32 = 0x6752ca;

pub(crate) fn draw(g: &mut Canvas, species: Species, amount: f32, phase: f32) {
    let (s, c) = (phase * std::f32::consts::TAU).sin_cos();
    let float = 1.25 * s;
    let cloud = path(-16., 7.)
        .c(-23., 4., -22., -6., -14., -7.)
        .c(-13., -15., -3., -16., 2., -11.)
        .c(8., -15., 15., -11., 15., -6.)
        .c(23., -4., 22., 6., 16., 8.)
        .q(12., 13., 4., 10.)
        .q(-1., 14., -6., 11.)
        .q(-9., 16., -15., 15.)
        .q(-12., 11., -14., 9.)
        .close();
    // Start in the space above the horns. The tail can extend towards
    // the temple as the head settles down and to the left.
    let t = Transform::from_translate(70. - 6. * amount, 5. + 22.5 * amount)
        .pre_scale(0.94 * amount, 0.88 * amount)
        .pre_translate(14.7, -14.2 + float);
    g.group(t, |g| {
        g.fill(0x544399, &cloud);
        g.group(Transform::from_scale(0.87, 0.82), |g| g.fill(PAPER, &cloud));
        mark(g, species, s, c);
    });
}

fn mark(g: &mut Canvas, species: Species, s: f32, c: f32) {
    use Species::*;
    match species {
        Rex => {
            // A single looping pencil mark. The two bends trade height as it floats.
            let bend = 1.65 * c;
            let ink = path(-11., 0.)
                .q(-3., -12. + bend, -3., -2. + bend)
                .line(-3., bend)
                .q(5., -10. - bend, 5., -1. - bend)
                .line(5., 1. - bend)
                .q(8., -2., 10., -2.)
                .c(12., -2., 12., 1., 11., 1.6)
                .q(10., 1.8, 6., 4.2 - bend)
                .q(1., 7. - bend, 1., 1. - bend)
                .line(1., -0.5 - bend)
                .q(-7., 10. + bend, -7., 1. + bend)
                .line(-7., -0.5 + bend)
                .q(-9., 3., -10.5, 3.)
                .q(-13., 2., -11., 0.)
                .close();
            g.fill(INK, &ink);
        }
        Stegosaurus => {
            // A ripple of three plates.
            for (x, pulse) in [(-9., s), (0., c), (9., -s)] {
                let r = 3.5 + pulse * 0.55;
                let y = -1.8 * pulse;
                g.fill(
                    INK,
                    &path(x - r, y)
                        .q(x - 0.7, y - 6., x, y - 6.)
                        .q(x + 0.7, y - 6., x + r, y)
                        .q(x + 0.7, y + 5., x, y + 5.)
                        .q(x - 0.7, y + 5., x - r, y)
                        .close(),
                );
            }
        }
        Ankylosaurus => {
            for (x, pulse) in [(-9., s), (0., -c), (9., -s)] {
                let r = 3.3 + 0.6 * pulse;
                g.dot(INK, x, -pulse, r, r);
            }
        }
        Brachiosaurus => {
            // New leaves follow the upward reach of the neck.
            g.group(Transform::from_rotate_at(10. * s, 0., 6.), |g| {
                g.slanted(INK, [-5., -1. + c], [6.8, 3.6], 31.);
                g.slanted(INK, [5., -3. - c], [7., 3.7], -34.);
                g.dot(INK, 0., 3., 1.8, 5.);
            });
        }
        Triceratops => {
            g.group(
                Transform::from_rotate_at(10. * s, 0., 0.).pre_scale(0.9, 0.79),
                |g| {
                    g.fill(
                        INK,
                        &path(-10., 5.)
                            .line(-1., -6.)
                            .line(1., -6.)
                            .line(10., 5.)
                            .close(),
                    );
                    g.fill(PAPER, &path(-3., 2.).line(0., -2.).line(3., 2.).close());
                    for (x, y) in [(-9., 4.), (0., -6.), (9., 4.)] {
                        g.dot(INK, x, y, 3., 3.);
                    }
                },
            );
        }
        Carnotaurus => {
            let scale = 0.90 + 0.08 * (c * c - s * s);
            g.group(Transform::from_scale(scale, scale), |g| {
                g.fill(
                    INK,
                    &path(1., -8.)
                        .line(8., -8.)
                        .line(2., -1.)
                        .line(9., -1.)
                        .line(-4., 8.)
                        .line(-1., 2.)
                        .line(-9., 2.)
                        .close(),
                );
            });
        }
        Raptor => {
            g.group(
                Transform::from_translate(3. * s, 0.).pre_rotate(16. * c),
                |g| {
                    g.slanted(INK, [5., 3.5], [5., 2.2], 38.);
                    g.dot(INK, -2., -2., 6.7, 6.7);
                    g.dot(PAPER, -2., -2., 3., 3.);
                },
            );
        }
        Parasaurolophus => {
            // A little equaliser follows the crested singer.
            for (x, pulse) in [(-10., s), (-5., c), (0., -s), (5., -c), (10., s)] {
                let h = 6.5 - f32::abs(x) * 0.33 + 1.5 * pulse;
                g.dot(INK, x, 0., 1.8, h);
            }
        }
        Spinosaurus => {
            // A rippling sail over a river.
            g.group(Transform::from_rotate_at(6. * s, 0., 0.), |g| {
                g.fill(
                    INK,
                    &path(-10., 3.)
                        .line(-6., -6.)
                        .line(-2., -3.)
                        .line(2., -8.)
                        .line(6., -3.)
                        .line(10., 3.)
                        .close(),
                );
                g.dot(INK, 0., 6. + c, 10., 1.2);
            });
        }
        Dilophosaurus => {
            // Twin crests open and close together.
            for side in [-1., 1.] {
                g.group(
                    Transform::from_rotate_at(side * (8. + 8. * s), 0., 5.),
                    |g| {
                        g.slanted(INK, [side * 5., -1.], [3., 7.], side * 24.);
                    },
                );
            }
        }
        Pachycephalosaurus => {
            // A dome with a steady orbiting dot.
            g.fill(
                INK,
                &path(-9., 5.)
                    .q(-9., -6., 0., -7.)
                    .q(9., -6., 9., 5.)
                    .close(),
            );
            g.dot(PAPER, 0., 3., 5., 2.);
            g.dot(INK, 11. * s, -8. + c, 1.5, 1.5);
        }
        Styracosaurus => {
            // A ring of horns turns as one.
            g.group(Transform::from_rotate_at(12. * s, 0., 0.), |g| {
                g.fill(
                    INK,
                    &path(-10., 3.)
                        .line(-8., -5.)
                        .line(-4., -2.)
                        .line(0., -9.)
                        .line(4., -2.)
                        .line(8., -5.)
                        .line(10., 3.)
                        .line(0., 8.)
                        .close(),
                );
                g.dot(PAPER, 0., 1., 4., 3.);
            });
        }
        Oviraptor => {
            // A sheltered egg rocks in its nest.
            g.group(Transform::from_rotate_at(14. * s, 0., 4.), |g| {
                g.dot(INK, 0., -1., 6., 8.);
                g.dot(PAPER, 0., -2., 3., 4.5);
            });
            g.dot(INK, 0., 7., 10., 1.5);
        }
        Amargasaurus => {
            // A gentle wave of long spines.
            for (x, pulse) in [(-8., s), (-3., c), (2., -s), (7., -c)] {
                g.slanted(INK, [x, 0.], [1.7, 6. + pulse], 12. + 5. * s);
            }
        }
        Therizinosaurus => {
            // Three curved, sweeping claw marks.
            for x in [-6., 0., 6.] {
                g.group(Transform::from_translate(0., 1.5 * s), |g| {
                    g.fill(
                        INK,
                        &path(x - 2., -6.)
                            .q(x + 3., 0., x - 1., 6.)
                            .q(x + 5., 2., x + 1., -6.)
                            .close(),
                    );
                });
            }
        }
        Corythosaurus => {
            // A crest-shaped note with a slow lilting bob.
            g.group(Transform::from_translate(2. * s, 1.5 * c), |g| {
                g.fill(
                    INK,
                    &path(-6., 5.)
                        .q(-7., -5., 1., -8.)
                        .q(9., -10., 9., -4.)
                        .q(3., -5., 1., 0.)
                        .line(1., 5.)
                        .close(),
                );
                g.dot(INK, -3., 5., 5., 3.);
            });
        }
    }
}
