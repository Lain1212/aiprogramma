use anyhow::{Context, Result, ensure};
use std::io::Cursor;

const MAX_SIDE: u32 = 1568;
const PHOTO_SIDE: u32 = 2200;

pub fn shrink(bytes: &[u8]) -> Result<Vec<u8>> {
    ensure!(bytes.len() <= 50 * 1024 * 1024, "Картинка больше 50 МБ");
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(1 << 30);
    reader.limits(limits);
    let jpeg = reader.format() == Some(image::ImageFormat::Jpeg);
    let picture = reader.decode().context("Поддерживаются картинки PNG и JPEG")?;
    if picture.width() <= MAX_SIDE && picture.height() <= MAX_SIDE {
        return Ok(bytes.to_vec());
    }
    let picture = picture.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::CatmullRom);
    let mut out = Cursor::new(Vec::new());
    if jpeg {
        picture.to_rgb8().write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
            &mut out, 90,
        ))?;
    } else {
        picture.write_to(&mut out, image::ImageFormat::Png)?;
    }
    Ok(out.into_inner())
}

pub fn from_rgba(width: usize, height: usize, rgba: Vec<u8>) -> Result<Vec<u8>> {
    let picture = image::RgbaImage::from_raw(width as u32, height as u32, rgba)
        .context("Повреждена картинка в буфере обмена")?;
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::from(picture).to_rgb8().write_to(&mut out, image::ImageFormat::Png)?;
    shrink(&out.into_inner())
}

/// Снимок для телефона: размер важнее точности.
pub fn photo(width: u32, height: u32, rgba: Vec<u8>) -> Result<Vec<u8>> {
    let picture = image::RgbaImage::from_raw(width, height, rgba).context("Повреждён снимок")?;
    let mut picture = image::DynamicImage::from(picture);
    if width.max(height) > PHOTO_SIDE {
        picture = picture.resize(PHOTO_SIDE, PHOTO_SIDE, image::imageops::FilterType::Triangle);
    }
    let mut out = Cursor::new(Vec::new());
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82);
    picture.to_rgb8().write_with_encoder(encoder)?;
    Ok(out.into_inner())
}

pub fn data_url(bytes: &[u8]) -> String {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let kind = if bytes.starts_with(b"\x89PNG") { "png" } else { "jpeg" };
    format!("data:image/{kind};base64,{}", STANDARD.encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_pictures_shrink_and_small_ones_stay_intact() {
        let big = from_rgba(3000, 1000, vec![200; 3000 * 1000 * 4]).unwrap();
        let size = image::load_from_memory(&big).unwrap();
        assert_eq!((size.width(), size.height()), (1568, 523));
        let small = from_rgba(20, 10, vec![9; 800]).unwrap();
        assert_eq!(shrink(&small).unwrap(), small);
        assert!(shrink(b"not an image").is_err());
        assert!(data_url(&small).starts_with("data:image/png;base64,"));
    }
}
