use crate::{Area, Face, Frame, Point, Retouch, RetouchTool, follow};

/// A face with every point near `middle`, `size` large.
fn dot(middle: Point, size: f32) -> Face {
    let points: Vec<Point> = (0..69)
        .map(|i| {
            let angle = i as f32;
            [
                middle[0] + angle.cos() * size / 2.0,
                middle[1] + angle.sin() * size / 2.0,
            ]
        })
        .collect();
    Face::new(&points).unwrap()
}

fn middle(face: &Face) -> Point {
    crate::face::center(&face.points)
}

#[test]
fn a_face_needs_every_point() {
    assert!(Face::new(&[[0.5, 0.5]; 68]).is_none());
    assert!(Face::new(&[[0.5, f32::NAN]; 69]).is_none());
}

#[test]
#[cfg(target_os = "macos")]
fn face_detection_rejects_overflowing_bgra_sizes() {
    // Both sizes would wrap to four bytes with unchecked arithmetic.
    let mut pixel = [0; 4];
    assert!(crate::find(&mut pixel, usize::MAX, usize::MAX).is_err());
    assert!(crate::find(&mut pixel, usize::MAX / 4 + 2, 1).is_err());
}

#[test]
fn a_frame_has_to_fit_its_size() {
    let whole = |width, height| Area {
        x: 0,
        y: 0,
        width,
        height,
    };
    let mut data = vec![0; Frame::bytes(8, 4)];
    assert_eq!(data.len(), 48);
    assert!(Frame::new(&mut data, 8, 4, whole(8, 4)).is_some());
    assert!(Frame::new(&mut data, 8, 4, whole(10, 4)).is_none());
    assert!(Frame::new(&mut data, 4, 4, whole(4, 4)).is_none());
    assert!(Frame::new(&mut data, 7, 4, whole(7, 4)).is_none());
}

#[test]
fn a_missed_face_is_filled_in_and_a_flicker_is_dropped() {
    let mut frames: Vec<Vec<Face>> = (0..40)
        .map(|i| vec![dot([0.3 + i as f32 * 0.005, 0.5], 0.2)])
        .collect();
    frames[10].clear();
    frames[11].clear();
    frames[20].push(dot([0.9, 0.9], 0.1));
    let steady = follow(&frames);
    assert_eq!(steady.len(), 40);
    for (i, faces) in steady.iter().enumerate() {
        assert_eq!(faces.len(), 1, "frame {i}");
        assert_eq!(faces[0].weight, 1.0);
        let at = middle(&faces[0]);
        assert!(
            (at[0] - (0.3 + i as f32 * 0.005)).abs() < 0.002,
            "{i}: {at:?}"
        );
    }
}

#[test]
fn a_face_that_comes_and_goes_fades() {
    let mut frames = vec![vec![dot([0.5, 0.5], 0.2)]; 60];
    frames[..20].fill(Vec::new());
    frames[45..].fill(Vec::new());
    let steady = follow(&frames);
    let weight = |now: usize| steady[now].first().map_or(0.0, |face| face.weight);
    assert_eq!(weight(19), 0.0);
    assert!(weight(20) > 0.0 && weight(20) < weight(22) && weight(22) < 1.0);
    assert_eq!(weight(30), 1.0);
    assert!(weight(44) < 0.3);
    assert_eq!(weight(45), 0.0);
}

#[test]
fn two_people_stay_apart_when_the_detector_swaps_them() {
    let (left, right) = (dot([0.3, 0.5], 0.2), dot([0.7, 0.5], 0.2));
    let frames: Vec<Vec<Face>> = (0..20)
        .map(|i| {
            if i % 2 == 0 {
                vec![left, right]
            } else {
                vec![right, left]
            }
        })
        .collect();
    for faces in follow(&frames) {
        let mut places: Vec<f32> = faces.iter().map(|face| middle(face)[0]).collect();
        places.sort_by(f32::total_cmp);
        assert!((places[0] - 0.3).abs() < 0.01 && (places[1] - 0.7).abs() < 0.01);
    }
}

