import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { printOutcomeFromError, printOutcomeFromStatus } from "../lib/booth/controller";
import { finishSession, limitCodeFromError, startSession, type EffectiveSettings, type LimitCode } from "../lib/booth/events";
import { createSessionTracker } from "../lib/booth/sessions";
import { capturePhoto } from "../lib/camera";
import { composeStrip, previewUrl } from "../lib/compositor";
import { createMirrorRunner, type MirrorDeps } from "../lib/mirror/controller";
import { buildMirrorConfig, initialMirrorState, reduceMirror, type MirrorEvent, type MirrorState } from "../lib/mirror/machine";
import type { MirrorScript } from "../lib/mirror/script";
import { deriveMirrorSessionEvents } from "../lib/mirror/sessions";
import { createSoundPlayer } from "../lib/mirror/sound";
import { cancelMediaJob, runClip } from "../lib/media/api";
import { tauriSessionVideo } from "../lib/media/sessionVideo";
import { enqueuePrint, listPrinters, printerStatus } from "../lib/printing";

type DistributiveOmit<T, K extends PropertyKey> = T extends unknown ? Omit<T, K> : never;

export type MirrorSend = (event: DistributiveOmit<MirrorEvent, "now"> & { now?: number }) => void;

/**
 * Connects the pure mirror reducer to React. `revealUrl` is the blob URL of the strip being revealed
 * (revoked when the next one is composed). `onLimit` fires when an event limit refuses a session.
 */
export function useMirror(
  flow: EffectiveSettings,
  script: MirrorScript,
  slots: number,
  deviceId: string | undefined,
  onLimit?: (code: LimitCode) => void,
) {
  const config = useMemo(
    () =>
      buildMirrorConfig({
        script,
        shotsPerSession: flow.shotsPerSession,
        slots,
        posePrompts: flow.mirror.posePrompts,
        countdownSeconds: flow.countdownSeconds,
        cooldownSeconds: flow.mirror.cooldownSeconds,
        print: flow.mirror.print,
        copies: flow.copies,
        experience: flow.experience,
        videoSeconds: flow.videoSeconds,
        printShowSeconds: flow.printShowSeconds,
        sessionVideo: flow.sessionVideo,
      }),
    [
      script,
      flow.shotsPerSession,
      slots,
      flow.mirror.posePrompts,
      flow.countdownSeconds,
      flow.mirror.cooldownSeconds,
      flow.mirror.print,
      flow.copies,
      flow.experience,
      flow.videoSeconds,
      flow.printShowSeconds,
      flow.sessionVideo,
    ],
  );
  const [state, setState] = useState<MirrorState>(() => initialMirrorState(config, Date.now()));
  const [revealUrl, setRevealUrl] = useState<string | null>(null);
  const stateRef = useRef(state);
  const runnerRef = useRef<ReturnType<typeof createMirrorRunner> | null>(null);
  const trackerRef = useRef<ReturnType<typeof createSessionTracker> | null>(null);
  const live = useRef({ flow, deviceId, onLimit });
  live.current = { flow, deviceId, onLimit };

  const send = useCallback<MirrorSend>((event) => {
    const prev = stateRef.current;
    const [next, effects] = reduceMirror(prev, { ...event, now: event.now ?? Date.now() } as MirrorEvent);
    if (next !== prev) {
      stateRef.current = next;
      setState(next);
      trackerRef.current?.handle(deriveMirrorSessionEvents(prev, next));
    }
    runnerRef.current?.run(effects);
  }, []);

  useEffect(() => {
    const player = createSoundPlayer(() => live.current.flow.mirror.sound);
    player.preload();
    let lastUrl: string | null = null;
    const deps: MirrorDeps = {
      now: () => Date.now(),
      playSound: player.play,
      capture: async (session) => {
        const sessionId = await trackerRef.current?.sessionId(session);
        return (await capturePhoto({ deviceId: live.current.deviceId, sessionId })).id;
      },
      compose: async (captureIds) => {
        const record = await composeStrip({ layoutId: live.current.flow.layoutId, captureIds });
        if (lastUrl) URL.revokeObjectURL(lastUrl);
        lastUrl = previewUrl(record);
        setRevealUrl(lastUrl);
        return record.id;
      },
      recordClip: async (kind, seconds, onProgress, onQueued, session) => {
        const sessionId = await trackerRef.current?.sessionId(session);
        return runClip({ kind, seconds, sessionId, mirror: live.current.flow.mirrorPreview }, onProgress, onQueued);
      },
      cancelClip: (jobId) => cancelMediaJob(jobId),
      sessionVideo: tauriSessionVideo(cancelMediaJob, async (session) => (await trackerRef.current?.sessionId(session)) ?? null, {
        recording: (session, on) => send({ type: "videoRecording", session, on }),
        ready: (session, clip) => send({ type: "videoReady", session, clip }),
      }),
      print: async (compositionId, copies) => {
        const printer = live.current.flow.printer ?? undefined;
        try {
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
    const runner = createMirrorRunner(deps, (e) => send(e));
    runnerRef.current = runner;
    trackerRef.current = createSessionTracker(
      { start: async () => (await startSession()).id, finish: finishSession },
      (err) => {
        const code = limitCodeFromError(err);
        if (code) {
          send({ type: "reset" });
          live.current.onLimit?.(code);
        }
      },
    );
    return () => {
      runner.dispose();
      player.stopAll();
      runnerRef.current = null;
      trackerRef.current = null;
      if (lastUrl) URL.revokeObjectURL(lastUrl);
    };
  }, [send]);

  // The reducer only takes a new config while waiting: offer it again whenever a session ends.
  const waiting = state.phase === "attract";
  useEffect(() => {
    if (waiting) send({ type: "configChanged", config });
  }, [config, waiting, send]);

  return { state, send, revealUrl };
}
