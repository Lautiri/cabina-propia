//! Renders a [`TemplateDoc`] to pixels: layers bottom to top on a white 600x1800 strip, tiled twice on the sheet.

use std::collections::HashMap;
use std::sync::Arc;

use image::{imageops, Rgb, RgbImage, RgbaImage};

use super::grading::{self, Grading};
use super::layout::parse_hex_color;
use super::render::{cover, ComposeError, ComposeResult, Photo};
use super::template::{Layer, LayerKind, TemplateDoc};
use super::text;

/// Where the renderer gets the bitmaps that are not in the document.
pub trait TemplateAssets {
    /// The event design overlay for one strip, resized to `w x h`; `None` when the event has no design.
    fn design(&self, w: u32, h: u32) -> ComposeResult<Option<Arc<RgbaImage>>>;
    /// An imported image resized to fit inside `max_w x max_h`, keeping its aspect.
    fn image(&self, asset_id: &str, max_w: u32, max_h: u32) -> ComposeResult<Arc<RgbaImage>>;
}

/// Largest layer bitmap side; bigger layers are rendered smaller and scaled up while compositing.
pub(crate) const MAX_BITMAP: f64 = 4096.0;

/// Largest size with the aspect of `(w, h)` that fits in `(max_w, max_h)`.
pub fn contain((w, h): (u32, u32), (max_w, max_h): (u32, u32)) -> (u32, u32) {
    let s = (f64::from(max_w) / f64::from(w.max(1))).min(f64::from(max_h) / f64::from(h.max(1)));
    let fit = |v: u32, max: u32| ((f64::from(v) * s).round() as u32).clamp(1, max.max(1));
    (fit(w, max_w), fit(h, max_h))
}

/// Box of a layer on the strip. Unrotated layers snap to whole pixels so they stay sharp.
#[derive(Clone, Copy)]
struct Placement {
    cx: f64,
    cy: f64,
    w: f64,
    h: f64,
    rotation: f64,
    opacity: f64,
}

impl Placement {
    fn of(layer: &Layer) -> Self {
        let Layer { mut x, mut y, mut w, mut h, rotation, opacity, .. } = *layer;
        if rotation == 0.0 {
            (x, y, w, h) = (x.round(), y.round(), w.round().max(1.0), h.round().max(1.0));
        }
        Self { cx: x + w / 2.0, cy: y + h / 2.0, w, h, rotation, opacity }
    }

    /// Bitmap size for the box and the bitmap pixels per canvas pixel.
    fn bitmap(&self) -> (u32, u32, f64) {
        let s = (MAX_BITMAP / self.w.max(self.h)).min(1.0);
        ((self.w * s).round().max(1.0) as u32, (self.h * s).round().max(1.0) as u32, s)
    }
}

#[inline]
fn blend(dst: &mut [u8], src: [u8; 3], a: u32) {
    match a {
        0 => {}
        255 => dst.copy_from_slice(&src),
        _ => {
            for i in 0..3 {
                dst[i] = ((u32::from(src[i]) * a + u32::from(dst[i]) * (255 - a) + 127) / 255) as u8;
            }
        }
    }
}

