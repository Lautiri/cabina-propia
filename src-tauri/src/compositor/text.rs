//! Text slot rendering with the bundled DejaVu Sans (see assets/fonts/LICENSE-DejaVu.txt).

use ab_glyph::{point, Font, FontRef, PxScale, ScaleFont};
use image::{Rgba, RgbaImage, RgbImage};

use super::layout::{TextAlign, TextSlot};
use super::template::TemplateFont;

static FONT_BYTES: &[u8] = include_bytes!("../../assets/fonts/DejaVuSans.ttf");

fn font() -> FontRef<'static> {
    FontRef::try_from_slice(FONT_BYTES).expect("bundled font is valid")
}

static ANTON_BYTES: &[u8] = include_bytes!("../../assets/fonts/Anton-Regular.ttf");
static JAKARTA_BYTES: &[u8] = include_bytes!("../../assets/fonts/PlusJakartaSans-Bold.ttf");
/// Same line height as the editor's CSS.
const LINE_HEIGHT: f32 = 1.1;

fn template_font(font: TemplateFont) -> FontRef<'static> {
    let bytes = match font {
        TemplateFont::Anton => ANTON_BYTES,
        TemplateFont::Jakarta => JAKARTA_BYTES,
    };
    FontRef::try_from_slice(bytes).expect("bundled font is valid")
}

/// Whether the template font has its own glyph for `c`.
pub fn has_glyph(font: TemplateFont, c: char) -> bool {
    template_font(font).glyph_id(c).0 != 0
}

/// One line of `text` with CSS font-size semantics, centered in a transparent bitmap at least `min` large
/// (wider when the line does not fit, like `white-space: nowrap`), never larger than 4096 a side.
pub fn template_line(text: &str, font: TemplateFont, font_size: f32, color: [u8; 3], (min_w, min_h): (u32, u32)) -> Option<RgbaImage> {
    let text = text.replace(['\n', '\r', '\t'], " ");
    let text = text.trim();
    if text.is_empty() || font_size <= 0.0 {
        return None;
    }
    let font = template_font(font);
    // ab_glyph scales by ascent minus descent; CSS scales by the em square.
    let scale = PxScale::from(font_size * font.height_unscaled() / font.units_per_em().unwrap_or(1000.0));
    let scaled = font.as_scaled(scale);
    let width = text_width(&scaled, text);
    // Parity with the box keeps the center on the same pixel.
    let fit = |need: f32, min: u32| {
        let need = (need.ceil() as u32).min(4096);
        if need > min { need + (need - min) % 2 } else { min }
    };
    let bw = fit(width + font_size * 0.4, min_w);
    let bh = fit((font_size * LINE_HEIGHT).max(scaled.ascent() - scaled.descent()) + 4.0, min_h);
    let mut img = RgbaImage::from_pixel(bw, bh, Rgba([color[0], color[1], color[2], 0]));
    let baseline = bh as f32 / 2.0 + (scaled.ascent() + scaled.descent()) / 2.0;
    let mut caret = (bw as f32 - width) / 2.0;
    let mut prev = None;
    for c in text.chars() {
        let id = scaled.glyph_id(c);
        if let Some(p) = prev {
            caret += scaled.kern(p, id);
        }
        let glyph = id.with_scale_and_position(scale, point(caret, baseline));
        caret += scaled.h_advance(id);
        prev = Some(id);
        let Some(outlined) = font.outline_glyph(glyph) else { continue };
        let b = outlined.px_bounds();
        outlined.draw(|gx, gy, cov| {
            let x = b.min.x as i64 + i64::from(gx);
            let y = b.min.y as i64 + i64::from(gy);
            if x < 0 || y < 0 || x >= i64::from(bw) || y >= i64::from(bh) {
                return;
            }
            let px = img.get_pixel_mut(x as u32, y as u32);
            px.0[3] = px.0[3].max((cov.clamp(0.0, 1.0) * 255.0).round() as u8);
        });
    }
    Some(img)
}

fn text_width<F: Font>(font: &impl ScaleFont<F>, text: &str) -> f32 {
    let mut width = 0.0;
    let mut prev = None;
    for c in text.chars() {
        let id = font.glyph_id(c);
        if let Some(p) = prev {
            width += font.kern(p, id);
        }
        width += font.h_advance(id);
        prev = Some(id);
    }
    width
}

/// Draws `text` inside `slot`: sized to ~80% of the slot height, shrunk to fit the width,
/// aligned horizontally and centered vertically. Coverage is alpha-blended over `img`.
pub fn draw_text(img: &mut RgbImage, slot: &TextSlot, color: [u8; 3], text: &str) {
    let text = text.trim();
    if text.is_empty() || slot.w == 0 || slot.h == 0 {
        return;
    }
    let font = font();
    let mut size = slot.h as f32 * 0.8;
    let measured = text_width(&font.as_scaled(PxScale::from(size)), text);
    if measured > slot.w as f32 {
        size *= slot.w as f32 / measured;
    }
    let scaled = font.as_scaled(PxScale::from(size));
    let width = text_width(&scaled, text);
    let height = scaled.ascent() - scaled.descent();
    let left = slot.x as f32
        + match slot.align {
            TextAlign::Left => 0.0,
            TextAlign::Center => (slot.w as f32 - width) / 2.0,
            TextAlign::Right => slot.w as f32 - width,
        };
    let baseline = slot.y as f32 + (slot.h as f32 - height) / 2.0 + scaled.ascent();

    // Clip to the slot (and the canvas) so oversized glyph outlines never bleed outside.
    let x_min = slot.x.max(0) as i64;
    let y_min = slot.y.max(0) as i64;
    let x_max = (slot.x as i64 + slot.w as i64).min(img.width() as i64);
    let y_max = (slot.y as i64 + slot.h as i64).min(img.height() as i64);

    let mut caret = left;
    let mut prev = None;
    for c in text.chars() {
        let id = scaled.glyph_id(c);
        if let Some(p) = prev {
            caret += scaled.kern(p, id);
        }
        let glyph = id.with_scale_and_position(PxScale::from(size), point(caret, baseline));
        caret += scaled.h_advance(id);
        prev = Some(id);
        let Some(outlined) = font.outline_glyph(glyph) else { continue };
        let b = outlined.px_bounds();
        outlined.draw(|gx, gy, cov| {
            let x = b.min.x as i64 + gx as i64;
            let y = b.min.y as i64 + gy as i64;
            if x < x_min || y < y_min || x >= x_max || y >= y_max {
                return;
            }
            let a = (cov.clamp(0.0, 1.0) * 255.0).round() as u32;
            if a == 0 {
                return;
            }
            let px = img.get_pixel_mut(x as u32, y as u32);
            for i in 0..3 {
                px.0[i] = ((color[i] as u32 * a + px.0[i] as u32 * (255 - a) + 127) / 255) as u8;
            }
        });
    }
}
