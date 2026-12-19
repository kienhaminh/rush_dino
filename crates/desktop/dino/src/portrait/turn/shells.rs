//! Head plates, frills and horns. The shell and skull turn about the same
//! axis. Their intersection moves across the cheek as the nape comes into view.
use super::svg::{Art, curve, ease, mix, sample};
use crate::Species;

pub(super) fn draw(art: &mut Art, species: Species, a: f64, front: bool) {
    use Species::*;
    match species {
        Stegosaurus => plates(art, a, front),
        Ankylosaurus => {
            if front {
                armor(art, a);
            }
            cheek_spikes(art, a, front);
        }
        Pachycephalosaurus => dome(art, a, front),
        Carnotaurus => horns(art, species, a, front),
        Triceratops | Styracosaurus => {
            if !front {
                frill(art, a, species == Styracosaurus, false);
            }
            horns(art, species, a, front);
            if front && a > 44. {
                frill(art, a, species == Styracosaurus, true);
            }
        }
        _ => {}
    }
}

// Tracks follow front, three-quarter, profile, rear three-quarter and back.
fn track(a: f64) -> impl Fn([f64; 5]) -> f64 {
    move |[f, l, s, r, b]| sample(a, &[(0., f), (45., l), (90., s), (135., r), (180., b)])
}

// A round-ended cone mounted normal to its base. Local -Y points at the tip.
// Signed width keeps the sheen on the inside of each mirrored pair.
fn spike(art: &mut Art, base: [f64; 2], tip: [f64; 2], width: f64) {
    cone(art, base, tip, width, 0., 1.);
}

fn cone(art: &mut Art, [x, y]: [f64; 2], [tx, ty]: [f64; 2], width: f64, bend: f64, gloss: f64) {
    let angle = (tx - x).atan2(y - ty).to_degrees();
    let length = (tx - x).hypot(y - ty);
    art.group(
        &format!(
            "translate({x:.2} {y:.2}) rotate({angle:.2}) scale({:.4} {:.4})",
            width / 25.,
            length / 54.
        ),
        1.,
    );
    let d = curve(&[
        [-25., -4.],
        [-24. + 1.35 * bend, -23.],
        [-9., -54. + 0.43 * bend],
        [0., -54.],
        [9., -54. - 0.43 * bend],
        [24. + 1.35 * bend, -23.],
        [25., -4.],
        [26., 9.],
        [-26., 9.],
        [-25., -4.],
    ]);
    art.oval([0., 2.], [24., 7.], 0., "#642439", 0.27);
    let skin = art.tint.take();
    let ivory = art.radial(
        6. * gloss,
        -43.,
        55.,
        "0:fffaf0 42:ffebd2 78:f5d3ae 95:e4b891 100:d89e78",
    );
    art.fill(&d, &ivory);
    art.clip(&d);
    let edge = art.radial(
        3. * gloss,
        -23.,
        33.,
        "0:ffdfc1:0 81:ffdfc1:0 96:f4c596:0.73 100:fdd6ae:0.87",
    );
    art.fill(&d, &edge);
    art.tint = skin;
    art.oval(
        [9. * gloss + bend * 0.65, -33.],
        [3.4, 17.],
        -27. * gloss,
        "#fffefa",
        0.55,
    );
    art.close();
    art.close();
}

