import { Channel, invoke } from "@tauri-apps/api/core";
import type { ShareStatusDto } from "../booth/shareQr";
import {
  createJobTracker,
  parseMediaSettings,
  resultFromJob,
  type ClipKind,
  type ClipResult,
  type MediaDiagnostics,
  type MediaEvent,
  type MediaJobDto,
  type MediaSettings,
  type ProgressFn,
} from "./clip";

export const loadMediaSettings = async (): Promise<MediaSettings> => parseMediaSettings(await invoke<unknown>("get_media_settings"));
export const saveMediaSettings = (settings: MediaSettings) => invoke<MediaSettings>("save_media_settings", { settings });
export const mediaDiagnostics = () => invoke<MediaDiagnostics>("media_diagnostics");
export const cancelMediaJob = (id: number) => invoke<MediaJobDto>("cancel_media_job", { id });
export const getMediaJob = (id: number) => invoke<MediaJobDto>("get_media_job", { id });
export const getMediaShare = (uploadId: number) => invoke<ShareStatusDto | null>("get_media_share", { uploadId });

/** Blob URL of a finished clip (raw bytes through IPC, no asset-protocol scope). Caller revokes it. */
export async function mediaBlobUrl(mediaId: number, kind: "video" | "gif"): Promise<string> {
  const bytes = await invoke<ArrayBuffer>("read_media_file", { mediaId });
  return URL.createObjectURL(new Blob([bytes], { type: kind === "gif" ? "image/gif" : "video/mp4" }));
}

const tracker = createJobTracker();
let subscribed: Promise<void> | null = null;

/** One channel for the app (the backend keeps a single subscriber); events fan out through the tracker. */
function ensureSubscribed(): Promise<void> {
  if (!subscribed) {
    const channel = new Channel<MediaEvent>();
    channel.onmessage = (e) => tracker.feed(e);
    subscribed = invoke<void>("subscribe_media_events", { onEvent: channel });
  }
  return subscribed;
}

export interface RunClipArgs {
  kind: ClipKind;
  seconds?: number;
  mirror?: boolean;
  sessionId?: number | null;
}

/** Resolves once an already queued job (e.g. the session video) is encoded; rejects when it fails. */
export async function waitMediaClip(jobId: number, onProgress: ProgressFn = () => undefined): Promise<ClipResult> {
  await ensureSubscribed();
  const waiting = tracker.track(jobId, onProgress);
  // A push that raced ahead of the subscription is recovered by one direct read.
  void getMediaJob(jobId).then((j) => tracker.settle(j), () => undefined);
  const done = await waiting;
  tracker.forget(jobId);
  const result = resultFromJob(done);
  if (!result) throw new Error(done.lastError ?? `clip ${done.state}`);
  return result;
}

/**
 * Queues a clip and resolves once it is encoded. Progress (recording, then processing) is pushed by the
 * worker. Rejects with the worker's message when the job fails or is cancelled.
 */
export async function runClip(args: RunClipArgs, onProgress: ProgressFn, onQueued?: (jobId: number) => void): Promise<ClipResult> {
  await ensureSubscribed();
  const job = await invoke<MediaJobDto>("start_media_job", {
    args: { kind: args.kind, seconds: args.seconds ?? null, mirror: args.mirror ?? false, sessionId: args.sessionId ?? null, eventId: null },
  });
  onQueued?.(job.id);
  return waitMediaClip(job.id, onProgress);
}
