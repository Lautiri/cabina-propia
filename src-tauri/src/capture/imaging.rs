//! Pure image helpers: JPEG encoding, preview downscale and mirroring.

use image::codecs::jpeg::JpegEncoder;
use image::imageops::{self, FilterType};
use image::{ExtendedColorType, ImageBuffer, Rgb, RgbImage};

use super::{CaptureError, CaptureResult, Frame};

pub const PREVIEW_MAX_WIDTH: u32 = 960;
pub const PREVIEW_MAX_HEIGHT: u32 = 540;

/// Encodes a frame as JPEG with the given quality (1-100).
pub fn encode_jpeg(frame: &Frame, quality: u8) -> CaptureResult<Vec<u8>> {
    encode_rgb(&frame.rgb, frame.width, frame.height, quality)
}

fn encode_rgb(rgb: &[u8], width: u32, height: u32, quality: u8) -> CaptureResult<Vec<u8>> {
    if rgb.len() != (width as usize) * (height as usize) * 3 {
        return Err(CaptureError::Image(format!(
            "buffer of {} bytes does not match {width}x{height} RGB",
            rgb.len()
        )));
    }
    let mut out = Vec::with_capacity(rgb.len() / 8);
    JpegEncoder::new_with_quality(&mut out, quality)
        .encode(rgb, width, height, ExtendedColorType::Rgb8)
        .map_err(|e| CaptureError::Image(e.to_string()))?;
    Ok(out)
}

/// Fits the frame inside 960x540 (preserving aspect ratio, never upscaling),
/// optionally mirrors it horizontally, and encodes it as JPEG.
pub fn preview_jpeg(frame: &Frame, mirror: bool, quality: u8) -> CaptureResult<Vec<u8>> {
    let (w, h) = (frame.width, frame.height);
    if w == 0 || h == 0 || frame.rgb.len() != (w as usize) * (h as usize) * 3 {
        return Err(CaptureError::Image("invalid frame buffer".into()));
    }
    let (tw, th) = fit_within(w, h, PREVIEW_MAX_WIDTH, PREVIEW_MAX_HEIGHT);
    let invalid = || CaptureError::Image("invalid frame buffer".into());
    if (tw, th) == (w, h) && !mirror {
        return encode_rgb(&frame.rgb, w, h, quality);
    }
    // Borrow the source buffer to avoid copying a full-size frame per tick.
    let src = ImageBuffer::<Rgb<u8>, &[u8]>::from_raw(w, h, &frame.rgb[..]).ok_or_else(invalid)?;
    // Triangle (bilinear with area support when shrinking) keeps the cost low
    // enough for 30 fps while avoiding the aliasing of nearest-neighbour.
    let mut img = if (tw, th) == (w, h) {
        RgbImage::from_raw(w, h, frame.rgb.clone()).ok_or_else(invalid)?
    } else {
        imageops::resize(&src, tw, th, FilterType::Triangle)
    };
    if mirror {
        imageops::flip_horizontal_in_place(&mut img);
    }
    encode_rgb(img.as_raw(), tw, th, quality)
}

fn fit_within(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if w <= max_w && h <= max_h {
        return (w, h);
    }
    let scale = f64::min(f64::from(max_w) / f64::from(w), f64::from(max_h) / f64::from(h));
    (
        ((f64::from(w) * scale).round() as u32).max(1),
        ((f64::from(h) * scale).round() as u32).max(1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::fake::FakeCamera;

    fn decode(jpeg: &[u8]) -> RgbImage {
        image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).unwrap().to_rgb8()
    }

    #[test]
    fn encode_roundtrips_dimensions() {
        let f = FakeCamera::render(320, 180, 0);
        let img = decode(&encode_jpeg(&f, 90).unwrap());
        assert_eq!(img.dimensions(), (320, 180));
    }

    #[test]
    fn encode_rejects_inconsistent_buffer() {
        let f = Frame { width: 10, height: 10, rgb: vec![0; 5] };
        assert!(encode_jpeg(&f, 90).is_err());
    }

    #[test]
    fn preview_downscales_to_fit_960x540() {
        let f = FakeCamera::render(1920, 1080, 0);
        let img = decode(&preview_jpeg(&f, false, 75).unwrap());
        assert_eq!(img.dimensions(), (960, 540));
    }

    #[test]
    fn preview_preserves_aspect_ratio_for_4_3() {
        let f = FakeCamera::render(1280, 960, 0);
        let (w, h) = decode(&preview_jpeg(&f, false, 75).unwrap()).dimensions();
        assert_eq!(h, 540);
        assert_eq!(w, 720);
    }

    #[test]
    fn preview_never_upscales() {
        let f = FakeCamera::render(320, 180, 0);
        let img = decode(&preview_jpeg(&f, false, 75).unwrap());
        assert_eq!(img.dimensions(), (320, 180));
    }

    #[test]
    fn mirror_flips_horizontally() {
        let f = FakeCamera::render(640, 360, 0);
        let plain = decode(&preview_jpeg(&f, false, 90).unwrap());
        let mirrored = decode(&preview_jpeg(&f, true, 90).unwrap());
        let left = plain.get_pixel(10, 100);
        assert!(left[0] > 200 && left[2] < 60, "left should be red: {left:?}");
        let mleft = mirrored.get_pixel(10, 100);
        assert!(mleft[2] > 200 && mleft[0] < 60, "mirrored left should be blue: {mleft:?}");
    }
}
