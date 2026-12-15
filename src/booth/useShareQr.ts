import { useEffect, useReducer } from "react";
import type { Phase } from "../lib/booth/machine";
import { initialQr, reduceQr, type QrState } from "../lib/booth/shareQr";
import { getShareStatus, subscribeUploads } from "../lib/booth/uploads";

/**
 * Drives the Thanks-screen QR: asks once for the current status, then relies on the worker's pushes
 * (no polling). The 1 s tick only advances the local "waiting too long" timeout.
 */
export function useShareQr(phase: Phase, compositionId: number | null): QrState {
  const [qr, dispatch] = useReducer(reduceQr, initialQr);

  useEffect(() => {
    if (phase !== "thanks" || compositionId === null) {
      dispatch({ type: "reset" });
      return;
    }
    let alive = true;
    dispatch({ type: "thanksEntered", compositionId, now: Date.now() });
    const off = subscribeUploads((e) => {
      if (e.type === "share") dispatch({ type: "share", compositionId: e.compositionId, shareUrl: e.shareUrl, qrSvg: e.qrSvg });
      else if (e.type === "online") dispatch({ type: "connectivity", online: e.online });
    });
    const answer = (status: Awaited<ReturnType<typeof getShareStatus>>) =>
      alive && dispatch({ type: "status", compositionId, now: Date.now(), status });
    getShareStatus(compositionId).then(answer, () => answer(null));
    const timer = setInterval(() => dispatch({ type: "tick", now: Date.now() }), 1000);
    return () => {
      alive = false;
      off();
      clearInterval(timer);
    };
  }, [phase, compositionId]);

  return qr;
}
