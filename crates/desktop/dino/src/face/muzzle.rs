use super::{Face, profile::Profile};
use crate::{
    Species::{self, *},
    model::{Acting, Palette, mix},
    paint::{glow, rgb},
    render::{Canvas, oval, path},
};

const LIP: u32 = 0x631727;

// Sculpt the jaw before placing the chin. The same gesture can be a tiny
// U on the long-neck, a broad chuckle on Carno or a crooked Raptor grin.
pub(super) fn shape(f: &mut Face, species: Species) {
    let (width, opening, lift) = match species {
        Rex => return,
        Stegosaurus => (0.74, 0.74, 0.69),
        Ankylosaurus => (1.18, 0.34, 0.85),
        Brachiosaurus => (0.58, 0.77, 0.74),
        Triceratops => (1.01, 0.81, 0.76),
        Carnotaurus => (1.13, 1.03, 0.48),
        Raptor => (1.09, 0.66, 0.92),
        Parasaurolophus => (0.94, 0.74, 0.39),
        Spinosaurus => (1.10, 0.67, 0.83),
        Dilophosaurus => (0.99, 0.78, 0.75),
        Pachycephalosaurus => (0.96, 0.44, 0.81),
        Styracosaurus => (1.02, 0.67, 0.74),
        Oviraptor => (0.64, 0.83, 0.35),
        Amargasaurus => (0.68, 0.75, 0.74),
        Therizinosaurus => (0.80, 0.49, 0.86),
        Corythosaurus => (0.89, 0.72, 0.55),
    };
    // A waiting bot still needs a readable round mouth, even on a wide jaw.
    f.half *= width + (1. - width) * f.round * 0.45;
    f.open *= opening + (1. - opening) * f.alert;
    // Carry the character into closed smiles without turning a frown into one.
    let quiet = f.smile.clamp(0., 1.) * (1. - f.joy);
    f.smile *= lift;
    f.smile += quiet
        * match species {
            Stegosaurus => 2.5,
            Ankylosaurus => 0.2,
            Brachiosaurus => 1.65,
            Raptor => 1.4,
            _ => 0.,
        };
}

