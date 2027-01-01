use std::collections::HashMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{App, DevicePixels, Global, RenderImage, SvgRenderer, SvgSize, size};
use image::{
    DynamicImage, GenericImageView as _, ImageDecoder as _, ImageFormat, ImageReader,
    imageops::FilterType,
};

const AVATAR_PREFIX: &str = "operator-avatar";
const MAX_AVATAR_BYTES: u64 = 10 * 1024 * 1024;
const SAVED_AVATAR_SIDE: u32 = 256;
const AVATAR_RASTER_SCALE: u32 = 2;
const SUPPORTED_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff", "svg",
];

type AvatarRenderCache = Mutex<HashMap<(PathBuf, u32), Arc<RenderImage>>>;
static AVATAR_RENDER_CACHE: OnceLock<AvatarRenderCache> = OnceLock::new();

/// Global handle to the operator's saved custom avatar file, synced from [`crate::state::AppState`].
pub struct OperatorAvatarGlobal(pub Option<PathBuf>);

impl Global for OperatorAvatarGlobal {}

fn clear_render_cache() {
    if let Some(cache) = AVATAR_RENDER_CACHE.get()
        && let Ok(mut guard) = cache.lock()
    {
        guard.clear();
    }
}

pub fn operator_avatar_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("rushdino-desktop")
}

fn is_supported_avatar_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if !name.starts_with(AVATAR_PREFIX) {
        return false;
    }
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| SUPPORTED_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

fn list_avatar_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && is_supported_avatar_file(path))
        .collect();
    paths.sort();
    paths
}

fn decode_and_crop_square(bytes: &[u8]) -> Result<image::RgbaImage, String> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|err| format!("Could not detect avatar image format: {err}"))?;
    let mut decoder = reader
        .into_decoder()
        .map_err(|_| "Selected file is not a valid image.".to_owned())?;
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder)
        .map_err(|_| "Selected file is not a valid image.".to_owned())?;
    if let Some(orientation) = orientation {
        img.apply_orientation(orientation);
    }
    let (w, h) = img.dimensions();
    let side = w.min(h).max(1);
    let x = (w.saturating_sub(side)) / 2;
    let y = (h.saturating_sub(side)) / 2;
    Ok(img.crop_imm(x, y, side, side).to_rgba8())
}

fn resize_square_rgba(square: &image::RgbaImage, target_side: u32) -> image::RgbaImage {
    let target_side = target_side.max(1);
    if square.width() == target_side && square.height() == target_side {
        return square.clone();
    }
    image::imageops::resize(square, target_side, target_side, FilterType::Lanczos3)
}

fn rgba_to_bgra_render_image(mut rgba: image::RgbaImage) -> Arc<RenderImage> {
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new([image::Frame::new(rgba)]))
}

pub fn load_operator_avatar_path() -> Option<PathBuf> {
    load_operator_avatar_in(&operator_avatar_dir())
}

pub fn load_operator_avatar_in(dir: &Path) -> Option<PathBuf> {
    let files = list_avatar_files(dir);
    files.into_iter().max_by_key(|path| {
        let mtime = fs::metadata(path)
            .and_then(|m| m.modified())
            .unwrap_or(UNIX_EPOCH);
        (mtime, path.clone())
    })
}

pub fn save_operator_avatar(source: &Path) -> Result<PathBuf, String> {
    save_operator_avatar_in(&operator_avatar_dir(), source)
}

