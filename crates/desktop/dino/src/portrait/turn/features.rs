//! The eye paintings are the original named SVG layers, with independent
//! projected orbits. The skin patterns rotate on the skull, under the eyes.
use super::{
    Art,
    face::Head,
    svg::{ease, mix, sample},
};
use crate::{
    Marking,
    Species::{self, *},
    portrait::{acting, artwork},
};
use std::sync::OnceLock;

struct Eye {
    white: &'static str,
    iris: &'static str,
    end: &'static str,
    brow: &'static str,
}
struct Eyes {
    defs: String,
    eyes: [Eye; 2],
}

fn paintings(species: Species) -> &'static Eyes {
    static PAIRS: [OnceLock<Eyes>; 16] = [const { OnceLock::new() }; 16];
    PAIRS[species as usize].get_or_init(|| {
        let xml = artwork::SOURCES[species as usize];
        let doc = usvg::roxmltree::Document::parse(xml).expect("portrait XML");
        let part = |id: &str| {
            doc.descendants()
                .find(|n| n.attribute("id").is_some_and(|v| v.ends_with(id)))
                .expect("named eye")
                .range()
        };
        let eyes = [("-eyeL", "-lookL", "-browL"), ("-eyeR", "-lookR", "-browR")].map(
            |(eye, look, brow)| {
                let area = part(eye);
                let iris = part(look);
                Eye {
                    white: &xml[area.start..iris.start],
                    iris: &xml[iris.clone()],
                    end: &xml[iris.end..area.end],
                    brow: &xml[part(brow)],
                }
            },
        );
        let mut defs = String::from("<defs>");
        let region = &xml[part("-eyeL").start..part("-browR").end];
        for node in doc
            .descendants()
            .find(|n| n.has_tag_name("defs"))
            .unwrap()
            .children()
        {
            if let Some(id) = node.attribute("id")
                && region.contains(&format!("#{id})"))
            {
                defs.push_str(&xml[node.range()]);
            }
        }
        defs.push_str("</defs>");
        Eyes { defs, eyes }
    })
}

pub(super) fn eyes(art: &mut Art, h: &Head) {
    if h.a >= 116. {
        return;
    }
    let [l, r, radius, y, ..] = acting::anchors(h.species).map(f64::from);
    let eyes = paintings(h.species);
    art.push(&eyes.defs);
    let open = 1. - h.pose.blink;
    let edge = h.x + h.r;
    for i in 0..2 {
        let near = i == 0;
        let (x, w, alpha) = if near {
            (
                sample(
                    h.a,
                    &[
                        (0., l),
                        (45., 151.),
                        (90., edge - 37.),
                        (108., edge - 4.),
                        (116., edge + 12.),
                    ],
                ),
                h.at([1., 1., 0.71, 0.16, 0.]),
                1. - ease(h.a, 99., 115.),
            )
        } else {
            (
                sample(
                    h.a,
                    &[
                        (0., r),
                        (30., edge - 39.),
                        (45., edge - 23.),
                        (68., edge + 10.),
                    ],
                ),
                sample(h.a, &[(0., 1.), (32., 0.78), (52., 0.44), (68., 0.22)]),
                1. - ease(h.a, 50., 68.),
            )
        };
        if alpha < 0.001 {
            continue;
        }
        // Preserve the screen-space eye painting and catchlight direction
        // as the parent rig reflects across its frontal axis.
        let index = if h.dir < 0. { 1 - i } else { i };
        let k = &eyes.eyes[index];
        let at = [l, r][index];
        let dy = h.side
            * if matches!(h.species, Ankylosaurus | Triceratops) {
                -6.
            } else {
                -1.
            };
        let gaze = h.pose.gaze + h.dir * h.side * 5.6;
        let w = w * h.dir;
        art.group(
            &format!(
                "translate({x:.2} {:.2}) scale({w:.4} 1) translate({:.3} {neg_y:.2})",
                y + dy,
                -at,
                neg_y = -y
            ),
            alpha,
        );
        let covered = !near && matches!(h.species, Dilophosaurus | Oviraptor);
        if covered {
            art.group("translate(0 0)", 1. - ease(h.a, 11., 34.));
        }
        art.push(k.brow);
        if covered {
            art.close();
        }
        if open > 0.06 {
            let scale = open.max(0.08);
            art.group(
                &format!("translate(0 {:.2}) scale(1 {scale:.4})", y * (1. - scale)),
                ease(open, 0.06, 0.23),
            );
            art.push(k.white);
            // Keep the pupils round through a blink; the moving eye clips the iris.
            let inv = 1. / scale.max(0.16);
            art.group(
                &format!(
                    "translate({gaze:.2} {:.2}) scale(1 {inv:.4})",
                    y * (1. - inv)
                ),
                1.,
            );
            art.push(k.iris);
            art.close();
            art.push(k.end);
            art.close();
        }
        if open < 0.28 {
            art.group(
                &format!("translate({at} {y}) scale({:.3} 1)", radius / 30.),
                1. - ease(open, 0.06, 0.28),
            );
            art.fill(
                "M-29 5 Q-1 -19 29 5 Q31 10 26 9 Q0 -5 -26 9 Q-31 10 -29 5Z",
                "#35203d",
            );
            art.close();
        }
        art.close();
    }
}