fn horns(art: &mut Art, species: Species, a: f64, front: bool) {
    let q = track(a);
    for near in [false, true] {
        let sign = if near { 1. } else { -1. };
        // Keep the silhouette behind the skull as its root rounds the brow.
        let reveal = if near {
            1. - ease(a, 106., 145.)
        } else {
            1. - ease(a, 20., 53.)
        };
        if (front && reveal == 0.) || (!front && reveal == 1.) {
            continue;
        }
        if front && reveal < 1. {
            let y = mix(15., 192., reveal);
            art.clip(&format!("M0 0H314V{y:.2} q-54 -52 -156 -54 H0Z"));
        }
        let (base, tip, radius, bend) = match (species, near) {
            (Species::Triceratops, true) => (
                [
                    q([99., 129., 186., 221., 218.]),
                    q([122., 126., 119., 122., 115.]),
                ],
                [
                    q([83., 113., 215., 244., 224.]),
                    q([68., 59., 56., 60., 33.]),
                ],
                26. + 3. * a.to_radians().sin(),
                q([-17., 10., 20., 16., 10.]),
            ),
            (Species::Triceratops, false) => (
                [
                    q([215., 237., 187., 159., 96.]),
                    q([122., 120., 119., 122., 115.]),
                ],
                [
                    q([231., 249., 215., 156., 90.]),
                    q([68., 61., 58., 62., 33.]),
                ],
                q([26., 23., 23., 24., 26.]),
                q([-17., -16., -20., 14., 10.]),
            ),
            (Species::Styracosaurus, true) => (
                [q([121., 163., 206., 202., 193.]), 104.],
                [q([111., 152., 215., 212., 203.]), 84.],
                11.,
                0.,
            ),
            (Species::Styracosaurus, false) => (
                [q([193., 223., 206., 154., 121.]), 104.],
                [q([203., 228., 215., 157., 111.]), 84.],
                11.,
                0.,
            ),
            (_, true) => (
                [
                    q([84., 100., 136., 214., 219.]),
                    q([76., 76., 80., 88., 90.]),
                ],
                [
                    q([55., 76., 117., 247., 243.]),
                    q([39., 35., 36., 48., 33.]),
                ],
                26.,
                0.,
            ),
            (_, false) => (
                [
                    q([230., 229., 138., 109., 95.]),
                    q([76., 76., 80., 87., 90.]),
                ],
                [
                    q([259., 264., 119., 93., 71.]),
                    q([39., 40., 39., 41., 33.]),
                ],
                q([26., 23., 24., 25., 26.]),
                0.,
            ),
        };
        cone(art, base, tip, radius * sign, bend, a.to_radians().cos());
        if front && reveal < 1. {
            art.close();
        }
    }
}

const SCALLOPS: &str = "M157 29 C135 29 121 41 111 58 C79 44 48 62 52 96 C23 101 11 134 28 161 C8 179 9 211 34 227 C30 253 47 267 68 266 C99 303 215 303 246 266 C267 267 284 253 280 227 C305 211 306 179 286 161 C303 134 291 101 262 96 C266 62 235 44 203 58 C193 41 179 29 157 29Z";
const SHIELD: &str = "M157 45 C125 45 128 65 97 68 C69 71 56 92 48 131 Q24 165 44 201 C48 262 96 288 157 288 C218 288 266 262 270 201 Q290 165 266 131 C258 92 245 71 217 68 C186 65 189 45 157 45Z";

fn frill(art: &mut Art, a: f64, purple: bool, front: bool) {
    let q = track(a);
    let side = a.to_radians().sin();
    let rear = ease(a, 88., 155.);
    let cx = q([157., 135., 115., 138., 157.]);
    let scale = q([1., 0.87, 0.59, 0.89, 1.]);
    if front {
        // Follow the skull's rounded temple. The upper edge of the frill
        // crosses the forehead first, the bottom corner trails the jaw.
        let x = sample(
            a,
            &[
                (44., -75.),
                (72., 28.),
                (90., 96.),
                (110., 151.),
                (135., 238.),
                (171., 337.),
            ],
        );
        let c = x + 86.;
        let l = x - 12.;
        let r = x + 17.;
        art.clip(&format!(
            "M-30 -30H{c}V90 C{r} 90 {l} 143 {x} 220 Q{r} 280 {l} 340 H-30Z"
        ));
    }
    let skew = -0.14 * side * (1. - rear);
    if purple && side > 0.28 {
        // The far set slides behind the solid frill, including the roots.
        frill_spikes(art, cx, scale, side, 1.);
    }
    art.group(
        &format!(
            "matrix({scale:.5} 0 {skew:.5} 1 {:.3} 0)",
            cx - 157. * scale - 160. * skew
        ),
        1.,
    );
    let (d, stops, rim, spot) = if purple {
        (
            SHIELD,
            "0:a95cbc 54:88459f 85:703484 100:ae6ac8",
            "0:e298f4 59:a85ec2 100:8d4aa9",
            "#c478dc",
        )
    } else {
        (
            SCALLOPS,
            "0:57b79a 54:329375 84:268266 100:65b99a",
            "0:97e4c3 59:4ea989 100:388e72",
            "#96f1be",
        )
    };
    let paint = art.radial(157. + 22. * side, 171., 150., stops);
    art.fill(d, &paint);
    art.clip(d);
    let light = art.linear(29., 152., rim);
    art.fill(d, &light);
    art.group("translate(7 6) scale(.955 .982)", 1.);
    art.fill(d, &paint);
    art.close();
    let center = 157. + side * 46.;
    let alpha = if purple { 0.62 } else { 0.93 };
    let radii = if purple {
        [19., 8.]
    } else {
        [12., 19. + rear * 4.]
    };
    art.oval([center, 68. + rear * 9.], radii, -10. * side, spot, alpha);
    for s in [-1., 1.] {
        let visible = if s < 0. {
            1.
        } else {
            1. - ease(side, 0.36, 0.96)
        };
        let size = 1. - 0.34 * side * s;
        let ox = 157. + 25. * side;
        let dots = if purple {
            [
                [62., 97., 12., 8., 38.],
                [95., 161., 11., 16., 10.],
                [38., 133., 14., 12., 16.],
            ]
        } else {
            [
                [55., 90., 10., 17., 38.],
                [98., 139., 10., 17., 49.],
                [109., 184., 9., 14., 79.],
            ]
        };
        for (i, [dx, y, rx, ry, angle]) in dots.into_iter().enumerate() {
            let opacity = if purple && i == 2 { rear } else { 1. };
            art.oval(
                [ox + dx * s * (1. - 0.17 * side), y + 12. * rear],
                [rx * size, ry],
                angle * s,
                spot,
                visible * alpha * opacity,
            );
        }
    }
    art.close();
    art.close();
    if purple {
        frill_spikes(art, cx, scale, side, -1.);
        if side < 0.72 {
            art.group("translate(0 0)", 1. - ease(side, 0.28, 0.72));
            frill_spikes(art, cx, scale, side, 1.);
            art.close();
        }
    }
    if front {
        art.close();
    }
}

