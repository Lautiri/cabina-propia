//! Pure layout math: where the composed image lands on the paper.
//!
//! The image is cover-fitted to the physical page, enlarged by the overscan bleed and the
//! per-printer calibration, and shifted by the calibration offset. The result is expressed as
//! a source crop rectangle plus a destination rectangle, so GDI `StretchDIBits` can do it in one call.

use super::{Calibration, Orientation};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub src: Rect,
    pub dest: Rect,
}

/// Whether the page should be printed landscape for an image of `img_w` x `img_h`.
pub fn wants_landscape(orientation: Orientation, img_w: u32, img_h: u32) -> bool {
    match orientation {
        Orientation::Landscape => true,
        Orientation::Portrait => false,
        Orientation::Auto => img_w > img_h,
    }
}

/// `page` is the physical page in device pixels, `origin` is where the page's top-left corner
/// sits in device coordinates (negative of the unprintable margin; (0,0) for borderless).
pub fn place_image(img: (u32, u32), page: (i32, i32), origin: (i32, i32), overscan_pct: f32, cal: &Calibration) -> Placement {
    let (iw, ih) = (img.0 as f64, img.1 as f64);
    let (pw, ph) = (page.0.max(0) as f64, page.1.max(0) as f64);
    if iw == 0.0 || ih == 0.0 || pw == 0.0 || ph == 0.0 {
        return Placement { src: Rect { x: 0, y: 0, w: img.0 as i32, h: img.1 as i32 }, dest: Rect { x: origin.0, y: origin.1, w: 0, h: 0 } };
    }
    // Cover fit: crop the source so its ratio matches the page ratio.
    let (sw, sh) = if iw * ph > ih * pw { (ih * pw / ph, ih) } else { (iw, iw * ph / pw) };
    let src = Rect { x: ((iw - sw) / 2.0).round() as i32, y: ((ih - sh) / 2.0).round() as i32, w: sw.round() as i32, h: sh.round() as i32 };
    let grow = 1.0 + (overscan_pct as f64 + cal.scale_pct as f64) / 100.0;
    let (dw, dh) = (pw * grow, ph * grow);
    let dx = origin.0 as f64 + (pw - dw) / 2.0 + pw * cal.offset_x_pct as f64 / 100.0;
    let dy = origin.1 as f64 + (ph - dh) / 2.0 + ph * cal.offset_y_pct as f64 / 100.0;
    Placement { src, dest: Rect { x: dx.round() as i32, y: dy.round() as i32, w: dw.round() as i32, h: dh.round() as i32 } }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_CAL: Calibration = Calibration { offset_x_pct: 0.0, offset_y_pct: 0.0, scale_pct: 0.0 };

    #[test]
    fn auto_orientation_follows_image() {
        assert!(wants_landscape(Orientation::Auto, 1800, 1200));
        assert!(!wants_landscape(Orientation::Auto, 1200, 1800));
        assert!(!wants_landscape(Orientation::Auto, 1200, 1200));
        assert!(wants_landscape(Orientation::Landscape, 1200, 1800));
        assert!(!wants_landscape(Orientation::Portrait, 1800, 1200));
    }

    #[test]
    fn exact_ratio_no_overscan_fills_page() {
        let p = place_image((1200, 1800), (600, 900), (0, 0), 0.0, &NO_CAL);
        assert_eq!(p.src, Rect { x: 0, y: 0, w: 1200, h: 1800 });
        assert_eq!(p.dest, Rect { x: 0, y: 0, w: 600, h: 900 });
    }

    #[test]
    fn overscan_enlarges_and_centers() {
        let p = place_image((1200, 1800), (1000, 1500), (0, 0), 2.0, &NO_CAL);
        assert_eq!(p.dest.w, 1020);
        assert_eq!(p.dest.h, 1530);
        assert_eq!(p.dest.x, -10);
        assert_eq!(p.dest.y, -15);
        assert_eq!(p.src, Rect { x: 0, y: 0, w: 1200, h: 1800 });
    }

    #[test]
    fn mismatched_ratio_is_cover_cropped_not_distorted() {
        // Square image on a 2:3 page: full height used, width cropped from the source.
        let p = place_image((1500, 1500), (1000, 1500), (0, 0), 0.0, &NO_CAL);
        assert_eq!(p.dest, Rect { x: 0, y: 0, w: 1000, h: 1500 });
        assert_eq!(p.src.h, 1500);
        assert_eq!(p.src.w, 1000);
        assert_eq!(p.src.x, 250);
    }

    #[test]
    fn calibration_offset_and_scale_apply() {
        let cal = Calibration { offset_x_pct: 1.0, offset_y_pct: -2.0, scale_pct: 1.0 };
        let p = place_image((1000, 1500), (1000, 1500), (0, 0), 0.0, &cal);
        assert_eq!(p.dest.w, 1010);
        assert_eq!(p.dest.h, 1515);
        // centered (-5,-7.5 -> -8) then shifted by +10 px and -30 px.
        assert_eq!(p.dest.x, -5 + 10);
        assert_eq!(p.dest.y, -8 - 30);
    }

    #[test]
    fn origin_shifts_destination() {
        let p = place_image((1000, 1500), (1000, 1500), (-30, -40), 0.0, &NO_CAL);
        assert_eq!((p.dest.x, p.dest.y), (-30, -40));
    }

    #[test]
    fn degenerate_inputs_do_not_panic() {
        let p = place_image((0, 0), (0, 0), (0, 0), 0.0, &NO_CAL);
        assert_eq!(p.dest.w, 0);
    }
}
