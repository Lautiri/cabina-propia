/** Decides what the app shows at start-up: the launcher, or straight into a mode (kiosk reboot-safe). */
import { isAppMode, type AppMode } from "./settings";

export type Launch = { screen: "launcher" } | { screen: "mode"; mode: AppMode };

export interface LaunchInput {
  autoStartLastMode: boolean;
  /** Persisted when the operator last picked a mode; anything unrecognised is ignored. */
  lastMode: unknown;
  /** True when the app was just started (not when the operator came back to the launcher). */
  boot: boolean;
}

/**
 * Auto-start only applies at boot and only with a valid remembered mode, so a corrupt value or a
 * fresh install lands on the launcher instead of a blank screen.
 */
export function resolveLaunch(i: LaunchInput): Launch {
  if (i.boot && i.autoStartLastMode && isAppMode(i.lastMode)) return { screen: "mode", mode: i.lastMode };
  return { screen: "launcher" };
}

/** The mode an event asks for wins over the global default, and the launcher highlights it. */
export const defaultMode = (effectiveMode: unknown): AppMode => (isAppMode(effectiveMode) ? effectiveMode : "booth");

export const LAST_MODE_KEY = "launcher.last_mode";
