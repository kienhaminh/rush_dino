//! The muzzle is part of the illuminated skull. The nasal ridge, nostrils
//! and jaw have different depths, so their parallax follows the head turn.
use super::Face;
use crate::{
    Species::{self, *},
    model::{self, Acting, Palette, mix},
    paint::{Color, glow, rgb},
    render::{Canvas, path},
};
use tiny_skia_path::Transform;

pub(super) struct Profile {
    pub jaw: f32,
    pub dy: f32,
    pub nose: f32,
    pub ridge: f32,
    pub width: f32,
    cheek: f32,
    chin: u32,
    species: Species,
}

impl Profile {
    pub fn new(species: Species, p: &Palette, a: &Acting) -> Self {
        // Projection of the jaw and the tip, height and breadth of the
        // nasal bridge, width of the throat, reflected colour under the chin.
        let (depth, reach, ridge, width, cheek, throat) = match species {
            Rex => (5.2, 10., 55., 23., 32., 0xe2dcff),
            Stegosaurus => (8., 13., 58., 13., 24., 0xffebbc),
            Ankylosaurus => (5., 9., 59., 23., 32., 0xf2e7ce),
            Brachiosaurus => (6., 10., 57., 15., 26., 0xfff6d9),
            Triceratops => (6.4, 12., 56., 17., 26., 0xffefc8),
            Carnotaurus => (4., 6.6, 55., 19., 29., 0xffd2a5),
            Raptor => (7.5, 16., 59., 18., 32., 0xffedf4),
            Parasaurolophus => (8., 12., 57., 14., 26., 0xffedc2),
            Spinosaurus => (7.5, 15., 58., 17., 27., 0xd5efdf),
            Dilophosaurus => (6.5, 13., 57., 17., 27., 0xffe2b8),
            Pachycephalosaurus => (5., 8., 56., 20., 30., 0xffe6bf),
            Styracosaurus => (6., 11., 56., 18., 27., 0xffeac8),
            Oviraptor => (6., 11., 57., 15., 25., 0xffe1b9),
            Amargasaurus => (6., 10., 57., 15., 25., 0xe3f4dc),
            Therizinosaurus => (7., 13., 58., 15., 26., 0xffead7),
            Corythosaurus => (7., 12., 57., 16., 27., 0xffe7bd),
        };
        Self {
            jaw: 48. - depth * a.turn,
            dy: 1.9 * a.nod - 0.28 * a.breath,
            nose: 48. - reach * a.turn,
            ridge,
            width,
            cheek,
            species,
            chin: mix(throat, p.skin, if species == Rex { 0.05 } else { 0.19 }),
        }
    }

    // The exact same wash is used above and below the eyes. Only the line of
    // occlusion against the iris should be visible when the snout rises.
    pub fn skin(&self, base: Color, p: &Palette, f: &Face, x: f32, y: f32) -> Color {
        let y = y - self.dy;
        if y < 37. {
            return base;
        }
        let u = (x - self.jaw) / self.cheek;
        let ridge = (x - self.nose) / self.width;
        let side = (x - self.jaw).abs();
        let cheek = 27.5 + (self.jaw - self.nose) * (if x < self.jaw { -0.65 } else { 0.28 });
        let roll = ((y - 59.) / 34.).clamp(0., 1.);
        let bridge = glow(ridge, (y - self.ridge - 6.) / 15.);
        let cheeks = glow((side - cheek) / (12. + f.blush), (y - 65.) / 9.);
        let sheen = glow(ridge * 1.9, (y - self.ridge - 5.3) / 5.);
        let hollow = glow((ridge.abs() - 1.) / 0.51, (y - 66.) / 12.);
        let shade = base
            .tint(p.dark, 0.26 * hollow + 0.22 * roll)
            .tint(0xfff4fa, 0.31 * bridge + 0.29 * sheen)
            .tint(0xffb0ce, (0.83 + f.blush * 0.36) * cheeks);
        let (rise, curve) = match self.species {
            Rex => (75.8, 10.),
            Stegosaurus => (74., 5.),
            Ankylosaurus => (76.7, 6.),
            Brachiosaurus => (70.4, 6.),
            Triceratops => (73., 3.),
            Carnotaurus => (76., 5.),
            Raptor => (75.4, 12.),
            Parasaurolophus => (73., 4.),
            Spinosaurus | Dilophosaurus => (75., 8.),
            Pachycephalosaurus | Styracosaurus => (74., 4.),
            Oviraptor | Therizinosaurus => (74., 5.),
            Amargasaurus | Corythosaurus => (72., 5.),
        };
        // Round the two ends into the cheek, tapering the far side as the
        // head turns. Keep the lower edge of the nose free of a hard seam.
        let v = (y - 82.) / 16.;
        let lip = y - rise + curve * u * u;
        let bib =
            ((lip + 1.7) * 0.42).clamp(0., 1.) * ((1.14 - u * u - v * v) * 3.65).clamp(0., 1.);
        let jaw_light = glow(u * 0.90, (y - 83.) / 16.);
        let bounce = glow(u * 1.35, (lip + 2.) / 7.);
        let jaw = shade.tint(p.dark, 0.3 * bounce).tint(self.chin, bib).tint(
            0x452157,
            bib * (0.18 + 0.24 * u * u - 0.38 * jaw_light + 0.17 * bounce),
        );
        if self.species == Raptor {
            let stripe = glow((side - 31.) / 23., (y - 65. + side * 0.49) / 8.);
            jaw.tint(p.dark, 0.96 * stripe)
        } else {
            jaw
        }
    }

