//! A picture ready to draw, and the light it throws on the page around it.

use std::{io::Cursor, path::Path, sync::Arc};

use gpui::{RenderImage, SvgRenderer};
use image::{
    DynamicImage, Frame, ImageDecoder as _, ImageFormat, ImageReader, RgbaImage, imageops,
};

/// The longest side a picture is drawn at; a larger one is scaled down once, so a camera's
/// original neither fills the graphics memory nor passes what a texture may be.
const MAX_SIDE: u32 = 8192;
/// The longest side a drawing (SVG) is drawn at, however small it says it is.
const DRAWING_SIDE: f32 = 2400.0;
/// The largest file read: past this the default app opens it.
const MAX_BYTES: u64 = 256 * 1024 * 1024;
/// The light's own size: only soft colour, so a handful of pixels carries it.
const LIGHT_SIDE: u32 = 96;

pub struct Picture {
    pub image: Arc<RenderImage>,
    /// The picture's own size, before any scaling down.
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    /// Some of it shows what is behind it.
    pub see_through: bool,
    pub light: Arc<RenderImage>,
}

/// A chat card at twice its displayed resolution. Only the first frame is needed.
pub(crate) fn thumbnail(
    data: &[u8],
    drawing: bool,
    svg: &SvgRenderer,
) -> Result<Arc<RenderImage>, String> {
    if drawing {
        let tree = svg.parse_svg(data).map_err(|e| e.to_string())?;
        let size = usvg::Tree::from_data(data, &usvg::Options::default())
            .map_err(|e| e.to_string())?
            .size();
        let scale = (964. / size.width()).min(512. / size.height());
        let side = |value: f32| gpui::DevicePixels(((value * scale).round() as i32).max(1));
        return svg
            .render_parsed(
                &tree,
                gpui::SvgSize::ExactSize(gpui::size(side(size.width()), side(size.height()))),
            )
            .map_err(|e| e.to_string());
    }
    let mut reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(unreadable)?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder).map_err(unreadable)?;
    picture.apply_orientation(orientation);
    Ok(drawable(picture.thumbnail(964, 512).into_rgba8()))
}

/// Reads and decodes the picture at `path`.
pub fn read(path: &Path, svg: &SvgRenderer) -> Result<Picture, String> {
    let bytes = std::fs::metadata(path)
        .map_err(|e| format!("Could not read the picture: {e}"))?
        .len();
    if bytes > MAX_BYTES {
        return Err("This picture is too large to show here.".into());
    }
    let data = std::fs::read(path).map_err(|e| format!("Could not read the picture: {e}"))?;
    let name = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if name.eq_ignore_ascii_case("svg") {
        return read_svg(&data, bytes, svg);
    }
    let reader = ImageReader::new(Cursor::new(&data))
        .with_guessed_format()
        .map_err(|e| format!("Could not read the picture: {e}"))?;
    let format = reader.format();
    let mut decoder = reader.into_decoder().map_err(unreadable)?;
    let turned = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder).map_err(unreadable)?;
    // A phone stores the picture as the sensor saw it and says how to turn it.
    picture.apply_orientation(turned);
    let (width, height) = (picture.width(), picture.height());
    if width.max(height) > MAX_SIDE {
        picture = picture.resize(MAX_SIDE, MAX_SIDE, imageops::FilterType::Triangle);
    }
    let see_through = picture.color().has_alpha();
    let pixels = picture.into_rgba8();
    let see_through = see_through && pixels.pixels().any(|p| p.0[3] < 255);
    let light = light(&pixels);
    let image = match format {
        // Its other frames play too.
        Some(ImageFormat::Gif) => gpui::Image::from_bytes(gpui::ImageFormat::Gif, data)
            .to_image_data(svg.clone())
            .map_err(|e| format!("Could not read the picture: {e}"))?,
        _ => drawable(pixels),
    };
    Ok(Picture {
        image,
        width,
        height,
        bytes,
        see_through,
        light,
    })
}

fn unreadable(error: image::ImageError) -> String {
    format!("Could not read the picture: {error}")
}

