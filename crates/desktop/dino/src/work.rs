//! Props sit in front of the chin. Their local coordinates are independent of
//! the skull's roll, so pages stay level and the pencil stays on the paper.
use crate::{
    paint::rgb,
    render::{Canvas, path},
};
use tiny_skia_path::Transform;

const EDGE: u32 = 0x494379;
const PAPER: u32 = 0xfffbed;

fn ease(t: f32) -> f32 {
    let x = t.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

// A book folds down onto a writing pad. Both surfaces share a pivot under
// the chin, so even reversing mid-swap never leaves two floating icons.
pub(crate) fn draw(g: &mut Canvas, [read, page]: [f32; 2], [write, stroke]: [f32; 2]) {
    let amount = read + write;
    if amount < 0.01 {
        return;
    }
    let swap = write / amount;
    // Keep the paper about a third of the portrait width. A small offset
    // gives the eraser room to pass the cheek on the return stroke.
    let surface = |y, width, height| {
        Transform::from_translate(50. + 7.5 * write, y)
            .pre_scale(width * amount, height * amount)
            .pre_translate(-50., -82.)
    };
    let open = ease(swap / 0.68);
    if open > 0.01 {
        let sheet = surface(87.2, 0.54 * (0.72 + 0.28 * open), 0.54 * open);
        let pen = ease((swap - 0.40) / 0.60);
        g.group(sheet, |g| notebook(g, stroke, pen));
    }
    let spread = 1. - ease((swap - 0.12) / 0.55);
    if spread > 0.01 {
        let binding = surface(87.8, 0.515 * (0.75 + 0.25 * spread), 0.46 * spread);
        g.group(binding, |g| book(g, page));
    }
}

fn book(g: &mut Canvas, phase: f32) {
    // A deep turquoise binding and a pair of curved, ivory page blocks.
    let cover = path(19., 72.)
        .q(18., 69., 22., 69.)
        .q(37., 68., 50., 74.)
        .q(63., 68., 78., 69.)
        .q(82., 69., 81., 72.)
        .line(79., 91.)
        .q(79., 94., 76., 94.)
        .q(62., 93., 54., 97.)
        .q(50., 99., 46., 97.)
        .q(38., 93., 24., 94.)
        .q(21., 94., 21., 91.)
        .close();
    g.shade(&cover, |x, y| {
        rgb(0x147f8b).tint(0x272055, (y - 66.) * 0.018 + 0.24 - (x - 50.).abs() * 0.008)
    });
    for side in [-1., 1.] {
        g.group(
            Transform::from_translate(50., 0.).pre_scale(side, 1.),
            |g| {
                g.shade(
                    &path(0., 76.)
                        .q(12., 71., 29., 71.)
                        .line(27., 92.)
                        .q(13., 91., 0., 96.)
                        .close(),
                    |x, y| rgb(0x35e0c6).tint(0x005574, (y - 70.) * 0.015 + 0.55 - x * 0.018),
                );
                let pages = path(0., 73.)
                    .q(10., 66., 23., 67.)
                    .q(26., 67., 26., 70.)
                    .line(24., 89.)
                    .q(11., 88., 0., 94.)
                    .close();
                g.shade(&pages, |x, y| {
                    rgb(0xbebcdb).tint(0x3c2d72, (y - 68.) * 0.025 + 0.42 - x * 0.012)
                });
                printed_page(g, 0.);
            },
        );
    }
    // Rotate the same printed surface about the binding. Its projected
    // edge travels monotonically right to left and lands flush with the page.
    if (0.78..0.99).contains(&phase) {
        let angle = std::f32::consts::PI * (phase - 0.78) / 0.21;
        let (lift, width) = angle.sin_cos();
        if width.abs() > 0.005 {
            let turn = Transform::from_row(width, -0.17 * lift, 0., 1., 50., 0.);
            g.group(turn, |g| printed_page(g, lift));
        }
    }
    g.shade(
        &path(30., 87.)
            .line(36., 87.)
            .line(36., 97.)
            .line(33., 94.)
            .line(30., 97.)
            .close(),
        |x, y| rgb(0xff8886).tint(0xdc264a, (y - 87.) * 0.044 + (x - 30.) * 0.062),
    );
}

fn printed_page(g: &mut Canvas, lift: f32) {
    let paper = path(0.7, 74.)
        .q(10., 68. - lift, 24., 69.)
        .line(22.5, 87.)
        .q(10., 86. - lift, 0.7, 91.5)
        .close();
    g.shade(&paper, |x, y| {
        rgb(PAPER).tint(0x907cd7, 0.45 + 0.22 * lift - x * 0.055 + (y - 80.) * 0.013)
    });
    for y in [75., 80.] {
        g.fill(
            crate::model::mix(0x9285b7, 0xe2def0, lift),
            &path(6., y + 1.)
                .q(12., y - 1.4, 19., y - 1.)
                .line(18.8, y + 1.1)
                .q(12., y + 0.6, 6., y + 3.)
                .close(),
        );
    }
}

/// Tip position along the line, shared with the eye track.
pub fn pencil_progress(phase: f32) -> f32 {
    ease((phase - 0.06) / 0.62) * (1. - ease((phase - 0.71) / 0.29))
}

fn notebook(g: &mut Canvas, phase: f32, pen: f32) {
    // A single low, foreshortened sheet lets the pencil dominate the silhouette.
    g.shade(
        &path(26., 69.)
            .q(27., 67., 31., 67.)
            .line(68., 67.)
            .q(71., 67., 72., 70.)
            .line(80., 92.)
            .q(82., 97., 77., 97.)
            .line(21., 97.)
            .q(16., 97., 18., 92.)
            .close(),
        |_, y| rgb(0x958fcb).tint(0x372d71, (y - 67.) * 0.023),
    );
    g.fill(
        0xb3abf7,
        &path(27., 74.)
            .line(70., 74.)
            .line(78., 94.5)
            .line(20., 94.5)
            .close(),
    );
    let sheet = path(29., 69.)
        .line(69., 69.)
        .line(77., 92.)
        .line(21., 92.)
        .close();
    g.shade(&sheet, |_, y| {
        rgb(0xfffdf8).tint(0xaba4e8, (83. - y) * 0.034)
    });
    g.fill(
        0xbab5e9,
        &path(32., 75.)
            .line(56., 75.)
            .line(56., 77.)
            .line(31., 77.)
            .close(),
    );

    if pen < 0.01 {
        return;
    }

    // Draw the same continuous stroke traversed by the graphite tip. Lift
    // on the return, then fade the completed stroke before the next line starts.
    let progress = ease((phase - 0.06) / 0.62);
    let lift = ease((phase - 0.66) / 0.13) * (1. - ease((phase - 0.87) / 0.13));
    let along = pencil_progress(phase);
    let trace = |t: f32| 86. + 1.6 * (t * std::f32::consts::TAU * 2.5).sin();
    if progress > 0.01 {
        let mut stroke = path(37., trace(0.) - 1.35);
        for i in 1..=16 {
            let t = i as f32 * progress / 16.;
            stroke = stroke.line(37. + t * 26., trace(t) - 1.35);
        }
        for i in (0..=16).rev() {
            let t = i as f32 * progress / 16.;
            stroke = stroke.line(37. + t * 26., trace(t) + 1.35);
        }
        g.fill(
            crate::model::mix(
                0x5145ac,
                0xfffdf8,
                1. - pen * (1. - ease((phase - 0.76) / 0.24)),
            ),
            &stroke.close(),
        );
    }
    let tip = Transform::from_translate(37. + along * 26., trace(progress) - 4. * lift)
        .pre_rotate(52. - 19. * along + 4. * lift)
        .pre_scale(pen, pen);
    g.group(tip, pencil);
}

fn pencil(g: &mut Canvas) {
    let outline = path(-1., 0.)
        .line(-7., -12.)
        .line(-7., -40.)
        .q(-7., -45., -2., -45.)
        .line(2., -45.)
        .q(7., -45., 7., -40.)
        .line(7., -12.)
        .line(1., 0.)
        .close();
    g.shade(&outline, |x, y| {
        rgb(EDGE).tint(0x98442e, 0.82 - (y + 30.).abs() * 0.035 - x * 0.032)
    });
    g.shade(
        &path(-5., -36.)
            .line(-5., -40.)
            .q(-5., -43., -2., -43.)
            .line(2., -43.)
            .q(5., -43., 5., -40.)
            .line(5., -36.)
            .close(),
        |x, _| rgb(0xffafae).tint(0xe33158, (x + 4.) * 0.104),
    );
    g.fill(
        0xffe1ac,
        &path(-5., -14.).line(5., -14.).line(0., -4.5).close(),
    );
    g.shade(
        &path(-5., -31.)
            .line(5., -31.)
            .line(5., -12.)
            .q(0., -15., -5., -12.)
            .close(),
        |x, _| rgb(0xffdb35).tint(0xf68716, (x + 1.) * 0.16),
    );
    g.fill(
        0xffed83,
        &path(-5., -31.)
            .line(-1., -31.)
            .line(-1., -13.5)
            .line(-5., -12.)
            .close(),
    );
    g.fill(
        0xe5e4ff,
        &path(-5., -35.)
            .line(5., -35.)
            .line(5., -32.)
            .line(-5., -32.)
            .close(),
    );
}

#[cfg(test)]
mod tests {
    use crate::{Expression, Pose, Props, Species, render};

    #[test]
    fn turning_pages_clear_the_smile_and_the_swap_keeps_a_surface_in_view() {
        for species in [Species::Rex, Species::Oviraptor, Species::Parasaurolophus] {
            let frame = |phase, writing| {
                let mut props = Props::default();
                props.book(1. - writing, phase);
                props.pencil(writing, 0.39);
                render(
                    species,
                    Expression::Excited,
                    0x747bf7,
                    Pose::default().with_props(props),
                    100,
                    None,
                )
            };
            let rest = frame(0., 0.);
            for step in 0..=20 {
                let progress = step as f32 / 20.;
                let turn = frame(0.78 + 0.21 * progress, 0.);
                // Top 79% includes the mouth and stops just above the lifted corner.
                assert!(
                    rest[..79 * 400] == turn[..79 * 400],
                    "{species:?} page enters face"
                );
                let swap = frame(0., progress);
                let width = swap.as_chunks::<4>().0[88 * 100..89 * 100]
                    .iter()
                    .filter(|pixel| pixel[3] > 127)
                    .count();
                assert!(
                    (24..=36).contains(&width),
                    "{species:?} paper width {width} at {progress}"
                );
            }
        }
    }

    #[test]
    fn distinct_work_silhouettes_move_under_every_face_at_chat_and_roster_size() {
        for species in Species::ALL {
            for side in [36_u16, 56] {
                let width = usize::from(side);
                let portrait = |reading: bool, phase| {
                    let mut props = Props::default();
                    if reading {
                        props.book(1., phase);
                    } else {
                        props.pencil(1., phase);
                    }
                    let image = render(
                        species,
                        Expression::Focused,
                        0x747bf7,
                        Pose::new([3., 6., 2.], [2., 2.], 0.).with_props(props),
                        side,
                        None,
                    );
                    let pixels = image.as_chunks::<4>().0;
                    for (i, pixel) in pixels.iter().enumerate() {
                        let x = i % width;
                        let y = i / width;
                        if x == 0 || y == 0 || x == width - 1 || y == width - 1 {
                            assert_eq!(pixel[3], 0, "{species:?} cropped at {x},{y} / {side}");
                        }
                    }
                    image
                };
                let book = portrait(true, 0.39);
                let page = portrait(true, 0.84);
                let pen = portrait(false, 0.39);
                let finish = portrait(false, 0.68);
                // A fixed head must stay still above the moving props.
                let top = width * (width * 2 / 5) * 4;
                assert!(book[..top] == page[..top]);
                assert!(pen[..top] == finish[..top]);
                assert!(book[top..] != page[top..] && pen[top..] != finish[top..]);
                let silhouette = |image: &[u8]| {
                    image
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .skip(width * width / 2)
                        .map(|p| p[3] > 127)
                        .collect::<Vec<_>>()
                };
                let delta = silhouette(&book)
                    .into_iter()
                    .zip(silhouette(&pen))
                    .filter(|(a, b)| a != b)
                    .count();
                assert!(delta > width, "{species:?}: only {delta} pixels differ");
            }
        }
    }
}
