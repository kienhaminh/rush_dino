//! Dino's face in the menu bar: one colour on clear, as macOS wants it, so the system tints it
//! for a light or dark bar. It is drawn for 18 points, not scaled down from the app icon, whose
//! horn and cheeks run together at that size: gaps part the head from the plates behind it.

use std::fmt::Write as _;

use gpui::{DevicePixels, SvgRenderer, SvgSize, size};

use super::model::Face;

/// The side of the glyph, in points.
pub const SIDE: u32 = 18;

const HEAD: &str = "M7.6 4.6 C11.6 4.4 14.6 7 14.7 10.8 C14.8 14.6 11.8 17 7.8 17 \
C3.6 17 0.8 15.6 0.8 12.9 C0.8 11.6 1.5 10.9 1.8 9.8 C2.4 6.6 4.4 4.8 7.6 4.6Z";
/// The plates down Dino's back: centre and radius.
const PLATES: [(f32, f32, f32); 3] = [(8.6, 2.9, 2.35), (13.0, 4.5, 2.3), (15.6, 8.6, 2.1)];
/// The clear line between the head and the plates.
const GAP: f32 = 0.9;
const AWAKE: &str = r##"<ellipse cx="4.5" cy="9" rx="1" ry="1.55"/>
<ellipse cx="9.9" cy="8.9" rx="1.5" ry="1.9"/>
<path d="M3.6 12.8 Q7 13.4 10.6 12.2 Q9.6 15 7 15 Q4.6 15 3.6 12.8Z"/>"##;
const ASLEEP: &str = r##"<g fill="none" stroke="#000" stroke-width="1.1" stroke-linecap="round">
<path d="M3.3 9.2 Q4.4 10.4 5.5 9.2"/><path d="M8.3 9.1 Q9.9 10.7 11.5 9.1"/>
<path d="M5 13.3 Q7 14.4 9.2 13"/></g>"##;
/// The dot of an unread reply: centre, radius, and the clear ring around it.
const DOT: (f32, f32, f32) = (14.9, 14.9, 2.7);
const DOT_RING: f32 = 1.2;

fn svg(face: Face, unread: bool, phase: u8) -> String {
    let holes = match face {
        Face::Awake => AWAKE,
        Face::Asleep | Face::Away => ASLEEP,
    };
    let (x, y, r) = DOT;
    let (dot, room) = if unread {
        (
            format!(r##"<circle cx="{x}" cy="{y}" r="{r}"/>"##),
            format!(r##"<circle cx="{x}" cy="{y}" r="{}"/>"##, r + DOT_RING),
        )
    } else {
        Default::default()
    };
    let mut plates = String::new();
    // One full-size plate travels along the crest. Keep the face, badge
    // and canvas fixed so the count and click target never shift.
    for (i, (x, y, r)) in PLATES.into_iter().enumerate() {
        let r = if phase == 0 || usize::from(phase) == i + 1 {
            r
        } else {
            r * 0.48
        };
        let _ = write!(plates, r##"<circle cx="{x}" cy="{y}" r="{r}"/>"##);
    }
    let mask = |id: &str, cut: &str| {
        format!(
            r##"<mask id="{id}" maskUnits="userSpaceOnUse" x="0" y="0" width="18" height="18">
<rect width="18" height="18" fill="#fff"/>{cut}{room}</mask>"##
        )
    };
    let behind = mask(
        "behind",
        &format!(
            r##"<path d="{HEAD}" stroke="#000" stroke-width="{}"/>"##,
            GAP * 2.0
        ),
    );
    let face = mask("face", holes);
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="18" height="18" viewBox="0 0 18 18">
<defs>{behind}{face}</defs><g mask="url(#behind)">{plates}</g>
<g mask="url(#face)"><path d="{HEAD}"/></g>{dot}</svg>"##
    )
}

/// The glyph `scale` pixels to a point, as a PNG in black on clear.
pub fn png(face: Face, unread: bool, scale: u32, renderer: &SvgRenderer) -> Option<Vec<u8>> {
    frame(face, unread, 0, scale, renderer)
}

pub(super) fn frame(
    face: Face,
    unread: bool,
    phase: u8,
    scale: u32,
    renderer: &SvgRenderer,
) -> Option<Vec<u8>> {
    let side = SIDE * scale;
    let drawing = renderer
        .parse_svg(svg(face, unread, phase).as_bytes())
        .ok()?;
    let device = DevicePixels(side as i32);
    let drawn = renderer
        .render_parsed(&drawing, SvgSize::ExactSize(size(device, device)))
        .ok()?;
    let pixels: Vec<u8> = drawn
        .as_bytes(0)?
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|[_, _, _, alpha]| [0, 0, 0, *alpha])
        .collect();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_raw(side, side, pixels)?
        .write_to(&mut png, image::ImageFormat::Png)
        .ok()?;
    Some(png.into_inner())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn drawn(face: Face, unread: bool, scale: u32) -> image::RgbaImage {
        let renderer = SvgRenderer::new(Arc::new(()));
        let png = png(face, unread, scale, &renderer).expect("the glyph draws");
        image::load_from_memory(&png).unwrap().to_rgba8()
    }

    #[test]
    fn control_wave_keeps_the_unread_dot_and_template_size() {
        let renderer = SvgRenderer::new(Arc::new(()));
        for scale in [1, 2] {
            let mut seen = Vec::new();
            for phase in 0..=3 {
                let png = frame(Face::Awake, true, phase, scale, &renderer).unwrap();
                let image = image::load_from_memory(&png).unwrap().to_rgba8();
                assert_eq!(image.dimensions(), (SIDE * scale, SIDE * scale));
                assert!(image.get_pixel(15 * scale, 15 * scale).0[3] > 245);
                assert!(!seen.contains(&png));
                seen.push(png);
            }
        }
    }

    // Failure cases: a colour the system cannot tint, a glyph cut at an edge or lost, or two
    // states that look the same in the bar.
    #[test]
    fn tray_icon_renders_distinct_monochrome_bitmaps_for_each_state() {
        for scale in [1, 2] {
            let mut seen = Vec::new();
            for face in [Face::Awake, Face::Asleep] {
                for unread in [false, true] {
                    let picture = drawn(face, unread, scale);
                    assert_eq!(picture.dimensions(), (SIDE * scale, SIDE * scale));
                    assert!(picture.pixels().all(|p| p.0[..3] == [0, 0, 0]));
                    let inked = picture.pixels().filter(|p| p.0[3] > 200).count();
                    let share = inked as f32 / (SIDE * scale * SIDE * scale) as f32;
                    assert!((0.3..0.7).contains(&share), "{face:?} covers {share}");
                    assert!(!seen.contains(&picture), "{face:?} {unread} at {scale}");
                    seen.push(picture);
                }
            }
        }
        // The pupil-side eye is a hole when awake, and the dot stands clear of the head.
        let awake = drawn(Face::Awake, false, 2);
        assert!(awake.get_pixel(20, 18).0[3] < 40);
        let unread = drawn(Face::Awake, true, 2);
        assert!(unread.get_pixel(30, 30).0[3] > 250);
        assert!(unread.get_pixel(23, 30).0[3] < 60);
    }
}
