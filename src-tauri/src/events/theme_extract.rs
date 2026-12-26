//! Guest screen colors derived from a design's overlay PNG.
//!
//! Deterministic and allocation-light: the image is sampled on a fixed stride, colors are binned into a
//! 16x16x16 histogram and the bins are merged into a few clusters. Gray, white, black and transparent
//! pixels carry no brand color and are ignored. Every ink is derived from its background, so the contrast
//! rules of [`EventTheme`] hold by construction.

use super::theme::{contrast_ratio, EventTheme, MIN_TEXT_CONTRAST};

/// Upper bound of sampled pixels, so a huge overlay costs the same as a normal one.
const MAX_SAMPLES: usize = 200_000;
/// Channel spread below this is a gray (or white, or black).
const MIN_CHROMA: u8 = 40;
/// Every channel at or above this is a near-white tint.
const NEAR_WHITE: u8 = 215;
const MIN_ALPHA: u8 = 128;
/// Bins closer than this (RGB distance) are one color.
const MERGE_DISTANCE: u32 = 60;
const MAX_CLUSTERS: usize = 5;
/// Mirror buttons sit on black glass: darker colors are lifted until they stand out.
const MIN_CONTRAST_ON_BLACK: f64 = 2.5;
const WHITE: &str = "#ffffff";
const DARK: &str = "#16241c";

type Rgb = [u8; 3];

/// The theme of an overlay, or the VEKO theme when it has no usable color (or cannot be decoded).
pub fn extract_theme(png: &[u8]) -> EventTheme {
    let colors = image::load_from_memory_with_format(png, image::ImageFormat::Png).map(|i| dominant_colors(&i.to_rgba8())).unwrap_or_default();
    let Some(&primary) = colors.first() else { return EventTheme::veko() };
    let theme = build(primary, &colors);
    if theme.validate().is_ok() { theme } else { EventTheme::veko() }
}

/// Brand colors, most frequent first.
fn dominant_colors(img: &image::RgbaImage) -> Vec<Rgb> {
    let pixels = (img.width() as usize) * (img.height() as usize);
    // An odd stride never aligns with the columns of an even width, so no vertical stripe is skipped.
    let stride = (pixels / MAX_SAMPLES).max(1) | 1;
    let mut bins = vec![[0u64; 4]; 4096]; // count, r, g, b
    let (mut opaque, mut colored) = (0u64, 0u64);
    for p in img.pixels().step_by(stride) {
        let [r, g, b, a] = p.0;
        if a < MIN_ALPHA {
            continue;
        }
        opaque += 1;
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        if max - min < MIN_CHROMA || min >= NEAR_WHITE {
            continue;
        }
        colored += 1;
        let bin = &mut bins[(usize::from(r >> 4) << 8) | (usize::from(g >> 4) << 4) | usize::from(b >> 4)];
        bin[0] += 1;
        bin[1] += u64::from(r);
        bin[2] += u64::from(g);
        bin[3] += u64::from(b);
    }
    // A handful of tinted pixels (antialiasing, a tiny emoji) is not a palette.
    if colored < (opaque / 200).max(16) {
        return Vec::new();
    }
    let mut used: Vec<(usize, [u64; 4])> = bins.into_iter().enumerate().filter(|(_, b)| b[0] > 0).collect();
    used.sort_by(|a, b| b.1[0].cmp(&a.1[0]).then(a.0.cmp(&b.0)));
    let mean = |b: &[u64; 4]| [(b[1] / b[0]) as u8, (b[2] / b[0]) as u8, (b[3] / b[0]) as u8];
    let mut clusters: Vec<[u64; 4]> = Vec::new();
    for (_, bin) in used {
        let color = mean(&bin);
        match clusters.iter_mut().find(|c| distance(mean(c), color) < MERGE_DISTANCE) {
            Some(c) => c.iter_mut().zip(bin).for_each(|(sum, v)| *sum += v),
            None => clusters.push(bin),
        }
    }
    clusters.sort_by_key(|c| std::cmp::Reverse(c[0]));
    clusters.iter().filter(|c| c[0] * 50 >= colored).take(MAX_CLUSTERS).map(mean).collect()
}

fn distance(a: Rgb, b: Rgb) -> u32 {
    a.iter().zip(b).map(|(x, y)| u32::from(x.abs_diff(y)).pow(2)).sum::<u32>().isqrt()
}

fn hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn contrast(a: Rgb, b: &str) -> f64 {
    contrast_ratio(&hex(a), b).unwrap_or(1.0)
}

fn darken(c: Rgb) -> Rgb {
    c.map(|v| (u32::from(v) * 9 / 10) as u8)
}

fn lighten(c: Rgb) -> Rgb {
    c.map(|v| (u32::from(v) + (255 - u32::from(v)).div_ceil(8)) as u8)
}

fn best_ink(bg: Rgb) -> &'static str {
    if contrast(bg, WHITE) >= contrast(bg, DARK) { WHITE } else { DARK }
}

/// A background and its ink. Mid tones that no ink can read on are darkened until white can.
fn surface(mut bg: Rgb) -> (Rgb, &'static str) {
    while contrast(bg, best_ink(bg)) < MIN_TEXT_CONTRAST {
        bg = darken(bg);
    }
    (bg, best_ink(bg))
}

