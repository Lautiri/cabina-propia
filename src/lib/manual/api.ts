/** Tauri calls of the operator console (types mirror `src-tauri/src/manual` and `commands/manual.rs`). */
import { invoke } from "@tauri-apps/api/core";
import type { ShareStatusDto } from "../booth/shareQr";
import type { Cursor, GalleryItem } from "./gallery";
import type { GalleryFilterDto } from "./filters";

export type { GalleryItem, Cursor };

export interface Page {
  items: GalleryItem[];
  next: Cursor | null;
}

export interface ShootRequest {
  layoutId: string;
  shots: number;
  intervalMs: number;
  deviceId?: string;
  printCopies: number;
  printer?: string;
  grading?: { brightness: number; contrast: number; saturation: number; grayscale: boolean };
}

export type ShootPrint =
  | { status: "skipped" }
  | { status: "queued"; jobId: number }
  | { status: "limitReached" }
  | { status: "failed"; message: string };

export interface ShootResult {
  sessionId: number;
  compositionId: number;
  captureIds: number[];
  print: ShootPrint;
}

export interface Breach {
  limit: number;
  used: number;
}

export type ReprintResult = { status: "queued"; overridden: Breach | null } | { status: "needsConfirm"; limit: number; used: number };

export interface BulkReprint {
  queued: number;
  overridden: number;
  needsConfirm: number[];
  failed: number[];
}

export interface Grading {
  brightness: number;
  contrast: number;
  saturation: number;
  grayscale: boolean;
}

export interface RecomposeEdit {
  layoutId?: string;
  swaps?: { slot: number; captureId: number }[];
  grading?: Grading;
  grayscale?: boolean;
}

export interface CaptureRef {
  id: number;
  path: string;
  createdAt: string;
}

export interface VersionInfo {
  id: number;
  version: number;
  layoutId: string;
  previewPath: string;
  createdAt: string;
  isHead: boolean;
}

export interface HardDeleted {
  removed: number;
  uploadsCancelled: number;
  printsCancelled: number;
}

export interface ExportReport {
  dir: string;
  copied: number;
  skipped: number[];
}

export interface ActionRow {
  id: number;
  at: number;
  eventId: number | null;
  action: string;
  targetIds: number[];
  params: unknown;
}

/** Soft-delete undo window; mirrors `DEFAULT_UNDO_WINDOW_MS` in Rust. */
export const UNDO_WINDOW_MS = 10_000;

export const listGallery = (filter: GalleryFilterDto, cursor: Cursor | null, limit: number) =>
  invoke<Page>("manual_list_gallery", { filter, cursor, limit });
export const getThumb = async (path: string): Promise<Blob> => new Blob([await invoke<ArrayBuffer>("manual_get_thumb", { path })], { type: "image/jpeg" });
export const manualShoot = (request: ShootRequest) => invoke<ShootResult>("manual_shoot", { request });
export const reprint = (compositionId: number, copies: number, printer: string | undefined, overrideConfirmed: boolean) =>
  invoke<ReprintResult>("manual_reprint", { compositionId, copies, printer, overrideConfirmed });
export const bulkReprint = (ids: number[], copies: number, printer: string | undefined, overrideConfirmed: boolean) =>
  invoke<BulkReprint>("manual_bulk_reprint", { ids, copies, printer, overrideConfirmed });
export const recompose = (id: number, edit: RecomposeEdit) => invoke<{ id: number }>("manual_recompose", { id, edit });
export const listVersions = (id: number) => invoke<VersionInfo[]>("manual_versions", { id });
export const listAlternatives = (id: number) => invoke<CaptureRef[]>("manual_alternatives", { id });
export const retakeCapture = (compositionId: number, deviceId?: string) => invoke<CaptureRef>("manual_retake_capture", { compositionId, deviceId });
export const softDelete = (ids: number[]) => invoke<number>("manual_delete_soft", { ids });
export const undoDelete = (ids: number[]) => invoke<number>("manual_undo_delete", { ids });
export const restore = (ids: number[]) => invoke<number>("manual_restore", { ids });
export const hardDelete = (ids: number[]) => invoke<HardDeleted>("manual_delete_hard", { ids });
export const setFavorite = (ids: number[], favorite: boolean) => invoke<number>("manual_set_favorite", { ids, favorite });
export const showQr = (compositionId: number) => invoke<ShareStatusDto | null>("manual_show_qr", { compositionId });
export const bulkReupload = (ids: number[]) => invoke<number>("manual_bulk_reupload", { ids });
export const exportSelection = (ids: number[]) => invoke<ExportReport>("manual_export_selection", { ids });
export const listActions = (eventId: number | null, beforeId: number | null, limit: number) =>
  invoke<ActionRow[]>("manual_list_actions", { eventId, beforeId, limit });