/// Composites `bmp`, drawn `dw x dh` canvas pixels large around the placement center and turned by its rotation.
/// Sampling outside the bitmap is transparent, which antialiases the edges.
fn draw(canvas: &mut RgbImage, bmp: &RgbaImage, at: Placement, (dw, dh): (f64, f64)) {
    let (cw, ch) = canvas.dimensions();
    let (bw, bh) = bmp.dimensions();
    let opacity = (at.opacity * 256.0).round() as u32;
    if opacity == 0 {
        return;
    }
    let with_opacity = |a: u32| (a * opacity + 128) >> 8;
    let (left, top) = (at.cx - dw / 2.0, at.cy - dh / 2.0);
    let whole = |v: f64| (v - v.round()).abs() < 1e-6;
    let stride = cw as usize * 3;
    let out: &mut [u8] = canvas;

    if at.rotation == 0.0 && whole(left) && whole(top) && (dw - f64::from(bw)).abs() < 1e-6 && (dh - f64::from(bh)).abs() < 1e-6 {
        let (left, top) = (left.round() as i64, top.round() as i64);
        let (x0, x1) = (left.max(0), (left + i64::from(bw)).min(i64::from(cw)));
        if x0 >= x1 {
            return;
        }
        for y in top.max(0)..(top + i64::from(bh)).min(i64::from(ch)) {
            let s = ((y - top) as usize * bw as usize + (x0 - left) as usize) * 4;
            let d = y as usize * stride + x0 as usize * 3;
            let n = (x1 - x0) as usize;
            for (dst, src) in out[d..d + n * 3].chunks_exact_mut(3).zip(bmp.as_raw()[s..s + n * 4].chunks_exact(4)) {
                blend(dst, [src[0], src[1], src[2]], with_opacity(u32::from(src[3])));
            }
        }
        return;
    }

    let (sin, cos) = at.rotation.to_radians().sin_cos();
    let half_w = (dw * cos.abs() + dh * sin.abs()) / 2.0 + 1.0;
    let half_h = (dw * sin.abs() + dh * cos.abs()) / 2.0 + 1.0;
    let range = |c: f64, half: f64, max: u32| (c - half).floor().max(0.0) as u32..(c + half).ceil().clamp(0.0, f64::from(max)) as u32;
    let (sx, sy) = (f64::from(bw) / dw, f64::from(bh) / dh);
    let raw = bmp.as_raw();
    for y in range(at.cy, half_h, ch) {
        let ry = f64::from(y) + 0.5 - at.cy;
        for x in range(at.cx, half_w, cw) {
            let rx = f64::from(x) + 0.5 - at.cx;
            // Inverse rotation into the layer box, then into bitmap pixel centers.
            let u = (rx * cos + ry * sin + dw / 2.0) * sx - 0.5;
            let v = (ry * cos - rx * sin + dh / 2.0) * sy - 0.5;
            if u <= -1.0 || v <= -1.0 || u >= f64::from(bw) || v >= f64::from(bh) {
                continue;
            }
            let (ix, iy) = (u.floor(), v.floor());
            let (fx, fy) = ((u - ix) as f32, (v - iy) as f32);
            let (ix, iy) = (ix as i64, iy as i64);
            let (mut a, mut rgb) = (0.0f32, [0.0f32; 3]);
            for (px, py, weight) in [(ix, iy, (1.0 - fx) * (1.0 - fy)), (ix + 1, iy, fx * (1.0 - fy)), (ix, iy + 1, (1.0 - fx) * fy), (ix + 1, iy + 1, fx * fy)] {
                if px < 0 || py < 0 || px >= i64::from(bw) || py >= i64::from(bh) {
                    continue;
                }
                let i = (py as usize * bw as usize + px as usize) * 4;
                let pa = weight * f32::from(raw[i + 3]);
                a += pa;
                for c in 0..3 {
                    rgb[c] += pa * f32::from(raw[i + c]);
                }
            }
            if a < 0.5 {
                continue;
            }
            let color = [(rgb[0] / a + 0.5) as u8, (rgb[1] / a + 0.5) as u8, (rgb[2] / a + 0.5) as u8];
            let d = y as usize * stride + x as usize * 3;
            blend(&mut out[d..d + 3], color, with_opacity((a + 0.5).min(255.0) as u32));
        }
    }
}

/// Cuts the four corners with an antialiased circle of `radius` bitmap pixels.
fn round_corners(img: &mut RgbaImage, radius: f64) {
    let (w, h) = img.dimensions();
    let r = radius.min(f64::from(w.min(h)) / 2.0);
    if r <= 0.0 {
        return;
    }
    let n = r.ceil() as u32;
    for dy in 0..n.min(h) {
        for dx in 0..n.min(w) {
            let (ex, ey) = ((r - f64::from(dx) - 0.5).max(0.0), (r - f64::from(dy) - 0.5).max(0.0));
            let coverage = (r - ex.hypot(ey) + 0.5).clamp(0.0, 1.0);
            if coverage >= 1.0 {
                continue;
            }
            let alpha = (coverage * 255.0).round() as u8;
            for (x, y) in [(dx, dy), (w - 1 - dx, dy), (dx, h - 1 - dy), (w - 1 - dx, h - 1 - dy)] {
                let p = img.get_pixel_mut(x, y);
                p.0[3] = p.0[3].min(alpha);
            }
        }
    }
}

