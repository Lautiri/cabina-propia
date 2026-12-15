//! QR rendering. Rust draws the SVG; React only injects it.

use qrcode::render::svg;
use qrcode::QrCode;

use super::UploadError;

/// Scannable SVG for `url` (quiet zone included, dark modules on white).
pub fn share_qr_svg(url: &str) -> Result<String, UploadError> {
    if url.trim().is_empty() {
        return Err(UploadError::Permanent("empty share url".into()));
    }
    let code = QrCode::new(url.as_bytes()).map_err(|e| UploadError::Permanent(format!("cannot encode QR: {e}")))?;
    Ok(code
        .render::<svg::Color>()
        .min_dimensions(256, 256)
        .quiet_zone(true)
        .dark_color(svg::Color("#000000"))
        .light_color(svg::Color("#ffffff"))
        .build())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_a_self_contained_svg() {
        let svg = share_qr_svg("https://share.example/s/abc123").unwrap();
        assert!(svg.contains("<svg") && svg.contains("</svg>"));
        assert!(svg.contains("#000000") && svg.contains("#ffffff"));
        assert!(!svg.contains("<script"), "no active content");
    }

    #[test]
    fn different_urls_give_different_codes_and_same_url_is_deterministic() {
        let a = share_qr_svg("https://share.example/s/a").unwrap();
        assert_eq!(a, share_qr_svg("https://share.example/s/a").unwrap());
        assert_ne!(a, share_qr_svg("https://share.example/s/b").unwrap());
    }

    #[test]
    fn empty_and_oversized_input_are_errors() {
        assert!(share_qr_svg("  ").is_err());
        assert!(share_qr_svg(&"x".repeat(5000)).is_err());
    }
}
