import { invoke } from "@tauri-apps/api/core";

export interface TextItem {
  slot: string;
  text: string;
}

export interface Grading {
  brightness?: number;
  contrast?: number;
  saturation?: number;
  grayscale?: boolean;
}

export interface ComposeRequest {
  layoutId: string;
  /** Capture ids in photo-index order. */
  captureIds: number[];
  overlayPath?: string;
  texts?: TextItem[];
  options?: { grading?: Grading; duplicate_2up?: boolean };
  eventId?: number;
}

export interface CompositionRecord {
  id: number;
  layout_id: string;
  path: string;
  preview_path: string;
  width: number;
  height: number;
  /** Preview JPEG bytes (serialized as a number array). */
  preview: number[];
}

export interface LayoutInfo {
  id: string;
  name: string;
  width: number;
  height: number;
  photo_count: number;
}

export const listLayouts = () => invoke<LayoutInfo[]>("list_layouts");

export const composeStrip = (request: ComposeRequest) => invoke<CompositionRecord>("compose_strip", { request });

export const previewUrl = (record: Pick<CompositionRecord, "preview">) =>
  URL.createObjectURL(new Blob([new Uint8Array(record.preview)], { type: "image/jpeg" }));

export interface CompositionSummary {
  id: number;
  layout_id: string;
  path: string;
  width: number;
  height: number;
}

/** Newest first. */
export const listRecentCompositions = (limit: number) =>
  invoke<CompositionSummary[]>("list_recent_compositions", { limit });
