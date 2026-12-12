//! The eyes and mouth are posed as curves. Gaze moves the pupils inside
//! the lids. The tongue and teeth share the outline of the moving mouth.
mod eye;
mod muzzle;
mod profile;

use crate::{
    Expression, ExpressionMix, Species,
    face::profile::Profile,
    model::{self, Acting, Palette},
    paint::{glow, rgb},
    render::{Canvas, path},
};

#[derive(Default)]
struct Face {
    height: f32,
    arch: f32,
    brow: f32,
    slope: f32,
    brow_clearance: f32,
    alert: f32,
    half: f32,
    open: f32,
    smile: f32,
    blush: f32,
    round: f32,
    joy: f32,
}

impl Face {
    fn blend(weights: ExpressionMix, side: f32) -> Self {
        use Expression::*;
        let mut f = Self::default();
        for (m, w) in weights.components() {
            // Lid aperture, brow height and angle, mouth half-width, gape, corner lift.
            let (h, b, r, l, o, s) = match m {
                Neutral => (11., 27., 0., 15., 0., 1.7),
                Attentive => (13., 24., -6., 16., 2.8, 3.),
                Surprised => (14., 22., -8., 8.1, 9.4, 0.),
                Excited => (13.4, 22.5, 7., 20., 13., 6.),
                Happy => (12.5, 24., -4., 20.5, 10.8, 5.8),
                Laughing => (0., 24., -10., 22., 14., 6.7),
                Angry => (8., 31., -27., 14., 0.4, -4.),
                Sad => (9., 26., 24., 12., 0., -4.),
                Scared => (13., 24., 20., 9., 7., -2.),
                Suspicious => (7. - side * 2., 29. + side * 2., side * 14., 13., 0., 0.5),
                Confused => (10. + side * 3., 25. - side * 3.1, side * 21., 10., 2., -1.5),
                Curious => (11.4 - side * 1.6, 25. + side * 2.6, side * 10., 15., 4., 4.),
                Proud => (0., 24., 6., 17., 0., 5.3),
                Shy => (9., 27., 11., 12., 3., 4.),
                Unimpressed => (5.3, 29., 1., 13., 0., 0.),
                Sleepy => (0., 29., 3., 9., 1.4, 2.),
                Focused => (10.7, 27., -13., 15., 0.65, 1.9),
            };
            f.height += h * w;
            f.brow += b * w;
            f.slope += r * w;
            f.brow_clearance += match m {
                Angry => 3.5,
                Focused => 1.8,
                _ => 0.,
            } * w;
            f.half += l * w;
            f.open += o * w;
            f.smile += s * w;
            if h == 0. {
                f.arch += if m == Sleepy { -1. } else { 1. } * w;
            }
            if matches!(m, Scared | Surprised | Focused) {
                f.alert += w;
            }
            // Shared by raised cheeks and visible teeth. Inferring joy from
            // jaw dimensions can flash a fang between two toothless poses.
            if matches!(m, Happy | Excited | Laughing) {
                f.joy += w;
            }
            if m == Surprised {
                f.round += w;
            }
            if m == Shy {
                f.blush += w;
            }
        }
        f
    }
}