fn frill_spikes(art: &mut Art, cx: f64, scale: f64, side: f64, sign: f64) {
    let depth = if sign > 0. { ease(side, 0.40, 1.) } else { 0. };
    let h = sign * scale * (1. - depth);
    let radius = (1. - sign * side * 0.16) * -sign;
    spike(
        art,
        [cx + 48. * h + 11. * side, 67. + 6. * depth],
        [cx + 59. * h + 16. * h * side, 20. - 6. * side + 37. * depth],
        radius * 22.,
    );
    spike(
        art,
        [cx + 102. * h + 5. * side, 121.],
        [cx + 139. * h - 10. * side, 108.],
        radius * 22.,
    );
    spike(
        art,
        [cx + 106. * h + 7. * side, 205.],
        [cx + 141. * h - 9. * side, 220.],
        radius * 20.,
    );
}

fn plates(art: &mut Art, a: f64, front: bool) {
    let side = a.to_radians().sin();
    let q = track(a);
    if front {
        let x = q([157., 195., 207., 216., 157.]);
        for k in [-1., 0., 1.] {
            let visibility = 1. - ease(a + k * 14., 55., 82.);
            if visibility <= 0. {
                continue;
            }
            let r = 10. - 3.5 * k.abs();
            let at = [
                x + k * (24. - 13. * side),
                108. + 4. * k.abs() + k * side * 5.,
            ];
            let paint = art.radial(
                at[0],
                at[1] - 0.48 * r,
                r * 1.35,
                "0:fff998 38:ffd341 73:ff9d00 100:d87005",
            );
            let w = 1. - ease(a, 43., 92.) * 0.46;
            art.oval(at, [r * w, r], -37. * side, &paint, visibility);
            art.oval(
                [at[0], at[1] - r * 0.54],
                [r * 0.43 * w, r * 0.23],
                14. * side,
                "#fffef0",
                visibility * visibility,
            );
        }
        if side < 0.25 {
            return;
        }
        let x = q([-25., 34., 52., 60., -17.]);
        art.clip(&format!("M-26 32H124V66 C86 86 {x} 134 {x} 220 H-26Z"));
    }
    // The two far plates turn edge-on and tuck under their partners.
    let far = 1. - ease(side, 0.72, 1.);
    if far > 0. {
        art.group("translate(0 0)", far);
        plate(
            art,
            [276. - 111. * side, 114.],
            44. - 29. * side,
            0.77 - 0.36 * side,
            0.91,
        );
        plate(
            art,
            [237. - 67. * side, 58.],
            27. - 17. * side,
            0.86 - 0.50 * side,
            1.02,
        );
        art.close();
    }
    plate(
        art,
        [38. - 27. * side, 114.],
        -44. + side * 10.,
        0.77 + 0.16 * side,
        0.91 + 0.29 * side,
    );
    plate(
        art,
        [77. - 26. * side, 58. - 4. * side],
        -27. - 5. * side,
        0.86 + 0.13 * side,
        1.02 + 0.10 * side,
    );
    plate(
        art,
        [157. - 16. * side, 19. - 3. * ease(a, 132., 180.)],
        -14. * side,
        1. - 0.12 * side,
        1.02 + 0.12 * side,
    );
    if front {
        art.close();
    }
}