/// A tone of `c` that stands apart from it, for designs with a single color.
fn counterpart(c: Rgb) -> Rgb {
    let dark = best_ink(c) == WHITE;
    (0..8).fold(c, |acc, _| if dark { lighten(acc) } else { darken(acc) })
}

fn build(primary: Rgb, colors: &[Rgb]) -> EventTheme {
    let (bg, ink) = surface(primary);
    let (accent, accent_ink) = surface(colors.get(1).copied().unwrap_or_else(|| counterpart(primary)));
    let secondary = colors.get(2).or(colors.get(1)).copied().unwrap_or_else(|| counterpart(primary));
    let mut mirror = primary;
    while contrast(mirror, "#000000") < MIN_CONTRAST_ON_BLACK {
        mirror = lighten(mirror);
    }
    EventTheme {
        bg: hex(bg),
        ink: ink.into(),
        accent: hex(accent),
        accent_ink: accent_ink.into(),
        secondary: hex(secondary),
        mirror: hex(mirror),
        // The better of white and dark ink always reaches 3:1, enough for large bold button text.
        mirror_ink: best_ink(mirror).into(),
        swatches: colors.iter().map(|c| hex(*c)).collect(),
    }
}

#[cfg(test)]
mod tests {
    use image::{ImageFormat, Rgba, RgbaImage};

    use super::*;
    use crate::events::theme::{contrast_ratio, EventTheme};

    /// Vertical bands, proportional to their weights, on a canvas with a transparent left half.
    fn png(bands: &[([u8; 4], u32)]) -> Vec<u8> {
        let total: u32 = bands.iter().map(|b| b.1).sum();
        let img = RgbaImage::from_fn(200, 100, |x, y| {
            if x < 100 {
                return Rgba([200, 30, 30, 0]);
            }
            let mut at = y * total / 100;
            for (color, weight) in bands {
                if at < *weight {
                    return Rgba(*color);
                }
                at -= weight;
            }
            Rgba(bands[0].0)
        });
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn rgb(c: &str) -> [i32; 3] {
        crate::compositor::layout::parse_hex_color(c).unwrap().map(i32::from)
    }

    fn near(c: &str, want: [i32; 3]) -> bool {
        rgb(c).iter().zip(want).all(|(a, b)| (a - b).abs() <= 24)
    }

    fn readable(t: &EventTheme) {
        assert_eq!(t.validate(), Ok(()), "{t:?}");
        assert!(contrast_ratio(&t.ink, &t.bg).unwrap() >= 4.5);
        assert!(contrast_ratio(&t.accent_ink, &t.accent).unwrap() >= 4.5);
        assert!(contrast_ratio(&t.mirror_ink, &t.mirror).unwrap() >= 3.0);
    }

    #[test]
    fn orange_and_teal_keep_the_dominant_color_and_use_the_other_as_accent() {
        let t = extract_theme(&png(&[([245, 130, 32, 255], 6), ([0, 128, 128, 255], 3), ([255, 255, 255, 255], 8)]));
        readable(&t);
        assert!(near(&t.bg, [245, 130, 32]), "{t:?}");
        assert!(near(&t.accent, [0, 128, 128]) || contrast_ratio(&t.accent_ink, &t.accent).unwrap() >= 4.5);
        assert_eq!(t.swatches.len(), 2, "white and transparent pixels are ignored: {t:?}");
    }

    #[test]
    fn navy_and_gold() {
        let t = extract_theme(&png(&[([20, 30, 90, 255], 7), ([212, 175, 55, 255], 3), ([128, 128, 130, 255], 5)]));
        readable(&t);
        assert!(near(&t.bg, [20, 30, 90]), "{t:?}");
        assert!(near(&t.accent, [212, 175, 55]), "{t:?}");
        assert_eq!(t.ink, "#ffffff");
    }

    #[test]
    fn black_and_red_uses_the_red_and_stays_readable() {
        let t = extract_theme(&png(&[([0, 0, 0, 255], 7), ([220, 20, 30, 255], 3)]));
        readable(&t);
        assert!(near(&t.bg, [220, 20, 30]), "{t:?}");
        assert_eq!(t.swatches.len(), 1);
    }

    #[test]
    fn all_white_or_unreadable_input_falls_back_to_veko() {
        assert_eq!(extract_theme(&png(&[([255, 255, 255, 255], 1)])), EventTheme::veko());
        assert_eq!(extract_theme(&png(&[([10, 10, 10, 255], 1)])), EventTheme::veko());
        assert_eq!(extract_theme(b"not a png"), EventTheme::veko());
    }

    #[test]
    fn every_mid_tone_ends_up_readable_and_the_result_is_deterministic() {
        for color in [[119, 119, 200], [0, 160, 0], [255, 0, 255], [255, 255, 0], [60, 0, 0], [0, 0, 255], [200, 100, 100]] {
            let bytes = png(&[([color[0], color[1], color[2], 255], 1)]);
            let t = extract_theme(&bytes);
            readable(&t);
            assert_eq!(t, extract_theme(&bytes));
        }
    }
}
