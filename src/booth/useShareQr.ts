import { useEffect, useReducer } from "react";
import { initialQr, reduceQr, type QrState } from "../lib/booth/shareQr";
import { getShareStatus, subscribeUploads } from "../lib/booth/uploads";
import { getMediaShare } from "../lib/media/api";

/**
 * Drives the Thanks-screen QR: asks once for the current status, then relies on the worker's pushes
 * (no polling). The 1 s tick only advances the local "waiting too long" timeout.
 * Active on the final screens: the print show (`printing`) and thanks.
 * `key` is a composition id for strips, or an upload id for clips (`source = "upload"`).
 */
export function useShareQr(phase: string, key: number | null, source: "composition" | "upload" = "composition"): QrState {
  const compositionId = key;
  const [qr, dispatch] = useReducer(reduceQr, initialQr);

  useEffect(() => {
    if ((phase !== "thanks" && phase !== "printing") || compositionId === null) {
      dispatch({ type: "reset" });
      return;
    }
    let alive = true;
    dispatch({ type: "thanksEntered", compositionId, now: Date.now() });
    const fetchStatus = source === "upload" ? getMediaShare : getShareStatus;
    const answer = (status: Awaited<ReturnType<typeof getShareStatus>>) =>
      alive && dispatch({ type: "status", compositionId, now: Date.now(), status });
    const off = subscribeUploads((e) => {
      if (e.type === "share" && source === "composition") {
        dispatch({ ...e });
      } else if (e.type === "job" && source === "upload" && e.job.id === compositionId) {
        // A clip has no composition: when its upload settles, ask for the link and QR once.
        if (e.job.state === "done" || e.job.state === "failed" || e.job.state === "cancelled") {
          fetchStatus(compositionId).then(answer, () => answer(null));
        }
      } else if (e.type === "online") dispatch({ type: "connectivity", online: e.online });
    });
    fetchStatus(compositionId).then(answer, () => answer(null));
    const timer = setInterval(() => dispatch({ type: "tick", now: Date.now() }), 1000);
    return () => {
      alive = false;
      off();
      clearInterval(timer);
    };
  }, [phase === "printing" || phase === "thanks", compositionId, source]);

  return qr;
}