#[test]
fn a_shaking_outline_is_held_still() {
    let frames: Vec<Vec<Face>> = (0..40)
        .map(|i| {
            let mut face = dot([0.5, 0.5], 0.3);
            face.points[4][0] += if i % 2 == 0 { 0.01 } else { -0.01 };
            vec![face]
        })
        .collect();
    let still = dot([0.5, 0.5], 0.3).points[4][0];
    for faces in &follow(&frames)[8..32] {
        assert!((faces[0].points[4][0] - still).abs() < 0.001);
    }
}

#[cfg(target_os = "macos")]
mod painted {
    use super::*;
    use crate::{
        find, retouch,
        sample::{Pose, SPOTS, paint},
    };

    const WIDTH: usize = 540;
    const HEIGHT: usize = 960;
    const WHOLE: Area = Area {
        x: 0,
        y: 0,
        width: WIDTH,
        height: HEIGHT,
    };

    struct Picture {
        pose: Pose,
        data: Vec<u8>,
    }

    impl Picture {
        /// Luma, blue and red at a place in head units.
        fn at(&self, x: f32, y: f32) -> [f32; 3] {
            let head = self.pose.height * HEIGHT as f32;
            let column = (self.pose.x * WIDTH as f32 + x * head) as usize;
            let row = (self.pose.y * HEIGHT as f32 + y * head) as usize;
            let mean = |from: usize, width: usize, x: usize, y: usize| {
                let sum: u32 = (y - 1..=y + 1)
                    .flat_map(|y| (x - 1..=x + 1).map(move |x| (x, y)))
                    .map(|(x, y)| u32::from(self.data[from + y * width + x]))
                    .sum();
                sum as f32 / 9.0
            };
            let blue = WIDTH * HEIGHT;
            let half = |from: usize| mean(from, WIDTH / 2, column / 2, row / 2);
            [
                mean(0, WIDTH, column, row),
                half(blue),
                half(blue + WIDTH * HEIGHT / 4),
            ]
        }

        fn luma(&self, x: f32, y: f32) -> f32 {
            self.at(x, y)[0]
        }

        /// How much darker a spot is than the skin on both sides of it.
        fn stands_out(&self, (x, y, _): (f32, f32, f32)) -> f32 {
            (self.luma(x - 0.05, y) + self.luma(x + 0.05, y)) / 2.0 - self.luma(x, y)
        }

        /// The width of the head at `y`, up to the wall or the hair behind it.
        fn width(&self, y: f32) -> f32 {
            let skin = |x: f32| self.at(x, y)[2] > 134.0;
            let steps = (0..500).map(|i| i as f32 * 0.001);
            let side = |sign: f32| steps.clone().take_while(|x| skin(sign * x)).count();
            (side(1.0) + side(-1.0)) as f32 * 0.001
        }
    }

    fn yuv(rgb: &[u8]) -> Vec<u8> {
        let mut data = vec![0; Frame::bytes(WIDTH, HEIGHT)];
        for (at, pixel) in rgb.as_chunks::<3>().0.iter().enumerate() {
            let [r, g, b] = pixel.map(f32::from);
            data[at] = (16.5 + 0.183 * r + 0.614 * g + 0.062 * b) as u8;
            let (x, y) = (at % WIDTH, at / WIDTH);
            if x % 2 == 0 && y % 2 == 0 {
                let half = WIDTH * HEIGHT + y / 2 * (WIDTH / 2) + x / 2;
                data[half] = (128.5 - 0.101 * r - 0.339 * g + 0.439 * b) as u8;
                data[half + WIDTH * HEIGHT / 4] = (128.5 + 0.439 * r - 0.399 * g - 0.040 * b) as u8;
            }
        }
        data
    }

