import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { capturePhoto } from "../lib/camera";
import { composeStrip } from "../lib/compositor";
import { enqueuePrint, listPrinters, printerStatus } from "../lib/printing";
import { createEffectRunner, printOutcomeFromStatus, type ControllerDeps } from "../lib/booth/controller";
import { buildMachineConfig, initialState, reduce, type BoothEvent, type BoothState } from "../lib/booth/machine";
import type { BoothSettings } from "../lib/booth/settings";

type DistributiveOmit<T, K extends PropertyKey> = T extends unknown ? Omit<T, K> : never;

/** Components send events without a timestamp; it is stamped here. */
export type Send = (event: DistributiveOmit<BoothEvent, "now"> & { now?: number }) => void;

/** Connects the pure reducer to React: one state, effects run outside of render. */
export function useBooth(settings: BoothSettings, slots: number, deviceId: string | undefined) {
  const config = useMemo(() => buildMachineConfig(settings, slots), [settings, slots]);
  const [state, setState] = useState<BoothState>(() => initialState(config, Date.now()));
  const stateRef = useRef(state);
  const runnerRef = useRef<ReturnType<typeof createEffectRunner> | null>(null);
  // Latest values for the async deps, without recreating the runner.
  const live = useRef({ settings, deviceId });
  live.current = { settings, deviceId };

  const send = useCallback<Send>((event) => {
    const [next, effects] = reduce(stateRef.current, { ...event, now: event.now ?? Date.now() } as BoothEvent);
    if (next !== stateRef.current) {
      stateRef.current = next;
      setState(next);
    }
    runnerRef.current?.run(effects);
  }, []);

  useEffect(() => {
    const deps: ControllerDeps = {
      now: () => Date.now(),
      capture: async () => (await capturePhoto({ deviceId: live.current.deviceId })).id,
      compose: async (captureIds) =>
        (await composeStrip({ layoutId: live.current.settings.layoutId, captureIds })).id,
      print: async (compositionId, copies) => {
        const printer = live.current.settings.printer ?? undefined;
        // Queued regardless: the queue holds the job until the printer recovers.
        await enqueuePrint({ compositionId, printer, copies });
        const name = printer ?? (await listPrinters()).find((p) => p.is_default)?.name;
        return printOutcomeFromStatus(name ? await printerStatus(name) : "unknown");
      },
    };
    const runner = createEffectRunner(deps, (e) => send(e));
    runnerRef.current = runner;
    const timer = setInterval(() => send({ type: "tick" }), 1000);
    const touch = () => send({ type: "touch" });
    window.addEventListener("pointerdown", touch, true);
    return () => {
      clearInterval(timer);
      window.removeEventListener("pointerdown", touch, true);
      runner.dispose();
      runnerRef.current = null;
    };
  }, [send]);

  useEffect(() => {
    send({ type: "configChanged", config });
  }, [config, send]);

  return { state, send };
}
