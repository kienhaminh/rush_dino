//! Pose landmarks measured in sheet space at the front, profile and nape.
//! The head, muzzle, two eye orbits and cranial ornaments turn at different
//! radii. Far features travel behind the silhouette instead of swapping views.
use super::{
    Appearance, Art, Pose, features,
    svg::{curve, mix, sample},
};
use crate::Species::{self, *};

struct Design {
    skull: [[f64; 4]; 3],
    skin: &'static str,
    chin: &'static str,
}

fn design(species: Species) -> Design {
    // Centre X, half-width, crown, jaw. Pigments run from key light to bounce.
    let (skull, skin, chin) = match species {
        Stegosaurus => (
            [
                [157, 118, 82, 294],
                [140, 106, 78, 289],
                [157, 112, 77, 288],
            ],
            "0:ffdf69 50:ffc340 88:e78a1f 100:ffae32",
            "0:fff9ce 62:ffe5ab 100:f2b168",
        ),
        Ankylosaurus => (
            [
                [157, 119, 74, 282],
                [141, 111, 79, 284],
                [157, 118, 70, 282],
            ],
            "0:ffafa0 56:ff8c7e 87:da5c57 100:f98572",
            "0:fff6df 62:ffe3c8 100:f9ae87",
        ),
        Brachiosaurus => (
            [[157, 108, 24, 296], [145, 99, 25, 294], [157, 103, 25, 292]],
            "0:86eee1 48:48cfcf 89:1ca3a1 100:52c9c3",
            "0:ffffec 60:fff3d8 100:e0b79e",
        ),
        Triceratops => (
            [[157, 106, 88, 291], [173, 92, 83, 288], [157, 96, 84, 281]],
            "0:a9f4d1 55:5ad5ac 88:31aa86 100:71dba9",
            "0:f7ffe9 58:d1efcb 100:92c89f",
        ),
        Carnotaurus => (
            [
                [157, 121, 42, 291],
                [138, 113, 45, 290],
                [157, 118, 42, 285],
            ],
            "0:ff7b7f 48:ee424c 84:c02137 100:e44451",
            "0:fff1d8 63:ffe1c6 100:f8b39b",
        ),
        Raptor => (
            [[157, 110, 87, 289], [141, 99, 84, 286], [157, 111, 87, 287]],
            "0:ff9fc2 42:fa669f 88:cd3470 100:ef5994",
            "0:fff2ed 56:ffe3e8 100:e79fae",
        ),
        Parasaurolophus => (
            [
                [157, 111, 87, 287],
                [147, 102, 86, 282],
                [157, 110, 81, 286],
            ],
            "0:e9c6ff 53:c594f0 89:9862c5 100:c393ef",
            "0:fff7f7 57:f9e4fc 100:d4b6dd",
        ),
        Spinosaurus => (
            [
                [157, 113, 90, 301],
                [145, 99, 91, 289],
                [157, 108, 113, 287],
            ],
            "0:91afff 55:6a8def 89:455fc3 100:789aef",
            "0:fffaff 58:f1eaff 100:b8b6e3",
        ),
        Dilophosaurus => (
            [
                [157, 117, 90, 294],
                [143, 111, 88, 285],
                [157, 112, 94, 288],
            ],
            "0:ffbf58 52:ff902e 89:e36521 100:ff9637",
            "0:fff7d9 55:ffdec4 100:f8ad84",
        ),
        Pachycephalosaurus => (
            [
                [157, 119, 88, 290],
                [141, 108, 89, 290],
                [157, 116, 84, 285],
            ],
            "0:e2885c 55:b75936 85:8f3926 100:bd5d3a",
            "0:fff4db 58:ffdeb6 100:d49775",
        ),
        Styracosaurus => (
            [[157, 107, 84, 287], [169, 100, 80, 283], [157, 97, 80, 278]],
            "0:c981dc 53:a854bb 88:823998 100:ab63ca",
            "0:fff4ff 60:f3c4f3 100:bc7dc9",
        ),
        Oviraptor => (
            [
                [157, 113, 80, 290],
                [146, 112, 77, 288],
                [157, 114, 78, 280],
            ],
            "0:fff5df 51:ffdcba 89:eaaa85 100:ffd4b3",
            "0:fff7e9 58:ffe3c9 100:f9b996",
        ),
        Amargasaurus => (
            [
                [157, 114, 37, 291],
                [142, 112, 40, 289],
                [157, 116, 38, 288],
            ],
            "0:bfdaff 47:90a9cc 88:647e9c 100:90aaca",
            "0:effff9 63:d3f3eb 100:94bfba",
        ),
        Therizinosaurus => (
            [
                [157, 116, 92, 294],
                [144, 111, 90, 291],
                [157, 111, 91, 291],
            ],
            "0:e3ee76 54:b8d535 90:8da31b 100:b5cf35",
            "0:fffdd0 61:fbf1b6 100:d4c672",
        ),
        Corythosaurus => (
            [
                [157, 115, 79, 290],
                [146, 108, 80, 290],
                [157, 111, 77, 281],
            ],
            "0:908bca 53:645e97 84:433c71 100:69639a",
            "0:fff7ff 57:eedbf1 100:b69fcb",
        ),
        Rex => unreachable!(),
    };
    Design {
        skull: skull.map(|row| row.map(f64::from)),
        skin,
        chin,
    }
}