pub fn save_operator_avatar_in(dir: &Path, source: &Path) -> Result<PathBuf, String> {
    if !source.is_file() {
        return Err("Selected avatar file could not be read.".to_owned());
    }
    let ext = source
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .filter(|e| SUPPORTED_EXTENSIONS.contains(&e.as_str()))
        .ok_or_else(|| {
            "Choose an image file (PNG, JPG, WebP, GIF, BMP, TIFF, or SVG).".to_owned()
        })?;

    let meta = fs::metadata(source)
        .map_err(|err| format!("Could not read avatar file metadata: {err}"))?;
    let len = meta.len();
    if len == 0 {
        return Err("Selected avatar image is empty.".to_owned());
    }
    if len > MAX_AVATAR_BYTES {
        return Err("Avatar image must be 10 MB or smaller.".to_owned());
    }

    fs::create_dir_all(dir).map_err(|err| format!("Could not create avatar folder: {err}"))?;

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = dir.join(format!(
        "{AVATAR_PREFIX}.tmp.{}.{}",
        std::process::id(),
        nanos
    ));

    let dest_path = if ext == "svg" {
        let dest = dir.join(format!("{AVATAR_PREFIX}-{nanos}.svg"));
        fs::copy(source, &tmp_path).map_err(|err| format!("Could not copy avatar image: {err}"))?;
        fs::rename(&tmp_path, &dest)
            .map_err(|err| format!("Could not save avatar image: {err}"))?;
        dest
    } else {
        let raw_bytes =
            fs::read(source).map_err(|err| format!("Could not read avatar image: {err}"))?;
        let square = decode_and_crop_square(&raw_bytes)?;
        let saved_rgba = if square.width() > SAVED_AVATAR_SIDE {
            resize_square_rgba(&square, SAVED_AVATAR_SIDE)
        } else {
            square
        };
        let mut encoded = Vec::new();
        DynamicImage::ImageRgba8(saved_rgba)
            .write_to(&mut Cursor::new(&mut encoded), ImageFormat::Png)
            .map_err(|err| format!("Could not encode avatar image: {err}"))?;
        fs::write(&tmp_path, &encoded)
            .map_err(|err| format!("Could not write avatar image: {err}"))?;
        let dest = dir.join(format!("{AVATAR_PREFIX}-{nanos}.png"));
        fs::rename(&tmp_path, &dest)
            .map_err(|err| format!("Could not save avatar image: {err}"))?;
        dest
    };

    for existing in list_avatar_files(dir) {
        if existing != dest_path {
            let _ = fs::remove_file(existing);
        }
    }
    clear_render_cache();

    Ok(dest_path)
}

pub fn remove_operator_avatar() -> Result<(), String> {
    remove_operator_avatar_in(&operator_avatar_dir())
}

pub fn remove_operator_avatar_in(dir: &Path) -> Result<(), String> {
    for path in list_avatar_files(dir) {
        fs::remove_file(&path).map_err(|err| format!("Could not remove avatar image: {err}"))?;
    }
    clear_render_cache();
    Ok(())
}

pub fn render_operator_avatar_image(
    path: &Path,
    size_px: f32,
    renderer: &SvgRenderer,
) -> Option<Arc<RenderImage>> {
    let side = size_px.round().max(1.0) as u32;
    let device_side = side.saturating_mul(AVATAR_RASTER_SCALE);
    let cache = AVATAR_RENDER_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (path.to_path_buf(), device_side);
    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.get(&key)
    {
        return Some(cached.clone());
    }

    let bytes = fs::read(path).ok()?;
    let is_svg = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    let rendered = if is_svg {
        let parsed = renderer.parse_svg(&bytes).ok()?;
        let device = DevicePixels(device_side as i32);
        renderer
            .render_parsed(&parsed, SvgSize::ExactSize(size(device, device)))
            .ok()?
    } else {
        let square = decode_and_crop_square(&bytes).ok()?;
        let resized = resize_square_rgba(&square, device_side);
        rgba_to_bgra_render_image(resized)
    };

    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, rendered.clone());
    }
    Some(rendered)
}

pub fn current_operator_avatar(cx: &App) -> Option<PathBuf> {
    cx.try_global::<OperatorAvatarGlobal>()
        .and_then(|global| global.0.clone())
}

