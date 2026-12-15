//! Data-driven strip layouts: canvas size in print pixels, photo slots and text slots.

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum LayoutError {
    #[error("invalid layout JSON: {0}")]
    Parse(String),
    #[error("layout '{layout}': {reason}")]
    Invalid { layout: String, reason: String },
    #[error("io error: {0}")]
    Io(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhotoSlot {
    /// Index of the source photo shown here. Several slots may share one photo (cloned strips).
    pub photo: usize,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    /// Draw order among photos; higher draws later.
    #[serde(default)]
    pub z: i32,
    /// Degrees clockwise; only multiples of 90 are supported.
    #[serde(default)]
    pub rotation: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextSlot {
    /// Key used by `TextItem::slot`, e.g. "phone".
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    /// `#RRGGBB`.
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default)]
    pub align: TextAlign,
}

fn default_color() -> String {
    "#000000".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub slots: Vec<PhotoSlot>,
    #[serde(default)]
    pub texts: Vec<TextSlot>,
    /// When set, the layout describes ONE strip and the output sheet tiles two copies side by side.
    #[serde(default)]
    pub duplicate_2up: bool,
}

impl Layout {
    pub fn from_json(json: &str) -> Result<Layout, LayoutError> {
        let layout: Layout = serde_json::from_str(json).map_err(|e| LayoutError::Parse(e.to_string()))?;
        layout.validate()?;
        Ok(layout)
    }

    pub fn validate(&self) -> Result<(), LayoutError> {
        let bad = |reason: String| LayoutError::Invalid { layout: self.id.clone(), reason };
        if self.id.trim().is_empty() {
            return Err(bad("id must not be blank".into()));
        }
        if self.width == 0 || self.height == 0 {
            return Err(bad("canvas must have a positive size".into()));
        }
        if self.slots.is_empty() {
            return Err(bad("needs at least one photo slot".into()));
        }
        for (i, s) in self.slots.iter().enumerate() {
            if s.w == 0 || s.h == 0 {
                return Err(bad(format!("photo slot {i} has zero size")));
            }
            if !inside(s.x, s.y, s.w, s.h, self.width, self.height) {
                return Err(bad(format!("photo slot {i} is outside the canvas")));
            }
            if s.rotation % 90 != 0 {
                return Err(bad(format!("photo slot {i}: rotation must be a multiple of 90")));
            }
        }
        for p in 0..self.photo_count() {
            if !self.slots.iter().any(|s| s.photo == p) {
                return Err(bad(format!("photo index {p} is never used (indexes must be contiguous)")));
            }
        }
        for (i, t) in self.texts.iter().enumerate() {
            if t.w == 0 || t.h == 0 {
                return Err(bad(format!("text slot {i} has zero size")));
            }
            if !inside(t.x, t.y, t.w, t.h, self.width, self.height) {
                return Err(bad(format!("text slot {i} is outside the canvas")));
            }
            if parse_hex_color(&t.color).is_none() {
                return Err(bad(format!("text slot {i}: color must be #RRGGBB")));
            }
        }
        Ok(())
    }

    /// Number of distinct source photos the layout needs.
    pub fn photo_count(&self) -> usize {
        self.slots.iter().map(|s| s.photo + 1).max().unwrap_or(0)
    }
}

fn inside(x: i32, y: i32, w: u32, h: u32, cw: u32, ch: u32) -> bool {
    x >= 0 && y >= 0 && (x as i64 + w as i64) <= cw as i64 && (y as i64 + h as i64) <= ch as i64
}

/// Parses `#RRGGBB` into RGB bytes.
pub fn parse_hex_color(s: &str) -> Option<[u8; 3]> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

const BUILTIN: [&str; 3] = [
    include_str!("../../assets/layouts/10X15-1.json"),
    include_str!("../../assets/layouts/10X15-7.json"),
    include_str!("../../assets/layouts/10X15-13.json"),
];

pub fn builtin_layouts() -> Vec<Layout> {
    BUILTIN.iter().map(|j| Layout::from_json(j).expect("built-in layout must be valid")).collect()
}

/// Built-ins plus any `*.json` in `dir`; a custom layout replaces a built-in with the same id.
pub fn load_layouts(dir: Option<&Path>) -> Result<Vec<Layout>, LayoutError> {
    let mut layouts = builtin_layouts();
    let Some(dir) = dir else { return Ok(layouts) };
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(layouts) };
    let mut files: Vec<_> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    for path in files {
        let json = std::fs::read_to_string(&path).map_err(|e| LayoutError::Io(format!("{}: {e}", path.display())))?;
        let layout = Layout::from_json(&json)
            .map_err(|e| LayoutError::Parse(format!("{}: {e}", path.display())))?;
        match layouts.iter_mut().find(|l| l.id == layout.id) {
            Some(existing) => *existing = layout,
            None => layouts.push(layout),
        }
    }
    Ok(layouts)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = r#"{"id":"t","width":100,"height":200,
        "slots":[{"photo":0,"x":10,"y":10,"w":80,"h":60}],
        "texts":[{"name":"phone","x":0,"y":0,"w":50,"h":10}]}"#;

    fn err(json: &str) -> String {
        Layout::from_json(json).unwrap_err().to_string()
    }

    #[test]
    fn parses_valid_layout_with_defaults() {
        let l = Layout::from_json(OK).unwrap();
        assert_eq!((l.width, l.height), (100, 200));
        assert_eq!(l.slots[0].z, 0);
        assert_eq!(l.slots[0].rotation, 0);
        assert_eq!(l.texts[0].color, "#000000");
        assert_eq!(l.texts[0].align, TextAlign::Center);
        assert!(!l.duplicate_2up);
        assert_eq!(l.photo_count(), 1);
    }

    #[test]
    fn rejects_malformed_json() {
        assert!(matches!(Layout::from_json("{nope"), Err(LayoutError::Parse(_))));
    }

    #[test]
    fn rejects_slot_outside_canvas() {
        let e = err(r#"{"id":"t","width":100,"height":100,"slots":[{"photo":0,"x":50,"y":0,"w":60,"h":10}]}"#);
        assert!(e.contains("outside the canvas"), "{e}");
        let e = err(r#"{"id":"t","width":100,"height":100,"slots":[{"photo":0,"x":-1,"y":0,"w":10,"h":10}]}"#);
        assert!(e.contains("outside the canvas"), "{e}");
    }

    #[test]
    fn rejects_zero_size_slot() {
        let e = err(r#"{"id":"t","width":100,"height":100,"slots":[{"photo":0,"x":0,"y":0,"w":0,"h":10}]}"#);
        assert!(e.contains("zero size"), "{e}");
    }

    #[test]
    fn rejects_zero_canvas_and_empty_slots_and_blank_id() {
        assert!(err(r#"{"id":"t","width":0,"height":100,"slots":[{"photo":0,"x":0,"y":0,"w":1,"h":1}]}"#).contains("canvas"));
        assert!(err(r#"{"id":"t","width":10,"height":10,"slots":[]}"#).contains("at least one"));
        assert!(err(r#"{"id":" ","width":10,"height":10,"slots":[{"photo":0,"x":0,"y":0,"w":1,"h":1}]}"#).contains("id"));
    }

    #[test]
    fn rejects_non_right_angle_rotation() {
        let e = err(r#"{"id":"t","width":100,"height":100,"slots":[{"photo":0,"x":0,"y":0,"w":10,"h":10,"rotation":45}]}"#);
        assert!(e.contains("rotation"), "{e}");
    }

    #[test]
    fn rejects_photo_index_gap() {
        let e = err(r#"{"id":"t","width":100,"height":100,"slots":[{"photo":2,"x":0,"y":0,"w":10,"h":10}]}"#);
        assert!(e.contains("photo index"), "{e}");
    }

    #[test]
    fn rejects_bad_text_slot() {
        let e = err(r#"{"id":"t","width":100,"height":100,"slots":[{"photo":0,"x":0,"y":0,"w":10,"h":10}],
            "texts":[{"name":"p","x":0,"y":0,"w":10,"h":10,"color":"red"}]}"#);
        assert!(e.contains("color"), "{e}");
        let e = err(r#"{"id":"t","width":100,"height":100,"slots":[{"photo":0,"x":0,"y":0,"w":10,"h":10}],
            "texts":[{"name":"p","x":90,"y":0,"w":20,"h":10}]}"#);
        assert!(e.contains("outside the canvas"), "{e}");
    }

    #[test]
    fn builtin_layouts_are_the_three_10x15_sheets() {
        let ls = builtin_layouts();
        let ids: Vec<_> = ls.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids, ["10X15-1", "10X15-7", "10X15-13"]);
        let by = |id: &str| ls.iter().find(|l| l.id == id).unwrap().clone();
        assert_eq!((by("10X15-1").width, by("10X15-1").height), (1200, 1800));
        assert_eq!(by("10X15-1").slots.len(), 6);
        assert_eq!(by("10X15-1").photo_count(), 3);
        assert_eq!((by("10X15-7").width, by("10X15-7").height), (1800, 1200));
        assert_eq!(by("10X15-7").photo_count(), 4);
        assert!(by("10X15-13").slots.iter().all(|s| s.rotation == -90));
        assert!(!by("10X15-13").texts.is_empty());
    }

    #[test]
    fn custom_dir_adds_and_overrides_layouts() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.json"), OK).unwrap();
        let override_json = OK.replace("\"t\"", "\"10X15-7\"");
        std::fs::write(dir.path().join("b.json"), override_json).unwrap();
        std::fs::write(dir.path().join("ignored.txt"), "x").unwrap();
        let ls = load_layouts(Some(dir.path())).unwrap();
        assert_eq!(ls.len(), 4);
        assert_eq!(ls.iter().find(|l| l.id == "10X15-7").unwrap().width, 100);
        assert!(ls.iter().any(|l| l.id == "t"));
        assert_eq!(load_layouts(None).unwrap().len(), 3);
        assert_eq!(load_layouts(Some(Path::new("/definitely/not/here"))).unwrap().len(), 3);
    }

    #[test]
    fn invalid_custom_file_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("bad.json"), "{").unwrap();
        assert!(load_layouts(Some(dir.path())).is_err());
    }
}
