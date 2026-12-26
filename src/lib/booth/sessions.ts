/**
 * Session bookkeeping for the guest flow. The reducer stays pure and knows nothing about the
 * database: this module derives session lifecycle events from state transitions and reports
 * them (start / finish) through injected dependencies.
 */
import type { BoothState } from "./machine";

export type SessionOutcome = "completed" | "abandoned" | "error";

export interface FinishPayload {
  outcome: SessionOutcome;
  errorKind: string | null;
  shotsTaken: number;
  retakes: number;
  printedCopies: number;
}

export type SessionEvent =
  | { type: "start"; session: number }
  | { type: "finish"; session: number; payload: FinishPayload };

/**
 * - idle -> countdown: a session starts.
 * - entering the print show (strips) or thanks (clips): it completed (the copies were queued for printing).
 * - any other phase -> idle (inactivity timeout, operator reset, error screen dismissed): it ended
 *   as `abandoned`, or `error` when the guest left from the error screen.
 */
export function deriveSessionEvents(prev: BoothState, next: BoothState): SessionEvent[] {
  if (prev.phase === "idle" && next.phase === "countdown") return [{ type: "start", session: next.session }];
  const isFinal = (p: BoothState["phase"]) => p === "printing" || p === "thanks";
  if (isFinal(next.phase) && !isFinal(prev.phase)) {
    return [
      {
        type: "finish",
        session: next.session,
        payload: {
          outcome: "completed",
          errorKind: null,
          shotsTaken: next.clip ? 1 : next.captureIds.length,
          retakes: next.retakesUsed,
          printedCopies: next.clip ? 0 : next.config.copies,
        },
      },
    ];
  }
  if (next.phase === "idle" && prev.phase !== "idle" && !isFinal(prev.phase)) {
    const isError = prev.phase === "error";
    return [
      {
        type: "finish",
        session: prev.session,
        payload: {
          outcome: isError ? "error" : "abandoned",
          errorKind: isError ? prev.error : null,
          shotsTaken: prev.captureIds.length,
          retakes: prev.retakesUsed,
          printedCopies: 0,
        },
      },
    ];
  }
  return [];
}

export interface SessionDeps {
  /** Resolves to the persisted session id; rejects when a limit blocks the session. */
  start(): Promise<number>;
  finish(id: number, payload: FinishPayload): Promise<void>;
}

/** Maps machine session numbers to persisted ids; `finish` waits for a slow `start`. */
export function createSessionTracker(deps: SessionDeps, onStartRejected: (err: unknown) => void) {
  const open = new Map<number, Promise<number | null>>();
  return {
    /**
     * Persisted id of a machine session that has not finished. Ask when the work starts, not when it ends:
     * the promise stays bound to that guest however late it is used.
     */
    sessionId: (session: number): Promise<number | null> => open.get(session) ?? Promise.resolve(null),
    handle(events: SessionEvent[]) {
      for (const e of events) {
        if (e.type === "start") {
          open.set(
            e.session,
            deps.start().catch((err: unknown) => {
              onStartRejected(err);
              return null;
            }),
          );
        } else {
          const pending = open.get(e.session);
          if (!pending) continue;
          open.delete(e.session);
          void pending.then((id) => (id === null ? undefined : deps.finish(id, e.payload).catch(() => undefined)));
        }
      }
    },
  };
}
