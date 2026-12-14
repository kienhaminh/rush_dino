//! Each eye has its own lid contour. The iris moves under it in head
//! coordinates, so a slanted eye needn't rotate its gaze with the lid.
use super::Face;
use crate::{
    Species::{self, *},
    model::{Acting, INK, Palette, mix},
    paint::{glow, rgb},
    render::{Canvas, oval, path},
};
use tiny_skia_path::Transform;

const WHITE: u32 = 0xfffefd;

pub(super) fn draw(
    g: &mut Canvas,
    f: &Face,
    a: &Acting,
    p: &Palette,
    side: f32,
    dy: f32,
    species: Species,
) {
    let t = a.turn;
    let wink = if side > 0. { a.wink } else { 0. };
    let blink = a.blink + (1. - a.blink) * wink;
    let near = side * t;
    // Half spacing, centre line, lid radius, opening and outer corner lift.
    let (span, line, radius, aperture, slant) = match species {
        Rex => (20.55, 52.7, 9.5, 0.89, 0.),
        Stegosaurus => (18.3, 51.8, 9.6, 0.81, 0.65),
        Ankylosaurus => (22.4, 52.8, 6.8, 0.54, -0.5),
        Brachiosaurus => (15.7, 47.6, 8.45, 0.94, -1.55),
        Triceratops => (20., 51.9, 10.6, 0.65, -2.3),
        Carnotaurus => (20.7, 50.8, 10., 0.74, 1.4),
        Raptor => (18.6, 51.2, 10.1, 0.62, 3.1),
        Parasaurolophus => (16.1, 48.7, 10.3, 0.88, 0.),
        Spinosaurus => (19.1, 51., 9.4, 0.68, 2.),
        Dilophosaurus => (18.8, 51., 10., 0.83, 1.6),
        Pachycephalosaurus => (21.2, 52., 7.8, 0.68, -0.7),
        Styracosaurus => (19.5, 52., 9.8, 0.68, -1.4),
        Oviraptor => (16., 49., 10.3, 0.93, 0.3),
        Amargasaurus => (17., 49.5, 9.2, 0.88, -1.),
        Therizinosaurus => (18.4, 51., 9.2, 0.58, 2.1),
        Corythosaurus => (17.3, 50., 9.7, 0.84, -0.8),
    };
    let x = 48. - 4.4 * t + side * (span - 0.4 * t);
    let y = line + dy - 1.3 * near + 0.6 * blink;
    let rx = radius + 1.22 * near;
    let ry = (f.height * aperture + 0.3 * near).max(0.) * (1. - blink);
    let close = (1. - ry / 3.).clamp(0., 1.);
    let curl = close * close * (3. - 2. * close);
    // A flat lower lid gives Stego smiling cheeks. Raptor's creases sweep
    // to a point, while Carno's nearly vertical sides echo its square jaw.
    let (roundness, edge, arch) = match species {
        Stegosaurus => (0.65, 0.66, 6.3),
        Ankylosaurus => (0.57, 0.55, 2.6),
        Brachiosaurus => (0.48, 0.57, 5.5),
        Triceratops => (0.61, 0.42, 3.7),
        Carnotaurus => (0.75, 0.76, 3.4),
        Raptor => (0.48, 0.36, 3.6),
        Parasaurolophus => (0.56, 0.56, 6.),
        Rex => (0.552, 0.552, 4.7),
        Spinosaurus | Therizinosaurus => (0.50, 0.42, 4.),
        Dilophosaurus | Oviraptor => (0.58, 0.53, 4.8),
        Pachycephalosaurus | Styracosaurus => (0.61, 0.54, 4.),
        Amargasaurus | Corythosaurus => (0.54, 0.56, 5.4),
    };
    let cheer = if species == Stegosaurus {
        0.72 * f.joy
    } else {
        0.
    };
    let lift = (f.arch * arch - 1.2 * blink * f.height / 13. + wink * 4.5) * curl;
    let w = rx - 1.25 * curl;
    let h = ry.max(1.3);
    let e = y + lift * 0.42 + cheer * ry * 0.52;
    let m = y - lift * 0.58;
    let rise = slant * side * (1. - 0.42 * curl);
    let k = w * (roundness + 0.12 * curl);
    let contour = |r: f32| {
        let hi = h + r;
        let lo = h + r - ry * cheer;
        let w = w + r;
        let left = e + rise;
        let right = e - rise;
        path(x - w, left)
            .c(x - w, left - hi * edge, x - k, m - hi, x, m - hi)
            .c(x + k, m - hi, x + w, right - hi * edge, x + w, right)
            .c(x + w, right + lo * edge, x + k, m + lo, x, m + lo)
            .c(x - k, m + lo, x - w, left + lo * edge, x - w, left)
            .close()
    };
    let rim = match species {
        Raptor => 0.85,
        Brachiosaurus | Stegosaurus => 0.76,
        _ => 0.5,
    };
    let visible = ((ry - 1.45) / 2.3).clamp(0., 1.);
    g.fill(0x211e49, &contour(rim * visible));
    if visible > 0. {
        let lid = contour(0.);
        let white = mix(INK, WHITE, visible);
        g.shade(&lid, |u, v| {
            let a = (u - x) / w;
            let b = (v - y) / h;
            let d = (a * a + b * b).min(1.);
            rgb(white).tint(0x482e3c, 0.2 * d * d + 0.69 * d.powi(10) * (-b).max(0.))
        });
        let [gx, gy] = a.gaze;
        // Preserve the catchlight when the far eye looks across the bridge.
        let shift = (1.88 * t - 0.58 * side + gx * 0.91) * (radius / 9.5).min(1.);
        let shift = if side < 0. && shift > 0.34 * rx {
            let room = 0.17 * rx;
            0.34 * rx + room * ((shift - 0.34 * rx) / room).tanh()
        } else {
            shift
        };
        let px = x + shift;
        let py = y + 0.08 + gy * 1.03 - cheer * 2.4;
        let (width, height, color) = match species {
            Rex => (0.83, 9.7, 0x736fff),
            Stegosaurus => (0.76, 8.2, 0xff9c54),
            Ankylosaurus => (1.01, 7.4, 0xb090fa),
            Brachiosaurus => (0.83, 11.6, 0x55e4ca),
            Triceratops => (0.76, 8.4, 0x83ce8c),
            Carnotaurus => (0.68, 8.1, 0xffb848),
            Raptor => (0.72, 7.5, 0xff76a9),
            Parasaurolophus => (0.89, 10.1, 0xffb057),
            Spinosaurus => (0.76, 8.2, 0x60d5d1),
            Dilophosaurus => (0.79, 8.7, 0xffb05a),
            Pachycephalosaurus => (0.83, 9., 0xffc078),
            Styracosaurus => (0.78, 8.5, 0xa2d582),
            Oviraptor => (0.83, 9., 0xff9db8),
            Amargasaurus => (0.85, 9.7, 0x85e0cf),
            Therizinosaurus => (0.75, 8.5, 0xd6c378),
            Corythosaurus => (0.87, 9.8, 0x81d4d0),
        };
        let r = (rx * width - 0.82 * f.alert).max(4.);
        let iris_h = height - f.alert;
        g.within(&lid, |g| {
            let iris = oval(px, py, r, iris_h);
            g.shade(&iris, |u, v| {
                let a = (u - px) / r;
                let b = (v - py) / iris_h;
                let d = a * a + b * b;
                let lum = glow(a + 0.43, (b - 0.66) * 1.43);
                let pupil = ((a - 0.14).powi(2) + (b + 0.10).powi(2)) / 0.59;
                let c = rgb(0x292451)
                    .tint(color, 0.28 + b * 0.62)
                    .tint(
                        0xf9f8ff,
                        0.88 * glow((a + 0.51) * 3.8, (b - 0.63) * 4.1) + 0.25 * lum,
                    )
                    .tint(0x100f1e, (1. - pupil) * 13. + 0.6)
                    .tint(0x0c0916, 0.93 * d.powi(8))
                    .tint(
                        0x847eb4,
                        0.24 * glow(a - 0.46, b + 0.43)
                            + 0.28 * glow((a - 0.25) * 2., (b - 0.55) * 3.),
                    );
                c.tint(INK, 1. - visible)
            });
            // Keep the highlights inside the pupil on smaller eyes and tucked lids.
            let shine = (r * 0.31).min(2.04).min(h * 0.27) * visible;
            let glint = (iris_h * 0.52).min(5.).min(h * (0.54 - cheer * 0.18));
            let offset = (r * 0.26).min(1.82);
            if shine > 0.06 {
                g.dot(WHITE, px + offset, py - glint, shine, shine * 1.035);
                if !g.small {
                    g.dot(
                        0xdad9ff,
                        px - 0.67 * offset,
                        py - glint * 0.5,
                        shine * 0.43,
                        shine * 0.43,
                    );
                }
            }
        });
    }
    let (brow_y, length, thickness, cant) = match species {
        Rex => (35.4, 1., 1., 6.),
        Stegosaurus => (36.8, 0.74, 0.86, 0.),
        Ankylosaurus => (40.8, 0.64, 0.76, 15.),
        Brachiosaurus => (29.8, 0.82, 0.72, 20.),
        Triceratops => (39., 1.04, 1.03, 19.),
        // Leave clearance for the inner end of this thick brow as it tips down.
        Carnotaurus => (36. - f.brow_clearance, 1.28, 1.24, -5.),
        Raptor => (38.6, 1.16, 0.77, -6.),
        Parasaurolophus => (33.3, 0.63, 0.9, 11.),
        Spinosaurus | Therizinosaurus => (37., 0.92, 0.78, -3.),
        Dilophosaurus => (36., 0.78, 0.83, 5.),
        // The high, round lid needs room under the angled writing brow.
        Oviraptor => (33. + 2. * blink, 0.78, 0.83, 5.),
        Pachycephalosaurus | Styracosaurus => (38., 0.88, 0.90, 12.),
        Amargasaurus | Corythosaurus => (34., 0.72, 0.78, 12.),
    };
    let by = brow_y + 0.49 * (f.brow - 24.) + dy * 0.67 + 1.4 * blink - near * 0.72;
    let mut tilt = side * (f.slope + cant) - 2.8 * t;
    if species == Carnotaurus {
        // Even at full frown a brow must fit between the lid and the horn.
        tilt = tilt.clamp(-24., 24.);
    }
    g.group(
        Transform::from_translate(x - 2.5 * side + 0.8 * t, by).pre_rotate(tilt),
        |g| {
            let arch = if side > 0. { 1.6 * t } else { 0. };
            // Tuck the outer tip below Carno's horn socket. Preserve the
            // inner end so the thick brow still clears the upper lid.
            let tuck = if species == Carnotaurus && side > 0. {
                (0.72 * t + 0.14 * (36. - by) - 0.032 * tilt).clamp(0., 1.2)
            } else {
                0.
            };
            let tail = arch - 1.75 * tuck;
            let brow = path(-6.8, 0.)
                .c(-4.3, -3.6 + arch, 1.4, -4.9 - tail, 5.4 - tuck, -1.8 - tail)
                .q(8. - tuck, 0.3 - tail, 6.2 - tuck, 0.2 - tail)
                .c(1.4, -1.2 - tail, -0.3, 0.7, -4.4, 2.3)
                .q(-7.2, 2.9, -6.8, 0.)
                .close();
            g.group(
                Transform::from_scale(side * (0.83 + 0.12 * near) * length, thickness),
                |g| {
                    g.shade(&brow, |u, v| {
                        rgb(p.dark)
                            .tint(0x15102f, 0.51 + v * 0.09)
                            .tint(0xa8aefa, 0.27 * glow(u / 7., v / 3.))
                    });
                },
            );
        },
    );
}
