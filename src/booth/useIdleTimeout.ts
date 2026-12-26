import { useEffect, useRef } from "react";

/** How long an operator overlay may sit untouched over the guest screen. */
export const IDLE_CLOSE_MS = 60_000;

/** Touch keyboards may only report `input`, so it counts as activity too. */
const ACTIVITY = ["pointerdown", "pointermove", "keydown", "input"] as const;

/** Calls `onIdle` once `ms` pass without pointer or key input while `active`. */
export function useIdleTimeout(active: boolean, onIdle: () => void, ms = IDLE_CLOSE_MS) {
  const latest = useRef(onIdle);
  latest.current = onIdle;
  useEffect(() => {
    if (!active) return;
    let timer: ReturnType<typeof setTimeout>;
    const restart = () => {
      clearTimeout(timer);
      timer = setTimeout(() => latest.current(), ms);
    };
    restart();
    for (const type of ACTIVITY) window.addEventListener(type, restart, true);
    return () => {
      clearTimeout(timer);
      for (const type of ACTIVITY) window.removeEventListener(type, restart, true);
    };
  }, [active, ms]);
}
