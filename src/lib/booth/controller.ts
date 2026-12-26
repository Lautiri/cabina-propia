/**
 * Thin imperative shell around the pure reducer: runs the effects it emits
 * (timers and Tauri calls) and reports results back as events.
 */
import { limitCodeFromError } from "./events";
import type { BoothEvent, Effect, PrintWarning } from "./machine";
import type { PrinterStatus } from "../printing";
import type { ClipKind, ClipPhase, ClipResult } from "../media/clip";
import type { SessionVideoRecorder } from "../media/sessionVideo";

export type PrintOutcome = { ok: true } | { ok: false; reason: PrintWarning };

export interface ControllerDeps {
  now(): number;
  /** Takes one photo for that machine session and resolves to its capture id. */
  capture(session: number): Promise<number>;
  compose(captureIds: number[]): Promise<number>;
  print(compositionId: number, copies: number): Promise<PrintOutcome>;
  /** Records and encodes a clip; `onQueued` receives the job id so the runner can cancel it. */
  recordClip?(
    kind: ClipKind,
    seconds: number,
    onProgress: (phase: ClipPhase, percent: number) => void,
    onQueued: (jobId: number) => void,
    session: number,
  ): Promise<ClipResult>;
  /** Stops a clip job whose guest walked away. */
  cancelClip?(jobId: number): Promise<unknown>;
  sessionVideo?: SessionVideoRecorder;
}

/** The enqueue refusals that leave nothing to print; null for any other failure. */
export function printOutcomeFromError(e: unknown): PrintOutcome | null {
  if (limitCodeFromError(e) === "event_print_limit") return { ok: false, reason: "limit" };
  // `QueueError::NoPrinter` on the Rust side.
  const message = e instanceof Error ? e.message : String(e);
  return message.includes("no printer available") ? { ok: false, reason: "noPrinter" } : null;
}

/** The job is queued either way; this only decides which message the guest sees. */
export function printOutcomeFromStatus(status: PrinterStatus): PrintOutcome {
  if (status === "paperOut") return { ok: false, reason: "paperOut" };
  if (status === "offline" || status === "paperJam" || status === "doorOpen" || status === "error") {
    return { ok: false, reason: "other" };
  }
  return { ok: true };
}

export function createEffectRunner(deps: ControllerDeps, send: (event: BoothEvent) => void) {
  let lead: ReturnType<typeof setTimeout> | null = null;
  let ticker: ReturnType<typeof setInterval> | null = null;
  let disposed = false;
  let activeClip: number | null = null;

  const emit = (event: BoothEvent) => {
    if (!disposed) send(event);
  };
  const clearTimers = () => {
    if (lead) clearTimeout(lead);
    if (ticker) clearInterval(ticker);
    lead = ticker = null;
  };

  function run(effects: Effect[]) {
    for (const fx of effects) {
      switch (fx.type) {
        case "cancelTimers":
          clearTimers();
          // The guest left (reset, timeout, error): do not keep recording or encoding for nobody.
          if (activeClip !== null) {
            void deps.cancelClip?.(activeClip)?.catch(() => undefined);
            activeClip = null;
          }
          break;
        case "startCountdown":
          clearTimers();
          lead = setTimeout(() => {
            lead = null;
            ticker = setInterval(() => emit({ type: "countdownTick", now: deps.now() }), 1000);
          }, fx.leadMs);
          break;
        case "capture":
          clearTimers();
          deps.capture(fx.session).then(
            (captureId) => emit({ type: "captureDone", session: fx.session, captureId, now: deps.now() }),
            () => emit({ type: "captureFailed", session: fx.session, now: deps.now() }),
          );
          break;
        case "compose":
          deps.compose(fx.captureIds).then(
            (compositionId) => emit({ type: "composeDone", session: fx.session, compositionId, now: deps.now() }),
            () => emit({ type: "composeFailed", session: fx.session, now: deps.now() }),
          );
          break;
        case "recordClip": {
          clearTimers();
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
      clearTimers();
      deps.sessionVideo?.dispose();
    },
  };
}