pub(super) fn markings(art: &mut Art, h: &Head) {
    let Head {
        a,
        x,
        r,
        top,
        species,
        side,
        ..
    } = *h;
    let facing = 1. - ease(a, 64., 97.);
    let rear = ease(a, 72., 155.);
    let cx = x + side * r * 0.94;
    if !matches!(
        species,
        Ankylosaurus
            | Pachycephalosaurus
            | Parasaurolophus
            | Dilophosaurus
            | Therizinosaurus
            | Raptor
            | Spinosaurus
    ) {
        art.oval(
            [x + side * 14., top + 16.],
            [21., 6.],
            -14. * side,
            "#fff9ec",
            0.48 * (1. - rear),
        );
    }
    match species {
        Brachiosaurus | Therizinosaurus => {
            let color = if species == Brachiosaurus {
                "#009e99"
            } else {
                "#66771b"
            };
            let cy = if species == Brachiosaurus { 63. } else { 111. };
            for (k, rad) in [7., 5., 3.4].into_iter().enumerate() {
                let sz = if species == Brachiosaurus {
                    rad
                } else {
                    rad * 0.68
                };
                art.oval(
                    [cx, cy + 17. * k as f64],
                    [sz * (1. - 0.45 * side), sz],
                    0.,
                    color,
                    facing,
                );
            }
        }
        Carnotaurus | Dilophosaurus | Parasaurolophus | Corythosaurus | Raptor => {
            let (color, cy) = match species {
                Carnotaurus => ("#9e1c32", 92.),
                Dilophosaurus => ("#d44a26", 123.),
                Parasaurolophus => ("#945ac7", 145.),
                Corythosaurus => ("#353065", 155.),
                _ => ("#be1f64", 105.),
            };
            for sign in [-1.0_f64, 1.] {
                let u = a.to_radians() + sign * 2.14;
                let show = ease(u.cos(), -0.51, 0.02);
                let center = x + r * u.sin();
                let flip = -sign;
                art.group(
                    &format!(
                        "translate({center:.2} {cy}) scale({:.3} 1)",
                        flip * (0.67 + 0.33 * u.cos().abs())
                    ),
                    show,
                );
                if species == Carnotaurus {
                    art.fill(
                        "M-78 -44 C-13 -57 52 -41 63 -14 C66 4 13 -21 -42 24Z",
                        color,
                    );
                    art.oval([-10., 68.], [38., 14.], -24., color, 0.89);
                    art.oval([-31., 112.], [20., 12.], -45., color, 0.85);
                    art.oval([35., 100.], [15., 9.], -28., color, 0.8);
                } else if species == Raptor {
                    art.fill(
                        "M-77 0 Q4 -28 67 11 Q5 -5 -72 23Z M-76 31 Q-8 10 53 40 Q-30 24 -64 54Z",
                        color,
                    );
                } else {
                    art.fill(
                        "M-64 30 Q-19 -17 69 2 Q-4 6 -50 66Z M-44 77 Q-14 37 43 38 Q9 50 -24 116Z",
                        color,
                    );
                }
                art.close();
            }
            if species == Carnotaurus || species == Raptor {
                art.group(
                    &format!("translate({cx:.3} {top}) scale({:.3} 1)", 1. - side * 0.55),
                    facing,
                );
                if species == Raptor {
                    art.fill(
                        "M-9 0 H9 L0 50Z M-37 -2 L-21 3 L-12 44Z M37 -2 L21 3 L12 44Z",
                        color,
                    )
                } else {
                    art.fill("M-28 0 Q-28 20 0 43 Q28 20 28 0Z", color)
                }
                art.close();
            }
        }
        Oviraptor | Amargasaurus => {
            for sign in [-1.0_f64, 1.] {
                let spots = species == Oviraptor;
                let phase = if spots { 1.84 } else { 0. };
                for k in 0..if spots { 3 } else { 2 } {
                    let u = a.to_radians()
                        + sign
                            * (phase
                                + if spots {
                                    [0., 0.22, -0.16][k]
                                } else {
                                    0.17 + 0.37 * k as f64
                                });
                    let y = if spots {
                        [136., 168., 171.][k]
                    } else {
                        59. + 8. * k as f64
                    };
                    let opacity = if spots {
                        ease(u.cos(), -0.14, 0.29)
                    } else {
                        ease(u.cos().abs(), 0.12, 0.35)
                    };
                    art.oval(
                        [x + r * u.sin() * if spots { 0.93 } else { 0.71 }, y],
                        [if spots { 16. } else { 11. }, if spots { 9. } else { 12. }],
                        -sign * 25.,
                        if spots { "#f37492" } else { "#526c8e" },
                        opacity * 0.84,
                    );
                }
            }
        }
        Spinosaurus => {
            for i in 0..3 {
                art.oval(
                    [cx, 105. + i as f64 * 14.],
                    [(26. - 6. * i as f64) * (1. - side * 0.62), 4.5],
                    0.,
                    "#314eac",
                    facing,
                );
            }
        }
        _ => {}
    }
}

