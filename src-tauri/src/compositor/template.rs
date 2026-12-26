//! Editable print template: the document model and its validation. Mirrors `src/lib/booth/template.ts`;
//! both load `fixtures/template-contract.json`. Rendering lives elsewhere.

use serde::{Deserialize, Serialize};

use super::layout::{builtin_layouts, parse_hex_color};

pub const TEMPLATE_VERSION: u32 = 1;
/// Size of one strip in pixels; the printed sheet holds two side by side.
pub const STRIP_WIDTH: u32 = 600;
pub const STRIP_HEIGHT: u32 = 1800;
pub const MAX_LAYERS: usize = 60;
pub const MAX_PHOTOS: u32 = 8;
/// Bound for coordinates and sizes, so a hostile document cannot force huge allocations.
pub const MAX_EXTENT: f64 = 20_000.0;
pub const MAX_LAYER_NAME_CHARS: usize = 80;
pub const MAX_LAYER_TEXT_CHARS: usize = 200;
pub const MAX_FONT_SIZE: f64 = 1_000.0;
/// Built-in layout whose strip the default template reproduces.
const DEFAULT_LAYOUT_ID: &str = "10X15-1";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateDoc {
    pub version: u32,
    pub width: u32,
    pub height: u32,
    #[serde(rename = "duplicate2up")]
    pub duplicate_2up: bool,
    /// Bottom to top.
    pub layers: Vec<Layer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: String,
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Degrees around the center.
    pub rotation: f64,
    pub opacity: f64,
    pub visible: bool,
    pub locked: bool,
    #[serde(flatten)]
    pub kind: LayerKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", rename_all_fields = "camelCase")]
pub enum LayerKind {
    Background { color: String },
    /// `photo` is the 0-based index of the session photo.
    Photo { photo: u32, radius: f64 },
    /// The event design overlay, stretched to the layer box.
    Design,
    Image { asset_id: String },
    Text { text: String, font: TemplateFont, font_size: f64, color: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TemplateFont {
    Anton,
    Jakarta,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TemplateIssue {
    /// `version`, `layers`, `layers.<id>.<property>`, or `doc` for a malformed document.
    pub field: String,
    pub message: String,
}

fn issue(field: impl Into<String>, message: &str) -> TemplateIssue {
    TemplateIssue { field: field.into(), message: message.into() }
}

impl TemplateDoc {
    /// Parses and validates an untrusted document.
    pub fn from_value(value: serde_json::Value) -> Result<Self, Vec<TemplateIssue>> {
        let doc: TemplateDoc = serde_json::from_value(value).map_err(|e| vec![issue("doc", &e.to_string())])?;
        doc.validate()?;
        Ok(doc)
    }

    pub fn validate(&self) -> Result<(), Vec<TemplateIssue>> {
        let mut issues = Vec::new();
        if self.version != TEMPLATE_VERSION {
            issues.push(issue("version", "unsupported version"));
        }
        if self.width != STRIP_WIDTH {
            issues.push(issue("width", "must be 600"));
        }
        if self.height != STRIP_HEIGHT {
            issues.push(issue("height", "must be 1800"));
        }
        if !self.duplicate_2up {
            issues.push(issue("duplicate2up", "must be true"));
        }
        if self.layers.len() > MAX_LAYERS {
            issues.push(issue("layers", "too many layers"));
        }
        let mut ids = std::collections::HashSet::new();
        for (i, layer) in self.layers.iter().enumerate() {
            if layer.id.is_empty() {
                issues.push(issue(format!("layers.{i}.id"), "is required"));
            } else if !ids.insert(layer.id.as_str()) {
                issues.push(issue(format!("layers.{}.id", layer.id), "is repeated"));
            }
            layer.validate_into(&mut issues);
        }
        let photos = self.photo_count();
        let mut used = [false; MAX_PHOTOS as usize];
        for p in self.visible_photos().filter(|p| *p < MAX_PHOTOS) {
            used[p as usize] = true;
        }
        if photos == 0 {
            issues.push(issue("layers", "needs a visible photo layer"));
        } else if !used[..(photos as usize).min(used.len())].iter().all(|u| *u) {
            issues.push(issue("layers", "photo indexes must be contiguous from 0"));
        }
        if issues.is_empty() { Ok(()) } else { Err(issues) }
    }

    fn visible_photos(&self) -> impl Iterator<Item = u32> + '_ {
        self.layers.iter().filter(|l| l.visible).filter_map(|l| match l.kind {
            LayerKind::Photo { photo, .. } => Some(photo),
            _ => None,
        })
    }

    /// Distinct session photos the visible layers need (for a valid document).
    pub fn photo_count(&self) -> u32 {
        self.visible_photos().filter(|p| *p < MAX_PHOTOS).map(|p| p + 1).max().unwrap_or(0)
    }
}

impl Layer {
    fn validate_into(&self, issues: &mut Vec<TemplateIssue>) {
        let mut bad = |property: &str, message: &str| issues.push(issue(format!("layers.{}.{property}", self.id), message));
        if self.name.chars().count() > MAX_LAYER_NAME_CHARS {
            bad("name", "too long");
        }
        for (property, v) in [("x", self.x), ("y", self.y)] {
            if !(-MAX_EXTENT..=MAX_EXTENT).contains(&v) {
                bad(property, "out of range");
            }
        }
        for (property, v) in [("w", self.w), ("h", self.h)] {
            if !(v > 0.0 && v <= MAX_EXTENT) {
                bad(property, "must be positive");
            }
        }
        if !(-180.0..=180.0).contains(&self.rotation) {
            bad("rotation", "must be between -180 and 180");
        }
        if !(0.0..=1.0).contains(&self.opacity) {
            bad("opacity", "must be between 0 and 1");
        }
        let is_color = |c: &str| parse_hex_color(c).is_some();
        match &self.kind {
            LayerKind::Background { color } => {
                if !is_color(color) {
                    bad("color", "must be #rrggbb");
                }
            }
            LayerKind::Photo { photo, radius } => {
                if *photo >= MAX_PHOTOS {
                    bad("photo", "must be between 0 and 7");
                }
                if !(0.0..=MAX_EXTENT).contains(radius) {
                    bad("radius", "must not be negative");
                }
            }
            LayerKind::Design => {}
            LayerKind::Image { asset_id } => {
                if asset_id.is_empty() {
                    bad("assetId", "is required");
                }
            }
            LayerKind::Text { text, font_size, color, .. } => {
                if text.chars().count() > MAX_LAYER_TEXT_CHARS {
                    bad("text", "too long");
                }
                if !(1.0..=MAX_FONT_SIZE).contains(font_size) {
                    bad("fontSize", "must be between 1 and 1000");
                }
                if !is_color(color) {
                    bad("color", "must be #rrggbb");
                }
            }
        }
    }
}

fn layer(id: String, name: String, (x, y, w, h): (f64, f64, f64, f64), kind: LayerKind) -> Layer {
    Layer { id, name, x, y, w, h, rotation: 0.0, opacity: 1.0, visible: true, locked: false, kind }
}

/// White background, the photo slots of the left strip of the 10X15-1 layout, and the event design on top.
pub fn default_template() -> TemplateDoc {
    let full = (0.0, 0.0, f64::from(STRIP_WIDTH), f64::from(STRIP_HEIGHT));
    let mut background = layer("background".into(), "Background".into(), full, LayerKind::Background { color: "#ffffff".into() });
    background.locked = true;
    let slots = builtin_layouts().into_iter().find(|l| l.id == DEFAULT_LAYOUT_ID).map(|l| l.slots).unwrap_or_default();
    let photos = slots.iter().filter(|s| s.x < STRIP_WIDTH as i32).map(|s| {
        let n = s.photo + 1;
        let rect = (f64::from(s.x), f64::from(s.y), f64::from(s.w), f64::from(s.h));
        layer(format!("photo-{n}"), format!("Photo {n}"), rect, LayerKind::Photo { photo: s.photo as u32, radius: 0.0 })
    });
    let mut layers = vec![background];
    layers.extend(photos);
    layers.push(layer("design".into(), "Design".into(), full, LayerKind::Design));
    TemplateDoc { version: TEMPLATE_VERSION, width: STRIP_WIDTH, height: STRIP_HEIGHT, duplicate_2up: true, layers }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../../../fixtures/template-contract.json")).unwrap()
    }

    /// JSON keeps `45` and `45.0` apart; the contract does not.
    fn floats(v: &Value) -> Value {
        match v {
            Value::Number(n) => json!(n.as_f64()),
            Value::Array(a) => a.iter().map(floats).collect(),
            Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), floats(v))).collect()),
            other => other.clone(),
        }
    }

    fn apply(case: &Value) -> Value {
        let mut doc = fixture()["default"].clone();
        if let Some(patch) = case["doc"].as_object() {
            doc.as_object_mut().unwrap().extend(patch.clone());
        }
        let layers = doc["layers"].as_array_mut().unwrap();
        if let Some(patch) = case["layer"].as_object() {
            let target = layers.iter_mut().find(|l| l["id"] == patch["id"]).unwrap();
            target.as_object_mut().unwrap().extend(patch.clone());
        }
        if let Some(ids) = case["remove"].as_array() {
            layers.retain(|l| !ids.contains(&l["id"]));
        }
        layers.extend(case["add"].as_array().cloned().unwrap_or_default());
        doc
    }

    #[test]
    fn the_default_template_matches_the_shared_fixture() {
        let doc = default_template();
        assert_eq!(doc.validate(), Ok(()));
        assert_eq!(doc.photo_count(), 3);
        assert_eq!(floats(&serde_json::to_value(&doc).unwrap()), floats(&fixture()["default"]));
    }

    #[test]
    fn accepts_and_roundtrips_every_valid_fixture() {
        for v in fixture()["valid"].as_array().unwrap() {
            let doc = TemplateDoc::from_value(v.clone()).unwrap();
            assert_eq!(floats(&serde_json::to_value(&doc).unwrap()), floats(v));
        }
    }

    #[test]
    fn reports_the_fields_of_every_invalid_fixture() {
        for case in fixture()["invalid"].as_array().unwrap() {
            let fields: Vec<String> = TemplateDoc::from_value(apply(case)).err().unwrap_or_default().into_iter().map(|i| i.field).collect();
            assert_eq!(json!(fields), case["fields"], "{}", case["name"]);
        }
    }

    #[test]
    fn non_finite_numbers_are_rejected() {
        let mut doc = default_template();
        doc.layers[1].x = f64::NAN;
        doc.layers[1].w = f64::INFINITY;
        let fields: Vec<String> = doc.validate().unwrap_err().into_iter().map(|i| i.field).collect();
        assert_eq!(fields, ["layers.photo-1.x", "layers.photo-1.w"]);
    }
}
