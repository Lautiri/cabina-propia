//! Print template commands. Thin: everything runs on a blocking worker (decoding, rendering, files).

use image::{Rgb, RgbImage};
use tauri::ipc::Response;
use tauri::State;

use super::CommandError;
use crate::compositor::grading::Grading;
use crate::compositor::render::{encode_sized, Photo};
use crate::compositor::template::{TemplateDoc, TemplateFont};
use crate::compositor::template_store::{AssetInfo, EventTemplate, TemplateError};
use crate::compositor::text;
use crate::state::AppState;

impl From<TemplateError> for CommandError {
    fn from(e: TemplateError) -> Self {
        Self(e.to_string())
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, CommandError> + Send + 'static) -> Result<T, CommandError> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| CommandError(e.to_string()))?
}

const PLACEHOLDER_COLORS: [[u8; 3]; 4] = [[255, 184, 0], [226, 51, 51], [22, 36, 28], [91, 98, 94]];

/// Numbered stand-ins so the preview shows which box gets which photo.
fn placeholder_photos(count: u32) -> Vec<Photo> {
    (0..count)
        .map(|i| {
            let mut img = RgbImage::from_pixel(600, 450, Rgb(PLACEHOLDER_COLORS[i as usize % PLACEHOLDER_COLORS.len()]));
            if let Some(label) = text::template_line(&(i + 1).to_string(), TemplateFont::Anton, 240.0, [255, 255, 255], (600, 450)) {
                for (dst, src) in img.pixels_mut().zip(label.pixels()) {
                    let a = u32::from(src[3]);
                    for c in 0..3 {
                        dst[c] = ((u32::from(src[c]) * a + u32::from(dst[c]) * (255 - a) + 127) / 255) as u8;
                    }
                }
            }
            Photo::new(img)
        })
        .collect()
}

#[tauri::command]
pub async fn get_event_template(state: State<'_, AppState>, event_id: i64) -> Result<EventTemplate, CommandError> {
    let store = state.templates.clone();
    blocking(move || Ok(store.get(event_id)?)).await
}

/// `doc` arrives untrusted: it is parsed and validated here.
#[tauri::command]
pub async fn save_event_template(state: State<'_, AppState>, event_id: i64, doc: serde_json::Value) -> Result<TemplateDoc, CommandError> {
    let store = state.templates.clone();
    blocking(move || Ok(store.save(event_id, &parse(doc)?)?)).await
}

fn parse(doc: serde_json::Value) -> Result<TemplateDoc, TemplateError> {
    TemplateDoc::from_value(doc).map_err(TemplateError::Invalid)
}

#[tauri::command]
pub async fn reset_event_template(state: State<'_, AppState>, event_id: i64) -> Result<(), CommandError> {
    let store = state.templates.clone();
    blocking(move || Ok(store.reset(event_id)?)).await
}

#[tauri::command]
pub async fn import_template_image(state: State<'_, AppState>, event_id: i64, name: String, bytes: Vec<u8>) -> Result<AssetInfo, CommandError> {
    let store = state.templates.clone();
    blocking(move || Ok(store.import_image(event_id, &name, &bytes)?)).await
}

#[tauri::command]
pub async fn get_template_asset(state: State<'_, AppState>, asset_id: String) -> Result<String, CommandError> {
    let store = state.templates.clone();
    blocking(move || Ok(store.asset_data_url(&asset_id)?)).await
}

/// The editor shows the preview large.
const PREVIEW_EDGE: u32 = 1200;

/// JPEG of the whole sheet (longest edge 1200 px) with placeholder photos, rendered by the print path.
#[tauri::command]
pub async fn render_event_template_preview(state: State<'_, AppState>, event_id: i64, doc: serde_json::Value) -> Result<Response, CommandError> {
    let store = state.templates.clone();
    blocking(move || {
        let doc = parse(doc)?;
        let sheet = store.render(event_id, &doc, &placeholder_photos(doc.photo_count()), &Grading::default(), None)?;
        let rendered = encode_sized(&sheet, PREVIEW_EDGE).map_err(TemplateError::Compose)?;
        Ok(Response::new(rendered.preview_jpeg))
    })
    .await
}

#[tauri::command]
pub async fn get_event_overlay(state: State<'_, AppState>, event_id: i64) -> Result<Option<String>, CommandError> {
    let store = state.templates.clone();
    blocking(move || Ok(store.overlay_data_url(event_id)?)).await
}

/// Photos a session of this event must offer: the saved template's count, else the layout's.
#[tauri::command]
pub async fn effective_photo_count(state: State<'_, AppState>, event_id: Option<i64>, layout_id: String) -> Result<usize, CommandError> {
    let svc = state.compositions.clone();
    blocking(move || svc.photo_count(event_id, &layout_id).map_err(|e| CommandError(e.to_string()))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_placeholders_are_distinct_and_numbered() {
        let photos = placeholder_photos(3);
        assert_eq!(photos.len(), 3);
        assert_ne!(photos[0].image.get_pixel(5, 5), photos[1].image.get_pixel(5, 5));
        assert!(photos[0].image.pixels().any(|p| p.0 == [255, 255, 255]), "number drawn");
    }
}