pub(super) fn cheeks(art: &mut Art, h: &Head, mark: Marking) {
    let [_, _, radius, y, ..] = acting::anchors(h.species).map(f64::from);
    let cy = if matches!(h.species, Therizinosaurus | Oviraptor) {
        219.
    } else {
        y + radius + 12.
    };
    if h.species == Corythosaurus {
        let track = h.at([157., 214., h.x + h.r + 8., 300., 340.]);
        for i in [-1.0_f64, 0., 1.] {
            let x = track + i * 21. * (1. - 0.48 * h.side);
            let y = 96. + 3. * i.abs();
            let opacity = 1. - ease(h.a, 58. - i * 12., 86. - i * 13.);
            let bead = art.radial(x - 1., y - 3., 10., "0:fffdd4 54:ffe278 100:e88d34");
            let r = 7. - 1.7 * i.abs();
            art.oval([x, y], [r * (1. - 0.41 * h.side), r], 0., &bead, opacity);
        }
    }
    let pink = match h.species {
        Raptor | Therizinosaurus => "#ffb1b7",
        _ => "#ff94ae",
    };
    for sign in [-1.0_f64, 1.] {
        let near = sign < 0.;
        let alpha = if near {
            if matches!(h.species, Triceratops | Styracosaurus) {
                1. - ease(h.a, 108., 135.)
            } else {
                1. - ease(h.a, 122., 148.)
            }
        } else {
            1. - ease(h.a, 9., 31.)
        };
        if alpha < 0.002 {
            continue;
        }
        let dist = if matches!(h.species, Therizinosaurus | Oviraptor) {
            0.66
        } else {
            0.74
        };
        let x = if near {
            h.at([
                157. - h.r * dist,
                126.,
                h.x + h.r - 61.,
                h.x + h.r - 11.,
                h.x + h.r,
            ])
        } else {
            sample(
                h.a,
                &[
                    (0., 157. + h.r * dist),
                    (45., h.x + h.r - 5.),
                    (67., h.x + h.r + 27.),
                ],
            )
        };
        let scale = if near {
            1. - 0.38 * ease(h.a, 88., 138.)
        } else {
            1. - 0.5 * ease(h.a, 0., 55.)
        };
        art.group(
            &format!("translate({x:.2} {cy:.2}) scale({scale:.3} 1)"),
            alpha,
        );
        if h.species == Dilophosaurus {
            for (dx, dy, r) in [(-10., -4., 5.), (2., 6., 6.), (11., -7., 4.)] {
                art.oval([dx, dy], [r, r], 0., "#ffe961", 1.);
            }
        } else {
            art.oval([0., 0.], [18., 10.], sign * 9., pink, 0.89);
            for i in [-5., 1.] {
                art.oval([i * h.dir, -1.], [2., 3.5], -22. * h.dir, "#fff3eb", 0.93);
            }
        }
        if mark != Marking::Natural {
            for i in [-1., 0., 1.] {
                let (size, angle) = match mark {
                    Marking::Stripes => (4.5, 23.),
                    Marking::Petals => (4., i * 33.),
                    _ => (2., 0.),
                };
                art.oval(
                    [6. * i, -14. + i.abs() * 1.5],
                    [1.8, size],
                    angle,
                    "#47224b",
                    0.34,
                )
            }
        }
        art.close();
    }
}

