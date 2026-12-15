//! Pure per-pixel photo grading: brightness, contrast, saturation, grayscale.

use image::RgbImage;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grading {
    /// Additive, -1.0..=1.0 (1.0 adds 255).
    pub brightness: f32,
    /// Multiplier around mid-gray; 1.0 is identity.
    pub contrast: f32,
    /// Multiplier around luma; 1.0 is identity, 0.0 is grayscale.
    pub saturation: f32,
    pub grayscale: bool,
}

impl Default for Grading {
    fn default() -> Self {
        Self { brightness: 0.0, contrast: 1.0, saturation: 1.0, grayscale: false }
    }
}

impl Grading {
    pub fn is_identity(&self) -> bool {
        *self == Grading::default()
    }
}

/// Rec. 601 luma.
pub fn luma(r: f32, g: f32, b: f32) -> f32 {
    0.299 * r + 0.587 * g + 0.114 * b
}

fn clamp_u8(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

pub fn adjust_brightness(img: &mut RgbImage, amount: f32) {
    let offset = (amount * 255.0).round() as i32;
    let lut: Vec<u8> = (0..256).map(|v| (v + offset).clamp(0, 255) as u8).collect();
    for p in img.pixels_mut() {
        for c in &mut p.0 {
            *c = lut[*c as usize];
        }
    }
}

pub fn adjust_contrast(img: &mut RgbImage, factor: f32) {
    let lut: Vec<u8> = (0..256).map(|v| clamp_u8((v as f32 - 128.0) * factor + 128.0)).collect();
    for p in img.pixels_mut() {
        for c in &mut p.0 {
            *c = lut[*c as usize];
        }
    }
}

pub fn adjust_saturation(img: &mut RgbImage, factor: f32) {
    for p in img.pixels_mut() {
        let [r, g, b] = p.0.map(f32::from);
        let y = luma(r, g, b);
        p.0 = [clamp_u8(y + (r - y) * factor), clamp_u8(y + (g - y) * factor), clamp_u8(y + (b - y) * factor)];
    }
}

pub fn to_grayscale(img: &mut RgbImage) {
    for p in img.pixels_mut() {
        let [r, g, b] = p.0.map(f32::from);
        let y = clamp_u8(luma(r, g, b));
        p.0 = [y, y, y];
    }
}

/// Applies the whole grading in a fixed order: brightness, contrast, saturation, grayscale.
pub fn apply(img: &mut RgbImage, g: &Grading) {
    if g.brightness != 0.0 {
        adjust_brightness(img, g.brightness);
    }
    if g.contrast != 1.0 {
        adjust_contrast(img, g.contrast);
    }
    if g.saturation != 1.0 {
        adjust_saturation(img, g.saturation);
    }
    if g.grayscale {
        to_grayscale(img);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    fn px(c: [u8; 3]) -> RgbImage {
        RgbImage::from_pixel(2, 2, Rgb(c))
    }
    fn get(i: &RgbImage) -> [u8; 3] {
        i.get_pixel(0, 0).0
    }

    #[test]
    fn brightness_adds_and_clamps() {
        let mut i = px([100, 200, 10]);
        adjust_brightness(&mut i, 0.2);
        assert_eq!(get(&i), [151, 251, 61]);
        adjust_brightness(&mut i, 1.0);
        assert_eq!(get(&i), [255, 255, 255]);
        let mut d = px([100, 5, 0]);
        adjust_brightness(&mut d, -0.1);
        assert_eq!(get(&d), [74, 0, 0]);
    }

    #[test]
    fn contrast_scales_around_midgray() {
        let mut i = px([128, 192, 64]);
        adjust_contrast(&mut i, 2.0);
        assert_eq!(get(&i), [128, 255, 0]);
        let mut j = px([0, 255, 128]);
        adjust_contrast(&mut j, 0.0);
        assert_eq!(get(&j), [128, 128, 128]);
    }

    #[test]
    fn saturation_zero_is_luma_and_one_is_identity() {
        let mut i = px([200, 100, 50]);
        adjust_saturation(&mut i, 1.0);
        assert_eq!(get(&i), [200, 100, 50]);
        adjust_saturation(&mut i, 0.0);
        let y = luma(200.0, 100.0, 50.0).round() as u8;
        assert_eq!(get(&i), [y, y, y]);
    }

    #[test]
    fn saturation_boost_moves_away_from_gray() {
        let mut i = px([200, 100, 50]);
        adjust_saturation(&mut i, 1.5);
        let p = get(&i);
        assert!(p[0] > 200 && p[2] < 50, "{p:?}");
    }

    #[test]
    fn grayscale_makes_channels_equal() {
        let mut i = px([255, 0, 0]);
        to_grayscale(&mut i);
        let p = get(&i);
        assert_eq!(p[0], p[1]);
        assert_eq!(p[1], p[2]);
        assert_eq!(p[0], 76);
    }

    #[test]
    fn default_grading_is_identity_and_noop() {
        assert!(Grading::default().is_identity());
        let mut i = px([12, 34, 56]);
        apply(&mut i, &Grading::default());
        assert_eq!(get(&i), [12, 34, 56]);
    }

    #[test]
    fn apply_combines_in_order() {
        let mut i = px([100, 100, 100]);
        let g = Grading { brightness: 0.1, contrast: 1.0, saturation: 1.0, grayscale: true };
        apply(&mut i, &g);
        assert_eq!(get(&i), [126, 126, 126]);
        assert!(!g.is_identity());
    }

    #[test]
    fn partial_json_uses_identity_defaults() {
        let g: Grading = serde_json::from_str(r#"{"grayscale":true}"#).unwrap();
        assert_eq!(g, Grading { grayscale: true, ..Grading::default() });
    }
}
