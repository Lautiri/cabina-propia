/** Mirrors `src-tauri/src/booth/settings.rs`; the Rust side stays the source of truth on save. */

import { isExperience, MAX_VIDEO_SECONDS, MIN_VIDEO_SECONDS, type Experience } from "../media/clip";
import { DEFAULT_MIRROR, isAppMode, mergeMirror, validateMirror, type AppMode, type MirrorSettings } from "../mirror/settings";

export const SCHEMA_VERSION = 1;
export const MAX_TEXT_CHARS = 80;

export type Language = "es" | "en";
/** Where the guest screens take their colors from. */
export type ThemeSource = "design" | "veko";

export const PRINT_SHOW_SECONDS = { min: 5, max: 120 } as const;
export const PHOTO_SLIDE_SECONDS = { min: 2, max: 15 } as const;
export const MAX_SHOT_DELAY_MS = 10_000;

export interface BoothSettings {
  schemaVersion: number;
  cameraDeviceId: string | null;
  cameraWidth: number;
  cameraHeight: number;
  mirrorPreview: boolean;
  countdownSeconds: number;
  shotsPerSession: number;
  delayBetweenShotsMs: number;
  flash: boolean;
  layoutId: string;
  printer: string | null;
  copies: number;
  overscanPct: number;
  offsetXPct: number;
  offsetYPct: number;
  inactivityTimeoutSeconds: number;
  maxRetakes: number;
  welcomeText: string;
  thanksText: string;
  language: Language;
  /** Default guest experience; an event may override it. */
  mode: AppMode;
  /** What guests take home: the strip (default), a video, a GIF or a boomerang. */
  experience: Experience;
  /** Length of the video experience. */
  videoSeconds: number;
  /** Skip the launcher on boot and start the last mode. */
  autoStartLastMode: boolean;
  mirror: MirrorSettings;
  /** Label of the start button; "" means the default copy. */
  startText: string;
  /** How long the photos are shown while printing. */
  printShowSeconds: number;
  photoSlideSeconds: number;
  /** Record what happens between photos. */
  sessionVideo: boolean;
  themeSource: ThemeSource;
}

export const DEFAULT_SETTINGS: BoothSettings = {
  schemaVersion: SCHEMA_VERSION,
  cameraDeviceId: null,
  cameraWidth: 1280,
  cameraHeight: 720,
  mirrorPreview: true,
  countdownSeconds: 3,
  shotsPerSession: 4,
  delayBetweenShotsMs: 1500,
  flash: true,
  layoutId: "10X15-1",
  printer: null,
  copies: 1,
  overscanPct: 2,
  offsetXPct: 0,
  offsetYPct: 0,
  inactivityTimeoutSeconds: 60,
  maxRetakes: 1,
  welcomeText: "",
  thanksText: "",
  language: "es",
  mode: "booth",
  experience: "strip",
  videoSeconds: 10,
  autoStartLastMode: false,
  mirror: DEFAULT_MIRROR,
  startText: "",
  printShowSeconds: 45,
  photoSlideSeconds: 4,
  sessionVideo: true,
  themeSource: "design",
};

export interface Issue {
  field: keyof BoothSettings;
  message: string;
}

export type ValidationResult = { ok: true; value: BoothSettings } | { ok: false; issues: Issue[] };

type Rule = (v: unknown) => string | null;

const int = (min: number, max: number): Rule => (v) =>
  typeof v === "number" && Number.isInteger(v) && v >= min && v <= max ? null : `must be an integer between ${min} and ${max}`;
const num = (min: number, max: number): Rule => (v) =>
  typeof v === "number" && Number.isFinite(v) && v >= min && v <= max ? null : `must be between ${min} and ${max}`;
const bool: Rule = (v) => (typeof v === "boolean" ? null : "must be true or false");
const nonEmpty: Rule = (v) => (typeof v === "string" && v.trim() !== "" ? null : "is required");
const text: Rule = (v) =>
  typeof v === "string" && [...v].length <= MAX_TEXT_CHARS ? null : `must be text up to ${MAX_TEXT_CHARS} characters`;
const nullableString: Rule = (v) => (v === null || typeof v === "string" ? null : "must be text or empty");
const oneOf = (...opts: string[]): Rule => (v) => (typeof v === "string" && opts.includes(v) ? null : `must be one of ${opts.join(", ")}`);

// Declaration order is the reporting order.
const RULES: { [K in keyof BoothSettings]: Rule } = {
  schemaVersion: (v) => (v === SCHEMA_VERSION ? null : "unsupported schema version"),
  cameraDeviceId: nullableString,
  cameraWidth: int(320, 7680),
  cameraHeight: int(240, 4320),
  mirrorPreview: bool,
  countdownSeconds: int(1, 10),
  shotsPerSession: int(1, 8),
  delayBetweenShotsMs: int(0, MAX_SHOT_DELAY_MS),
  flash: bool,
  layoutId: nonEmpty,
  printer: nullableString,
  copies: int(1, 10),
  overscanPct: num(0, 10),
  offsetXPct: num(-10, 10),
  offsetYPct: num(-10, 10),
  inactivityTimeoutSeconds: int(10, 600),
  maxRetakes: int(0, 5),
  welcomeText: text,
  thanksText: text,
  language: oneOf("es", "en"),
  mode: (v) => (isAppMode(v) ? null : "must be booth or mirror"),
  experience: (v) => (isExperience(v) ? null : "must be strip, video, gif or boomerang"),
  videoSeconds: int(MIN_VIDEO_SECONDS, MAX_VIDEO_SECONDS),
  autoStartLastMode: bool,
  mirror: (v) => validateMirror(v)[0]?.message ?? null,
  startText: text,
  printShowSeconds: int(PRINT_SHOW_SECONDS.min, PRINT_SHOW_SECONDS.max),
  photoSlideSeconds: int(PHOTO_SLIDE_SECONDS.min, PHOTO_SLIDE_SECONDS.max),
  sessionVideo: bool,
  themeSource: oneOf("design", "veko"),
};

export function validateSettings(input: unknown): ValidationResult {
  if (typeof input !== "object" || input === null) {
    return { ok: false, issues: [{ field: "schemaVersion", message: "settings must be an object" }] };
  }
  const obj = input as Record<string, unknown>;
  const issues: Issue[] = [];
  for (const field of Object.keys(RULES) as (keyof BoothSettings)[]) {
    const message = RULES[field](obj[field]);
    if (message) issues.push({ field, message });
  }
  return issues.length === 0 ? { ok: true, value: input as BoothSettings } : { ok: false, issues };
}

/** Stored (possibly partial or stale) data -> valid settings; anything unusable falls back to defaults. */
export function parseSettings(stored: unknown): BoothSettings {
  if (typeof stored !== "object" || stored === null) return DEFAULT_SETTINGS;
  const s = stored as { mirror?: unknown };
  const r = validateSettings({ ...DEFAULT_SETTINGS, ...s, mirror: mergeMirror(s.mirror), schemaVersion: SCHEMA_VERSION });
  return r.ok ? r.value : DEFAULT_SETTINGS;
}