fn opaque(img: &RgbImage) -> RgbaImage {
    let mut out = RgbaImage::new(img.width(), img.height());
    for (dst, src) in out.chunks_exact_mut(4).zip(img.chunks_exact(3)) {
        dst.copy_from_slice(&[src[0], src[1], src[2], 255]);
    }
    out
}

fn color(hex: &str) -> [u8; 3] {
    parse_hex_color(hex).unwrap_or([0, 0, 0])
}

pub fn render_strip(doc: &TemplateDoc, photos: &[Photo], grading: &Grading, assets: &dyn TemplateAssets) -> ComposeResult<RgbImage> {
    let needed = doc.photo_count() as usize;
    if photos.len() < needed {
        return Err(ComposeError::NotEnoughPhotos { layout: "template".into(), needed, got: photos.len() });
    }
    let mut canvas = RgbImage::from_pixel(doc.width, doc.height, Rgb([255, 255, 255]));
    // Layers repeating a photo at one size share the resized and graded pixels.
    let mut covered: HashMap<(u32, u32, u32), RgbImage> = HashMap::new();
    for layer in doc.layers.iter().filter(|l| l.visible && l.opacity > 0.0) {
        let at = Placement::of(layer);
        let (bw, bh, scale) = at.bitmap();
        let boxed = (at.w, at.h);
        match &layer.kind {
            LayerKind::Background { color: c } => {
                let [r, g, b] = color(c);
                draw(&mut canvas, &RgbaImage::from_pixel(bw, bh, image::Rgba([r, g, b, 255])), at, boxed);
            }
            LayerKind::Photo { photo, radius } => {
                let key = (*photo, bw, bh);
                if !covered.contains_key(&key) {
                    let mut img = cover(&photos[*photo as usize], bw, bh)?;
                    grading::apply(&mut img, grading);
                    covered.insert(key, img);
                }
                let mut bmp = opaque(&covered[&key]);
                round_corners(&mut bmp, radius * scale);
                draw(&mut canvas, &bmp, at, boxed);
            }
            LayerKind::Design => {
                if let Some(bmp) = assets.design(bw, bh)? {
                    draw(&mut canvas, &bmp, at, boxed);
                }
            }
            LayerKind::Image { asset_id } => {
                let bmp = assets.image(asset_id, bw, bh)?;
                let size = (f64::from(bmp.width()) / scale, f64::from(bmp.height()) / scale);
                draw(&mut canvas, &bmp, at, size);
            }
            LayerKind::Text { text: content, font, font_size, color: c } => {
                let min = (bw, bh);
                let Some(bmp) = text::template_line(content, *font, (font_size * scale) as f32, color(c), min) else { continue };
                // The line overflows its box evenly on both sides, so the center stays put.
                let size = (f64::from(bmp.width()) / scale, f64::from(bmp.height()) / scale);
                draw(&mut canvas, &bmp, at, size);
            }
        }
    }
    Ok(canvas)
}

