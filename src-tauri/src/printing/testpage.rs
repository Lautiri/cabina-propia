//! Calibration test page: lets the operator see whether overscan/offset leave white edges or crop content.

use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, Rgb, RgbImage};

const RED: Rgb<u8> = Rgb([220, 30, 30]);
const BLACK: Rgb<u8> = Rgb([0, 0, 0]);
const GREY: Rgb<u8> = Rgb([190, 190, 190]);

/// Portrait 2:3 page: red frame hugging the edge, 10% grey grid, black centre cross.
pub fn render_test_page(width: u32, height: u32) -> Vec<u8> {
    let mut img = RgbImage::from_pixel(width, height, Rgb([255, 255, 255]));
    let band = (width.min(height) / 100).max(2);
    for y in 0..height {
        for x in 0..width {
            let on_grid = (1..10).any(|i| {
                let gx = width * i / 10;
                let gy = height * i / 10;
                x.abs_diff(gx) < 1 || y.abs_diff(gy) < 1
            });
            let on_cross = x.abs_diff(width / 2) < band / 2 + 1 || y.abs_diff(height / 2) < band / 2 + 1;
            let on_frame = x < band || y < band || x >= width - band || y >= height - band;
            if on_frame {
                img.put_pixel(x, y, RED);
            } else if on_cross {
                img.put_pixel(x, y, BLACK);
            } else if on_grid {
                img.put_pixel(x, y, GREY);
            }
        }
    }
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 92)
        .encode(img.as_raw(), width, height, ExtendedColorType::Rgb8)
        .expect("encoding an in-memory RGB image cannot fail");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_is_a_jpeg_with_requested_size_and_red_frame() {
        let jpeg = render_test_page(600, 900);
        let img = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).unwrap().to_rgb8();
        assert_eq!(img.dimensions(), (600, 900));
        let p = img.get_pixel(1, 450);
        assert!(p[0] > 180 && p[1] < 90 && p[2] < 90, "edge should be red, got {p:?}");
        let c = img.get_pixel(300, 450);
        assert!(c[0] < 60 && c[1] < 60, "centre cross should be dark, got {c:?}");
        let w = img.get_pixel(100, 100);
        assert!(w[0] > 230, "inside the frame stays white, got {w:?}");
    }
}