pub(super) struct Head {
    pub species: Species,
    pub pose: Pose,
    pub a: f64,
    pub dir: f64,
    pub x: f64,
    pub r: f64,
    pub top: f64,
    pub bottom: f64,
    pub side: f64,
}
impl Head {
    pub fn at(&self, values: [f64; 5]) -> f64 {
        sample(
            self.a,
            &[
                (0., values[0]),
                (45., values[1]),
                (90., values[2]),
                (135., values[3]),
                (180., values[4]),
            ],
        )
    }

    fn contour(&self) -> String {
        let Self {
            x,
            r,
            top,
            bottom,
            side,
            ..
        } = *self;
        let (shoulder, cheek, chin) = match self.species {
            Brachiosaurus => (0.44, 0.71, 0.64),
            Raptor => (0.68, 0.54, 0.25),
            Triceratops | Styracosaurus => (0.69, 0.67, 0.77),
            Amargasaurus => (0.65, 0.61, 0.56),
            Spinosaurus => (0.72, 0.62, 0.36),
            Ankylosaurus => (0.73, 0.63, 0.73),
            Carnotaurus => (0.69, 0.61, 0.77),
            _ => (0.68, 0.65, 0.66),
        };
        let h = bottom - top;
        let y = top + h * cheek;
        let w = r * mix(shoulder, 0.61, side * 0.6);
        let ch = r * mix(chin, 0.62, side);
        let t = x + 5. * side;
        let b = x + side * 7.;
        curve(&[
            [t, top],
            [t - w, top],
            [x - r, y - h * 0.33],
            [x - r, y],
            [x - r, y + h * 0.22],
            [b - ch, bottom],
            [b, bottom],
            [b + ch, bottom],
            [x + r, y + h * 0.2],
            [x + r, y],
            [x + r, y - h * 0.33],
            [t + w, top],
            [t, top],
        ])
    }

    pub fn chin_paint(&self, art: &mut Art) -> String {
        let paint = design(self.species).chin;
        let x = self.x + self.at([0., 54., 96., 125., 191.]);

        let y = self.bottom - self.at([92., 92., 89., 81., 65.]);
        art.radial(x, y + 26., 113., paint)
    }

    fn chin(&self, art: &mut Art) {
        let shade = self.chin_paint(art);
        let x = self.x + self.at([0., 54., 96., 125., 191.]);
        let w = self.at([self.r * 0.86, 92., 76., 49., 29.]);
        let y = self.bottom - self.at([92., 92., 89., 81., 65.]);
        let h = 128.;
        art.fill(
            &curve(&[
                [x, y + 18.],
                [x - w * 0.36, y + 15.],
                [x - w, y - 18.],
                [x - w, y + 36.],
                [x - w, y + h],
                [x - w * 0.52, y + h],
                [x, y + h],
                [x + w * 0.86, y + h],
                [x + w, y + 86.],
                [x + w, y + 36.],
                [x + w, y - 18.],
                [x + w * 0.36, y + 15.],
                [x, y + 18.],
            ]),
            &shade,
        );
    }
    fn gear(&self, art: &mut Art, front: bool) {
        super::shells::draw(art, self.species, self.a, front);
        super::plumes::draw(art, self.species, self.a, front, self.dir);
    }
}

pub(super) fn draw(art: &mut Art, appearance: Appearance, pose: Pose) {
    let species = appearance.species;
    let signed = (pose.yaw + 180.).rem_euclid(360.) - 180.;
    let a = signed.abs();
    let dir = if signed < -1e-7 { -1. } else { 1. };
    let side = a.to_radians().sin();
    let d = design(species);
    let [x, r, top, bottom] = std::array::from_fn(|i| {
        let [f, p, b] = d.skull.map(|row| row[i]);
        mix(if a <= 90. { f } else { b }, p, side * side)
    });
    let head = Head {
        species,
        pose,
        a,
        dir,
        x,
        r,
        top,
        bottom,
        side,
    };
    let outline = head.contour();
    art.group(
        &format!(
            "translate(157 {:.3}) rotate({:.3}) scale({dir} {:.5}) translate(-157 -157)",
            157. + pose.lift,
            pose.roll,
            1. - pose.nod.abs() * 0.0015
        ),
        1.,
    );
    head.gear(art, false);
    let shift = pose.nod * a.to_radians().cos();
    let nod = format!("translate(0 {shift:.3})");
    if a > 74. && a < 169. {
        art.group(&nod, 1.);
        features::muzzle(art, &head, false);
        art.close();
    }
    let body = art.radial(x + side * 20., top + 36., bottom - top + 13., d.skin);
    art.fill(&outline, &body);
    art.clip(&outline);
    let rim = art.linear(top, 88., "0:ffffff:0.18 91:ffffff:0");
    art.group(
        &format!("translate(0 4) translate({x:.2} 0) scale(.96 1) translate(-{x:.2} 0)"),
        1.,
    );
    art.fill(&outline, &rim);
    art.close();
    art.group(&nod, 1.);
    head.chin(art);
    features::markings(art, &head);
    art.close();
    art.close();
    head.gear(art, true);
    art.group(&nod, 1.);
    art.clip(&outline);
    features::eyes(art, &head);
    art.close();
    features::tufts(art, &head);
    features::muzzle(art, &head, true);
    art.clip(&outline);
    features::cheeks(art, &head, appearance.marking);
    art.close();
    art.close();
    art.close();
}
