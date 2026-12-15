//! Text slot rendering with the bundled DejaVu Sans (see assets/fonts/LICENSE-DejaVu.txt).

use ab_glyph::{point, Font, FontRef, PxScale, ScaleFont};
use image::RgbImage;

use super::layout::{TextAlign, TextSlot};

static FONT_BYTES: &[u8] = include_bytes!("../../assets/fonts/DejaVuSans.ttf");

fn font() -> FontRef<'static> {
    FontRef::try_from_slice(FONT_BYTES).expect("bundled font is valid")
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
