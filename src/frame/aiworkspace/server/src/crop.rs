//! A generated picture in the shape the macro asked for: many models cannot
//! make a picture of any aspect, and a picture paid for is kept — so `asset.import_object { aspect }` crops a picture
//! whose aspect is off the asked one by more than [`TOLERANCE`] around its centre, never scales it and never has it
//! generated again. The crop keeps the picture's format; WebP is written lossless (the encoder has no lossy mode).

use image::codecs::{jpeg::JpegEncoder, png::PngEncoder, webp::WebPEncoder};
use image::{DynamicImage, ImageFormat};

/// The relative error of a picture's aspect (`|actual - asked| / asked`, of width / height) above which it is cropped: the
/// 5% the AICC contract allows between a request's `size` and `aspect_ratio`.
pub const TOLERANCE: f64 = 0.05;

/// The quality a cropped JPEG is written with.
const JPEG_QUALITY: u8 = 92;

/// The media types a picture can be cropped in.
pub const CROPPABLE: &[&str] = &["image/png", "image/jpeg", "image/webp"];

/// `W:H` with positive integers, such as `3:4`.
pub fn parse_aspect(s: &str) -> Option<(u32, u32)> {
    let (w, h) = s.split_once(':')?;
    let number = |t: &str| t.bytes().all(|b| b.is_ascii_digit()).then(|| t.parse::<u32>().ok()).flatten().filter(|n| *n > 0);
    Some((number(w)?, number(h)?))
}

/// Whether a `w`×`h` picture is off `aspect` by more than [`TOLERANCE`].
pub fn off_aspect(w: u64, h: u64, (aw, ah): (u32, u32)) -> bool {
    let asked = aw as f64 / ah as f64;
    ((w as f64 / h as f64) - asked).abs() / asked > TOLERANCE
}

/// The centred box of `aspect` in a `w`×`h` picture, `(x, y, width, height)`: the full height of a picture too wide for
/// it, the full width of one too tall.
pub fn centred_box(w: u32, h: u32, (aw, ah): (u32, u32)) -> (u32, u32, u32, u32) {
    let (w64, h64, aw, ah) = (w as u64, h as u64, aw as u64, ah as u64);
    if w64 * ah > h64 * aw {
        let cw = ((h64 * aw + ah / 2) / ah).clamp(1, w64) as u32;
        ((w - cw) / 2, 0, cw, h)
    } else {
        let ch = ((w64 * ah + aw / 2) / aw).clamp(1, h64) as u32;
        (0, (h - ch) / 2, w, ch)
    }
}

