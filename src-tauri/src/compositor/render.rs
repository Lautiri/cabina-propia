//! Rendering: cover-crop photos into slots, alpha-blend the overlay above them,
//! draw text, and encode print-ready and preview JPEGs.

use std::collections::HashMap;

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::codecs::jpeg::JpegEncoder;
use image::{imageops, ExtendedColorType, Rgb, RgbImage, RgbaImage};
use serde::{Deserialize, Serialize};

use super::grading::{self, Grading};
use super::layout::{parse_hex_color, Layout, LayoutError};
use super::text;

pub const PRINT_JPEG_QUALITY: u8 = 95;
pub const PREVIEW_JPEG_QUALITY: u8 = 80;
/// Longest edge of the preview JPEG.
pub const PREVIEW_MAX_EDGE: u32 = 600;

#[derive(Debug, thiserror::Error)]
pub enum ComposeError {
    #[error(transparent)]
    Layout(#[from] LayoutError),
    #[error("layout '{layout}' needs {needed} photos, got {got}")]
    NotEnoughPhotos { layout: String, needed: usize, got: usize },
    #[error("overlay error: {0}")]
    Overlay(String),
    #[error("image error: {0}")]
    Image(String),
}

pub type ComposeResult<T> = Result<T, ComposeError>;

/// A source photo plus an optional crop offset (-1.0..=1.0 per axis; 0 centers the crop).
#[derive(Debug, Clone)]
pub struct Photo {
    pub image: RgbImage,
    pub offset_x: f32,
    pub offset_y: f32,
}

impl Photo {
    pub fn new(image: RgbImage) -> Self {
        Self { image, offset_x: 0.0, offset_y: 0.0 }
    }