pub(crate) fn draw(
    g: &mut Canvas,
    species: Species,
    weights: ExpressionMix,
    p: &Palette,
    a: &Acting,
) {
    let mut f = Face::blend(weights, 1.);
    muzzle::shape(&mut f, species);
    let t = a.turn;
    let profile = Profile::new(species, p, a);
    let dy = profile.dy;
    let jaw = profile.jaw;
    let gape = f.open * (1. + 0.04 * a.breath);
    let chin = 90.4 + 0.34 * gape + 0.83 * dy;
    let square = species == Species::Carnotaurus;
    let tapered = species == Species::Raptor;
    // The same muscle controls act on different skulls. Keep width,
    // dome height and muzzle independent so the outline reads at 16 px.
    use Species::*;
    let (temple, dome, cheeks) = match species {
        Rex => (0., 0., 0.),
        Stegosaurus => (-1.7, 3.7, -2.1),
        Ankylosaurus => (3., 4.6, 2.3),
        Brachiosaurus => (-3.4, -6., -5.4),
        Triceratops => (3.6, 2.8, -1.4),
        Carnotaurus => (-0.5, -0.9, -5.1),
        Raptor => (0.3, 4.6, -3.1),
        Parasaurolophus => (-1.8, 3.5, 0.8),
        Spinosaurus => (-1.0, 2.0, -1.4),
        Dilophosaurus => (-1.5, 2.5, -2.2),
        Pachycephalosaurus => (1.0, -2.0, -1.0),
        Styracosaurus => (3.0, 2.5, -2.0),
        Oviraptor => (-2.0, 2.0, -3.0),
        Amargasaurus => (-2.5, -1.0, -3.0),
        Therizinosaurus => (-1.0, 1.5, -2.8),
        Corythosaurus => (-1.8, 3.0, -1.0),
    };
    let left = if tapered {
        10.9 - 7.1 * t
    } else {
        6.8 - 1.4 * t - cheeks
    };
    let right = 90.2 - 1.0 * t + cheeks;
    // Carno has a nearly vertical temple and sturdy jaw. The raptor's
    // forehead slopes into a narrow beak profile under the swept feathers.
    let crown = if species == Brachiosaurus {
        // A high, gently ridged arch rising out of the long neck.
        path(left, 68. + dy)
            .c(left - 0.6, 57. + dy, 17., 57. + dy, 17., 43. + dy)
            .c(15., 27., 29., 11., 44., 10.)
            .c(66., 8., 80., 26., 82., 47. + dy)
            .c(83., 55. + dy, right + 2., 68. + dy, right - 2., 76. + dy)
    } else if species == Stegosaurus {
        path(left, 68. + dy)
            .c(left, 60. + dy, 12., 59., 13., 51. + dy)
            .c(16., 31., 32., 22., 56., 24.)
            .c(77., 25., 86., 39., 88., 53. + dy)
            .c(90., 62. + dy, right, 66. + dy, right - 2., 76. + dy)
    } else if species == Pachycephalosaurus {
        // Thick, high forehead and a compact, broad lower jaw.
        path(left, 68. + dy)
            .c(left - 2., 44., 14., 15., 47., 15.)
            .c(79., 15., 90., 39., right - 2., 76. + dy)
    } else if matches!(species, Oviraptor | Therizinosaurus) {
        // Full cheeks on a tapering forehead, above the small beak.
        path(left, 68. + dy)
            .c(left, 60. + dy, 14., 58., 15., 49. + dy)
            .c(17., 30., 30., 19., 46., 19.)
            .c(68., 19., 78., 34., 81., 49. + dy)
            .c(83., 56. + dy, right + 4., 65., right - 2., 76. + dy)
    } else if square {
        path(left, 68. + dy)
            .c(left, 57. + dy, 10., 54. + dy, 10.5, 44. + dy)
            .c(11., 23., 23., 18.9, 45., 18.9)
            .c(75., 18.9, 87., 24., 87.5, 49. + dy)
            .c(87., 56. + dy, 86., 62. + dy, right, 68. + dy)
    } else if tapered {
        path(left, 68. + dy)
            .c(left + 1., 58. + dy, 10., 60. + dy, 12.2, 51. + dy)
            .c(12., 31., 28., 26.4, 52., 24.4)
            .c(71., 22., 87., 32., 88., 51. + dy)
            .c(88.5, 57. + dy, 86., 64. + dy, right - 4., 70. + dy)
    } else {
        path(left, 68. + dy)
            .c(
                left,
                61. + dy,
                10.6 - temple,
                61. + dy,
                11.1 - temple,
                55. + dy,
            )
            .c(
                12.4 - temple,
                31. + dome,
                27.5 - temple,
                19.8 + dome,
                50.6,
                19.8 + dome,
            )
            .c(
                75.6 + temple,
                19.8 + dome,
                84.3 + temple,
                32.2 + dome,
                88.7 + temple,
                53. + dy,
            )
            .c(
                90.3 + temple,
                60. + dy,
                right + 1.4,
                68. + dy,
                right - 2.,
                76. + dy,
            )
    };
    let lower = |curve: crate::render::Curve| {
        if square {
            curve
                .c(right - 2., chin - 1., 82., chin, 60., chin)
                .line(31., chin)
                .c(14., chin, left, chin - 5., left, 68. + dy)
        } else if matches!(
            species,
            Stegosaurus | Triceratops | Styracosaurus | Oviraptor
        ) {
            curve
                .c(right - 11., chin - 8., jaw + 15., chin, jaw, chin)
                .c(jaw - 14., chin, left + 0.8, chin - 13., left, 68. + dy)
        } else if tapered {
            curve.c(74., chin - 6., jaw + 15., chin, jaw - 3., chin).c(
                15.,
                chin,
                left - 1.5,
                chin - 14.,
                left,
                68. + dy,
            )
        } else {
            curve.c(right - 8., chin - 5., 69., chin, jaw, chin).c(
                21.,
                chin,
                left,
                chin - 8.,
                left,
                68. + dy,
            )
        }
    };
    let skull = lower(crown).close();
    // Light from above, blue bounce from the ground and a narrow cool rim.
    let skin = |x: f32, y: f32| {
        let v = (y - 55.) / (35. - dome);
        let u = (x - 50.) / (40. + temple);
        let r = if square {
            u.powi(4) + v.powi(4)
        } else {
            u * u + v * v
        };
        let rim = ((r - 0.64) * 3.3).clamp(0., 1.).powi(2);
        let sheen = glow((x - 51.) / 32., (y - 31. - dome) / 15.);
        let glint = glow((x - 52.) / 11., (y - 30. - dome) / 6.);
        let temple = glow((x - 84.) / 11., (y - 50.) / 38.);
        let base = rgb(p.skin)
            .tint(0x21156b, 0.045 + 0.22 * v + 0.11 * r)
            .tint(
                0xd5e4ff,
                0.31 * sheen + 0.38 * glint + 0.61 * rim * (0.59 - 0.55 * v) + 0.26 * temple,
            );
        profile.skin(base, p, &f, x, y)
    };
    g.shade(&skull, skin);
    if species == Spinosaurus {
        // A long, low crocodilian snout projects beyond the skull, with a
        // rounded tip; it shares the same light and projected nose position.
        let nose = profile.nose;
        let snout = path(nose - 21., 67. + dy)
            .c(
                nose - 24.,
                58. + dy,
                nose - 15.,
                53. + dy,
                nose - 4.,
                56. + dy,
            )
            .c(
                nose + 8.,
                58. + dy,
                nose + 19.,
                62. + dy,
                nose + 20.,
                70. + dy,
            )
            .c(
                nose + 15.,
                76. + dy,
                nose - 16.,
                77. + dy,
                nose - 21.,
                67. + dy,
            )
            .close();
        g.shade(&snout, skin);
    }
    model::forehead(g, species, p, -1.4 * t, dy * 0.25);
    profile.freckles(g, p, a);
    // Curious and suspicious looks give the two lids different apertures.
    let far = Face::blend(weights, -1.);
    eye::draw(g, &far, a, p, -1., dy, species);
    eye::draw(g, &f, a, p, 1., dy, species);
    // The bridge covers the inner corner of the far eye on a turn.
    let n = profile.nose;
    let (width, rise) = (profile.width, profile.ridge);
    g.shade(
        &path(n - width, 67. + dy)
            .c(n - width, rise + 5. + dy, n - 7., rise + dy, n, rise + dy)
            .c(
                n + 8.,
                rise + dy,
                n + width,
                rise + 3. + dy,
                n + width,
                67. + dy,
            )
            .close(),
        skin,
    );
    // Paint the cheek pigment over the bridge wash so it cannot cut a
    // marking in half, but leave beaks and nostrils in the foreground.
    profile.markings(g, p, a);
    muzzle::draw(g, p, a, &f, &profile, species);
    profile.nostrils(g, p, a);
}
