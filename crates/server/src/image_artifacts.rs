use rushdino_common::{AppError, Result};

pub(crate) fn validate_png(image: &[u8]) -> Result<()> {
    let mut offset = 8usize;
    let mut first_chunk = true;
    let mut has_image_data = false;
    loop {
        let header_end = offset.checked_add(8).ok_or_else(failed)?;
        if header_end > image.len() {
            return Err(failed());
        }
        let length = u32::from_be_bytes(image[offset..offset + 4].try_into().map_err(|_| failed())?)
            as usize;
        let kind = &image[offset + 4..header_end];
        let data_end = header_end.checked_add(length).ok_or_else(failed)?;
        let chunk_end = data_end.checked_add(4).ok_or_else(failed)?;
        if chunk_end > image.len() {
            return Err(failed());
        }
        if first_chunk {
            if kind != b"IHDR" || length != 13 {
                return Err(failed());
            }
            let mut crc_input = Vec::with_capacity(17);
            crc_input.extend_from_slice(kind);
            crc_input.extend_from_slice(&image[header_end..data_end]);
            if crc32(&crc_input)
                != u32::from_be_bytes(
                    image[data_end..chunk_end]
                        .try_into()
                        .map_err(|_| failed())?,
                )
            {
                return Err(failed());
            }
            first_chunk = false;
        }
        if kind == b"IDAT" && length > 0 {
            has_image_data = true;
        }
        if kind == b"IEND" {
            if length != 0 || !has_image_data || chunk_end != image.len() {
                return Err(failed());
            }
            return Ok(());
        }
        offset = chunk_end;
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = 0u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

fn failed() -> AppError {
    AppError::Agent("invalid PNG image artifact".into())
}
