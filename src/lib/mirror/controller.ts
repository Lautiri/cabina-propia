/** Imperative shell for the mirror reducer: one timer, async work, sounds. Results come back as events. */
import type { PrintOutcome } from "../booth/controller";
import type { MirrorEffect, MirrorEvent } from "./machine";
import type { SoundCue } from "./script";

export interface MirrorDeps {
  now(): number;
  capture(): Promise<number>;
  compose(captureIds: number[]): Promise<number>;
  print(compositionId: number, copies: number): Promise<PrintOutcome>;
  playSound(cue: SoundCue): void;
}

export function createMirrorRunner(deps: MirrorDeps, send: (event: MirrorEvent) => void) {
  let timer: ReturnType<typeof setTimeout> | null = null;
  let disposed = false;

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
          break;
        case "setTimer":
          clearTimer();
          timer = setTimeout(() => {
            timer = null;
            emit({ type: "timer", id: fx.id, now: deps.now() });
          }, fx.ms);
          break;
        case "sound":
          deps.playSound(fx.cue);
          break;
        case "capture":
          deps.capture().then(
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
    },
  };
}