// The lower snout and upper lip share the same two Bézier segments.
pub(super) fn draw(
    g: &mut Canvas,
    p: &Palette,
    a: &Acting,
    f: &Face,
    profile: &Profile,
    species: Species,
) {
    let x = profile.jaw;
    let dy = profile.dy;
    let fullness = match species {
        Rex => 0.,
        Stegosaurus => 0.2,
        Ankylosaurus => -0.37,
        Brachiosaurus => 0.58,
        Triceratops => -0.26,
        Carnotaurus => 0.81,
        Raptor => -0.27,
        Parasaurolophus => 0.51,
        Spinosaurus | Dilophosaurus => -0.12,
        Pachycephalosaurus | Amargasaurus => 0.35,
        Styracosaurus | Oviraptor | Therizinosaurus => -0.18,
        Corythosaurus => 0.42,
    };
    let gape = f.open * (1. + 0.04 * a.breath);
    let t = a.turn;
    let y = dy - 0.08 * gape
        + match species {
            Brachiosaurus => 72.8,
            Triceratops => 75.,
            Raptor => 75.2,
            Ankylosaurus => 77.6,
            _ => 76.6,
        };
    let w = f.half * 0.89;
    let wide = (w / 18.).min(1.) * (1. - f.round);
    let l = x - w * (1. - 0.25 * t * (1. - f.round));
    let r = x + w * (1. + 0.095 * t * (1. - f.round));
    let slope = wide * t;
    let smirk = if species == Raptor {
        2.35 * (f.smile / 3.).clamp(0., 1.)
    } else {
        0.
    };
    // The tip of the beak curves over the opening as the jaw drops.
    let dip = match species {
        Stegosaurus => 1.4,
        Triceratops => 4.5,
        Styracosaurus => 3.3,
        Oviraptor => 2.8,
        Therizinosaurus => 1.65,
        Ankylosaurus => -0.8,
        Parasaurolophus => -0.5,
        _ => 0.,
    } * (gape / 6.).min(1.)
        * (1. - f.round);
    let full = f.round + (1. - f.round) * fullness * (gape / 6.).min(1.);
    let yl = y - f.smile * (1. - 0.92 * slope) + 0.74 * slope + smirk;
    let yr = y - f.smile * (1. + 0.49 * slope) - 0.3 * slope - smirk * 0.74;
    let bow = if matches!(
        species,
        Triceratops | Styracosaurus | Oviraptor | Therizinosaurus
    ) {
        0.77 * dip
    } else {
        0.
    };
    let top = |start: crate::render::Curve| {
        start
            .c(
                l + (x - l) * 0.34,
                yl + (y - yl) * 0.65,
                x - (x - l) * 0.5,
                y + bow,
                x,
                y + dip,
            )
            .c(
                x + (r - x) * 0.5,
                y + bow,
                r - (r - x) * 0.17,
                yr + (y - yr) * 0.65,
                r,
                yr,
            )
    };
    let bottom = y + gape + 1.49;
    let lip = top(path(l, yl))
        .c(r + 0.56, yr - 0.23, r + 0.8, yr + 0.65, r + 0.2, yr + 1.17)
        .c(
            r - (r - x) * (0.33 - 0.37 * full),
            yr + 1.28 + (bottom - yr) * 0.68,
            x + w * (0.48 + 0.11 * full),
            bottom,
            x,
            bottom,
        )
        .c(
            x - w * (0.41 + 0.18 * full),
            bottom,
            l + (x - l) * (0.24 - 0.28 * full),
            yl + 1.6 + (bottom - yl) * 0.65,
            l - 0.26,
            yl + 1.2,
        )
        .q(l - 0.92, yl, l, yl)
        .close();
    g.shade(&lip, |u, v| {
        let inside = glow((u - x) / w, (v - y - 5.) / 11.);
        rgb(0x340d21).tint(LIP, inside)
    });
    g.within(&lip, |g| {
        if gape > 1.8 {
            let h = (gape - 1.8) * (0.99 - f.round * 0.42);
            let center = bottom + 0.12 * h;
            g.shade(&oval(x + 0.3, center, w * 0.615, h), |u, v| {
                let dx = (u - x) / (w * 0.615);
                let dy = (v - center) / h;
                rgb(0xf66478)
                    .tint(
                        0x920f26,
                        0.8 * (dx * dx + dy * dy) + 0.29 * glow(dx * 4., (dy + 0.93) * 2.7),
                    )
                    .tint(0xffbeaf, 0.78 * glow(dx * 1.07, (dy + 0.38) * 1.5))
            });
        }
        if matches!(
            species,
            Rex | Raptor | Carnotaurus | Spinosaurus | Dilophosaurus
        ) && f.joy > 0.
        {
            // Anchor each tooth on its own half of the curved upper lip.
            // As the muzzle turns, the far tooth slips behind it. Roll and
            // nod already move the entire jaw, including the clipping path.
            let turn = (t / 1.38).clamp(0., 1.);
            for (corner, gum, hidden) in [
                (l, y + (yl - y) * 0.16, turn * turn),
                (r, y + (yr - y) * 0.13, 0.),
            ] {
                let tx = x + (corner - x) * 0.46;
                let ty = gum - 4.9 * (1. - f.joy) - 3.55 * hidden;
                let radius = 3.12 * (1. - 0.23 * hidden);
                let height = 4.25;
                g.shade(&oval(tx, ty, radius, height), |u, v| {
                    let a = (u - tx) / radius;
                    let b = (v - ty) / height;
                    rgb(0xfffdf2).tint(
                        0x783c39,
                        0.53 * (a * a + b * b) + 0.13 - b * 0.52 - a * 0.13,
                    )
                });
            }
        }
    });
    // Keratin follows the same moving seam as the upper lip. The narrow
    // point, deep hook and flattened duck bill each have their own contour.
    let nx = 0.75 * profile.nose + 0.25 * x;
    let (beak, hue, warmth) = match species {
        Stegosaurus => (
            top(path(l, yl))
                .q(x + 10., y - 4., nx + 5., y - 6.)
                .q(nx - 1., y - 9., nx - 6., y - 5.)
                .q(nx - 9., y - 2., l, yl)
                .close(),
            0xffc46b,
            0.61,
        ),
        Oviraptor => (
            top(path(l, yl))
                .q(nx + 9., y - 10., nx, y - 11.)
                .q(nx - 8., y - 11., l, yl)
                .close(),
            0xffa941,
            0.92,
        ),
        Triceratops | Styracosaurus | Therizinosaurus => (
            top(path(l, yl))
                .c(x + 9., yr - 2., nx + 8., y - 9., nx, y - 10.)
                .c(nx - 6., y - 10., nx - 9., yl - 2., l, yl)
                .close(),
            0xffd690,
            0.84,
        ),
        Parasaurolophus | Corythosaurus => {
            let far = nx - 21.5 + 3.4 * t;
            let near = nx + 22. + 4.8 * t;
            (
                top(path(l, yl))
                    .q(near, yr + 2., near, y - 5.5)
                    .c(near - 1., y - 10., nx + 12., y - 9., nx + 7., y - 13.)
                    .q(nx, y - 17., nx - 7., y - 13.)
                    .c(nx - 12., y - 9., far, y - 8., far, y - 4.)
                    .q(far, yl + 0.6, l, yl)
                    .close(),
                0xff943e,
                0.8,
            )
        }
        _ => return,
    };
    let keratin = mix(p.skin, hue, warmth);
    g.shade(&beak, |u, v| {
        let h = v - y;
        let d = u - nx;
        rgb(keratin)
            .tint(0x7a3034, 0.25 + h * 0.031 + 0.0005 * d * d)
            .tint(0xfff1ba, 0.66 * glow(d / 11., (h + 6.) / 5.))
    });
}
