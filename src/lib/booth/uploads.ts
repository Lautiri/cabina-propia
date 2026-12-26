/** Drive upload queue on the frontend: types (mirror `src-tauri/src/uploads/queue.rs`), a pure list reducer and Tauri calls. */
import { Channel, invoke } from "@tauri-apps/api/core";
import type { TKey } from "./i18n";
import type { ShareStatusDto, UploadStatusState } from "./shareQr";

export type UploadState = UploadStatusState;

export interface UploadJob {
  id: number;
  eventId: number | null;
  compositionId: number | null;
  kind: string;
  fileName: string;
  size: number;
  bytesSent: number;
  state: UploadState;
  attempts: number;
  lastError: string | null;
  /** Unix ms; set while the job waits out a backoff. */
  nextAttemptAt: number | null;
  shareUrl: string | null;
  enqueuedAt: number;
}

export interface UploadCounts {
  pending: number;
  done: number;
  failed: number;
}

export type UploadEvent =
  | { type: "job"; job: UploadJob }
  | { type: "share"; compositionId: number; shareUrl: string; qrSvg: string; sessionShareUrl?: string | null }
  | { type: "online"; online: boolean }
  | { type: "counts"; counts: UploadCounts };

export interface UploadsView {
  jobs: UploadJob[];
  counts: UploadCounts;
  online: boolean;
}

export const emptyView: UploadsView = { jobs: [], counts: { pending: 0, done: 0, failed: 0 }, online: true };

export const MAX_VISIBLE_JOBS = 100;

/** Folds one pushed event into the operator's list (newest first, capped). */
export function applyUploadEvent(view: UploadsView, e: UploadEvent, limit = MAX_VISIBLE_JOBS): UploadsView {
  switch (e.type) {
    case "job": {
      const rest = view.jobs.filter((j) => j.id !== e.job.id);
      const jobs = [e.job, ...rest].sort((a, b) => b.id - a.id).slice(0, limit);
      return { ...view, jobs };
    }
    case "counts":
      return { ...view, counts: e.counts };
    case "online":
      return { ...view, online: e.online };
    case "share":
      return view;
  }
}

export function progressPct(job: UploadJob): number {
  if (job.state === "done") return 100;
  if (job.size <= 0) return 0;
  return Math.min(100, Math.floor((job.bytesSent / job.size) * 100));
}

export const canRetry = (job: UploadJob) => job.state === "failed" || job.state === "cancelled";
export const canCancel = (job: UploadJob) => job.state === "queued" || job.state === "uploading";

const STATE_KEYS: Record<UploadState, TKey> = {
  queued: "uploadStateQueued",
  uploading: "uploadStateUploading",
  completing: "uploadStateCompleting",
  done: "uploadStateDone",
  failed: "uploadStateFailed",
  cancelled: "uploadStateCancelled",
};
export const stateKey = (s: UploadState): TKey => STATE_KEYS[s];

// ---- Tauri ---------------------------------------------------------------------------------------

export const listUploads = (limit = MAX_VISIBLE_JOBS) => invoke<UploadJob[]>("list_uploads", { limit });
export const getUploadCounts = () => invoke<UploadCounts>("get_upload_counts");
export const cancelUpload = (id: number) => invoke<UploadJob>("cancel_upload", { id });
export const retryUpload = (id: number) => invoke<UploadJob>("retry_upload", { id });
export const retryUploadsNow = () => invoke<void>("retry_uploads_now");
export const getShareStatus = (compositionId: number) => invoke<ShareStatusDto | null>("get_share_status", { compositionId });

const handlers = new Set<(e: UploadEvent) => void>();
let subscribed = false;

/**
 * The backend keeps a single subscriber, so the app opens one channel and fans events out here.
 * Returns the unsubscribe function.
 */
export function subscribeUploads(handler: (e: UploadEvent) => void): () => void {
  handlers.add(handler);
  if (!subscribed) {
    subscribed = true;
    const channel = new Channel<UploadEvent>();
    channel.onmessage = (e) => handlers.forEach((h) => h(e));
    invoke("subscribe_upload_events", { onEvent: channel }).catch(() => {
      subscribed = false;
    });
  }
  return () => {
    handlers.delete(handler);
  };
}