fn read_svg(data: &[u8], bytes: u64, svg: &SvgRenderer) -> Result<Picture, String> {
    let (image, pixels, (width, height)) = draw_svg(data, svg)?;
    Ok(Picture {
        width,
        height,
        bytes,
        see_through: pixels.pixels().any(|p| p.0[3] < 255),
        light: light(&pixels),
        image,
    })
}

/// A drawing as a PNG, for what shows no drawings, and the size it says it has.
pub fn svg_as_png(data: &[u8], svg: &SvgRenderer) -> Result<(Vec<u8>, (u32, u32)), String> {
    let (_, pixels, size) = draw_svg(data, svg)?;
    let mut png = Cursor::new(Vec::new());
    pixels
        .write_to(&mut png, ImageFormat::Png)
        .map_err(|e| format!("Could not draw the drawing: {e}"))?;
    Ok((png.into_inner(), size))
}

type Drawn = (Arc<RenderImage>, RgbaImage, (u32, u32));

fn draw_svg(data: &[u8], svg: &SvgRenderer) -> Result<Drawn, String> {
    let unreadable = |e: usvg::Error| format!("Could not read the drawing: {e}");
    let own = usvg::Tree::from_data(data, &usvg::Options::default())
        .map_err(unreadable)?
        .size();
    // Lines stay sharp when zoomed in: a small icon is drawn far larger than it is.
    let scale = (DRAWING_SIDE / own.width().max(own.height())).max(1.0);
    let image = svg
        .render_parsed(
            &svg.parse_svg(data).map_err(unreadable)?,
            gpui::SvgSize::Size(gpui::size(
                gpui::DevicePixels((own.width() * scale) as i32),
                gpui::DevicePixels((own.height() * scale) as i32),
            )),
        )
        .map_err(unreadable)?;
    let size = image.size(0);
    let mut pixels = image
        .as_bytes(0)
        .and_then(|raw| {
            RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, raw.to_vec())
        })
        .ok_or("Could not read the drawing.")?;
    swap_red_and_blue(&mut pixels);
    let size = |side: f32| (side.round() as u32).max(1);
    Ok((image, pixels, (size(own.width()), size(own.height()))))
}

/// The renderer takes blue first.
fn swap_red_and_blue(pixels: &mut RgbaImage) {
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
}

/// RGBA pixels as an image the renderer draws.
pub fn drawable(mut pixels: RgbaImage) -> Arc<RenderImage> {
    swap_red_and_blue(&mut pixels);
    Arc::new(RenderImage::new([Frame::new(pixels)]))
}

const DARKEST_LIGHT: i32 = 70;
const BRIGHTEST_LIGHT: i32 = 160;

/// The light a picture throws on the page: its colours spread out until no shape is left, a
/// little richer than the picture so they still read once they are faint.
pub fn light(picture: &RgbaImage) -> Arc<RenderImage> {
    drawable(spread(picture))
}

fn spread(picture: &RgbaImage) -> RgbaImage {
    soften(DynamicImage::ImageRgba8(imageops::thumbnail(
        picture, 24, 24,
    )))
}

/// [`light`] of a decoded video frame, whose pixels are already blue first.
pub fn light_of_frame(frame: &DynamicImage) -> Arc<RenderImage> {
    // DynamicImage runs these filters inside the optimized image crate even in a
    // debug build. Instantiating them here can take longer than a video frame.
    let light = soften(frame.thumbnail_exact(24, 24));
    Arc::new(RenderImage::new([Frame::new(light)]))
}

fn soften(small: DynamicImage) -> RgbaImage {
    let mut soft = small.fast_blur(3.2).into_rgba8();
    for pixel in soft.pixels_mut() {
        let [r, g, b, a] = pixel.0;
        let [r, g, b] = light_tone([r, g, b]);
        *pixel = image::Rgba([r, g, b, a]);
    }
    DynamicImage::ImageRgba8(soft)
        .resize_exact(LIGHT_SIDE, LIGHT_SIDE, imageops::FilterType::CatmullRom)
        .fast_blur(6.0)
        .into_rgba8()
}