/// The print sheet: the strip rendered once and placed twice side by side.
pub fn render_sheet(doc: &TemplateDoc, photos: &[Photo], grading: &Grading, assets: &dyn TemplateAssets) -> ComposeResult<RgbImage> {
    let strip = render_strip(doc, photos, grading, assets)?;
    let (w, h) = strip.dimensions();
    let mut sheet = RgbImage::new(w * 2, h);
    imageops::replace(&mut sheet, &strip, 0, 0);
    imageops::replace(&mut sheet, &strip, i64::from(w), 0);
    Ok(sheet)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::render::resize_rgba;
    use crate::compositor::template::{default_template, TemplateFont};
    use image::{Rgb, Rgba};

    const RED: [u8; 3] = [255, 0, 0];
    const GREEN: [u8; 3] = [0, 255, 0];
    const BLUE: [u8; 3] = [0, 0, 255];
    const WHITE: [u8; 3] = [255, 255, 255];

    #[derive(Default)]
    struct Fake {
        design: Option<RgbaImage>,
        image: Option<RgbaImage>,
    }

    impl TemplateAssets for Fake {
        fn design(&self, w: u32, h: u32) -> ComposeResult<Option<Arc<RgbaImage>>> {
            Ok(self.design.as_ref().map(|d| Arc::new(resize_rgba(d, w, h).unwrap())))
        }
        fn image(&self, _id: &str, max_w: u32, max_h: u32) -> ComposeResult<Arc<RgbaImage>> {
            let img = self.image.as_ref().expect("image");
            let (w, h) = contain(img.dimensions(), (max_w, max_h));
            Ok(Arc::new(resize_rgba(img, w, h)?))
        }
    }

    fn solid(c: [u8; 3]) -> Photo {
        Photo::new(RgbImage::from_pixel(80, 60, Rgb(c)))
    }

    fn layer(kind: LayerKind, x: f64, y: f64, w: f64, h: f64) -> Layer {
        Layer { id: "l".into(), name: "l".into(), x, y, w, h, rotation: 0.0, opacity: 1.0, visible: true, locked: false, kind }
    }

    fn doc(layers: Vec<Layer>) -> TemplateDoc {
        TemplateDoc { layers, ..default_template() }
    }

    fn bg(c: &str, x: f64, y: f64, w: f64, h: f64) -> Layer {
        layer(LayerKind::Background { color: c.into() }, x, y, w, h)
    }

    fn strip(layers: Vec<Layer>, photos: &[Photo], assets: &Fake) -> RgbImage {
        render_strip(&doc(layers), photos, &Grading::default(), assets).unwrap()
    }

    fn at(img: &RgbImage, x: u32, y: u32) -> [u8; 3] {
        img.get_pixel(x, y).0
    }

    #[test]
    fn the_strip_is_600_by_1800_on_white_and_the_sheet_holds_two_copies() {
        let d = doc(vec![bg("#ff0000", 0.0, 0.0, 100.0, 100.0)]);
        let strip = render_strip(&d, &[], &Grading::default(), &Fake::default()).unwrap();
        assert_eq!(strip.dimensions(), (600, 1800));
        assert_eq!(at(&strip, 50, 50), RED);
        assert_eq!(at(&strip, 300, 900), WHITE);
        let sheet = render_sheet(&d, &[], &Grading::default(), &Fake::default()).unwrap();
        assert_eq!(sheet.dimensions(), (1200, 1800));
        assert_eq!((at(&sheet, 50, 50), at(&sheet, 650, 50), at(&sheet, 599, 50), at(&sheet, 700, 50)), (RED, RED, WHITE, WHITE));
    }

    #[test]
    fn layers_draw_bottom_to_top_and_hidden_ones_are_skipped() {
        let mut hidden = bg("#0000ff", 0.0, 0.0, 600.0, 1800.0);
        hidden.visible = false;
        let img = strip(vec![bg("#ff0000", 0.0, 0.0, 200.0, 200.0), bg("#00ff00", 100.0, 0.0, 200.0, 200.0), hidden], &[], &Fake::default());
        assert_eq!((at(&img, 50, 50), at(&img, 150, 50), at(&img, 250, 50)), (RED, GREEN, GREEN));
    }

    #[test]
    fn opacity_blends_with_what_is_below_and_layers_clip_at_the_canvas() {
        let mut half = bg("#000000", -100.0, -100.0, 200.0, 200.0);
        half.opacity = 0.5;
        let img = strip(vec![half, bg("#ff0000", 500.0, 1700.0, 20000.0, 20000.0)], &[], &Fake::default());
        let p = at(&img, 50, 50);
        assert!((126..=129).contains(&p[0]) && p[0] == p[2], "{p:?}");
        assert_eq!(at(&img, 150, 50), WHITE);
        assert_eq!(at(&img, 599, 1799), RED);
    }

    #[test]
    fn rotation_is_around_the_center_with_antialiased_edges() {
        let mut bar = bg("#000000", 100.0, 290.0, 400.0, 20.0);
        bar.rotation = 90.0;
        let img = strip(vec![bar], &[], &Fake::default());
        assert_eq!(at(&img, 300, 110), [0, 0, 0], "the bar is now vertical around (300, 300)");
        assert_eq!(at(&img, 110, 300), WHITE);

        let mut square = bg("#000000", 200.0, 200.0, 200.0, 200.0);
        square.rotation = 30.0;
        let img = strip(vec![square], &[], &Fake::default());
        assert_eq!(at(&img, 300, 300), [0, 0, 0]);
        assert_eq!(at(&img, 202, 202), WHITE, "the corner turned away");
        assert!(img.pixels().any(|p| p.0[0] > 20 && p.0[0] < 235), "edge pixels are partially covered");
    }

    #[test]
    fn photos_are_cover_cropped_into_their_box_with_rounded_corners() {
        let wide = Photo::new(RgbImage::from_fn(200, 100, |x, _| Rgb(if x < 100 { RED } else { GREEN })));
        let img = strip(vec![layer(LayerKind::Photo { photo: 0, radius: 40.0 }, 100.0, 100.0, 200.0, 200.0)], &[wide], &Fake::default());
        assert_eq!((at(&img, 110, 200), at(&img, 290, 200)), (RED, GREEN));
        assert_eq!(at(&img, 101, 101), WHITE, "corner is cut");
        assert_eq!(at(&img, 299, 299), WHITE);
        assert_eq!(at(&img, 250, 101), GREEN, "straight edges stay");
    }

    #[test]
    fn a_missing_photo_is_an_error_and_grading_applies_to_photos_only() {
        let d = doc(vec![layer(LayerKind::Photo { photo: 1, radius: 0.0 }, 0.0, 0.0, 10.0, 10.0)]);
        let r = render_strip(&d, &[solid(RED)], &Grading::default(), &Fake::default());
        assert!(matches!(r, Err(ComposeError::NotEnoughPhotos { needed: 2, got: 1, .. })));
        let gray = Grading { grayscale: true, ..Grading::default() };
        let d = doc(vec![bg("#ff0000", 0.0, 20.0, 10.0, 10.0), layer(LayerKind::Photo { photo: 0, radius: 0.0 }, 0.0, 0.0, 10.0, 10.0)]);
        let img = render_strip(&d, &[solid(RED)], &gray, &Fake::default()).unwrap();
        assert_eq!((at(&img, 5, 5), at(&img, 5, 25)), ([76, 76, 76], RED));
    }

    #[test]
    fn the_design_is_stretched_to_its_box_and_alpha_blended() {
        let design = RgbaImage::from_fn(10, 10, |_, y| if y < 5 { Rgba([0, 0, 255, 255]) } else { Rgba([0, 0, 0, 0]) });
        let assets = Fake { design: Some(design), ..Default::default() };
        let layers = vec![bg("#ff0000", 0.0, 0.0, 600.0, 1800.0), layer(LayerKind::Design, 0.0, 0.0, 600.0, 1800.0)];
        let img = strip(layers.clone(), &[], &assets);
        assert_eq!((at(&img, 300, 100), at(&img, 300, 1700)), (BLUE, RED));
        assert_eq!(at(&strip(layers, &[], &Fake::default()), 300, 100), RED, "no design assigned: nothing drawn");
    }

    #[test]
    fn images_keep_their_aspect_inside_the_box() {
        let assets = Fake { image: Some(RgbaImage::from_pixel(100, 50, Rgba([0, 255, 0, 255]))), ..Default::default() };
        let img = strip(vec![layer(LayerKind::Image { asset_id: "a".into() }, 100.0, 100.0, 200.0, 200.0)], &[], &assets);
        assert_eq!(at(&img, 200, 200), GREEN);
        assert_eq!((at(&img, 200, 120), at(&img, 200, 280)), (WHITE, WHITE), "letterboxed");
        assert_eq!(at(&img, 102, 200), GREEN);
    }

    fn ink(img: &RgbImage) -> Option<(u32, u32, u32, u32)> {
        let mut b: Option<(u32, u32, u32, u32)> = None;
        for (x, y, p) in img.enumerate_pixels() {
            if p.0 != WHITE {
                let (x0, y0, x1, y1) = b.unwrap_or((x, y, x, y));
                b = Some((x0.min(x), y0.min(y), x1.max(x), y1.max(y)));
            }
        }
        b
    }

    fn text(s: &str, font: TemplateFont, size: f64, w: f64) -> Layer {
        layer(LayerKind::Text { text: s.into(), font, font_size: size, color: "#000000".into() }, 300.0 - w / 2.0, 800.0, w, 100.0)
    }

    #[test]
    fn text_is_centered_on_its_box_on_one_line_even_when_wider_than_it() {
        for font in [TemplateFont::Anton, TemplateFont::Jakarta] {
            let (x0, y0, x1, y1) = ink(&strip(vec![text("HOLA HOLA", font, 60.0, 500.0)], &[], &Fake::default())).unwrap();
            assert!(((x0 + x1) / 2).abs_diff(300) <= 4, "{x0} {x1}");
            assert!(((y0 + y1) / 2).abs_diff(850) <= 8, "{y0} {y1}");
            assert!((35..=60).contains(&(y1 - y0)), "cap height follows the em size: {}", y1 - y0);
            let narrow = ink(&strip(vec![text("HOLA HOLA", font, 60.0, 40.0)], &[], &Fake::default())).unwrap();
            assert!(narrow.2 - narrow.0 > 200, "not clipped nor wrapped: {narrow:?}");
        }
    }

    #[test]
    fn font_size_is_the_css_em_size_in_strip_pixels() {
        use ab_glyph::{Font, FontRef};
        for (font, bytes) in [
            (TemplateFont::Anton, include_bytes!("../../assets/fonts/Anton-Regular.ttf").as_slice()),
            (TemplateFont::Jakarta, include_bytes!("../../assets/fonts/PlusJakartaSans-Bold.ttf").as_slice()),
        ] {
            let face = FontRef::try_from_slice(bytes).unwrap();
            let h = face.outline(face.glyph_id('H')).unwrap().bounds;
            let cap = f64::from((h.max.y - h.min.y).abs() / face.units_per_em().unwrap()) * 80.0;
            let (_, y0, _, y1) = ink(&strip(vec![text("H", font, 80.0, 200.0)], &[], &Fake::default())).unwrap();
            let measured = f64::from(y1 - y0 + 1);
            assert!((measured - cap).abs() <= 1.5, "{font:?}: cap height {measured}px, expected {cap:.1}px");
        }
    }

    #[test]
    fn both_fonts_draw_every_spanish_character() {
        for font in [TemplateFont::Anton, TemplateFont::Jakarta] {
            let missing = missing_glyph_ink(font);
            for c in "áéíóúüñÁÉÍÓÚÜÑ¿¡".chars() {
                assert!(crate::compositor::text::has_glyph(font, c), "{font:?} lacks {c}");
                let img = strip(vec![text(&c.to_string(), font, 80.0, 200.0)], &[], &Fake::default());
                assert!(ink(&img).is_some() && ink(&img) != missing, "{font:?} {c}");
            }
        }
    }

    fn missing_glyph_ink(font: TemplateFont) -> Option<(u32, u32, u32, u32)> {
        ink(&strip(vec![text("\u{10FFFD}", font, 80.0, 200.0)], &[], &Fake::default()))
    }

    #[test]
    fn a_huge_layer_does_not_allocate_its_full_size() {
        let mut huge = layer(LayerKind::Photo { photo: 0, radius: 0.0 }, -9000.0, -9000.0, 20000.0, 20000.0);
        huge.rotation = 10.0;
        let img = strip(vec![huge], &[solid(BLUE)], &Fake::default());
        assert_eq!(at(&img, 300, 900), BLUE);
    }
}
