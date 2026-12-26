/**
 * Clip experiences (video, GIF, boomerang) on the frontend: shared types, the mapping from a finished media
 * job to what the guest screens need, and a tracker that turns pushed worker events into one awaited result.
 * Pure: the Tauri calls live in api.ts.
 */

export type Experience = "strip" | "video" | "gif" | "boomerang";
export type ClipKind = "video" | "gif" | "boomerang";
export type ClipPhase = "recording" | "processing";

export const EXPERIENCES: Experience[] = ["strip", "video", "gif", "boomerang"];
export const MIN_VIDEO_SECONDS = 3;
export const MAX_VIDEO_SECONDS = 30;

export const isExperience = (v: unknown): v is Experience => typeof v === "string" && (EXPERIENCES as string[]).includes(v);

/** The clip kind an experience records, or null for the photo strip. */
export const clipKindOf = (e: Experience): ClipKind | null => (e === "strip" ? null : e);

export type MediaJobState = "queued" | "encoding" | "done" | "failed" | "cancelled";

export interface MediaOutputDto {
  id: number;
  /** `video` or `gif`. */
  kind: "video" | "gif";
  path: string;
  mime: string;
  width: number;
  height: number;
  size: number;
  durationMs: number;
  uploadId: number | null;
}

export interface MediaJobDto {
  id: number;
  eventId: number | null;
  sessionId: number | null;
  /** `session` is the video recorded between photos; it is started by its own command, never by `runClip`. */
  kind: ClipKind | "session";
  state: MediaJobState;
  phase: ClipPhase | null;
  progress: number;
  lastError: string | null;
  encodeMs: number | null;
  outputs: MediaOutputDto[];
}

export type MediaEvent =
  | { type: "job"; job: MediaJobDto }
  | { type: "progress"; jobId: number; phase: ClipPhase; percent: number };

/** What the guest screens need to play the clip and show its QR. */
export interface ClipResult {
  jobId: number;
  mediaId: number;
  kind: "video" | "gif";
  width: number;
  height: number;
  /** Upload whose share link the QR points to; null when nothing is uploaded for this event. */
  uploadId: number | null;
}

/** The clip a guest sees: the first output (the MP4 of a boomerang, the only file of the others). */
export function resultFromJob(job: MediaJobDto): ClipResult | null {
  const out = job.outputs[0];
  if (job.state !== "done" || !out) return null;
  return { jobId: job.id, mediaId: out.id, kind: out.kind, width: out.width, height: out.height, uploadId: out.uploadId };
}

export type ProgressFn = (phase: ClipPhase, percent: number) => void;

/**
 * Worker events can arrive before the command that created the job has returned its id, so every event is
 * remembered per job and replayed when somebody starts tracking that id.
 */
export function createJobTracker() {
  const seen = new Map<number, MediaJobDto>();
  const lastProgress = new Map<number, { phase: ClipPhase; percent: number }>();
  const waiters = new Map<number, { onProgress?: ProgressFn; settle: (job: MediaJobDto) => void }>();

  function terminal(job: MediaJobDto) {
    return job.state === "done" || job.state === "failed" || job.state === "cancelled";
  }

  return {
    feed(e: MediaEvent) {
      if (e.type === "progress") {
        lastProgress.set(e.jobId, { phase: e.phase, percent: e.percent });
        waiters.get(e.jobId)?.onProgress?.(e.phase, e.percent);
        return;
      }
      seen.set(e.job.id, e.job);
      const w = waiters.get(e.job.id);
      if (w && terminal(e.job)) {
        waiters.delete(e.job.id);
        w.settle(e.job);
      }
    },
    /** Resolves with the job once it is done, failed or cancelled. */
    track(jobId: number, onProgress?: ProgressFn): Promise<MediaJobDto> {
      return new Promise((resolve) => {
        const known = seen.get(jobId);
        const p = lastProgress.get(jobId);
        if (p) onProgress?.(p.phase, p.percent);
        if (known && terminal(known)) return resolve(known);
        waiters.set(jobId, { onProgress, settle: resolve });
      });
    },
    /** Settles a tracked job from a direct read (used when a push may have been missed). */
    settle(job: MediaJobDto) {
      this.feed({ type: "job", job });
    },
    forget(jobId: number) {
      seen.delete(jobId);
      lastProgress.delete(jobId);
      waiters.delete(jobId);
    },
  };
}