fn plate(art: &mut Art, [x, y]: [f64; 2], angle: f64, w: f64, h: f64) {
    art.group(
        &format!("translate({x:.2} {y:.2}) rotate({angle:.2}) scale({w:.4} {h:.4})"),
        1.,
    );
    let paint = art.radial(0., 72., 73., "0:6f1b14 55:9f3125 92:c74f3c 100:eb8a6a");
    art.fill(
        "M-43 78 C-47 49 -23 12 -6 2 Q0 -2 6 2 C23 12 47 49 43 78 Q0 112 -43 78Z",
        &paint,
    );
    let flame = art.linear(14., 63., "0:ff7620 100:da4004");
    art.fill("M-13 73 Q-30 52 -16 31 Q-16 41 -10 50 Q-10 32 0 14 Q10 32 10 50 Q16 41 16 31 Q30 52 13 73Z", &flame);
    let ember = art.linear(24., 53., "0:ffbf1f 100:fb8105");
    art.fill("M-7 74 Q-14 51 0 24 Q14 51 7 74Z", &ember);
    art.close();
}

// A single continuous edge follows the brows and then the occipital ridge.
// Nesting three copies gives the shell a bright lip and a narrow contact shadow.
fn armor(art: &mut Art, a: f64) {
    let q = track(a);
    let x = q([157., 145., 136., 142., 157.]);
    let left = x - 122.;
    let right = q([279., 252., 231., 247., 279.]);
    let [u, v] = [
        q([101., 151., 193., 82., 101.]),
        q([126., 124., 123., 178., 187.]),
    ];
    let [m, n] = [
        q([157., 203., 216., 151., 157.]),
        q([154., 150., 131., 180., 205.]),
    ];
    let [j, k] = [
        q([213., 232., 220., 213., 213.]),
        q([126., 127., 129., 129., 187.]),
    ];
    let ly = q([166., 180., 189., 194., 173.]);
    let ry = q([166., 159., 151., 151., 173.]);
    let slope = 1. - ease(a, 52., 85.) * (1. - ease(a, 96., 151.));
    let outline = curve(&[
        [left, ly],
        [left - 6., 39.],
        [right + 6., 39.],
        [right, ry],
        [right - 11., ry + 20. * slope],
        [mix(j, right, 0.45), k],
        [j, k],
        [mix(j, m, 0.46), k],
        [mix(j, m, 0.65), n],
        [m, n],
        [mix(m, u, 0.35), n],
        [mix(m, u, 0.54), v],
        [u, v],
        [u - 30. - 35. * (1. - slope), v],
        [left + 11., ly + 20.],
        [left, ly],
    ]);
    let paint = art.radial(x, 87., 133., "0:e96184 55:bd385b 100:8c2944");
    art.fill(&outline, &paint);
    art.clip(&outline);
    for (offset, color) in [
        (5, "0:df4e75 100:992849"),
        (17, "0:ff91aa 100:be4060"),
        (23, "0:ed6388 100:aa3155"),
    ] {
        art.group(&format!("translate(0 -{offset})"), 1.);
        let g = art.linear(72., 115., color);
        art.fill(&outline, &g);
        art.close();
    }
    art.close();
    // The crown is always visible. Side bosses pass behind it on the far side.
    let side = a.to_radians().sin();
    let far = 1. - ease(side, 0.82, 1.);
    let center = q([157., 151., 139., 144., 157.]);
    boss(
        art,
        [q([224., 207., 174., 210., 224.]), 100. - 4. * side],
        [31., 19.],
        34.,
        far,
        true,
    );
    boss(
        art,
        [center, 83.],
        [41. + 7. * side, 30.],
        14. * side,
        1.,
        true,
    );
    boss(
        art,
        [
            q([90., 96., 90., 101., 90.]),
            q([100., 104., 111., 116., 100.]),
        ],
        [31. + 13. * side, 19. + 13. * side],
        -34. + 31. * side,
        1.,
        true,
    );
    let back = ease(a, 75., 167.);
    boss(
        art,
        [q([40., 40., 28., 59., 157.]), 134. + 24. * side],
        [47. * back.sqrt(), 36. * back.sqrt()],
        -18. * side,
        ease(back, 0., 0.3),
        true,
    );
}

