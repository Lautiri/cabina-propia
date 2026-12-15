//! Small JPEG thumbnails of saved captures for the review/selection grid.

use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::ExtendedColorType;

/// Decodes `path`, fits it inside `max_edge` x `max_edge` (never upscaling) and re-encodes as JPEG.
pub fn thumbnail_jpeg(path: &Path, max_edge: u32, quality: u8) -> Result<Vec<u8>, String> {
    if max_edge == 0 {
        return Err("max_edge must be positive".into());
    }
    let img = image::open(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let thumb = if img.width() > max_edge || img.height() > max_edge { img.thumbnail(max_edge, max_edge) } else { img };
    let rgb = thumb.to_rgb8();
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality)
        .encode(rgb.as_raw(), rgb.width(), rgb.height(), ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_jpeg(dir: &Path, w: u32, h: u32) -> std::path::PathBuf {
        let p = dir.join("a.jpg");
        let img = image::RgbImage::from_pixel(w, h, image::Rgb([10, 200, 30]));
        img.save(&p).unwrap();
        p
    }

    #[test]
    fn downsizes_keeping_aspect_ratio() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_jpeg(dir.path(), 400, 200);
        let out = thumbnail_jpeg(&p, 100, 80).unwrap();
        let img = image::load_from_memory(&out).unwrap();
        assert_eq!((img.width(), img.height()), (100, 50));
    }

    #[test]
    fn never_upscales() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_jpeg(dir.path(), 40, 30);
        let img = image::load_from_memory(&thumbnail_jpeg(&p, 100, 80).unwrap()).unwrap();
        assert_eq!((img.width(), img.height()), (40, 30));
    }

    #[test]
    fn reports_missing_files_and_bad_size() {
        let dir = tempfile::tempdir().unwrap();
        assert!(thumbnail_jpeg(&dir.path().join("nope.jpg"), 100, 80).is_err());
        let p = write_jpeg(dir.path(), 10, 10);
        assert!(thumbnail_jpeg(&p, 0, 80).is_err());
    }
}