/** Media settings mirror `src-tauri/src/media/settings.rs`. */
export interface MediaSettings {
  ffmpegPath: string;
  preset: string;
  crf: number;
  videoFps: number;
  maxHeight: number;
  slowMotion: number;
  overlayPath: string;
  audioDevice: string;
  gifFps: number;
  gifWidth: number;
  gifSeconds: number;
  gifLoop: number;
  gifMaxMb: number;
  boomerangFrames: number;
  boomerangFps: number;
  boomerangWidth: number;
  boomerangAlsoGif: boolean;
  highQuality: boolean;
  minFreeMb: number;
  retentionDays: number;
  encodeTimeoutSeconds: number;
}

export const DEFAULT_MEDIA_SETTINGS: MediaSettings = {
  ffmpegPath: "",
  preset: "veryfast",
  crf: 23,
  videoFps: 30,
  maxHeight: 1080,
  slowMotion: 1,
  overlayPath: "",
  audioDevice: "",
  gifFps: 10,
  gifWidth: 480,
  gifSeconds: 3,
  gifLoop: 0,
  gifMaxMb: 8,
  boomerangFrames: 16,
  boomerangFps: 12,
  boomerangWidth: 720,
  boomerangAlsoGif: false,
  highQuality: false,
  minFreeMb: 1024,
  retentionDays: 0,
  encodeTimeoutSeconds: 120,
};

export const X264_PRESETS = ["ultrafast", "superfast", "veryfast", "faster", "fast", "medium", "slow", "slower", "veryslow"];

export interface MediaDiagnostics {
  found: boolean;
  path: string | null;
  source: "setting" | "bundled" | "path" | null;
  version: { major: number; minor: number; raw: string } | null;
  hasLibx264: boolean;
  ok: boolean;
  error: string | null;
  videoDevices: string[];
  audioDevices: string[];
}

/** Stored (possibly partial) settings -> complete settings; unknown or mistyped fields fall back to defaults. */
export function parseMediaSettings(stored: unknown): MediaSettings {
  const o = (typeof stored === "object" && stored !== null ? stored : {}) as Record<string, unknown>;
  const out: Record<string, unknown> = { ...DEFAULT_MEDIA_SETTINGS };
  for (const [k, d] of Object.entries(DEFAULT_MEDIA_SETTINGS)) {
    if (typeof o[k] === typeof d && (typeof d !== "number" || Number.isFinite(o[k] as number))) out[k] = o[k];
  }
  return out as unknown as MediaSettings;
}

/** Field -> problem, for the ranges the operator can break. Rust validates again on save. */
export function validateMediaSettings(s: MediaSettings): Partial<Record<keyof MediaSettings, string>> {
  const errors: Partial<Record<keyof MediaSettings, string>> = {};
  const range = (k: keyof MediaSettings, min: number, max: number, integer = true) => {
    const v = s[k] as number;
    if (!Number.isFinite(v) || (integer && !Number.isInteger(v)) || v < min || v > max) errors[k] = `${min}-${max}`;
  };
  if (!X264_PRESETS.includes(s.preset)) errors.preset = X264_PRESETS.join(", ");
  range("crf", 10, 40);
  range("videoFps", 10, 60);
  range("maxHeight", 240, 2160);
  range("slowMotion", 1, 4, false);
  range("gifFps", 2, 30);
  range("gifWidth", 160, 1280);
  range("gifSeconds", 1, 10);
  range("gifLoop", -1, 100);
  range("gifMaxMb", 1, 50);
  range("boomerangFrames", 3, 40);
  range("boomerangFps", 2, 30);
  range("boomerangWidth", 160, 1920);
  range("minFreeMb", 0, 1_000_000);
  range("retentionDays", 0, 3650);
  range("encodeTimeoutSeconds", 10, 3600);
  return errors;
}
