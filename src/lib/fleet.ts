import { invoke } from "@tauri-apps/api/core";

export type FleetMode = "booth" | "mirror" | "manual" | "idle";

/** Tells the fleet agent what only the UI knows. Best effort: the heartbeat must never depend on the UI. */
export function reportFleetState(report: { mode: FleetMode | null; cameraOk?: boolean | null; lastError?: string | null }): void {
  void invoke("fleet_report_state", { report: { cameraOk: null, lastError: null, ...report } }).catch(() => {});
}