pub fn sync_operator_avatar_global(path: Option<PathBuf>, cx: &mut App) {
    clear_render_cache();
    cx.set_global(OperatorAvatarGlobal(path));
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use image::{Rgba, RgbaImage};

    use super::*;

    fn write_sample_image(path: &Path, width: u32, height: u32, format: ImageFormat) {
        let mut img = RgbaImage::new(width, height);
        for (x, y, pixel) in img.enumerate_pixels_mut() {
            *pixel = Rgba([(x % 256) as u8, (y % 256) as u8, 200, 255]);
        }
        DynamicImage::ImageRgba8(img)
            .save_with_format(path, format)
            .unwrap();
    }

    #[test]
    fn save_load_replace_and_remove_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let src_dir = tempfile::tempdir().unwrap();
        let png_src = src_dir.path().join("me.PNG");
        let jpg_src = src_dir.path().join("me2.jpg");
        write_sample_image(&png_src, 64, 64, ImageFormat::Png);
        write_sample_image(&jpg_src, 80, 80, ImageFormat::Jpeg);

        assert_eq!(load_operator_avatar_in(dir.path()), None);

        let saved_one = save_operator_avatar_in(dir.path(), &png_src).unwrap();
        assert!(saved_one.exists());
        assert_eq!(saved_one.extension().and_then(|e| e.to_str()), Some("png"));
        assert_eq!(load_operator_avatar_in(dir.path()), Some(saved_one.clone()));

        let saved_two = save_operator_avatar_in(dir.path(), &jpg_src).unwrap();
        assert_ne!(saved_one, saved_two);
        assert!(!saved_one.exists());
        assert!(saved_two.exists());
        assert_eq!(saved_two.extension().and_then(|e| e.to_str()), Some("png"));
        assert_eq!(load_operator_avatar_in(dir.path()), Some(saved_two));

        remove_operator_avatar_in(dir.path()).unwrap();
        assert_eq!(load_operator_avatar_in(dir.path()), None);
    }

    #[test]
    fn save_resizes_and_center_crops_large_non_square_image_to_256px_png() {
        let dir = tempfile::tempdir().unwrap();
        let src_dir = tempfile::tempdir().unwrap();
        let large_src = src_dir.path().join("portrait.png");
        write_sample_image(&large_src, 600, 400, ImageFormat::Png);

        let saved = save_operator_avatar_in(dir.path(), &large_src).unwrap();
        let saved_img = image::open(&saved).unwrap();
        assert_eq!(
            saved_img.dimensions(),
            (SAVED_AVATAR_SIDE, SAVED_AVATAR_SIDE)
        );
    }

    #[test]
    fn rgba_to_bgra_and_retina_resize_produce_exact_device_pixels() {
        let mut rgba = RgbaImage::new(128, 128);
        for (_, _, pixel) in rgba.enumerate_pixels_mut() {
            *pixel = Rgba([10, 80, 220, 255]);
        }
        let mut buf = Vec::new();
        DynamicImage::ImageRgba8(rgba)
            .write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
            .unwrap();
        let square = decode_and_crop_square(&buf).unwrap();
        let resized = resize_square_rgba(&square, 64);
        assert_eq!(resized.dimensions(), (64, 64));

        let rendered = rgba_to_bgra_render_image(resized);
        let size = rendered.size(0);
        assert_eq!(size.width.0, 64);
        assert_eq!(size.height.0, 64);
        let bytes = rendered.as_bytes(0).unwrap();
        assert_eq!(&bytes[..4], &[220, 80, 10, 255]);
    }

    #[test]
    fn rejects_non_image_empty_corrupt_and_oversized_files() {
        let dir = tempfile::tempdir().unwrap();
        let src_dir = tempfile::tempdir().unwrap();

        let txt = src_dir.path().join("notes.txt");
        fs::write(&txt, b"hello").unwrap();
        assert!(save_operator_avatar_in(dir.path(), &txt).is_err());

        let corrupt = src_dir.path().join("broken.png");
        fs::write(&corrupt, b"not-valid-png-bytes").unwrap();
        assert!(save_operator_avatar_in(dir.path(), &corrupt).is_err());

        let empty = src_dir.path().join("empty.png");
        fs::write(&empty, b"").unwrap();
        assert!(save_operator_avatar_in(dir.path(), &empty).is_err());

        let missing = src_dir.path().join("missing.png");
        assert!(save_operator_avatar_in(dir.path(), &missing).is_err());

        let big = src_dir.path().join("huge.png");
        fs::File::create(&big)
            .unwrap()
            .set_len(MAX_AVATAR_BYTES + 1)
            .unwrap();
        assert!(save_operator_avatar_in(dir.path(), &big).is_err());
    }
}