/// A colour as light: richer, and held between dark and bright, so neither a night shot nor a
/// white page takes the contrast from the text that sits on it.
pub fn light_tone(color: [u8; 3]) -> [u8; 3] {
    let [r, g, b] = color.map(i32::from);
    let grey = (r * 3 + g * 6 + b) / 10;
    let held = DARKEST_LIGHT + grey * (BRIGHTEST_LIGHT - DARKEST_LIGHT) / 255;
    [r, g, b].map(|c| (held + (c - grey) * 5 / 4).clamp(0, 255) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn saved(name: &str, picture: &DynamicImage) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        picture.save(&path).unwrap();
        (dir, path)
    }

    fn svg() -> SvgRenderer {
        SvgRenderer::new(Arc::new(()))
    }

    #[test]
    fn artifact_thumbnails_fit_the_card_in_both_orientations() {
        let svg = svg();
        let drawing = br#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="200"><rect width="100" height="200"/></svg>"#;
        let portrait = thumbnail(drawing, true, &svg).unwrap().size(0);
        assert_eq!((portrait.width.0, portrait.height.0), (256, 512));
        let (_dir, path) = saved("wide.png", &DynamicImage::new_rgba8(1928, 512));
        let wide = thumbnail(&std::fs::read(path).unwrap(), false, &svg)
            .unwrap()
            .size(0);
        assert_eq!((wide.width.0, wide.height.0), (964, 256));
        assert!(thumbnail(b"broken", false, &svg).is_err());
    }

    // Failure cases: red and blue arrive swapped, the size is the texture's rather than the
    // picture's own, or an opaque picture is said to be see-through.
    #[test]
    fn a_picture_keeps_its_size_and_colours() {
        let mut pixels = RgbaImage::from_pixel(40, 20, Rgba([200, 10, 30, 255]));
        let (_dir, path) = saved("photo.png", &DynamicImage::ImageRgba8(pixels.clone()));
        let picture = read(&path, &svg()).unwrap();
        assert_eq!((picture.width, picture.height), (40, 20));
        assert_eq!(
            &picture.image.as_bytes(0).unwrap()[..4],
            &[30, 10, 200, 255]
        );
        assert!(!picture.see_through);

        pixels.put_pixel(3, 3, Rgba([0, 0, 0, 0]));
        let (_dir, path) = saved("cutout.png", &DynamicImage::ImageRgba8(pixels));
        assert!(read(&path, &svg()).unwrap().see_through);
    }

    // Failure cases: a huge original is drawn whole, or its label tells the scaled-down size.
    #[test]
    fn an_oversized_picture_is_drawn_smaller_and_still_tells_its_size() {
        let wide = DynamicImage::ImageLuma8(image::GrayImage::new(MAX_SIDE + 808, 90));
        let (_dir, path) = saved("panorama.png", &wide);
        let picture = read(&path, &svg()).unwrap();
        assert_eq!((picture.width, picture.height), (9000, 90));
        assert_eq!(picture.image.size(0).width.0, MAX_SIDE as i32);
    }

    // Failure case: the light keeps an edge or a detail of the picture, so the page behind it
    // looks like a second, broken picture.
    #[test]
    fn the_light_has_the_colours_and_none_of_the_shapes() {
        let mut picture = RgbaImage::from_pixel(400, 400, Rgba([220, 40, 40, 255]));
        for (x, _, pixel) in picture.enumerate_pixels_mut() {
            if x >= 200 {
                *pixel = Rgba([40, 40, 220, 255]);
            }
        }
        let light = spread(&picture);
        let video = light_of_frame(&DynamicImage::ImageRgba8(picture));
        assert_eq!(video.as_bytes(0).unwrap(), light.as_raw().as_slice());
        let (left, right) = (light.get_pixel(4, 48), light.get_pixel(91, 48));
        assert!(left.0[0] > left.0[2] && right.0[2] > right.0[0]);
        let step = (1..LIGHT_SIDE)
            .map(|x| {
                let (a, b) = (light.get_pixel(x - 1, 48), light.get_pixel(x, 48));
                a.0[0].abs_diff(b.0[0])
            })
            .max()
            .unwrap();
        assert!(step < 16, "a hard edge is left in the light: {step}");
    }

    #[test]
    fn a_broken_picture_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.png");
        std::fs::write(&path, b"not a picture").unwrap();
        assert!(
            read(&path, &svg())
                .err()
                .unwrap()
                .contains("Could not read")
        );
        assert!(read(&dir.path().join("gone.png"), &svg()).is_err());
    }
}
