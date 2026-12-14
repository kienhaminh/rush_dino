//! Silhouettes and forehead accents for the additional dinosaur cast.
//! Cheeks stay clear for ID-derived markings.
use crate::{
    Species::{self, *},
    model::{Palette, horn, mix},
    paint::{glow, rgb},
    render::{Canvas, path},
};
use tiny_skia_path::Transform;

// Lit coloured keratin and feather shapes share the portrait's light direction.
fn sculpt(g: &mut Canvas, shape: &Vec<zeno::Command>, p: &Palette, hue: u32) {
    let color = mix(p.skin, hue, 0.55);
    g.shade(shape, |x, y| {
        rgb(color)
            .tint(p.dark, 0.14 + 0.006 * y)
            .tint(0xffebca, 0.56 * glow((x - 49.) / 32., (y - 9.) / 20.))
    });
}

pub(crate) fn crown(g: &mut Canvas, species: Species, p: &Palette) {
    match species {
        Spinosaurus => {
            // A low, swept sail ridge with a contrasting central stripe.
            let sail = path(20., 38.)
                .c(25., 16., 35., 4., 41., 11.)
                .q(49., -1., 54., 8.)
                .q(62., 4., 65., 15.)
                .q(76., 17., 78., 39.)
                .close();
            sculpt(g, &sail, p, 0x197d94);
            for (x, tip, high) in [(30., 39., 11.), (46., 51., 6.), (62., 62., 12.)] {
                let ray = path(x - 4., 32.)
                    .q(tip - 5., high, tip, high)
                    .q(tip + 2., high, x + 1., 32.)
                    .close();
                g.shade(&ray, |_, y| rgb(p.light).tint(0xffea9a, 0.67 - 0.028 * y));
            }
        }
        Dilophosaurus => {
            // Two overlapping, swept ridges, seen in three-quarter view.
            // Fan-shaped seams flow from the root, under a warm leading rim.
            for (x, y, width) in [(14., 11., 0.85), (39., 5., 1.)] {
                g.group(Transform::from_translate(x, y).pre_scale(width, 1.), |g| {
                    let ridge = path(-3., 22.)
                        .c(0., 5., 10., -2., 32., 0.)
                        .q(48., 1., 50., 9.)
                        .c(48., 16., 38., 18., 29., 33.)
                        .c(13., 44., -7., 44., -3., 22.)
                        .close();
                    let base = mix(p.skin, 0xed5450, 0.83);
                    g.shade(&ridge, |u, v| {
                        rgb(base)
                            .tint(p.dark, 0.025 * v + 0.002 * (u - 23.).abs())
                            .tint(0xffc768, 0.84 * glow((u - 22.) / 29., (v - 3.) / 14.))
                    });
                    let rim = path(-3., 22.)
                        .c(1., 5., 12., -1., 32., 0.)
                        .q(45., 1., 49., 8.)
                        .c(37., 2., 9., 0., -3., 22.)
                        .close();
                    g.fill(mix(base, 0xffed93, 0.7), &rim);
                    for (u, v) in [(15., 7.), (27., 5.), (40., 8.)] {
                        g.fill(
                            mix(base, 0xffbd5e, 0.72),
                            &path(6., 27.)
                                .q(u - 9., v + 3., u, v)
                                .q(u - 6., v + 4., 10., 27.)
                                .close(),
                        );
                    }
                });
            }
        }
        Pachycephalosaurus => {
            let dome = path(17., 38.)
                .c(17., 16., 27., 3., 48., 3.)
                .c(70., 3., 81., 16., 81., 38.)
                .close();
            sculpt(g, &dome, p, 0xffc478);
            for (x, y) in [
                (22., 28.),
                (27., 18.),
                (35., 12.),
                (62., 12.),
                (70., 18.),
                (75., 28.),
            ] {
                g.pearl(mix(p.skin, 0xffe3a2, 0.52), x, y, 3.2, 3.2);
            }
        }
        Styracosaurus => {
            // Long spikes radiate from a broad, warm-edged frill.
            for (x, y, angle) in [
                (10., 37., -60.),
                (20., 19., -35.),
                (38., 12., -12.),
                (58., 12., 12.),
                (76., 19., 35.),
                (86., 37., 60.),
            ] {
                horn(g, p, x, y, angle, 0.65, false);
            }
            let frill = path(5., 43.)
                .c(4., 23., 17., 8., 48., 7.)
                .c(79., 7., 93., 24., 91., 43.)
                .c(90., 68., 75., 61., 48., 61.)
                .c(19., 61., 6., 66., 5., 43.)
                .close();
            sculpt(g, &frill, p, 0xa34e65);
            for (x, y) in [(18., 29.), (28., 18.), (48., 14.), (68., 18.), (79., 29.)] {
                g.pearl(mix(p.skin, 0xffd38f, 0.6), x, y, 3.3, 3.3);
            }
        }
        Oviraptor => {
            // A forward hook with a darker saddle, distinct from Cory's half-disc.
            let crest = path(24., 34.)
                .c(22., 22., 33., 19., 29., 8.)
                .q(26., -1., 38., 2.)
                .c(53., 5., 63., 16., 64., 34.)
                .close();
            sculpt(g, &crest, p, 0xf28240);
            let ridge = path(31., 5.)
                .q(46., 3., 54., 20.)
                .q(43., 10., 36., 11.)
                .q(32., 11., 31., 5.)
                .close();
            g.fill(mix(p.light, 0xffdb82, 0.75), &ridge);
        }
        Amargasaurus => {} // Neck and spines are drawn behind the head.
        Therizinosaurus => {
            // Three curling plumes swept back from a shared root. Highlights
            // follow the curved shafts and disappear into the forehead.
            for (x, y, angle) in [(34., 32., -37.), (62., 32., 34.), (47., 29., 0.)] {
                g.group(Transform::from_translate(x, y).pre_rotate(angle), |g| {
                    let feather = path(-8., 6.)
                        .c(-19., -13., -6., -26., 15., -26.)
                        .q(19., -26., 16., -23.)
                        .q(11., -19., 10., -13.)
                        .line(6., -10.)
                        .line(10., -11.)
                        .q(11., 0., 2., 6.)
                        .close();
                    let color = mix(p.skin, 0x278987, 0.32);
                    g.shade(&feather, |u, v| {
                        rgb(color)
                            .tint(p.dark, 0.46 + 0.016 * v + 0.012 * u)
                            .tint(0xfff2bc, 0.74 * glow((u - 4.) / 16., (v + 23.) / 12.))
                    });
                    g.fill(
                        mix(p.light, 0xfff5bc, 0.58),
                        &path(-5., 4.)
                            .q(-7., -14., 10., -22.)
                            .q(-2., -13., -1., 3.)
                            .close(),
                    );
                });
            }
        }
        Corythosaurus => {
            // Upright helmet with a rolled rim, not the backward para crest.
            let helmet = path(25., 37.)
                .c(22., 20., 29., 2., 45., 1.)
                .c(63., 0., 76., 11., 74., 37.)
                .close();
            sculpt(g, &helmet, p, 0xd88c38);
            let rim = path(33., 27.)
                .c(30., 15., 36., 7., 46., 7.)
                .c(58., 7., 65., 14., 65., 27.)
                .c(59., 17., 55., 13., 46., 13.)
                .c(39., 13., 36., 20., 33., 27.)
                .close();
            g.fill(mix(p.skin, 0xffe398, 0.72), &rim);
        }
        _ => {}
    }
}

