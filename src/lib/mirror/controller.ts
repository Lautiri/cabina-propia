/** Imperative shell for the mirror reducer: one timer, async work, sounds. Results come back as events. */
import type { PrintOutcome } from "../booth/controller";
import type { MirrorEffect, MirrorEvent } from "./machine";
import type { SoundCue } from "./script";
import type { ClipKind, ClipPhase, ClipResult } from "../media/clip";
import type { SessionVideoRecorder } from "../media/sessionVideo";

export interface MirrorDeps {
  now(): number;
  /** Takes one photo for that machine session and resolves to its capture id. */
  capture(session: number): Promise<number>;
  compose(captureIds: number[]): Promise<number>;
  print(compositionId: number, copies: number): Promise<PrintOutcome>;
  playSound(cue: SoundCue): void;
  recordClip?(
    kind: ClipKind,
    seconds: number,
    onProgress: (phase: ClipPhase, percent: number) => void,
    onQueued: (jobId: number) => void,
    session: number,
  ): Promise<ClipResult>;
  cancelClip?(jobId: number): Promise<unknown>;
  sessionVideo?: SessionVideoRecorder;
}

export function createMirrorRunner(deps: MirrorDeps, send: (event: MirrorEvent) => void) {
  let timer: ReturnType<typeof setTimeout> | null = null;
  let disposed = false;
  let activeClip: number | null = null;

  const emit = (event: MirrorEvent) => {
    if (!disposed) send(event);
  };
  const clearTimer = () => {
    if (timer) clearTimeout(timer);
    timer = null;
  };

  function run(effects: MirrorEffect[]) {
    for (const fx of effects) {
      switch (fx.type) {
        case "clearTimer":
          clearTimer();
          // Whoever was being recorded is gone (reset, error): stop the job instead of encoding for nobody.
          if (activeClip !== null) {
            void deps.cancelClip?.(activeClip)?.catch(() => undefined);
            activeClip = null;
          }
          break;
        case "setTimer":
          clearTimer();
          timer = setTimeout(() => {
            timer = null;
            emit({ type: "timer", id: fx.id, now: deps.now() });
          }, fx.ms);
          break;
        case "startSessionVideo":
          deps.sessionVideo?.start(fx.session);
          break;
        case "finishSessionVideo":
          deps.sessionVideo?.finish();
          break;
        case "acceptSessionVideo":
          deps.sessionVideo?.accept();
          break;
        case "cancelSessionVideo":
          deps.sessionVideo?.cancel();
          break;
        case "sound":
          deps.playSound(fx.cue);
          break;
        case "capture":
          deps.capture(fx.session).then(
            (captureId) => emit({ type: "captureDone", session: fx.session, captureId, now: deps.now() }),
            () => emit({ type: "captureFailed", session: fx.session, now: deps.now() }),
          );
          break;
        case "recordClip": {
          if (!deps.recordClip) {
            emit({ type: "clipFailed", session: fx.session, now: deps.now() });
            break;
          }
          deps
            .recordClip(
              fx.kind,
              fx.seconds,
              (phase, percent) => emit({ type: "clipProgress", session: fx.session, phase, percent, now: deps.now() }),
              (jobId) => (activeClip = jobId),
              fx.session,
            )
            .then(
              (clip) => {
                activeClip = null;
                emit({ type: "clipDone", session: fx.session, clip, now: deps.now() });
              },
              () => {
                activeClip = null;
                emit({ type: "clipFailed", session: fx.session, now: deps.now() });
              },
            );
          break;
        }
        case "compose":
          deps.compose(fx.captureIds).then(
            (compositionId) => emit({ type: "composeDone", session: fx.session, compositionId, now: deps.now() }),
            () => emit({ type: "composeFailed", session: fx.session, now: deps.now() }),
          );
          break;
        case "print":
          deps.print(fx.compositionId, fx.copies).then(
            (outcome) =>
              emit(
                outcome.ok
                  ? { type: "printResult", session: fx.session, ok: true, now: deps.now() }
                  : { type: "printResult", session: fx.session, ok: false, reason: outcome.reason, now: deps.now() },
              ),
            () => emit({ type: "printResult", session: fx.session, ok: false, reason: "other", now: deps.now() }),
          );
          break;
      }
    }
  }

  return {
    run,
    dispose() {
      disposed = true;
      clearTimer();
      deps.sessionVideo?.dispose();
    },
  };
}