/// Top, hinge, dropped centre, jaw tip and half-width. The profile
/// changes the hinge position independently of the projecting bill tip.
fn bill(species: Species) -> ([f64; 6], &'static str) {
    let (params, pigment) = match species {
        Stegosaurus => (
            [182, 217, 245, 282, 49, 297],
            "0:fffaaf 55:ffe476 100:ef992a",
        ),
        Ankylosaurus => (
            [182, 219, 235, 268, 58, 299],
            "0:ffb49a 54:ff9075 100:d9534a",
        ),
        Brachiosaurus => (
            [180, 213, 246, 279, 57, 286],
            "0:fffbee 60:fff0db 100:edc69f",
        ),
        Triceratops => (
            [222, 241, 265, 291, 44, 284],
            "0:fff694 50:ffda4e 100:fb9020",
        ),
        Carnotaurus => (
            [153, 209, 218, 278, 67, 294],
            "0:ff8d83 56:fa5956 100:cd263e",
        ),
        Raptor => (
            [198, 218, 245, 281, 70, 306],
            "0:ffacc7 56:ff72a3 100:c9356a",
        ),
        Parasaurolophus => (
            [195, 224, 235, 281, 64, 304],
            "0:ffda87 60:ffab48 100:ed7238",
        ),
        Spinosaurus => (
            [184, 223, 245, 287, 67, 306],
            "0:91b7ff 58:7695ff 100:4960c3",
        ),
        Dilophosaurus => (
            [183, 220, 244, 280, 64, 298],
            "0:ffc26a 50:ff9139 100:e06023",
        ),
        Pachycephalosaurus => (
            [171, 215, 241, 278, 59, 297],
            "0:e39468 55:c96d45 100:90422b",
        ),
        Styracosaurus => (
            [187, 220, 242, 276, 46, 284],
            "0:fff9ac 58:ffda5c 100:ee8922",
        ),
        Oviraptor => (
            [173, 211, 229, 274, 45, 286],
            "0:ffb871 58:ff8c38 100:e56024",
        ),
        Amargasaurus => (
            [167, 205, 263, 267, 70, 306],
            "0:b6cced 54:92acce 100:637c99",
        ),
        Therizinosaurus => (
            [194, 220, 252, 287, 45, 288],
            "0:fff1b3 55:ffc46d 100:e8923e",
        ),
        Corythosaurus => (
            [171, 215, 228, 283, 64, 306],
            "0:ffd981 56:ffb84f 100:e87e2f",
        ),
        Rex => unreachable!(),
    };
    (params.map(f64::from), pigment)
}