    pub fn freckles(&self, g: &mut Canvas, p: &Palette, a: &Acting) {
        if g.marking != crate::Marking::Natural {
            return;
        }
        if !g.small {
            // Pigment follows the cheek, while the nares sit farther forward.
            let flecks: &[(f32, f32, f32)] = match self.species {
                Rex => &[(18., 66., 1.), (20.5, 67.5, 0.67), (16., 68., 0.73)],
                Stegosaurus => &[(17., 65., 1.6), (21., 63., 1.1), (21.5, 67., 0.95)],
                Brachiosaurus => &[(16., 65., 1.5), (19., 63.7, 0.86)],
                Raptor => &[(18., 65., 1.1), (21., 64., 0.8)],
                _ => &[],
            };
            for side in [-1., 1.] {
                let scale = 1. + 0.15 * side * a.turn;
                for &(x, y, r) in flecks {
                    g.dot(
                        mix(p.skin, p.dark, 0.48),
                        self.jaw + side * x * scale,
                        y + self.dy - 1.5 * side * a.turn,
                        r * scale,
                        r,
                    );
                }
            }
        }
    }

    fn nostril_shape(&self) -> (f32, f32, f32, f32, f32) {
        // A broad side-facing slit in the armour, a narrow opening near the
        // tip of the raptor's long nose or tiny nares above the cutting bill.
        match self.species {
            Rex => (10.2, 63.6, 2.25, 1.48, -39.),
            Stegosaurus => (6.5, 64.5, 1.83, 0.95, -17.),
            Ankylosaurus => (18.7, 66., 2.7, 1.31, -4.),
            Brachiosaurus => (7.3, 62.7, 1.86, 1.26, -55.),
            Triceratops => (9.7, 63.3, 2., 1.15, -33.),
            Carnotaurus => (8.1, 63.8, 2.35, 1.5, -18.),
            Raptor => (7.4, 65.3, 2.42, 0.94, -9.),
            Parasaurolophus => (6.15, 66.6, 1.89, 1.25, -48.),
            Spinosaurus => (10., 63.2, 2.5, 1.0, -22.),
            Dilophosaurus => (9., 63.5, 2.1, 1.1, -25.),
            Pachycephalosaurus => (8., 64., 1.8, 1.2, -25.),
            Styracosaurus => (9., 63., 1.8, 1.1, -32.),
            Oviraptor => (6.8, 63., 1.7, 1., -35.),
            Amargasaurus => (6.5, 62., 1.8, 1.2, -40.),
            Therizinosaurus => (7., 63., 1.8, 1., -30.),
            Corythosaurus => (6.5, 64., 1.9, 1.1, -38.),
        }
    }

    pub fn markings(&self, g: &mut Canvas, p: &Palette, a: &Acting) {
        let span = self.nostril_shape().0 - 0.55 * a.turn;
        crate::markings::draw(g, p, [self.jaw, self.dy], [self.nose, span], a.turn);
    }

    pub fn nostrils(&self, g: &mut Canvas, p: &Palette, a: &Acting) {
        let (span, line, length, height, angle) = self.nostril_shape();
        for side in [-1., 1.] {
            let near = side * a.turn;
            let x = self.nose + side * (span - 0.55 * a.turn);
            let y = self.dy + line - 1.12 * near;
            let length = length * (1. + 0.13 * near);
            let height = height * (1. + 0.045 * a.breath);
            let frame = Transform::from_translate(x, y)
                .pre_rotate(side * angle - 3. * a.turn)
                .pre_scale(side * length, height);
            g.group(frame, |g| {
                // Recess the upper edge. A short glint catches only the lower
                // lip, instead of outlining a hole all the way round.
                let slit = path(-1., 0.16)
                    .c(-0.96, -0.95, 0.36, -1.36, 1., -0.46)
                    .c(1.29, 0., 0.04, 0.97, -0.45, 0.83)
                    .q(-1., 0.77, -1., 0.16)
                    .close();
                if !g.small {
                    g.group(Transform::from_translate(0., 0.39), |g| {
                        g.fill(mix(p.skin, 0xfff0df, 0.43), &slit)
                    });
                }
                g.shade(&slit, |x, y| {
                    rgb(p.dark).tint(0x190f29, 0.64 - 0.36 * y - 0.14 * x)
                });
            });
        }
        if matches!(self.species, Triceratops | Styracosaurus) {
            model::nose_horn(
                g,
                p,
                self.nose + 0.26 * (self.jaw - self.nose),
                self.dy + 64.,
            );
        }
    }
}
