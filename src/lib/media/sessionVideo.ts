/**
 * Session video (what happens between photos). Recording and encoding live in Rust; this is the frontend
 * side: the commands plus a recorder that keeps at most one take alive. Nothing here ever blocks the guest
 * flow: every call is fire-and-forget and failures are only logged.
 */
import { invoke } from "@tauri-apps/api/core";
import { waitMediaClip } from "./api";
import { resultFromJob, type ClipResult, type MediaJobDto } from "./clip";

export type RecordingId = string | number;

export const startSessionVideo = (sessionId: number | null) => invoke<{ recordingId: RecordingId }>("start_session_video", { sessionId });
export const finishSessionVideo = (recordingId: RecordingId) => invoke<{ jobId: number }>("finish_session_video", { recordingId });
export const cancelSessionVideo = (recordingId: RecordingId) => invoke<void>("cancel_session_video", { recordingId });
/** The guest kept the take: without this the encoded file is never uploaded. */
export const releaseSessionVideo = (jobId: number) => invoke<MediaJobDto>("release_session_video", { jobId });

export interface SessionVideoDeps {
  /** Persisted id of a machine session, bound to that guest when asked; `null` when unknown. */
  sessionId(session: number): Promise<number | null>;
  start(sessionId: number | null): Promise<{ recordingId: RecordingId }>;
  finish(recordingId: RecordingId): Promise<{ jobId: number }>;
  cancel(recordingId: RecordingId): Promise<unknown>;
  cancelJob(jobId: number): Promise<unknown>;
  /** Lets the job's file be uploaded; resolves to the job, with its upload when already encoded. */
  release(jobId: number): Promise<MediaJobDto>;
  /** Resolves once the encode job produced its file. */
  waitClip(jobId: number): Promise<ClipResult>;
}

export interface SessionVideoReport {
  recording(session: number, on: boolean): void;
  ready(session: number, clip: ClipResult): void;
}

interface Take {
  session: number;
  recording: Promise<RecordingId | null>;
  finishing: boolean;
  dropped: boolean;
  accepted: boolean;
  jobId: number | null;
  uploadId: number | null;
}

export function createSessionVideoRecorder(
  deps: SessionVideoDeps,
  report: SessionVideoReport,
  log: (message: string, error: unknown) => void = (m, e) => console.warn(m, e),
) {
  let take: Take | null = null;
  const attempt = (what: string, p: Promise<unknown>) => void p.catch((e: unknown) => log(`session video: ${what} failed`, e));

  function drop(t: Take) {
    t.dropped = true;
    if (t.jobId !== null) attempt("cancel job", deps.cancelJob(t.jobId));
    else if (!t.finishing) attempt("cancel", t.recording.then((id) => (id === null ? undefined : deps.cancel(id))));
    // Otherwise the job is cancelled as soon as `finish` returns its id.
  }

  /** The encode result and the release can arrive in either order: a known upload is never lost. */
  function publish(t: Take, clip: ClipResult) {
    t.uploadId = clip.uploadId ?? t.uploadId;
    report.ready(t.session, { ...clip, uploadId: t.uploadId });
  }

  function release(t: Take) {
    if (t.jobId === null) return; // Released as soon as `finish` returns its id.
    attempt(
      "release",
      deps.release(t.jobId).then((job) => {
        const clip = resultFromJob(job);
        if (clip) publish(t, clip);
      }),
    );
  }

  function cancel() {
    // An accepted take belongs to its guest, whatever happens to the screen afterwards.
    if (take && !take.accepted) drop(take);
    take = null;
  }

  return {
    start(session: number) {
      // A finished take of another guest keeps encoding; only an unfinished one or a retake replaces it.
      if (take && !take.accepted && (!take.finishing || take.session === session)) drop(take);
      const t: Take = { session, finishing: false, dropped: false, accepted: false, jobId: null, uploadId: null, recording: Promise.resolve(null) };
      // Asked now, so the answer stays this guest's however late it arrives.
      t.recording = deps
        .sessionId(session)
        .catch(() => null)
        .then(async (id) => {
          // Cancelled or retaken meanwhile: nothing was started, so there is nothing to undo.
          if (t.dropped) return null;
          try {
            const { recordingId } = await deps.start(id);
            if (!t.dropped) report.recording(session, true);
            return recordingId;
          } catch (e) {
            log("session video: unavailable", e);
            return null;
          }
        });
      take = t;
    },
    finish() {
      const t = take;
      if (!t || t.finishing) return;
      t.finishing = true;
      attempt(
        "finish",
        t.recording.then(async (id) => {
          if (id === null) return;
          if (t.dropped) return void (await deps.cancel(id));
          try {
            const { jobId } = await deps.finish(id);
            t.jobId = jobId;
            if (t.dropped) return void (await deps.cancelJob(jobId));
            if (t.accepted) release(t);
            const clip = await deps.waitClip(jobId);
            if (!t.dropped) publish(t, clip);
          } catch (e) {
            if (t.dropped) return;
            report.recording(t.session, false);
            throw e;
          }
        }),
      );
    },
    /** The guest kept the current take. */
    accept() {
      if (!take || !take.finishing || take.accepted) return;
      take.accepted = true;
      release(take);
    },
    cancel,
    /** On unmount: stops a take that is still recording; a finished one is already on its way. */
    dispose() {
      if (take && !take.finishing) cancel();
      take = null;
    },
  };
}

export type SessionVideoRecorder = ReturnType<typeof createSessionVideoRecorder>;

/** The recorder wired to the Tauri commands; `cancelJob` is the media queue's cancel. */
export const tauriSessionVideo = (
  cancelJob: (jobId: number) => Promise<unknown>,
  sessionId: SessionVideoDeps["sessionId"],
  report: SessionVideoReport,
) =>
  createSessionVideoRecorder(
    { sessionId, start: startSessionVideo, finish: finishSessionVideo, cancel: cancelSessionVideo, cancelJob, release: releaseSessionVideo, waitClip: waitMediaClip },
    report,
  );