pub(super) fn muzzle(art: &mut Art, h: &Head, front: bool) {
    use super::svg::curve;
    let Head {
        species, a, side, ..
    } = *h;
    if a >= 169. || (front && a >= 123.) {
        return;
    }
    let ([top, hinge, tip, jaw, w, reach], pigment) = bill(species);
    let hook = matches!(
        species,
        Triceratops | Stegosaurus | Styracosaurus | Therizinosaurus
    );
    let duck = matches!(species, Parasaurolophus | Corythosaurus);
    let long = matches!(species, Spinosaurus | Raptor | Carnotaurus | Amargasaurus);
    let x0 = h.x + h.r;
    let left = h.at([
        157. - w,
        158. - w * 0.23,
        x0 - if long { 52. } else { 40. },
        x0 - 27.,
        180.,
    ]);
    let right = h.at([
        157. + w,
        if long || duck { 285. } else { 280. },
        reach,
        x0 + if long { 17. } else { 8. },
        178.,
    ]);
    let span = right - left;
    let nose = left + span * (0.5 + side * if hook { 0.39 } else { 0.23 });
    let y = hinge - 3. * side;
    let high = top + side * if long { 1. } else { -1. };
    let bridge = tip - side * if hook { 0. } else { 7. };
    let lip = if hook {
        0.09
    } else if species == Carnotaurus {
        0.32
    } else {
        0.23
    };
    let edge = y + side * (bridge - y) * if hook { 0.86 } else { 0.42 };
    let t = if duck || species == Brachiosaurus {
        0.28
    } else {
        0.08
    };
    let d = curve(&[
        [left, y],
        [left + span * t, y - 10.],
        [nose - span * 0.32, high],
        [nose, high],
        [nose + (right - nose) * 0.64, high],
        [right, edge - 16.],
        [right, edge],
        [right, edge + mix(8., 14., side)],
        [nose + span * lip * (1. - 0.83 * side), bridge],
        [nose, bridge],
        [nose - span * lip, bridge],
        [left, y + 11.],
        [left, y],
    ]);
    // A copy behind the skull retains the outer silhouette. The moving
    // tangent hides the hinge, then the nearer nostril, in that order.
    if front && a > 86. {
        let seam = mix(left - 19., right + 21., ease(a, 86., 123.));
        art.clip(&format!("M{seam:.2} 70 q-18 109 4 208 L360 330V70Z"));
    }
    let cut = 1. - ease(a, 88., 106.);
    if a < 129. {
        let l = left
            + w * if hook {
                0.14
            } else if long {
                0.04
            } else {
                0.15
            };
        let end = right - w * 0.14 - side * if long { 35. } else { 17. };
        let mid = mix(l, end, 0.5 + side * 0.14);
        let half = (end - l) * 0.5;
        let low = jaw + h.pose.grin - 12. * side - 9. * ease(a, 85., 108.);
        let depth = ease(a, 12., 66.);
        // The underside projects beyond the temple. It wraps the lip and
        // stays visible as the mouth narrows near the profile.
        let base = low + 11. - 8. * ease(a, 94., 117.);
        let chin = h.chin_paint(art);
        let contour = curve(&[
            [l - 18., y + 3.],
            [l + 10., y - 6.],
            [end - 12., y - 10.],
            [end + 9., y + 3.],
            [end + 14., y + 32.],
            [mid + half * 0.92, base],
            [mid - 4., base],
            [mid - 32., base + 3.],
            [l - 24., base - 15.],
            [l - 18., y + 3.],
        ]);
        art.group("translate(0 0)", depth * (1. - ease(a, 113., 129.)));
        art.fill(&contour, &chin);
        art.close();
        if front && cut > 0. {
            let color = art.tint.take();
            let open = curve(&[
                [l, y - 3.],
                [l + half * 0.22, y + 6.],
                [end - 13., y + 2.],
                [end, y - 2.],
                [end - 5., y + 13.],
                [mid + half * 0.64, low],
                [mid, low],
                [mid - half * 0.59, low],
                [l + half * 0.31, y + 19.],
                [l, y - 3.],
            ]);
            art.group(
                &format!(
                    "translate({mid:.2} {y}) scale({:.3} {:.3}) translate({:.2} {:.2})",
                    0.35 + cut * 0.65,
                    0.4 + cut * 0.6,
                    -mid,
                    -y
                ),
                cut,
            );
            if species == Amargasaurus {
                let shade = art.linear(y, 58., "0:293648 100:4d5868");
                art.oval(
                    [mid + side * 6., y + 20.],
                    [half * 0.95, 40. - side * 6.],
                    6. * side,
                    &shade,
                    1.,
                );
            } else {
                if hook || duck {
                    art.group(
                        &format!(
                            "translate({mid:.2} {:.2}) scale(1.13 1.06) translate({:.2} {:.2})",
                            y, -mid, -y
                        ),
                        1.,
                    );
                    art.fill(&open, "#ffb143");
                    art.close();
                }
                let paint = art.linear(y, low - y, "0:3b0c23 37:621729 85:a72238 100:e74b5e");
                art.fill(&open, &paint);
                art.clip(&open);
                let rose = art.linear(low - 21., 23., "0:e5465c 100:ff9595");
                art.oval(
                    [mid, low],
                    [half * 0.69, (low - bridge) * 0.57],
                    0.,
                    &rose,
                    1.,
                );
                if matches!(species, Raptor | Spinosaurus | Carnotaurus) {
                    for far in [false, true] {
                        let u = if far { 1. - ease(a, 36., 80.) } else { 1. };
                        if u <= 0.01 {
                            continue;
                        }
                        let f: f64 = if far { 1. } else { -1. };
                        let px = mix(
                            157. + f * 0.46 * w,
                            left + span * (0.27 + 0.5 * f.max(0.)),
                            side,
                        );
                        let py = mix(bridge - 9., y + 4., side);
                        let tooth = art.linear(1., 22., "0:d2afa7 50:fff1e5 100:ffffff");
                        art.group(&format!("translate({px:.2} {py:.2}) scale({u:.3} 1)"), u);
                        art.fill(
                            "M-10 -5 L10 -5 C10 20 3 24 0 24 C-7 24 -10 9 -10 -5Z",
                            &tooth,
                        );
                        art.close();
                    }
                }
                art.close();
            }
            art.close();
            art.tint = color;
        }
    }
    let saved = art.tint;
    if matches!(species, Stegosaurus | Oviraptor | Therizinosaurus) {
        art.tint = None;
    }
    let paint = art.radial(nose - 9. * h.dir, high + 5., (bridge - high) * 1.3, pigment);
    art.fill(&d, &paint);
    art.clip(&d);
    art.oval(
        [nose - 2. * h.dir, high + 7.],
        [0.2 * w, 3.6],
        5. * side,
        "#fffbee",
        0.39,
    );
    let ink = match species {
        Brachiosaurus | Stegosaurus | Oviraptor | Parasaurolophus | Corythosaurus
        | Therizinosaurus | Triceratops | Styracosaurus => "#8a4826",
        Amargasaurus | Spinosaurus => "#2c4066",
        _ => "#73222a",
    };
    for sign in [-1.0_f64, 1.] {
        let u = if sign < 0. {
            1. - ease(a, 94., 128.)
        } else {
            1. - ease(a, 36., 68.)
        };
        let px = mix(
            157. + sign * w * 0.44,
            nose + span * (0.11 + 0.22 * sign.max(0.)),
            side,
        );
        let py = high + (y - high) * 0.54;
        let size = if hook || duck { 2.3 } else { 3.8 };
        art.oval(
            [px, py],
            [
                size * u,
                size * if species == Amargasaurus { 2.9 } else { 1.7 },
            ],
            sign * (if species == Amargasaurus { 16. } else { 42. }),
            ink,
            u,
        );
    }
    if species == Spinosaurus {
        for (dx, dy) in [(-12., 13.), (-24., 20.), (2., 18.), (11., 11.)] {
            art.oval(
                [nose - 23. * side + dx * h.dir, high + dy],
                [3.4, 2.8],
                0.,
                "#4455ae",
                0.86,
            );
        }
    }
    art.close();
    if matches!(species, Triceratops | Styracosaurus) {
        let px = nose - 14. * side;
        let horn = art.linear(-27., 37., "0:fff9e9 58:fff0d5 100:e3b48d");
        art.group(
            &format!(
                "translate({px:.2} {:.2}) rotate({:.1})",
                high + 3.,
                18. * side
            ),
            1.,
        );
        art.oval([0., 3.], [17., 7.], 0., "#ac652b", 0.34);
        art.fill(
            "M-16 0 C-15 -15 -4 -30 0 -30 C6 -30 16 -13 16 0 C16 11 -16 11 -16 0Z",
            &horn,
        );
        art.close();
    }
    art.tint = saved;
    if front && a > 86. {
        art.close();
    }
}

