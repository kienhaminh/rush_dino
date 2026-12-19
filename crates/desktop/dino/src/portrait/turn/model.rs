//! Rex turnaround in the 314-unit design coordinate system.
//! Use the shared frontal axis at 0 and 180 and reflect the rig for the return.
//! The near and far features have separate projection and occlusion tracks.
use super::contours;
use super::svg::{Art, curve, ease, mix, sample};
use std::fmt::Write;

#[derive(Default, Clone, Copy)]
pub struct Pose {
    pub yaw: f64,
    pub roll: f64,
    pub lift: f64,
    pub nod: f64,
    pub gaze: f64,
    pub blink: f64,
    pub grin: f64,
    pub crest: f64,
}

pub(super) fn draw(art: &mut Art, pose: Pose) {
    let signed = (pose.yaw + 180.).rem_euclid(360.) - 180.;
    let dir = if signed < 0. { -1. } else { 1. };
    let a = signed.abs();
    art.group(
        &format!(
            "translate(157 {:.3}) rotate({:.3}) scale({dir} {:.5}) translate(-157 -157)",
            157. + pose.lift,
            pose.roll,
            1. - pose.nod.abs() * 0.0015
        ),
        1.,
    );
    let mut rig = Rig { a, dir, pose, art };
    rig.head();
    art.close();
}
struct Rig<'a> {
    a: f64,
    dir: f64,
    pose: Pose,
    art: &'a mut Art,
}

// Spline through the drawn contours. Each triple is two handles and an endpoint.
fn shape<const N: usize, const K: usize>(
    a: f64,
    keys: &[(f64, [[i16; 2]; N]); K],
) -> [[f64; 2]; N] {
    std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            let track = keys
                .each_ref()
                .map(|(angle, points)| (*angle, f64::from(points[i][j])));
            sample(a, &track)
        })
    })
}