    pub fn decode(bytes: &[u8]) -> ComposeResult<Self> {
        let img = image::load_from_memory(bytes).map_err(|e| ComposeError::Image(e.to_string()))?;
        Ok(Self::new(img.to_rgb8()))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextItem {
    /// Name of the layout text slot (e.g. "phone"). Layouts without that slot ignore it.
    pub slot: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComposeOptions {
    pub grading: Grading,
    /// Tile two copies of the rendered strip side by side (in addition to a layout-level flag).
    pub duplicate_2up: bool,
}

#[derive(Debug, Clone)]
pub struct Rendered {
    pub width: u32,
    pub height: u32,
    pub jpeg: Vec<u8>,
    pub preview_jpeg: Vec<u8>,
}

fn img_err(e: impl std::fmt::Display) -> ComposeError {
    ComposeError::Image(e.to_string())
}

fn resize_raw(
    src: &[u8],
    (sw, sh): (u32, u32),
    (dw, dh): (u32, u32),
    pixel: PixelType,
    crop: Option<(f64, f64, f64, f64)>,
) -> ComposeResult<Vec<u8>> {
    let src = ImageRef::new(sw, sh, src, pixel).map_err(img_err)?;
    let mut dst = Image::new(dw, dh, pixel);
    let mut opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3));
    if let Some((l, t, w, h)) = crop {
        opts = opts.crop(l, t, w, h);
    }
    Resizer::new().resize(&src, &mut dst, &opts).map_err(img_err)?;
    Ok(dst.into_vec())
}

fn resize_rgb(src: &RgbImage, dw: u32, dh: u32) -> ComposeResult<RgbImage> {
    let raw = resize_raw(src.as_raw(), src.dimensions(), (dw, dh), PixelType::U8x3, None)?;
    RgbImage::from_raw(dw, dh, raw).ok_or_else(|| img_err("bad resized buffer"))
}

/// Alpha-aware resize (colors of transparent pixels do not bleed).
pub(crate) fn resize_rgba(src: &RgbaImage, dw: u32, dh: u32) -> ComposeResult<RgbaImage> {
    if src.dimensions() == (dw, dh) {
        return Ok(src.clone());
    }
    let raw = resize_raw(src.as_raw(), src.dimensions(), (dw, dh), PixelType::U8x4, None)?;
    RgbaImage::from_raw(dw, dh, raw).ok_or_else(|| img_err("bad resized buffer"))
}

/// Center (or offset) cover-crop of `photo` to exactly `dw x dh`.
pub(crate) fn cover(photo: &Photo, dw: u32, dh: u32) -> ComposeResult<RgbImage> {
    let (sw, sh) = photo.image.dimensions();
    if sw == 0 || sh == 0 {
        return Err(img_err("empty photo"));
    }
    let (sw_f, sh_f) = (sw as f64, sh as f64);
    let ox = (0.5 + 0.5 * photo.offset_x.clamp(-1.0, 1.0) as f64).clamp(0.0, 1.0);
    let oy = (0.5 + 0.5 * photo.offset_y.clamp(-1.0, 1.0) as f64).clamp(0.0, 1.0);
    let crop = if sw as u64 * dh as u64 > dw as u64 * sh as u64 {
        let cw = sh_f * dw as f64 / dh as f64;
        ((sw_f - cw) * ox, 0.0, cw, sh_f)
    } else {
        let ch = sw_f * dh as f64 / dw as f64;
        (0.0, (sh_f - ch) * oy, sw_f, ch)
    };
    let raw = resize_raw(photo.image.as_raw(), (sw, sh), (dw, dh), PixelType::U8x3, Some(crop))?;
    RgbImage::from_raw(dw, dh, raw).ok_or_else(|| img_err("bad resized buffer"))
}

/// Blits `src` at (x, y), clipping to the canvas.
fn blit(canvas: &mut RgbImage, src: &RgbImage, x: i32, y: i32) {
    let (cw, ch) = (canvas.width() as i64, canvas.height() as i64);
    let x0 = (x as i64).max(0);
    let x1 = (x as i64 + src.width() as i64).min(cw);
    if x0 >= x1 {
        return;
    }
    let stride_c = canvas.width() as usize * 3;
    let stride_s = src.width() as usize * 3;
    let canvas_raw: &mut [u8] = canvas;
    for cy in (y as i64).max(0)..(y as i64 + src.height() as i64).min(ch) {
        let sy = (cy - y as i64) as usize;
        let sx0 = (x0 - x as i64) as usize * 3;
        let len = (x1 - x0) as usize * 3;
        let d = cy as usize * stride_c + x0 as usize * 3;
        canvas_raw[d..d + len].copy_from_slice(&src.as_raw()[sy * stride_s + sx0..sy * stride_s + sx0 + len]);
    }
}

fn draw_overlay(canvas: &mut RgbImage, png: &[u8]) -> ComposeResult<()> {
    let ov = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|e| ComposeError::Overlay(e.to_string()))?
        .to_rgba8();
    let (cw, ch) = canvas.dimensions();
    let ov = if ov.dimensions() == (cw, ch) {
        ov
    } else {
        let raw = resize_raw(ov.as_raw(), ov.dimensions(), (cw, ch), PixelType::U8x4, None)
            .map_err(|e| ComposeError::Overlay(e.to_string()))?;
        RgbaImage::from_raw(cw, ch, raw).ok_or_else(|| ComposeError::Overlay("bad resized buffer".into()))?
    };
    for (dst, src) in canvas.chunks_exact_mut(3).zip(ov.chunks_exact(4)) {
        let a = src[3] as u32;
        match a {
            0 => {}
            255 => dst.copy_from_slice(&src[..3]),
            _ => {
                for i in 0..3 {
                    dst[i] = ((src[i] as u32 * a + dst[i] as u32 * (255 - a) + 127) / 255) as u8;
                }
            }
        }
    }
    Ok(())
}

/// Renders the sheet to raw RGB pixels (no encoding). Draw order: photos by `z`, overlay, text.
pub fn render(
    layout: &Layout,
    photos: &[Photo],
    overlay_png: Option<&[u8]>,
    texts: &[TextItem],
    opts: &ComposeOptions,
) -> ComposeResult<RgbImage> {
    layout.validate()?;
    let needed = layout.photo_count();
    if photos.len() < needed {
        return Err(ComposeError::NotEnoughPhotos { layout: layout.id.clone(), needed, got: photos.len() });
    }
    let mut canvas = RgbImage::from_pixel(layout.width, layout.height, Rgb([255, 255, 255]));

    let mut order: Vec<_> = layout.slots.iter().collect();
    order.sort_by_key(|s| s.z); // stable: ties keep layout order
    // Cloned slots (same photo, size and rotation) are resized and graded once.
    let mut cache: HashMap<(usize, u32, u32, i32), RgbImage> = HashMap::new();
    for slot in order {
        let turns = slot.rotation.rem_euclid(360);
        let key = (slot.photo, slot.w, slot.h, turns);
        if !cache.contains_key(&key) {
            let (rw, rh) = if turns % 180 == 90 { (slot.h, slot.w) } else { (slot.w, slot.h) };
            let mut img = cover(&photos[slot.photo], rw, rh)?;
            grading::apply(&mut img, &opts.grading);
            let img = match turns {
                90 => imageops::rotate90(&img),
                180 => imageops::rotate180(&img),
                270 => imageops::rotate270(&img),
                _ => img,
            };
            cache.insert(key, img);
        }
        blit(&mut canvas, &cache[&key], slot.x, slot.y);
    }

    if let Some(png) = overlay_png {
        draw_overlay(&mut canvas, png)?;
    }

    for item in texts {
        for slot in layout.texts.iter().filter(|t| t.name == item.slot) {
            let color = parse_hex_color(&slot.color).unwrap_or([0, 0, 0]);
            text::draw_text(&mut canvas, slot, color, &item.text);
        }
    }

    if opts.duplicate_2up || layout.duplicate_2up {
        let (w, h) = canvas.dimensions();
        let mut sheet = RgbImage::new(w * 2, h);
        blit(&mut sheet, &canvas, 0, 0);
        blit(&mut sheet, &canvas, w as i32, 0);
        return Ok(sheet);
    }
    Ok(canvas)
}

fn encode_jpeg(img: &RgbImage, quality: u8) -> ComposeResult<Vec<u8>> {
    let mut out = Vec::with_capacity(img.as_raw().len() / 6);
    JpegEncoder::new_with_quality(&mut out, quality)
        .encode(img.as_raw(), img.width(), img.height(), ExtendedColorType::Rgb8)
        .map_err(img_err)?;
    Ok(out)
}

/// Renders and encodes: print JPEG (quality 95) plus a small preview JPEG.
pub fn compose(
    layout: &Layout,
    photos: Vec<Photo>,
    overlay_png: Option<&[u8]>,
    texts: &[TextItem],
    opts: &ComposeOptions,
) -> ComposeResult<Rendered> {
    encode(&render(layout, &photos, overlay_png, texts, opts)?)
}

/// Print JPEG plus preview JPEG of an already rendered sheet.
pub(crate) fn encode(img: &RgbImage) -> ComposeResult<Rendered> {
    encode_sized(img, PREVIEW_MAX_EDGE)
}

/// [`encode`] with a preview of at most `preview_edge` pixels a side.
pub(crate) fn encode_sized(img: &RgbImage, preview_edge: u32) -> ComposeResult<Rendered> {
    let (w, h) = img.dimensions();
    let longest = w.max(h);
    let resized;
    let preview = if longest > preview_edge {
        let pw = ((w as u64 * preview_edge as u64 + longest as u64 / 2) / longest as u64).max(1) as u32;
        let ph = ((h as u64 * preview_edge as u64 + longest as u64 / 2) / longest as u64).max(1) as u32;
        resized = resize_rgb(img, pw, ph)?;
        &resized
    } else {
        img
    };
    let jpeg = encode_jpeg(img, PRINT_JPEG_QUALITY)?;
    let preview_jpeg = encode_jpeg(preview, PREVIEW_JPEG_QUALITY)?;
    Ok(Rendered { width: w, height: h, jpeg, preview_jpeg })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::layout::builtin_layouts;
    use image::{Rgb, Rgba, RgbaImage};

    const RED: [u8; 3] = [255, 0, 0];
    const GREEN: [u8; 3] = [0, 255, 0];
    const BLUE: [u8; 3] = [0, 0, 255];

    fn solid(w: u32, h: u32, c: [u8; 3]) -> Photo {
        Photo::new(RgbImage::from_pixel(w, h, Rgb(c)))
    }

    /// Left half `a`, right half `b`.
    fn halves(w: u32, h: u32, a: [u8; 3], b: [u8; 3]) -> Photo {
        Photo::new(RgbImage::from_fn(w, h, |x, _| Rgb(if x < w / 2 { a } else { b })))
    }

    fn layout(json: &str) -> Layout {
        Layout::from_json(json).unwrap()
    }

    fn two_slots() -> Layout {
        layout(
            r#"{"id":"t","width":100,"height":200,"slots":[
            {"photo":0,"x":10,"y":10,"w":80,"h":80},
            {"photo":1,"x":10,"y":110,"w":80,"h":80}]}"#,
        )
    }

    fn png(img: &RgbaImage) -> Vec<u8> {
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    fn at(img: &RgbImage, x: u32, y: u32) -> [u8; 3] {
        img.get_pixel(x, y).0
    }

    fn render_simple(l: &Layout, photos: Vec<Photo>, overlay: Option<&[u8]>) -> RgbImage {
        render(l, &photos, overlay, &[], &ComposeOptions::default()).unwrap()
    }

    #[test]
    fn slot_interiors_hold_their_photo_and_background_is_white() {
        let img = render_simple(&two_slots(), vec![solid(400, 300, RED), solid(300, 400, BLUE)], None);
        assert_eq!((img.width(), img.height()), (100, 200));
        assert_eq!(at(&img, 50, 50), RED);
        assert_eq!(at(&img, 50, 150), BLUE);
        assert_eq!(at(&img, 12, 12), RED);
        assert_eq!(at(&img, 87, 187), BLUE);
        assert_eq!(at(&img, 2, 2), [255, 255, 255]);
        assert_eq!(at(&img, 50, 100), [255, 255, 255]);
    }

    #[test]
    fn cover_crop_centers_wide_photo_in_square_slot() {
        // 200x100 -> slot 80x80: the crop is the central 100x100, so the red/green seam stays at the middle.
        let img = render_simple(&two_slots(), vec![halves(200, 100, RED, GREEN), solid(10, 10, BLUE)], None);
        assert_eq!(at(&img, 20, 50), RED);
        assert_eq!(at(&img, 80, 50), GREEN);
        assert_eq!(at(&img, 45, 50), RED);
        assert_eq!(at(&img, 55, 50), GREEN);
    }

    #[test]
    fn cover_crop_offset_shifts_the_window() {
        // Crop window is 100 wide of 200: offset -1 shows only the left (red) half, +1 only the right (green).
        let mut left = halves(200, 100, RED, GREEN);
        left.offset_x = -1.0;
        let mut right = halves(200, 100, RED, GREEN);
        right.offset_x = 1.0;
        let img = render_simple(&two_slots(), vec![left, right], None);
        assert_eq!(at(&img, 15, 50), RED);
        assert_eq!(at(&img, 85, 50), RED);
        assert_eq!(at(&img, 15, 150), GREEN);
        assert_eq!(at(&img, 85, 150), GREEN);
    }

    #[test]
    fn cover_crop_handles_tall_photo_in_wide_slot() {
        let l = layout(r#"{"id":"t","width":120,"height":60,"slots":[{"photo":0,"x":10,"y":10,"w":100,"h":40}]}"#);
        // 100x200 top red / bottom green; crop is central 100x40 -> the seam at y=100 lands mid-slot.
        let tall = Photo::new(RgbImage::from_fn(100, 200, |_, y| Rgb(if y < 100 { RED } else { GREEN })));
        let img = render_simple(&l, vec![tall], None);
        assert_eq!(at(&img, 60, 15), RED);
        assert_eq!(at(&img, 60, 45), GREEN);
    }

    #[test]
    fn rotation_turns_the_photo_inside_the_slot() {
        // Landscape photo (left red, right green) in a portrait slot rotated +90 (clockwise): left goes to the top.
        let l = layout(
            r#"{"id":"t","width":60,"height":120,"slots":[{"photo":0,"x":5,"y":5,"w":50,"h":100,"rotation":90}]}"#,
        );
        let img = render_simple(&l, vec![halves(100, 50, RED, GREEN)], None);
        assert_eq!(at(&img, 30, 15), RED);
        assert_eq!(at(&img, 30, 95), GREEN);
        let l = layout(
            r#"{"id":"t","width":60,"height":120,"slots":[{"photo":0,"x":5,"y":5,"w":50,"h":100,"rotation":-90}]}"#,
        );
        let img = render_simple(&l, vec![halves(100, 50, RED, GREEN)], None);
        assert_eq!(at(&img, 30, 15), GREEN);
        assert_eq!(at(&img, 30, 95), RED);
    }

    #[test]
    fn higher_z_photo_draws_on_top() {
        let l = layout(
            r#"{"id":"t","width":100,"height":100,"slots":[
            {"photo":0,"x":0,"y":0,"w":100,"h":100,"z":5},
            {"photo":1,"x":20,"y":20,"w":60,"h":60,"z":1}]}"#,
        );
        let img = render_simple(&l, vec![solid(10, 10, RED), solid(10, 10, BLUE)], None);
        assert_eq!(at(&img, 50, 50), RED);
    }

    #[test]
    fn clone_slots_share_one_photo() {
        let l = layout(
            r#"{"id":"t","width":100,"height":50,"slots":[
            {"photo":0,"x":0,"y":0,"w":40,"h":50},{"photo":0,"x":60,"y":0,"w":40,"h":50}]}"#,
        );
        let img = render_simple(&l, vec![solid(10, 10, GREEN)], None);
        assert_eq!(at(&img, 20, 25), GREEN);
        assert_eq!(at(&img, 80, 25), GREEN);
        assert_eq!(l.photo_count(), 1);
    }

    #[test]
    fn overlay_blends_above_photos() {
        let mut ov = RgbaImage::from_pixel(100, 200, Rgba([0, 0, 0, 0]));
        // opaque white frame row at y=50, half-transparent black at y=60, opaque outside slots at (2,2).
        for x in 0..100 {
            ov.put_pixel(x, 50, Rgba([255, 255, 255, 255]));
            ov.put_pixel(x, 60, Rgba([0, 0, 0, 128]));
        }
        ov.put_pixel(2, 2, Rgba([10, 20, 30, 255]));
        let img = render_simple(&two_slots(), vec![solid(10, 10, RED), solid(10, 10, BLUE)], Some(&png(&ov)));
        assert_eq!(at(&img, 40, 50), [255, 255, 255]);
        let p = at(&img, 40, 60);
        assert!((126..=129).contains(&p[0]) && p[1] == 0 && p[2] == 0, "{p:?}");
        assert_eq!(at(&img, 40, 70), RED, "transparent overlay pixels leave the photo untouched");
        assert_eq!(at(&img, 2, 2), [10, 20, 30]);
        assert_eq!(at(&img, 50, 150), BLUE);
    }

    #[test]
    fn overlay_of_other_size_is_scaled_to_canvas() {
        let ov = RgbaImage::from_pixel(50, 100, Rgba([0, 255, 0, 255]));
        let img = render_simple(&two_slots(), vec![solid(10, 10, RED), solid(10, 10, BLUE)], Some(&png(&ov)));
        assert_eq!(at(&img, 50, 50), GREEN);
        assert_eq!(at(&img, 50, 150), GREEN);
    }

    #[test]
    fn invalid_overlay_is_an_error() {
        let r = render(&two_slots(), &[solid(1, 1, RED), solid(1, 1, RED)], Some(b"not a png"), &[], &ComposeOptions::default());
        assert!(matches!(r, Err(ComposeError::Overlay(_))));
    }

    #[test]
    fn too_few_photos_is_an_error() {
        let r = render(&two_slots(), &[solid(1, 1, RED)], None, &[], &ComposeOptions::default());
        assert!(matches!(r, Err(ComposeError::NotEnoughPhotos { needed: 2, got: 1, .. })));
    }

    fn text_layout() -> Layout {
        layout(
            r##"{"id":"t","width":200,"height":100,"slots":[{"photo":0,"x":0,"y":60,"w":200,"h":40}],
            "texts":[{"name":"phone","x":20,"y":5,"w":160,"h":40,"color":"#FF0000"}]}"##,
        )
    }

    fn dark_pixels(img: &RgbImage, x0: u32, y0: u32, x1: u32, y1: u32) -> usize {
        let mut n = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                if at(img, x, y) != [255, 255, 255] {
                    n += 1;
                }
            }
        }
        n
    }

    #[test]
    fn text_is_drawn_inside_its_slot_only() {
        let t = [TextItem { slot: "phone".into(), text: "11 5555-1234".into() }];
        let img = render(&text_layout(), &[solid(4, 4, BLUE)], None, &t, &ComposeOptions::default()).unwrap();
        assert!(dark_pixels(&img, 20, 5, 180, 45) > 50, "text should leave ink in its slot");
        assert_eq!(dark_pixels(&img, 0, 0, 200, 5), 0);
        assert_eq!(dark_pixels(&img, 0, 0, 20, 55), 0);
        assert_eq!(dark_pixels(&img, 180, 0, 200, 55), 0);
        assert_eq!(dark_pixels(&img, 0, 45, 200, 60), 0);
        // slot color is applied: some fully red pixel in the glyph cores
        let red = (5..45).flat_map(|y| (20..180).map(move |x| (x, y))).any(|(x, y)| at(&img, x, y) == [255, 0, 0]);
        assert!(red);
    }

    #[test]
    fn text_for_unknown_slot_or_empty_text_is_ignored() {
        let none = render(&text_layout(), &[solid(4, 4, BLUE)], None, &[], &ComposeOptions::default()).unwrap();
        let t = [
            TextItem { slot: "nope".into(), text: "x".into() },
            TextItem { slot: "phone".into(), text: String::new() },
        ];
        let img = render(&text_layout(), &[solid(4, 4, BLUE)], None, &t, &ComposeOptions::default()).unwrap();
        assert_eq!(img, none);
    }

    #[test]
    fn long_text_is_shrunk_to_fit_the_slot_width() {
        let t = [TextItem { slot: "phone".into(), text: "0123456789 0123456789 0123456789 0123456789".into() }];
        let img = render(&text_layout(), &[solid(4, 4, BLUE)], None, &t, &ComposeOptions::default()).unwrap();
        assert!(dark_pixels(&img, 20, 5, 180, 45) > 50);
        assert_eq!(dark_pixels(&img, 0, 0, 20, 55), 0);
        assert_eq!(dark_pixels(&img, 180, 0, 200, 55), 0);
    }

    #[test]
    fn grading_is_applied_to_photos() {
        let opts = ComposeOptions { grading: Grading { grayscale: true, ..Grading::default() }, ..Default::default() };
        let img = render(&two_slots(), &[solid(10, 10, RED), solid(10, 10, BLUE)], None, &[], &opts).unwrap();
        let p = at(&img, 50, 50);
        assert_eq!(p[0], p[1]);
        assert_eq!(p[1], p[2]);
        assert_eq!(p[0], 76);
    }

    #[test]
    fn duplicate_2up_tiles_two_identical_strips() {
        let opts = ComposeOptions { duplicate_2up: true, ..Default::default() };
        let img = render(&two_slots(), &[solid(10, 10, RED), solid(10, 10, BLUE)], None, &[], &opts).unwrap();
        assert_eq!((img.width(), img.height()), (200, 200));
        for (x, y) in [(50, 50), (50, 150), (2, 2), (50, 100)] {
            assert_eq!(at(&img, x, y), at(&img, x + 100, y));
        }
        assert_eq!(at(&img, 150, 50), RED);
    }

    #[test]
    fn layout_level_duplicate_flag_is_honoured() {
        let mut l = two_slots();
        l.duplicate_2up = true;
        let img = render_simple(&l, vec![solid(10, 10, RED), solid(10, 10, BLUE)], None);
        assert_eq!(img.width(), 200);
    }

    #[test]
    fn compose_outputs_decodable_print_and_preview_jpegs() {
        let r = compose(
            &two_slots(),
            vec![solid(400, 300, RED), solid(300, 400, BLUE)],
            None,
            &[],
            &ComposeOptions::default(),
        )
        .unwrap();
        assert_eq!((r.width, r.height), (100, 200));
        let full = image::load_from_memory(&r.jpeg).unwrap().to_rgb8();
        assert_eq!((full.width(), full.height()), (100, 200));
        let p = at(&full, 50, 50);
        assert!(p[0] > 240 && p[1] < 15 && p[2] < 15, "{p:?}");
        let prev = image::load_from_memory(&r.preview_jpeg).unwrap();
        assert!(prev.width().max(prev.height()) <= PREVIEW_MAX_EDGE);
        assert_eq!(prev.width() * 2, prev.height(), "preview keeps aspect ratio");
    }

    #[test]
    fn preview_is_downscaled_for_large_sheets() {
        let l = builtin_layouts().remove(0);
        let r = compose(&l, vec![solid(64, 48, RED), solid(64, 48, GREEN), solid(64, 48, BLUE)], None, &[], &ComposeOptions::default()).unwrap();
        assert_eq!((r.width, r.height), (1200, 1800));
        let prev = image::load_from_memory(&r.preview_jpeg).unwrap();
        assert_eq!((prev.width(), prev.height()), (400, 600));
        assert_eq!(r.jpeg[0..2], [0xFF, 0xD8]);
    }

    #[test]
    fn builtin_layouts_compose_with_rotated_slots() {
        for l in builtin_layouts() {
            let photos: Vec<Photo> = (0..l.photo_count()).map(|_| solid(300, 200, RED)).collect();
            let img = render_simple(&l, photos, None);
            let s = &l.slots[0];
            assert_eq!(at(&img, (s.x as u32) + s.w / 2, (s.y as u32) + s.h / 2), RED, "{}", l.id);
        }
    }

    #[test]
    fn perf_three_photo_strip_under_500ms_in_release() {
        let l = builtin_layouts().remove(0);
        let photos: Vec<Photo> = (0..3)
            .map(|i| Photo::new(RgbImage::from_fn(1920, 1080, |x, y| Rgb([(x % 251) as u8, (y % 241) as u8, (i * 80) as u8]))))
            .collect();
        let ov = png(&RgbaImage::from_fn(1200, 1800, |x, y| Rgba([(x % 255) as u8, 0, (y % 255) as u8, if (x / 50 + y / 50) % 2 == 0 { 255 } else { 0 }])));
        let t = [TextItem { slot: "phone".into(), text: "11 5555-1234".into() }];
        let start = std::time::Instant::now();
        let r = compose(&l, photos, Some(&ov), &t, &ComposeOptions::default()).unwrap();
        let ms = start.elapsed().as_millis();
        eprintln!("compose 1200x1800 3 photos: {ms} ms ({} KB)", r.jpeg.len() / 1024);
        if !cfg!(debug_assertions) {
            assert!(ms < 500, "compose took {ms} ms");
        }
    }
}
