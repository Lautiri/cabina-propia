import { dictionaries } from "../booth/i18n";
import { getSetting, setSetting } from "../camera";
import { LAST_MODE_KEY } from "./launcher";
import type { AppMode } from "./settings";
import { DEFAULT_SCRIPT, validateScript, type MirrorScript, type ScriptIssue } from "./script";

export const SCRIPT_KEY = "mirror.script";

export const isKnownTextKey = (key: string) => key in dictionaries.es && key in dictionaries.en;

/** Stored script -> a script that is safe to run; anything missing or broken falls back to the default. */
export function resolveScript(stored: unknown): MirrorScript {
  if (stored === null || stored === undefined) return DEFAULT_SCRIPT;
  return validateScript(stored, isKnownTextKey).length === 0 ? (stored as MirrorScript) : DEFAULT_SCRIPT;
}

export async function loadScript(): Promise<MirrorScript> {
  return resolveScript(await getSetting<unknown>(SCRIPT_KEY).catch(() => null));
}

/** Refuses invalid scripts so a typo can never take the mirror down. */
export async function saveScript(script: MirrorScript): Promise<ScriptIssue[]> {
  const issues = validateScript(script, isKnownTextKey);
  if (issues.length === 0) await setSetting(SCRIPT_KEY, script);
  return issues;
}

export const loadLastMode = () => getSetting<unknown>(LAST_MODE_KEY).catch(() => null);
export const rememberMode = (mode: AppMode) => setSetting(LAST_MODE_KEY, mode);