impl Rig<'_> {
    fn head(&mut self) {
        let a = self.a;
        let q = |v0, v1, v2, v3, v4| {
            sample(a, &[(0., v0), (45., v1), (90., v2), (135., v3), (180., v4)])
        };
        let skull = shape(a, &contours::SKULL);
        let outline = curve(&skull);
        let nod = self.pose.nod;
        let shift = nod * a.to_radians().cos();
        // The snout remains visible beyond the skull even when the face is hidden.
        if a > 72. && a < 172. {
            self.art.group(&format!("translate(0 {shift:.3})"), 1.);
            self.snout(false);
            self.art.close();
        }
        let base = self.art.radial(
            q(157., 174., 168., 182., 157.),
            q(97., 88., 85., 113., 105.),
            218.,
            "0:9bafff 31:829cfe 55:6e88f6 75:5a71df 93:4f61c1 100:545eba",
        );
        self.art.fill(&outline, &base);
        self.art.clip(&outline);
        let bounce = self
            .art
            .linear(210., 86., "0:ffc3e6:0 73:f0bfe0:0.025 100:ffc5eb:0.24");
        self.art.fill(&outline, &bounce);
        // Reuse the upper silhouette for the thin plane of reflected light.
        let rim = self
            .art
            .linear(68., 104., "0:d8e8ff:0.94 64:bbd6ff:0.3 100:91aaff:0");
        let mut r = skull;
        for p in &mut r {
            p[0] = 157. + (p[0] - 157.) * 0.956;
            p[1] += 6.5 - 3.8 * ease(a, 130., 180.);
        }
        self.art.fill(&format!("{} {}", outline, reverse(&r)), &rim);
        self.art.group(&format!("translate(0 {shift:.3})"), 1.);
        self.chin();
        self.art.close();
        self.art.close();
        let gloss = q(157., 184., 153., 196., 157.);
        let gy = q(90., 88., 95., 103., 106.) + 0.32 * shift;
        let opacity = 0.61 * (1. - ease(a, 125., 164.));
        self.art.oval(
            [gloss, gy],
            [q(18., 17., 19., 14., 9.), 5.9],
            q(0., -1., -21., 9., 0.),
            "#e0edff",
            opacity,
        );
        self.art.oval(
            [gloss + self.dir * 26., gy + 1.5],
            [3.5, 3.],
            0.,
            "#fffaff",
            opacity * 0.84 * (1. - ease(a, 27., 65.)),
        );
        self.crown(&skull, &outline);
        self.art.group(&format!("translate(0 {shift:.3})"), 1.);
        self.art.clip(&outline);
        let skin = self.art.tint.take();
        self.eye(false);
        self.eye(true);
        self.cheeks();
        self.art.close();
        self.mouth();
        self.art.tint = skin;
        self.snout(true);
        self.art.close();
    }

    fn chin(&mut self) {
        let a = self.a;
        if a >= 168. {
            return;
        }
        let chin = shape(a, &contours::CHIN);
        let x = sample(
            a,
            &[
                (0., 157.),
                (45., 191.),
                (90., 208.),
                (135., 246.),
                (160., 276.),
            ],
        );
        let shade = self
            .art
            .radial(x, 206., 112., "0:fcfaff 52:e7dfff 86:cbc0f4 100:b8aaeb");
        self.art.fill(&curve(&chin), &shade)
    }

    fn crown(&mut self, head: &[[f64; 2]; 19], outline: &str) {
        let a = self.a;
        let q = |v0, v1, v2, v3, v4| {
            sample(a, &[(0., v0), (45., v1), (90., v2), (135., v3), (180., v4)])
        };
        // Three roots follow one sagittal arc from crown to nape. Project the
        // same profile through every yaw, including the two overlapping views.
        let side = a.to_radians().sin();
        let flex = self.pose.crest * self.dir;
        let top = [157. - (19. - flex) * side, 65. + 4. * side * side];
        // Let the tips peek out before the broadest part crosses the cheek.
        // Both offsets die away by profile, preserving the rear alignment.
        let reach = side * (1. + 0.21 * (1. - side * side))
            + 0.094 * ease(a, 6., 20.) * (1. - ease(a, 20., 56.));
        let middle = [157. - (76. - 0.5 * flex) * reach, 105. + 5. * side * side];
        let nape_offset = 8. * ease(a, 0., 19.) * (1. - ease(a, 19., 48.));
        let low = [157. - 107. * reach - nape_offset, 160. + 3. * side * side];
        let crown_r = [q(54., 51., 50., 53., 53.), q(43., 46., 48., 48., 46.)];
        let middle_r = [q(40., 43., 44., 46., 43.), q(39., 43., 43., 46., 42.)];
        let emerge = ease(a, 135., 179.);
        // Root shadows sit on the head and follow each plate as it comes
        // around the silhouette. The overlaps hide the inner edges.
        self.art.clip(outline);
        for ([x, y], radius, depth) in [
            (top, 58., emerge),
            (middle, 50., ease(a, 108., 160.)),
            (low, 48., ease(a, 99., 161.)),
        ] {
            let center = [x + 2. * self.dir, y + 8.];
            let shadow = self.art.radial(
                center[0],
                center[1],
                radius,
                "0:252161:0.35 65:2f2166:0.17 100:2a216b:0",
            );
            self.art.oval(center, [radius; 2], 0., &shadow, depth);
        }
        self.art.close();
        let exterior = "M-40 -40H354V354H-40Z";
        // The mask exposes each root slowly as it passes the rim. Move the
        // rest of the mask clear only once the plate is in front of the head.
        let veil = |v: f64| {
            let mut c = *head;
            for p in &mut c {
                p[0] += v * 122.;
                p[1] += v * 135.;
            }
            format!("{exterior}{}", curve(&c))
        };
        self.art.clip(&veil(
            ease(a, 125., 180.) * 0.38 + ease(a, 152., 179.) * 0.42,
        ));
        self.plate(top, crown_r[0], crown_r[1]);
        self.art.close();
        self.art.clip(&veil(
            ease(a, 73., 151.) * 0.22 + ease(a, 121., 170.) * 0.42,
        ));
        let reveal = ease(a, 48., 86.);
        if reveal < 1. {
            // Slide the seam between the facing arcs, keeping both ends
            // on their intersections even as the depth ordering reverses.
            self.art
                .clip(&crest_seam(top, crown_r, middle, middle_r, reveal));
        }
        self.rooted_plate(middle, middle_r[0], middle_r[1], false);
        if reveal < 1. {
            self.art.close();
        }
        self.art.close();
        self.art.clip(&veil(
            ease(a, 76., 133.) * 0.20 + ease(a, 115., 170.) * 0.88,
        ));
        self.rooted_plate(
            low,
            q(34., 39., 37., 41., 37.),
            q(34., 38., 36., 38., 36.),
            true,
        );
        self.art.close();
    }

    // The crest emerges from the skull as a rounded wedge in profile.
    // Behind the head the contact edge opens out to a complete dome.
    fn rooted_plate(&mut self, at: [f64; 2], rx: f64, ry: f64, low: bool) {
        let circle = [
            [0., -1.],
            [0.552, -1.],
            [1., -0.552],
            [1., 0.],
            [1., 0.552],
            [0.552, 1.],
            [0., 1.],
            [-0.552, 1.],
            [-1., 0.552],
            [-1., 0.],
            [-1., -0.552],
            [-0.552, -1.],
            [0., -1.],
        ];
        let mut side = circle;
        if low {
            side[1..9].copy_from_slice(&[
                [0.36, -1.],
                [0.74, -0.75],
                [0.46, -0.33],
                [0.02, 0.23],
                [-0.07, 0.98],
                [-0.51, 0.83],
                [-0.79, 0.735],
                [-1., 0.46],
            ]);
        } else {
            side[2..9].copy_from_slice(&[
                [1.06, -0.53],
                [0.73, -0.25],
                [0.26, 0.15],
                [0.12, 0.96],
                [-0.37, 0.84],
                [-0.75, 0.75],
                [-1., 0.45],
            ]);
        }
        let wedge = ease(self.a, 71., 99.) * (1. - ease(self.a, 116., 164.));
        let points: [[f64; 2]; 13] = std::array::from_fn(|i| {
            [
                at[0] + rx * mix(circle[i][0], side[i][0], wedge),
                at[1] + ry * mix(circle[i][1], side[i][1], wedge),
            ]
        });
        self.art.clip(&curve(&points));
        self.plate(at, rx, ry);
        self.art.close();
    }
    fn plate(&mut self, at: [f64; 2], rx: f64, ry: f64) {
        let paint = self.art.radial(
            at[0] + 0.08 * self.dir * rx,
            at[1] - 0.8 * ry,
            1.66 * ry,
            "0:817dce 38:5657a2 73:3a3e82 100:282565",
        );
        self.art.oval(at, [rx, ry], 0., &paint, 1.);
        let rim = self.art.radial(
            at[0],
            at[1] + ry * 0.32,
            ry * 1.36,
            "0:cec9ff:0 80:cec9ff:0 100:c4bbff:0.18",
        );
        self.art
            .oval(at, [rx, ry], 0., &rim, ease(self.a, 72., 167.));
    }

    fn cheeks(&mut self) {
        let a = self.a;
        for (x, y, r, h) in [
            (
                sample(
                    a,
                    &[
                        (0., 68.),
                        (23., 91.),
                        (45., 118.),
                        (90., 175.),
                        (113., 226.),
                        (125., 249.),
                        (135., 262.),
                        (150., 271.),
                    ],
                ),
                sample(a, &[(0., 213.), (45., 212.), (90., 211.), (135., 220.)]),
                sample(
                    a,
                    &[
                        (0., 16.5),
                        (45., 20.),
                        (90., 22.5),
                        (111., 18.),
                        (135., 9.),
                        (151., 0.),
                    ],
                ),
                1.,
            ),
            (
                sample(a, &[(0., 246.), (23., 257.), (45., 266.), (70., 274.)]),
                213.,
                sample(a, &[(0., 16.5), (22., 12.), (42., 5.), (65., 0.)]),
                -1.,
            ),
        ] {
            // Foreshorten and soften the cheek before it meets the silhouette.
            // Fade the small highlights first so no single bright pixel remains.
            let blush = ease(r, 1.5, 8.5);
            if blush == 0. {
                continue;
            }
            let g = self
                .art
                .linear(y - 10., 21., "0:ffbbcf 55:f4a7ce 100:d881ca");
            let height = (10.5 + ease(a, 114., 135.)) * r.min(8.) / 8.;
            self.art
                .oval([x, y], [r, height], -4. * h, &g, 0.97 * blush);
            for (dx, m) in [(-0.22, 1.), (0.19, 0.78)] {
                self.art.oval(
                    [x + dx * r * h, y - 0.8],
                    [r * 0.097 * m, 3.6 * m * height / 10.5],
                    26. * h,
                    "#fff7ed",
                    0.92 * ease(r, 4., 8.5),
                );
            }
        }
    }

    fn eye(&mut self, near: bool) {
        let a = self.a;
        let h = if near { 1. } else { -1. };
        let (x, y, r, height, iris_x, iris_width) = if near {
            (
                sample(
                    a,
                    &[
                        (0., 97.5),
                        (23., 121.),
                        (45., 146.),
                        (69., 181.),
                        (90., 205.),
                        (104., 238.),
                        (114., 264.),
                    ],
                ),
                sample(a, &[(0., 169.), (45., 163.), (90., 161.), (120., 164.)]),
                sample(
                    a,
                    &[
                        (0., 30.5),
                        (45., 33.),
                        (68., 30.),
                        (90., 23.),
                        (104., 13.),
                        (114., 0.),
                    ],
                ),
                33.4 + 2. * ease(a, 45., 85.),
                sample(a, &[(0., 6.4), (45., 10.), (90., 10.4), (120., 0.)]),
                sample(
                    a,
                    &[(0., 25.4), (45., 24.), (70., 20.), (90., 13.5), (120., 0.)],
                ),
            )
        } else {
            (
                sample(
                    a,
                    &[
                        (0., 216.5),
                        (23., 237.),
                        (45., 250.),
                        (61., 262.),
                        (70., 282.),
                    ],
                ),
                sample(a, &[(0., 169.), (45., 157.), (74., 156.)]),
                sample(
                    a,
                    &[(0., 30.5), (22., 25.), (45., 12.6), (60., 6.9), (74., 0.)],
                ),
                33.4,
                sample(a, &[(0., -6.4), (23., -1.2), (45., 1.3), (74., 0.)]),
                sample(a, &[(0., 25.4), (22., 19.), (45., 9.1), (74., 0.)]),
            )
        };
        if r < 0.1 {
            return;
        }
        let blink = self.pose.blink;
        let shrink = ease(r, 0., 12.);
        let radius = height * shrink.sqrt() * (1. - blink);
        let cy = y + 3.1 * blink;
        let width = r * (1. - 0.08 * blink);
        let gl = |ox: f64| self.dir * ox;
        // Both edges of the same lid bend into a smile as the aperture closes.
        // Two linked half-ellipses preserve round corners throughout a blink.
        let curl = ease(blink, 0.36, 1.) * shrink;
        let end = cy + 4. * curl;
        let middle = cy - 7. * curl;
        let lid = |w: f64, h: f64| {
            let k = 0.55228475;
            curve(&[
                [x - w, end],
                [x - w, end - k * h],
                [x - k * w, middle - h],
                [x, middle - h],
                [x + k * w, middle - h],
                [x + w, end - k * h],
                [x + w, end],
                [x + w, end + k * h],
                [x + k * w, middle + h],
                [x, middle + h],
                [x - k * w, middle + h],
                [x - w, end + k * h],
                [x - w, end],
            ])
        };
        let ink = self.art.linear(
            middle - radius - 6.,
            2. * radius + 12.,
            "0:211832 42:241a48 100:7865af",
        );
        self.art.fill(
            &lid(
                width + (1.55 + 1.7 * blink) * shrink,
                radius + (2.1 + 3.6 * blink) * shrink,
            ),
            &ink,
        );
        if radius > 0.05 {
            let white = self.art.radial(
                x,
                cy + radius * 0.11,
                r.max(radius) * 1.3,
                "0:ffffff 52:fffbff 76:f6effb 96:d9ccf2 100:ac96c8",
            );
            let d = lid(width, radius);
            self.art.fill(&d, &white);
            self.art.clip(&d);
            let px = x + iris_x + gl(self.pose.gaze) * r / 31.;
            let py = y + 1.2 - 3.5 * ease(a, 60., 90.) + self.pose.nod * 0.19;
            let ir = iris_width.min(width * 0.92);
            let iris = self.art.linear(
                py - 27.,
                58.,
                "0:271b43 37:191431 67:3c245e 93:9464dc 100:b790f9",
            );
            self.art.oval([px, py], [ir, 29.4], 0., &iris, 1.);
            self.art
                .oval([px, py - 4.1], [ir * 0.728, 21.7], 0., "#17122b", 1.);
            self.art.oval(
                [px + gl(ir * 0.235), py - 14.0],
                [ir.min(24.) * 0.283, 7.],
                gl(10.),
                "#ffffff",
                1.,
            );
            self.art.oval(
                [px - gl(ir * 0.235), py - 3.5],
                [ir * 0.084, 2.19],
                gl(10.),
                "#fffaff",
                1. - ease(a, 55., 89.),
            );
            self.art.close();
        }
        let by =
            y - 57. + blink * 2.1 - 0.22 * self.pose.grin - h * self.pose.gaze * self.dir * 0.4;
        let bx = x + h * sample(a, &[(0., 6.8), (45., -2.), (90., -1.)])
            - if near {
                9. * ease(a, 90., 106.)
            } else {
                15. * ease(a, 0., 45.)
            };
        let brow_scale = if near {
            sample(a, &[(0., 1.), (45., 1.13), (90., 0.94), (106., 0.)])
        } else {
            sample(a, &[(0., 1.), (45., 0.51), (60., 0.)])
        };
        if brow_scale > 0.01 {
            self.art.group(
                &format!(
                    "translate({bx:.3} {by:.3}) scale({:.3} {:.3}) rotate({:.3})",
                    h * brow_scale,
                    shrink,
                    -h * 14. * ease(a, 20., 95.)
                ),
                1.,
            );
            self.art.fill(
                "M-17 1C-13 -12 8 -13 17 2C21 9 16 11 10 7Q-2 -3 -13 3Q-18 5 -17 1Z",
                "#30377b",
            );
            self.art.close();
        }
    }

    fn mouth(&mut self) {
        let a = self.a;
        if a >= 115. {
            return;
        }
        let mut points = shape(a, &contours::MOUTH);
        let jaw = self.pose.grin * (1. - ease(a, 49., 90.));
        for p in &mut points {
            p[1] += jaw * ease(p[1], 222., 275.);
        }
        let d = curve(&points);
        let color = self
            .art
            .linear(219., 55., "0:36122a 23:5a192f 76:a12f42 100:bd444f");
        self.art.fill(&d, &color);
        self.art.clip(&d);
        let tongue = self
            .art
            .linear(245. + jaw, 32., "0:db4762 62:f4738a 100:ff97a9");
        let x = sample(a, &[(0., 157.), (45., 203.), (90., 224.), (120., 253.)]);
        self.art.oval(
            [x, points[9][1] - 4.],
            [
                sample(a, &[(0., 31.), (45., 30.), (90., 22.), (120., 4.)]),
                22.,
            ],
            0.,
            &tongue,
            1.,
        );
        let tooth = self
            .art
            .linear(222., 23., "0:c5a4c1 43:eee4ef 69:fffbf1 100:ffffff");
        for (x, y, r, angle) in [
            (
                sample(a, &[(0., 133.), (45., 197.), (90., 241.), (115., 254.)]),
                231. - 1.6 * ease(a, 20., 91.),
                sample(a, &[(0., 10.), (45., 10.), (90., 9.), (114., 0.)]),
                a * 0.2,
            ),
            (
                sample(a, &[(0., 181.), (45., 240.), (90., 262.)]),
                231. - 1.8 * ease(a, 10., 55.),
                10. * (1. - ease(a, 55., 86.)),
                a * 0.33,
            ),
        ] {
            self.art
                .oval([x, y], [r, 14.5 * ease(r, 0., 7.)], angle, &tooth, 1.);
        }
        self.art.close();
    }

    fn snout(&mut self, front: bool) {
        let a = self.a;
        if a >= 171. {
            return;
        }
        let mut p = shape(a, &contours::SNOUT);
        if front && a > 96. {
            if a >= 127. {
                return;
            }
            // Roll the root of the muzzle into the cheek. Round the corner as
            // it recedes, while the tip stays fixed to the rear silhouette.
            let t = ease(a, 96., 121.);
            let root = mix(
                p[0][0],
                sample(
                    a,
                    &[
                        (96., 214.),
                        (105., 227.),
                        (113., 242.),
                        (121., 257.),
                        (127., 264.),
                    ],
                ),
                ease(a, 96., 103.),
            );
            p[0][0] = root;
            p[0][1] = mix(p[0][1], 206., t);
            p[1][0] = mix(p[1][0], root - 1., t);
            p[1][1] = mix(p[1][1], 186., t);
            p[2][0] = mix(p[2][0], root + 1., t);
            p[3][0] = p[3][0].max(root + 3.);
            p[10][0] = p[10][0].max(root + 4.);
            p[11][0] = mix(p[11][0], root + 3., t);
            p[11][1] = mix(p[11][1], 225., t);
            p[12] = p[0];
            self.art.group("translate(0 0)", 1. - ease(a, 117., 127.));
        }
        let d = curve(&p);
        let gx = sample(
            a,
            &[
                (0., 157.),
                (45., 228.),
                (90., 259.),
                (135., 271.),
                (165., 254.),
            ],
        );
        let gy = sample(
            a,
            &[
                (0., 173.),
                (45., 171.),
                (90., 171.),
                (135., 178.),
                (165., 183.),
            ],
        );
        let r = sample(a, &[(0., 75.), (45., 75.), (90., 68.), (140., 63.)]);
        let paint = self
            .art
            .radial(gx, gy, r, "0:a6bdff 43:879fff 83:6d89f9 100:576edb");
        self.art.fill(&d, &paint);
        self.art.clip(&d);
        let glint = ease(a, 67., 106.);
        self.art.oval(
            [gx + glint * 7., gy + 7.],
            [18.5 - 8. * glint, 4.3 - 1.8 * glint],
            glint * 18.,
            "#dce7ff",
            0.61 * (1. - ease(a, 91., 126.)),
        );
        let hole = |x: f64, y: f64, angle: f64, s: f64, sign: f64, art: &mut Art| {
            if s <= 0.005 {
                return;
            }
            let paint = art.linear(y - 6., 13., "0:171e42 55:303369 100:4853a5");
            art.oval([x, y + 1.], [4.9 * s, 7.1], angle, "#b6c5ff", 0.63 * s);
            art.oval([x, y], [4.2 * s, 6.35], angle, &paint, s.min(1.));
            for (dx, dy, r) in [(15., 5., 2.35), (12., 12., 1.85), (21., 9., 1.4)] {
                art.oval(
                    [x + sign * dx * s, y + dy],
                    [r * s, r],
                    0.,
                    "#4c68c8",
                    0.73 * s,
                );
            }
        };
        hole(
            sample(
                a,
                &[
                    (0., 126.),
                    (45., 202.),
                    (75., 254.),
                    (90., 276.),
                    (113., 290.),
                ],
            ),
            199. - 6. * ease(a, 51., 90.),
            -36.,
            1. - ease(a, 96., 120.),
            -1.,
            self.art,
        );
        hole(
            sample(a, &[(0., 188.), (30., 248.), (45., 267.), (63., 289.)]),
            199. - 5. * ease(a, 0., 50.),
            36. - 28. * ease(a, 30., 65.),
            1. - ease(a, 36., 65.),
            1.,
            self.art,
        );
        self.art.close();
        if front && a > 96. {
            self.art.close()
        }
    }
}

/// The center of the lower plate stays to the left of the upper plate.
/// Clip only their shared vertical span. Cosine spacing resolves both
/// nearly-horizontal tangents at the ends of the ellipse arcs.
fn crest_seam(
    top: [f64; 2],
    [rx, ry]: [f64; 2],
    middle: [f64; 2],
    [mx, my]: [f64; 2],
    reveal: f64,
) -> String {
    let mut path = String::from("M-40 -40");
    let span = |dy: f64| (1. - dy * dy).max(0.).sqrt();
    for i in 0..=32 {
        let u = (1. - (std::f64::consts::PI * f64::from(i) / 32.).cos()) * 0.5;
        let y = mix(middle[1] - my, top[1] + ry, u);
        let left = top[0] - rx * span((y - top[1]) / ry);
        let right = middle[0] + mx * span((y - middle[1]) / my);
        let x = mix(left, left.max(right), reveal);
        let _ = write!(path, "L{x:.3} {y:.3}");
    }
    path.push_str("H354V354H-40Z");
    path
}

fn reverse<const N: usize>(points: &[[f64; 2]; N]) -> String {
    let mut p = *points;
    p.reverse();
    curve(&p)
}
