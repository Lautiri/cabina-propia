/** Live view of what the triggers report, for the operator's calibration screen. */
import type { TriggerMessage } from "./triggers";
import type { TriggerKind } from "./settings";

export const MAX_LOG = 12;

export interface DiagEntry {
  id: number;
  source: TriggerKind;
  detail: string | null;
  at: number;
}

export interface DiagState {
  score: number;
  present: boolean;
  /** `null` until the serial source reports anything. */
  serialConnected: boolean | null;
  log: DiagEntry[];
  nextId: number;
}

export const initialDiag: DiagState = { score: 0, present: false, serialConnected: null, log: [], nextId: 1 };

/** Newest first, capped. Scores replace the current reading instead of piling up. */
export function reduceDiag(s: DiagState, m: TriggerMessage): DiagState {
  switch (m.type) {
    case "score":
      return { ...s, score: Math.min(1, Math.max(0, m.score)), present: m.present };
    case "link":
      return m.source === "serial" ? { ...s, serialConnected: m.connected } : s;
    case "trigger":
      return {
        ...s,
        nextId: s.nextId + 1,
        log: [{ id: s.nextId, source: m.source, detail: m.detail, at: m.at }, ...s.log].slice(0, MAX_LOG),
      };
  }
}
