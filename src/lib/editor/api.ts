/** Tauri calls of the design editor (template commands). */
import { invoke } from "@tauri-apps/api/core";
import type { TemplateDoc } from "../booth/template";

export interface StoredTemplate {
  doc: TemplateDoc;
  /** False while the event still prints the default layout. */
  saved: boolean;
}

export interface ImportedImage {
  assetId: string;
  width: number;
  height: number;
}

export const getTemplate = (eventId: number) => invoke<StoredTemplate>("get_event_template", { eventId });
export const saveTemplate = (eventId: number, doc: TemplateDoc) => invoke<TemplateDoc>("save_event_template", { eventId, doc });
export const resetTemplate = (eventId: number) => invoke<void>("reset_event_template", { eventId });
export const importImage = (eventId: number, name: string, bytes: Uint8Array) =>
  invoke<ImportedImage>("import_template_image", { eventId, name, bytes });
export const getTemplateAsset = (assetId: string) => invoke<string>("get_template_asset", { assetId });
export const getOverlay = (eventId: number) => invoke<string | null>("get_event_overlay", { eventId });

/** The strip exactly as the compositor prints it. */
export async function renderPreview(eventId: number, doc: TemplateDoc): Promise<Blob> {
  const data = await invoke<ArrayBuffer | number[]>("render_event_template_preview", { eventId, doc });
  return new Blob([new Uint8Array(data)], { type: "image/jpeg" });
}
