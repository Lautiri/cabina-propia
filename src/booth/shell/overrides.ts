/** Two-scope editing: what an event overrides versus what belongs to the booth. */
import type { EventOverrides, EventOverridesPatch } from "../../lib/booth/events";
import { MAX_TEXT_CHARS, validateSettings, type BoothSettings } from "../../lib/booth/settings";

/** Settings an event can override; the override has the same name as the global setting. */
export const SHARED_KEYS = [
  "mode",
  "experience",
  "videoSeconds",
  "shotsPerSession",
  "countdownSeconds",
  "copies",
  "welcomeText",
  "thanksText",
  "startText",
  "printShowSeconds",
  "photoSlideSeconds",
  "sessionVideo",
  "themeSource",
  "delayBetweenShotsMs",
] as const satisfies readonly (keyof EventOverrides & keyof BoothSettings)[];

export type SharedKey = (typeof SHARED_KEYS)[number];
export const isSharedKey = (key: string): key is SharedKey => (SHARED_KEYS as readonly string[]).includes(key);

const changes = <T extends object>(before: T, after: T): Partial<T> =>
  Object.fromEntries(
    (Object.keys(after) as (keyof T)[]).filter((k) => !Object.is(before[k] ?? null, after[k] ?? null)).map((k) => [k, after[k]]),
  ) as Partial<T>;

/** The partial patch for `updateEventOverrides`: only what changed, null meaning "use the general value". */
export function diffOverrides(before: EventOverrides, after: EventOverrides): EventOverridesPatch {
  const { branding: b1, upload: u1, ...rest1 } = before;
  const { branding: b2, upload: u2, ...rest2 } = after;
  const patch: EventOverridesPatch = changes(rest1, rest2);
  const branding = changes(b1, b2);
  const upload = changes(u1, u2);
  if (Object.keys(branding).length) patch.branding = branding;
  if (Object.keys(upload).length) patch.upload = upload;
  return patch;
}

const HEX = /^#[0-9a-fA-F]{6}$/;

/** Problems keyed by field name; empty means both scopes can be saved. */
export function scopeIssues(global: BoothSettings, overrides: EventOverrides): Record<string, string> {
  const merged: Record<string, unknown> = { ...global };
  for (const key of SHARED_KEYS) if (overrides[key] != null) merged[key] = overrides[key];
  const issues: Record<string, string> = {};
  for (const source of [global, merged]) {
    const r = validateSettings(source);
    if (!r.ok) for (const i of r.issues) issues[i.field] = i.message;
  }
  if (overrides.phoneText && [...overrides.phoneText].length > MAX_TEXT_CHARS) issues.phoneText = `must be text up to ${MAX_TEXT_CHARS} characters`;
  const { title, accentColor } = overrides.branding;
  if (title && [...title].length > MAX_TEXT_CHARS) issues.brandingTitle = `must be text up to ${MAX_TEXT_CHARS} characters`;
  if (accentColor && !HEX.test(accentColor)) issues.accentColor = "must be a #RRGGBB color";
  return issues;
}
