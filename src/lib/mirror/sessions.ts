/** Session bookkeeping for the mirror: derives start/finish events (stats) from state transitions. */
import type { SessionEvent } from "../booth/sessions";
import type { MirrorState } from "./machine";

/**
 * - attract -> any guest phase: a session starts (a script without intro or countdown goes straight to capturing).
 * - entering thanks: it completed (the photo exists; copies were queued if printing is on).
 * - any session phase -> attract (reset, camera error, error timeout): abandoned, or `error` when it ended from the error screen.
 */
export function deriveMirrorSessionEvents(prev: MirrorState, next: MirrorState): SessionEvent[] {
  if (prev.phase === "attract" && next.phase !== "attract") return [{ type: "start", session: next.session }];
  if (next.phase === "thanks" && prev.phase !== "thanks") {
    return [
      {
        type: "finish",
        session: next.session,
        payload: {
          outcome: "completed",
          errorKind: null,
          shotsTaken: next.clip ? 1 : next.captureIds.length,
          retakes: 0,
          printedCopies: next.config.print && !next.clip ? next.config.copies : 0,
        },
      },
    ];
  }
  const live = ["script", "capturing", "recording", "processing", "composing", "reveal", "error"];
  if (next.phase === "attract" && live.includes(prev.phase)) {
    const isError = prev.phase === "error";
    return [
      {
        type: "finish",
        session: prev.session,
        payload: {
          outcome: isError ? "error" : "abandoned",
          errorKind: isError ? prev.error : null,
          shotsTaken: prev.captureIds.length,
          retakes: 0,
          printedCopies: 0,
        },
      },
    ];
  }
  return [];
}
