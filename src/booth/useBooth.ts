import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { capturePhoto } from "../lib/camera";
import { composeStrip } from "../lib/compositor";
import { enqueuePrint, listPrinters, printerStatus } from "../lib/printing";
import { createEffectRunner, printOutcomeFromError, printOutcomeFromStatus, type ControllerDeps } from "../lib/booth/controller";
import { finishSession, limitCodeFromError, startSession, type LimitCode } from "../lib/booth/events";
import { buildMachineConfig, initialState, reduce, type BoothEvent, type BoothState } from "../lib/booth/machine";
import { cancelMediaJob, runClip } from "../lib/media/api";
import { tauriSessionVideo } from "../lib/media/sessionVideo";
import { createSessionTracker, deriveSessionEvents } from "../lib/booth/sessions";
import type { BoothSettings } from "../lib/booth/settings";

type DistributiveOmit<T, K extends PropertyKey> = T extends unknown ? Omit<T, K> : never;

/** Components send events without a timestamp; it is stamped here. */
export type Send = (event: DistributiveOmit<BoothEvent, "now"> & { now?: number }) => void;

/**
 * Connects the pure reducer to React: one state, effects run outside of render.
 * `onLimit` fires when an event limit (sessions, hard stop) refuses a session that was just started.
 */
export function useBooth(settings: BoothSettings, slots: number, deviceId: string | undefined, onLimit?: (code: LimitCode) => void) {
  const config = useMemo(() => buildMachineConfig(settings, slots), [settings, slots]);
  const [state, setState] = useState<BoothState>(() => initialState(config, Date.now()));
  const stateRef = useRef(state);
  const runnerRef = useRef<ReturnType<typeof createEffectRunner> | null>(null);
  const trackerRef = useRef<ReturnType<typeof createSessionTracker> | null>(null);
  // Latest values for the async deps, without recreating the runner.
  const live = useRef({ settings, deviceId, onLimit });
  live.current = { settings, deviceId, onLimit };

  const send = useCallback<Send>((event) => {
    const prev = stateRef.current;
    const [next, effects] = reduce(prev, { ...event, now: event.now ?? Date.now() } as BoothEvent);
    if (next !== prev) {
      stateRef.current = next;
      setState(next);
      trackerRef.current?.handle(deriveSessionEvents(prev, next));
    }
    runnerRef.current?.run(effects);
  }, []);

  useEffect(() => {
    const deps: ControllerDeps = {
      now: () => Date.now(),
      capture: async (session) => {
        const sessionId = await trackerRef.current?.sessionId(session);
        return (await capturePhoto({ deviceId: live.current.deviceId, sessionId })).id;
      },
      compose: async (captureIds) =>
        (await composeStrip({ layoutId: live.current.settings.layoutId, captureIds })).id,
      recordClip: async (kind, seconds, onProgress, onQueued, session) => {
        const sessionId = await trackerRef.current?.sessionId(session);
        return runClip({ kind, seconds, sessionId, mirror: live.current.settings.mirrorPreview }, onProgress, onQueued);
      },
      cancelClip: (jobId) => cancelMediaJob(jobId),
      sessionVideo: tauriSessionVideo(cancelMediaJob, async (session) => (await trackerRef.current?.sessionId(session)) ?? null, {
        recording: (session, on) => send({ type: "videoRecording", session, on }),
        ready: (session, clip) => send({ type: "videoReady", session, clip }),
      }),
      print: async (compositionId, copies) => {
        const printer = live.current.settings.printer ?? undefined;
        try {
          // Queued regardless: the queue holds the job until the printer recovers.
          await enqueuePrint({ compositionId, printer, copies });
        } catch (e) {
          const refused = printOutcomeFromError(e);
          if (refused) return refused;
          throw e;
        }
        const name = printer ?? (await listPrinters()).find((p) => p.is_default)?.name;
        return printOutcomeFromStatus(name ? await printerStatus(name) : "unknown");
      },
    };
    const runner = createEffectRunner(deps, (e) => send(e));
    runnerRef.current = runner;
    trackerRef.current = createSessionTracker(
      { start: async () => (await startSession()).id, finish: finishSession },
      (err) => {
        // A limit refused the session: back to idle, where the gate explains why.
        const code = limitCodeFromError(err);
        if (code) {
          send({ type: "reset" });
          live.current.onLimit?.(code);
        }
      },
    );
    const timer = setInterval(() => send({ type: "tick" }), 1000);
    const touch = () => send({ type: "touch" });
    window.addEventListener("pointerdown", touch, true);
    return () => {
      clearInterval(timer);
      window.removeEventListener("pointerdown", touch, true);
      runner.dispose();
      runnerRef.current = null;
      trackerRef.current = null;
    };
  }, [send]);

  // The reducer only takes a new config while idle: offer it again whenever a session ends.
  const idle = state.phase === "idle";
  useEffect(() => {
    if (idle) send({ type: "configChanged", config });
  }, [config, idle, send]);

  return { state, send };
}