    fn draw(pose: Pose) -> (Picture, Vec<Face>) {
        let rgb = paint(WIDTH, HEIGHT, pose);
        let mut pixels: Vec<u8> = rgb
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [b, g, r, 255])
            .collect();
        let faces = find(&mut pixels, WIDTH, HEIGHT).unwrap();
        assert_eq!(faces.len(), 1);
        let data = yuv(&rgb);
        (Picture { pose, data }, faces)
    }

    fn with(before: &Picture, faces: &[Face], tools: Retouch, area: Area) -> Picture {
        let mut data = before.data.clone();
        let mut frame = Frame::new(&mut data, WIDTH, HEIGHT, area).unwrap();
        retouch(&mut frame, faces, &tools);
        Picture {
            pose: before.pose,
            data,
        }
    }

    fn only(tool: RetouchTool, amount: f64) -> Retouch {
        Retouch::default().with(tool, amount)
    }

    fn open_mouth() -> Pose {
        Pose {
            mouth: 0.8,
            ..Pose::default()
        }
    }

    #[test]
    fn nothing_changes_without_a_tool_or_a_face() {
        let (before, faces) = draw(Pose::default());
        let after = with(&before, &faces, Retouch::default(), WHOLE);
        assert!(after.data == before.data);
        let after = with(&before, &[], Retouch::NATURAL, WHOLE);
        assert!(after.data == before.data);
        let mut wall = vec![200; 320 * 320 * 4];
        assert!(find(&mut wall, 320, 320).unwrap().is_empty());
        assert!(find(&mut wall, 320, 300).is_err());
    }

    #[test]
    fn every_tool_changes_the_face_and_leaves_the_rest() {
        let (before, faces) = draw(open_mouth());
        for tool in RetouchTool::all() {
            for amount in [*tool.range().start(), *tool.range().end()] {
                let after = with(&before, &faces, only(tool, amount), WHOLE);
                assert_eq!(
                    after.data == before.data,
                    amount == 0.0,
                    "{tool:?} {amount}"
                );
                // The top of the picture and the shirt.
                let top = WIDTH * HEIGHT / 10;
                assert!(after.data[..top] == before.data[..top], "{tool:?}");
                let shirt = WIDTH * HEIGHT * 9 / 10..WIDTH * HEIGHT;
                assert!(after.data[shirt.clone()] == before.data[shirt], "{tool:?}");
            }
        }
    }

    #[test]
    fn spots_go_and_nostrils_stay_on_every_skin() {
        for skin in [[0.97, 0.84, 0.77], [0.86, 0.66, 0.55], [0.42, 0.27, 0.2]] {
            let pose = Pose {
                skin,
                ..Pose::default()
            };
            let (before, faces) = draw(pose);
            let after = with(&before, &faces, only(RetouchTool::Blemishes, 100.0), WHOLE);
            for spot in SPOTS {
                let (was, is) = (before.stands_out(spot), after.stands_out(spot));
                assert!(is.abs() < 0.3 * was, "{skin:?} {spot:?}: {was} to {is}");
            }
            let nostril = (0.036, 0.158);
            let change = after.luma(nostril.0, nostril.1) - before.luma(nostril.0, nostril.1);
            assert!(change.abs() < 4.0, "{skin:?}: {change}");
        }
    }

    #[test]
    fn smoothing_evens_the_skin_and_keeps_the_features() {
        let (before, faces) = draw(Pose::default());
        let after = with(&before, &faces, only(RetouchTool::Smooth, 100.0), WHOLE);
        let rough = |picture: &Picture| {
            let places = (0..60).map(|i| -0.1 + i as f32 * 0.003);
            let values: Vec<f32> = places.map(|x| picture.luma(x, -0.23)).collect();
            values
                .windows(2)
                .map(|pair| (pair[1] - pair[0]).abs())
                .sum::<f32>()
        };
        assert!(rough(&after) < 0.75 * rough(&before));
        for (x, y) in [(0.155, -0.068), (0.165, -0.2), (0.0, 0.27)] {
            let change = after.luma(x, y) - before.luma(x, y);
            assert!(change.abs() < 3.0, "{x} {y}: {change}");
        }
    }

    #[test]
    fn shadows_and_lines_lift_and_skin_brightens() {
        let (before, faces) = draw(Pose::default());
        let after = |tool| with(&before, &faces, only(tool, 100.0), WHOLE);
        let circles = after(RetouchTool::DarkCircles);
        for x in [-0.15, 0.15] {
            let change = circles.luma(x, 0.035) - before.luma(x, 0.035);
            assert!(change > 4.0, "{x}: {change}");
        }
        let lines = after(RetouchTool::SmileLines);
        assert!(lines.luma(-0.114, 0.21) > before.luma(-0.114, 0.21) + 4.0);
        let bright = after(RetouchTool::Brighten);
        assert!(bright.luma(0.0, -0.23) > before.luma(0.0, -0.23) + 10.0);
        let hair = bright.luma(0.0, -0.45) - before.luma(0.0, -0.45);
        assert!(hair.abs() < 3.0, "{hair}");
    }

    #[test]
    fn a_flushed_cheek_comes_closer_to_the_rest() {
        let (before, faces) = draw(Pose::default());
        let after = with(&before, &faces, only(RetouchTool::Even, 100.0), WHOLE);
        let flush = |p: &Picture| p.at(-0.2, 0.09)[2] - p.at(-0.05, 0.36)[2];
        assert!(flush(&after) < 0.75 * flush(&before));
    }

    #[test]
    fn eyes_clear_and_teeth_lose_their_yellow() {
        let (before, faces) = draw(open_mouth());
        let eyes = with(&before, &faces, only(RetouchTool::BrightEyes, 100.0), WHOLE);
        assert!(eyes.luma(-0.193, -0.055) > before.luma(-0.193, -0.055) + 6.0);
        assert!(eyes.luma(-0.15, -0.066) <= before.luma(-0.15, -0.066) + 1.0);
        let teeth = with(&before, &faces, only(RetouchTool::WhiteTeeth, 100.0), WHOLE);
        let yellow = |p: &Picture| 128.0 - p.at(0.0, 0.246)[1];
        assert!(yellow(&teeth) < 0.5 * yellow(&before));
        let lip = teeth.at(0.0, 0.31)[2] - before.at(0.0, 0.31)[2];
        assert!(lip.abs() < 2.0, "{lip}");
    }

    #[test]
    fn the_face_gets_slimmer_or_wider() {
        let (before, faces) = draw(Pose::default());
        let width = |tool, amount, y| with(&before, &faces, only(tool, amount), WHOLE).width(y);
        let cheeks = before.width(0.3);
        assert!(width(RetouchTool::Slim, 50.0, 0.3) < cheeks - 0.03);
        assert!(width(RetouchTool::Slim, -50.0, 0.3) > cheeks + 0.02);
        assert!(width(RetouchTool::Jaw, 100.0, 0.4) < before.width(0.4) - 0.03);
    }

    #[test]
    fn bars_are_not_pulled_into_the_picture() {
        // The bottom bar starts right under the chin, and a shorter chin pulls from below it.
        let (mut before, faces) = draw(Pose::default());
        let end = (HEIGHT as f32 * (0.44 + 0.5 * 0.505)) as usize / 2 * 2;
        before.data[end * WIDTH..WIDTH * HEIGHT].fill(16);
        let area = Area {
            height: end,
            ..WHOLE
        };
        let after = with(&before, &faces, only(RetouchTool::Chin, -50.0), area);
        assert!(
            after.data[end * WIDTH..WIDTH * HEIGHT]
                .iter()
                .all(|v| *v == 16)
        );
        let line = |row: usize| &after.data[row * WIDTH + 200..row * WIDTH + 340];
        assert!((end - 12..end).all(|row| line(row).iter().all(|v| *v > 24)));
    }
}