// The near horns point at the viewer on their way around the cheek. Project
// their two halves separately so the tip rounds into a full, unbroken knob.
fn cheek_spikes(art: &mut Art, a: f64, front: bool) {
    let q = track(a);
    let side = a.to_radians().sin();
    for near in [false, true] {
        let root = if near {
            q([55., 68., 115., 232., 259.])
        } else {
            q([259., 245., 140., 77., 55.])
        };
        let reach = if near {
            sample(
                a,
                &[
                    (0., -38.),
                    (45., -55.),
                    (90., -61.),
                    (126., -52.),
                    (153., 0.),
                    (180., 38.),
                ],
            )
        } else {
            q([38., 34., 0., -31., -38.])
        };
        let exposure = if near {
            1.
        } else {
            1. - ease(side, 0.05, 0.44)
        };
        if (front && exposure == 0.) || (!front && exposure == 1.) {
            continue;
        }
        art.group("translate(0 0)", if front { exposure } else { 1. });
        for [dy, r, tilt] in [[0., 23., 8.], [49., 21., 3.]] {
            let x = root + if dy == 0. { 0. } else { reach * 0.14 };
            let y = 161. + dy + side * 10.;
            let radius = r * 0.42 + 10. * (1. - ease(reach.abs(), 0., 40.));
            let l = radius.max(-reach);
            let h = radius.max(reach);
            let skew = tilt * (reach / 38.).clamp(-1., 1.);
            let shape = curve(&[
                [x, y - r],
                [x - l * 0.59, y - r],
                [x - l, y - r * 0.53],
                [x - l, y + skew],
                [x - l, y + r * 0.25],
                [x - l * 0.36, y + r],
                [x, y + r],
                [x + h * 0.36, y + r],
                [x + h, y + r * 0.25],
                [x + h, y - skew],
                [x + h, y - r * 0.53],
                [x + h * 0.59, y - r],
                [x, y - r],
            ]);
            let g = art.radial(
                x + reach * 0.39,
                y - r * 0.79,
                2.1 * r,
                "0:fffcef 39:ffe6ca 79:e9bc94 100:ce8d64",
            );
            art.group("translate(0 3)", 0.22);
            art.fill(&shape, "#75223a");
            art.close();
            art.fill(&shape, &g);
            art.oval(
                [x + reach * 0.4, y - r * 0.6],
                [6. + reach.abs() * 0.22, 3.],
                reach * 0.18,
                "#fffefa",
                0.8,
            );
        }
        art.close();
    }
}

fn boss(art: &mut Art, [x, y]: [f64; 2], [rx, ry]: [f64; 2], angle: f64, opacity: f64, red: bool) {
    if opacity <= 0. {
        return;
    }
    art.group(
        &format!("translate({x:.2} {y:.2}) rotate({angle:.2}) scale({rx:.3} {ry:.3})"),
        opacity,
    );
    let (stops, glow) = if red {
        ("0:fa8ba6 29:d95575 74:a73351 100:831e38", "#ffb4c8")
    } else {
        ("0:f8b882 36:d7814b 75:b45c2e 100:8c3d1b", "#ffd8b7")
    };
    let g = art.radial(0., -0.86, 1.85, stops);
    art.oval([0., 0.13], [0.98, 1.01], 0., "#5b191f", 0.3);
    art.oval([0., 0.], [1., 1.], 0., &g, 1.);
    art.oval([0., -0.41], [0.72, 0.54], 0., glow, 0.12);
    art.oval([0., -0.68], [0.31, 0.16], 0., glow, 0.7);
    art.close();
}

