/** Statistics types (mirror `src-tauri/src/events/stats.rs`), pure presentation helpers and Tauri calls. */
import { invoke } from "@tauri-apps/api/core";
import type { TKey } from "./i18n";

export interface Stats {
  sessionsTotal: number;
  sessionsCompleted: number;
  sessionsAbandoned: number;
  sessionsError: number;
  /** 0..1 */
  completionRate: number;
  shotsTotal: number;
  retakesTotal: number;
  capturesTotal: number;
  printsTotal: number;
  printJobsDone: number;
  printJobsFailed: number;
  printRetries: number;
  /** Drive uploads of the scope. */
  uploadsDone: number;
  uploadsPending: number;
  uploadsFailed: number;
  avgSessionSeconds: number | null;
  /** 24 entries: sessions started per local hour. */
  hourly: number[];
  peakHour: number | null;
  paperRollSize: number;
  paperRollsUsed: number;
  paperRollsNeeded: number;
  errorsByKind: Record<string, number>;
  /** Finished video, GIF and boomerang clips by kind. */
  clipsByKind: Record<string, number>;
  clipsFailed: number;
  clipAvgEncodeMs: number | null;
}

export interface Bar {
  hour: number;
  count: number;
  /** Height as a percentage of the busiest hour (0 when there is no data). */
  pct: number;
}

export function hourlyBars(hourly: number[]): Bar[] {
  const max = Math.max(0, ...hourly);
  return Array.from({ length: 24 }, (_, hour) => {
    const count = hourly[hour] ?? 0;
    return { hour, count, pct: max === 0 ? 0 : (count / max) * 100 };
  });
}

export const formatPercent = (rate: number) => `${Math.round(rate * 100)}%`;

/** `m:ss`, or `-` when unknown. */
export function formatDuration(seconds: number | null): string {
  if (seconds === null || !Number.isFinite(seconds)) return "-";
  const total = Math.round(seconds);
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
}

export const formatHour = (h: number | null) => (h === null ? "-" : `${String(h).padStart(2, "0")}:00`);

/** Rolls with at most one decimal: 0.5, 1.5, 2. */
export const formatRolls = (rolls: number) => String(Math.round(rolls * 10) / 10);

/** Minutes east of UTC, as the Rust side expects it for the hourly histogram. */
export const tzOffsetMinutes = () => -new Date().getTimezoneOffset();

export const getEventStats = (id: number) => invoke<Stats>("get_event_stats", { id, tzOffsetMinutes: tzOffsetMinutes() });
export const getGlobalStats = () => invoke<Stats>("get_global_stats", { tzOffsetMinutes: tzOffsetMinutes() });
/** Writes the CSV in the app data folder and resolves to its path. */
export const exportEventCsv = (id: number) => invoke<string>("export_event_csv", { id });

export const PAPER_ROLL_SIZE_KEY = "print.paper_roll_size";
export const savePaperRollSize = (size: number) => invoke<void>("set_setting", { key: PAPER_ROLL_SIZE_KEY, value: size });

/** Translation key for an error kind from `errorsByKind`; unknown kinds fall back to "other". */
export function errorKindKey(kind: string): TKey {
  switch (kind) {
    case "camera":
      return "errorKindCamera";
    case "compose":
      return "errorKindCompose";
    case "print":
      return "errorKindPrint";
    case "media":
      return "errorKindMedia";
    default:
      return "errorKindUnknown";
  }
}
