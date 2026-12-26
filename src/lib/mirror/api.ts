import { dictionaries } from "../booth/i18n";
import { getSetting, setSetting } from "../camera";
import { LAST_MODE_KEY } from "./launcher";
import type { AppMode } from "./settings";
import { DEFAULT_SCRIPT, validateScript, type MirrorScript, type ScriptIssue } from "./script";

export const SCRIPT_KEY = "mirror.script";

export const isKnownTextKey = (key: string) => key in dictionaries.es && key in dictionaries.en;

/** Content only: key order (the database changes it) and the redundant `enabled: true` are ignored. */
const canonical = (value: unknown): string =>
  JSON.stringify(value, (key, v: unknown) => {
    if (key === "enabled" && v === true) return undefined;
    return typeof v === "object" && v !== null && !Array.isArray(v) ? Object.fromEntries(Object.entries(v).sort()) : v;
  });

/** The default before `from` became optional; a stored copy of it was never a choice to count from 3. */
const OLD_DEFAULT = canonical({
  ...DEFAULT_SCRIPT,
  perShot: DEFAULT_SCRIPT.perShot.map((s) => (s.kind === "countdown" ? { ...s, from: 3 } : s)),
});

/** Stored script -> a script that is safe to run; anything missing or broken falls back to the default. */
export function resolveScript(stored: unknown): MirrorScript {
  if (stored === null || stored === undefined || canonical(stored) === OLD_DEFAULT) return DEFAULT_SCRIPT;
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