pub(super) fn tufts(art: &mut Art, h: &Head) {
    let green = h.species == Therizinosaurus;
    if !green && h.species != Oviraptor {
        return;
    }
    let (light, dark) = if green {
        (
            "0:fffec6 58:f4ed9b 100:decb5c",
            "0:d6eb56 54:afc42b 100:768b13",
        )
    } else {
        (
            "0:fff9ef 54:ffebce 100:f6c29a",
            "0:ffebd7 54:ffd7b6 100:e79069",
        )
    };
    for sign in [-1., 1.] {
        let x = if sign < 0. {
            h.at([78., 109., 155., 210., 238.])
        } else {
            h.at([236., 238., 243., 92., 76.])
        };
        let opacity = if sign < 0. {
            1. - ease(h.a, 112., 162.)
        } else {
            1. - ease(h.a, 35., 58.)
        };
        if opacity < 0.001 {
            continue;
        }
        let scale = if sign < 0. {
            1. - 0.45 * ease(h.a, 96., 160.)
        } else {
            1. - ease(h.a, 11., 60.) * 0.98
        };
        art.group(
            &format!("translate({x:.2} 218) scale({:.2} 1)", -sign * scale),
            opacity,
        );
        for (i, d) in [
            "M34 5 Q-13 -10 -47 43 C-59 69 -26 57 -13 44 Q-17 62 -5 63 Q11 65 34 5Z",
            "M29 -1 C-7 -25 -65 7 -62 29 Q-57 42 -32 27 Q-48 48 -37 51 C-20 53 19 19 29 -1Z",
        ]
        .iter()
        .enumerate()
        {
            let shade = art.linear(-9., 77., light);
            art.group("translate(0 2)", 0.2);
            art.fill(d, "#924824");
            art.close();
            art.fill(d, &shade);
            if green && i == 0 {
                let p = art.linear(-12., 71., dark);
                art.fill(
                    "M15 -6 Q-48 -55 -71 7 Q-60 0 -42 1 Q-72 25 -59 52 Q-50 25 15 -6Z",
                    &p,
                );
            }
        }
        art.close();
    }
    if green {
        for sign in [-1., 1.] {
            let u = h.a.to_radians() + sign * 2.35;
            let alpha = ease(u.cos(), -0.09, 0.49);
            if alpha <= 0. {
                continue;
            }
            let at = h.x + h.r * 0.58 * u.sin();
            art.group(&format!("translate({at:.2} 218) scale({sign} 1)"), alpha);
            let p = art.linear(-38., 106., dark);
            art.fill("M-25 -35 Q38 0 50 28 Q39 24 22 18 Q49 48 30 65 Q7 56 -11 31 Q0 54 -13 74 Q-42 43 -25 -35Z",&p);
            art.close();
        }
    }
}