fn dome(art: &mut Art, a: f64, front: bool) {
    let q = track(a);
    let side = a.to_radians().sin();
    let far = 1. - ease(side, 0.09, 0.5);
    let far_x = q([265., 215., 159., 205., 265.]);
    if !front {
        if far < 1. {
            dome_edge(art, far_x, 1., side, 1.);
        }
        return;
    }
    let rear = ease(a, 85., 154.);
    let x = q([157., 149., 131., 135., 157.]);
    let top = 29. - 9. * ease(a, 110., 180.);
    let left = x - 91. - 11. * side;
    let right = q([248., 217., 201., 222., 248.]);
    let ly = q([129., 146., 170., 157., 146.]);
    let ry = q([129., 120., 120., 133., 146.]);
    let apex = q([157., 188., 183., 185., 157.]);
    // The flange must reach under the forehead studs even when they turn
    // edge-on. Its seam sits below their centres in a three-quarter view.
    let y = q([96., 102., 111., 119., 137.]);
    let studs_y = q([96., 90., 96., 111., 137.]);
    let cap = curve(&[
        [left, ly],
        [left + 10., 53.],
        [x - 44., top],
        [x, top],
        [x + 44., top],
        [right - 10., 53.],
        [right, ry],
        [right - 26. + 17. * side, ry - 20.],
        [apex + 33. - 26. * side, y],
        [apex, y],
        [apex - 33., y],
        [left + 26., ly - 20.],
        [left, ly],
    ]);
    let base = art.radial(
        x,
        top + 43.,
        110.,
        "0:ffe1c0 46:facda4 84:de956b 100:c67f57",
    );
    art.fill(&cap, &base);
    art.clip(&cap);
    art.group("translate(0 -15)", 1.);
    let paint = art.radial(x, top + 35., 110., "0:ffe1c0 50:f2ba8e 100:cc815a");
    art.fill(&cap, &paint);
    art.close();
    art.oval([x, top + 15.], [26., 7.], -10. * side, "#fff7e9", 0.50);
    art.close();

    // A fan of large nodules wraps around the back. As each rounds the
    // temple it grows to its face-on size and exposes the next one.
    dome_edge(art, x - 108. + 13. * side, -1., side, 1.);
    if far > 0. {
        dome_edge(art, far_x, 1., side, far);
    }
    for h in [1., -1.] {
        let near = h > 0.;
        let ink = if near {
            ease(a, 40., 78.)
        } else {
            ease(a, 143., 177.)
        };
        let spot = if near {
            q([53., 61., 113., 209., 244.])
        } else {
            q([240., 240., 52., 52., 70.])
        };
        for [dx, dy, r] in [[0., 0., 12.], [17., 14., 8.], [-7., 23., 8.]] {
            art.oval(
                [spot + dx * h * (0.65 + 0.35 * side), 194. + dy],
                [r, 7.],
                (60. - 100. * side) * h,
                "#6b2a1b",
                0.49 * ink,
            );
        }
    }
    let width = 26. * ease(a, 0., 50.);
    boss(
        art,
        [
            q([72., 88., 119., 189., 215.]),
            q([130., 122., 134., 114., 131.]),
        ],
        [width, width + 2.],
        30. * a.to_radians().cos(),
        ease(a, 4., 39.),
        false,
    );
    boss(
        art,
        [q([55., 45., 36., 61., 99.]), 131. + 11. * side],
        [26., 28.],
        30. - 6. * side,
        rear,
        false,
    );
    boss(
        art,
        [q([39., 50., 69., 120., 157.]), 141. + 11. * side],
        [30. * ease(a, 32., 73.); 2],
        19. * side,
        ease(a, 39., 84.),
        false,
    );
    for k in [-1., 0., 1.] {
        let w = 1. - ease(a + k * 18., 56., 94.);
        if w > 0. {
            let r = 15. - k.abs() * 3.;
            boss(
                art,
                [
                    apex + k * (30. - 13. * side) * (0.4 + 0.6 * w),
                    studs_y + k.abs() * 4. - k * 8. * side,
                ],
                [r * (1. - 0.24 * side) * w.sqrt(), (r + 2.) * w.sqrt()],
                36. * k - 31. * side,
                ease(w, 0., 0.32),
                false,
            );
        }
    }
}

fn dome_edge(art: &mut Art, edge: f64, sign: f64, side: f64, visible: f64) {
    boss(
        art,
        [edge - 25. * sign, 92. + 22. * side],
        [19., 25.],
        32. * -sign,
        visible,
        false,
    );
    boss(
        art,
        [edge, 171. + 4. * side],
        [15., 22.],
        10. * -sign,
        visible,
        false,
    );
    boss(
        art,
        [edge - 8. * sign, 130. + 15. * side],
        [22., 26.],
        22. * -sign,
        visible,
        false,
    );
}