pub(crate) fn forehead(g: &mut Canvas, species: Species, p: &Palette, x: f32, y: f32) {
    g.group(Transform::from_translate(x, y), |g| match species {
        Spinosaurus => {
            for (u, v, w) in [(39., 29., 5.), (49., 27., 6.), (59., 29., 5.)] {
                g.slanted(mix(p.skin, 0x125b75, 0.53), [u, v], [w, 2.], -12.);
            }
        }
        Dilophosaurus => {
            for (u, v) in [(42., 28.), (48., 26.), (54., 28.)] {
                g.dot(mix(p.light, 0xffbd62, 0.6), u, v, 1.8, 1.8);
            }
        }
        Pachycephalosaurus => {
            for (u, v, r) in [(38., 26., 2.), (48., 24., 2.7), (58., 26., 2.)] {
                g.pearl(mix(p.light, 0xffd498, 0.5), u, v, r, r);
            }
        }
        Styracosaurus => {
            for (u, angle) in [(24., -20.), (73., 20.)] {
                horn(g, p, u, 30., angle, 0.38, true);
            }
        }
        Oviraptor => {
            for (u, v) in [(42., 28.), (48., 26.), (54., 28.)] {
                g.dot(mix(p.skin, 0xe75d73, 0.55), u, v, 1.6, 2.3);
            }
        }
        Amargasaurus => {
            for (u, v, r) in [
                (37., 28., 1.7),
                (44., 25., 2.2),
                (52., 25., 2.2),
                (59., 28., 1.7),
            ] {
                g.dot(p.shade, u, v, r, r);
            }
        }
        Therizinosaurus => {
            for (u, v, angle) in [(39., 30., -25.), (48., 27., 0.), (57., 30., 25.)] {
                g.slanted(mix(p.skin, 0xffd6a7, 0.45), [u, v], [1.8, 4.], angle);
            }
        }
        Corythosaurus => {
            for (u, v) in [(42., 28.), (48., 26.), (54., 28.)] {
                g.dot(mix(p.skin, 0xffd986, 0.55), u, v, 2., 1.5);
            }
        }
        _ => {}
    });
}
