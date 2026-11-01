use super::{error, protocol::Image};
use image::ImageEncoder;
use rushdino_common::Result;
use std::{
    fs,
    io::{Cursor, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
const MAX_BYTES: u64 = 32 * 1024 * 1024;

pub(super) async fn read(app_data: &Path, image: Image) -> Result<Vec<u8>> {
    let brain = app_data.join("brain");
    let directory = brain.join(&image.conversation);
    for p in [&brain, &directory] {
        if fs::symlink_metadata(p)
            .map_err(|_| error("returned no image artifact"))?
            .file_type()
            .is_symlink()
        {
            return Err(error("returned an unsafe image artifact"));
        }
    }
    let prefix = format!("{}_", image.name);
    let mut selected = None;
    for entry in fs::read_dir(&directory).map_err(|_| error("returned no image artifact"))? {
        let entry = entry?;
        let filename = entry.file_name();
        let Some(filename) = filename.to_str() else {
            continue;
        };
        let Some((stem, extension)) = filename.rsplit_once('.') else {
            continue;
        };
        if !matches!(
            extension.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg"
        ) || !stem
            .strip_prefix(&prefix)
            .is_some_and(|v| !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit()))
        {
            continue;
        }
        let meta = fs::symlink_metadata(entry.path())?;
        if !meta.is_file()
            || meta.file_type().is_symlink()
            || meta.len() > MAX_BYTES
            || selected.is_some()
        {
            return Err(error("returned an unsafe or ambiguous image artifact"));
        }
        let mut bytes = Vec::new();
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(entry.path())?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(error("returned an oversized image artifact"));
        }
        selected = Some(bytes);
    }
    let bytes = selected.ok_or_else(|| error("returned no image artifact"))?;
    tokio::task::spawn_blocking(move || normalize(bytes))
        .await
        .map_err(|_| error("could not decode its image"))?
}

fn normalize(bytes: Vec<u8>) -> Result<Vec<u8>> {
    let format =
        image::guess_format(&bytes).map_err(|_| error("returned a corrupt image artifact"))?;
    if !matches!(format, image::ImageFormat::Png | image::ImageFormat::Jpeg) {
        return Err(error("returned an unsupported image artifact"));
    }
    match format {
        image::ImageFormat::Png => crate::image_artifacts::validate_png(&bytes)
            .map_err(|_| error("returned a corrupt image artifact"))?,
        image::ImageFormat::Jpeg
            if bytes.starts_with(&[0xff, 0xd8]) && bytes.ends_with(&[0xff, 0xd9]) => {}
        _ => return Err(error("returned a truncated image artifact")),
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader
        .decode()
        .map_err(|_| error("returned a corrupt or oversized image artifact"))?;
    let mut output = BoundedImage(Vec::new());
    image::codecs::png::PngEncoder::new(&mut output)
        .write_image(
            decoded.as_bytes(),
            decoded.width(),
            decoded.height(),
            decoded.color().into(),
        )
        .map_err(|_| error("could not save its image within size limits"))?;
    let bytes = output.0;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(error("returned an oversized image artifact"));
    }
    Ok(bytes)
}

struct BoundedImage(Vec<u8>);
impl Write for BoundedImage {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.0.len().saturating_add(bytes.len()) > MAX_BYTES as usize {
            return Err(std::io::Error::other("image size limit"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
