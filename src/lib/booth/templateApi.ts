/** Thin typed wrappers over the print template commands (`src-tauri/src/commands/template.rs`). */
import { invoke } from "@tauri-apps/api/core";
import type { TemplateDoc } from "./template";

export interface EventTemplate {
  /** The saved document, or the default one. */
  doc: TemplateDoc;
  saved: boolean;
}

export interface TemplateAsset {
  assetId: string;
  width: number;
  height: number;
}

export const getEventTemplate = (eventId: number) => invoke<EventTemplate>("get_event_template", { eventId });

export const saveEventTemplate = (eventId: number, doc: TemplateDoc) => invoke<TemplateDoc>("save_event_template", { eventId, doc });

export const resetEventTemplate = (eventId: number) => invoke<void>("reset_event_template", { eventId });

/** PNG or JPEG, up to 20 MB and 40 megapixels. `name` is only a label. */
export const importTemplateImage = (eventId: number, name: string, bytes: Uint8Array) =>
  // Raw body: JSON args would send a 20 MB image as an array of numbers. Headers are ASCII, so the name is encoded.
  invoke<TemplateAsset>("import_template_image", bytes, {
    headers: { "x-event-id": String(eventId), "x-file-name": encodeURIComponent(name) },
  });

/** Data URL of an imported image. */
export const getTemplateAsset = (assetId: string) => invoke<string>("get_template_asset", { assetId });

/** JPEG of the whole sheet with placeholder photos, exactly as the compositor prints it. */
export async function renderEventTemplatePreview(eventId: number, doc: TemplateDoc): Promise<Blob> {
  const data = await invoke<ArrayBuffer | number[]>("render_event_template_preview", { eventId, doc });
  return new Blob([new Uint8Array(data)], { type: "image/jpeg" });
}

/** Data URL of the event design as one strip shows it. */
export const getEventOverlay = (eventId: number) => invoke<string | null>("get_event_overlay", { eventId });

/** Photos a session must offer: the saved template's count, else the layout's. */
export const effectivePhotoCount = (eventId: number | null, layoutId: string) =>
  invoke<number>("effective_photo_count", { eventId, layoutId });