/// `bytes` cropped to `aspect` around the centre, in their own format; `None` when the picture is within [`TOLERANCE`]
/// of it. An error when it is not a PNG, JPEG or WebP this can decode and encode again.
pub fn crop_to_aspect(bytes: &[u8], aspect: (u32, u32)) -> Result<Option<Vec<u8>>, String> {
    let format = image::guess_format(bytes).map_err(|e| e.to_string())?;
    if !matches!(format, ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP) {
        return Err(format!("{} pictures are not cropped", format.to_mime_type()));
    }
    let picture = image::load_from_memory_with_format(bytes, format).map_err(|e| e.to_string())?;
    if !off_aspect(picture.width() as u64, picture.height() as u64, aspect) {
        return Ok(None);
    }
    let (x, y, w, h) = centred_box(picture.width(), picture.height(), aspect);
    let cropped = picture.crop_imm(x, y, w, h);
    let mut out = Vec::new();
    match format {
        ImageFormat::Jpeg => {
            let rgb = if cropped.color().has_alpha() { DynamicImage::ImageRgb8(cropped.to_rgb8()) } else { cropped };
            rgb.write_with_encoder(JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY))
        }
        ImageFormat::Png => cropped.write_with_encoder(PngEncoder::new(&mut out)),
        _ => cropped.write_with_encoder(WebPEncoder::new_lossless(&mut out)),
    }
    .map_err(|e| e.to_string())?;
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    /// A `w`×`h` picture: red in its left quarter, blue in its right quarter, green between.
    fn bands(w: u32, h: u32, format: ImageFormat) -> Vec<u8> {
        let img = RgbImage::from_fn(w, h, |x, _| if x < w / 4 { Rgb([255, 0, 0]) } else if x >= w - w / 4 { Rgb([0, 0, 255]) } else { Rgb([0, 255, 0]) });
        let mut out = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(img).write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn aspects_are_positive_integer_pairs() {
        assert_eq!(parse_aspect("3:4"), Some((3, 4)));
        assert_eq!(parse_aspect("1024:1536"), Some((1024, 1536)));
        for bad in ["", "3", "0:4", "3:0", "a:b", "3:4:5", "-3:4", "+3:4", "1.5:1", " 3:4", "3x4"] {
            assert_eq!(parse_aspect(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn five_percent_of_the_asked_aspect_is_kept() {
        assert!(!off_aspect(1024, 1536, (2, 3)));
        assert!(!off_aspect(1040, 1000, (1, 1)), "4% wider");
        assert!(!off_aspect(1000, 1050, (1, 1)), "the ratio is 4.8% off");
        assert!(off_aspect(1060, 1000, (1, 1)), "6% wider");
        assert!(off_aspect(1024, 1024, (16, 9)));
        assert!(off_aspect(1536, 1024, (2, 3)), "landscape for portrait");
    }

    #[test]
    fn the_box_is_centred_and_keeps_the_full_other_side() {
        assert_eq!(centred_box(1000, 500, (1, 1)), (250, 0, 500, 500));
        assert_eq!(centred_box(500, 1000, (1, 1)), (0, 250, 500, 500));
        assert_eq!(centred_box(1024, 1024, (16, 9)), (0, 224, 1024, 576));
        assert_eq!(centred_box(1024, 1024, (3, 4)), (128, 0, 768, 1024));
        assert_eq!(centred_box(1000, 1000, (16, 9)), (0, 218, 1000, 563), "rounded to the nearest pixel");
        assert_eq!(centred_box(3, 1000, (1000, 1)), (0, 499, 3, 1), "never empty");
    }

    #[test]
    fn a_crop_keeps_the_format_and_the_middle() {
        for format in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::WebP] {
            let wide = bands(400, 200, format);
            let out = crop_to_aspect(&wide, (1, 1)).unwrap().expect("2:1 is off 1:1");
            assert_eq!(image::guess_format(&out).unwrap(), format);
            let back = image::load_from_memory(&out).unwrap().to_rgb8();
            assert_eq!((back.width(), back.height()), (200, 200), "{format:?}: the full height, never scaled");
            // the crop is the middle: the red and blue quarters are gone (away from JPEG's blocks at the old edges)
            for x in [20, 100, 180] {
                let p = back.get_pixel(x, 100).0;
                assert!(p[1] > 200 && p[0] < 60 && p[2] < 60, "{format:?} at {x}: {p:?}");
            }
            assert_eq!(crop_to_aspect(&wide, (2, 1)).unwrap(), None, "{format:?}: within the tolerance");
            assert_eq!(crop_to_aspect(&bands(410, 200, format), (2, 1)).unwrap(), None, "{format:?}: 2.5% off");
        }
        let tall = crop_to_aspect(&bands(200, 400, ImageFormat::Png), (3, 4)).unwrap().unwrap();
        let back = image::load_from_memory(&tall).unwrap();
        assert_eq!((back.width(), back.height()), (200, 267));
    }

    #[test]
    fn what_cannot_be_decoded_is_not_cropped() {
        let gif = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";
        assert!(crop_to_aspect(gif, (1, 1)).unwrap_err().contains("image/gif"));
        let mut broken = bands(400, 200, ImageFormat::Png);
        broken.truncate(40);
        assert!(crop_to_aspect(&broken, (1, 1)).is_err());
        assert!(crop_to_aspect(b"not a picture", (1, 1)).is_err());
    }
}
