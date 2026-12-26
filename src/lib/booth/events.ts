/** Events (party/shoot) on the frontend: types, form model + validation, limit-code mapping, Tauri calls. */
import { invoke } from "@tauri-apps/api/core";
import type { TKey } from "./i18n";
import type { FinishPayload } from "./sessions";
import { MAX_SHOT_DELAY_MS, MAX_TEXT_CHARS, parseSettings, PHOTO_SLIDE_SECONDS, PRINT_SHOW_SECONDS, type BoothSettings, type ThemeSource } from "./settings";
import { parseTheme, type EventTheme } from "./theme";
import { isAppMode, type AppMode } from "../mirror/settings";
import { isExperience, MAX_VIDEO_SECONDS, MIN_VIDEO_SECONDS, type Experience } from "../media/clip";

export const MAX_NAME_CHARS = 80;
export const MAX_LIMIT = 1_000_000;

export const EVENT_TYPES = ["casamiento", "quinceanos", "cumpleanos", "egresados", "empresa", "otro"] as const;
export type EventType = (typeof EVENT_TYPES)[number];
const isEventType = (v: string): v is EventType => (EVENT_TYPES as readonly string[]).includes(v);

export type EventStatus = "draft" | "active" | "closed";

export interface Branding {
  title: string | null;
  accentColor: string | null;
}

export interface EventOverrides {
  /** Guest experience for this event; null uses the global default. */
  mode: AppMode | null;
  /** What guests take home in this event; null uses the global default. */
  experience: Experience | null;
  videoSeconds: number | null;
  shotsPerSession: number | null;
  countdownSeconds: number | null;
  copies: number | null;
  welcomeText: string | null;
  thanksText: string | null;
  phoneText: string | null;
  branding: Branding;
  upload: UploadChoices;
  startText: string | null;
  printShowSeconds: number | null;
  photoSlideSeconds: number | null;
  sessionVideo: boolean | null;
  themeSource: ThemeSource | null;
  delayBetweenShotsMs: number | null;
}

/** Partial overrides for `updateEventOverrides`: absent keys are kept, null clears. */
export type EventOverridesPatch = Partial<Omit<EventOverrides, "branding" | "upload">> & {
  branding?: Partial<Branding>;
  upload?: Partial<UploadChoices>;
};

/** What to send to Drive for the event. */
export interface UploadChoices {
  strips: boolean;
  rawPhotos: boolean;
  /** Videos and GIFs. */
  media: boolean;
  sessionVideo: boolean;
}

export interface EventInput {
  name: string;
  clientName: string;
  startsAt: string | null;
  endsAt: string | null;
  layoutId: string;
  overrides: EventOverrides;
  maxPrints: number | null;
  maxSessions: number | null;
  /** Unix ms. */
  hardStopAt: number | null;
  /** One of `EVENT_TYPES`. */
  eventType: string | null;
}

export interface EventRecord extends EventInput {
  id: number;
  status: EventStatus;
  designRemoteId: string | null;
  designOverlayPath: string | null;
  driveFolderId: string | null;
  driveFolderUrl: string | null;
  /** Guest screen colors derived from the assigned design. */
  theme: EventTheme | null;
  /** Sessions, photos, prints, clips or uploads exist: it is not a new event. */
  hasData: boolean;
  createdAt: string;
  updatedAt: string;
}

/** Global settings overlaid with the active event; extras describe the event itself. */
export type EffectiveSettings = BoothSettings & {
  eventId: number | null;
  eventName: string | null;
  phoneText: string;
  branding: Branding;
  eventType: string | null;
  designRemoteId: string | null;
  theme: EventTheme | null;
};

export function parseEffectiveSettings(stored: unknown): EffectiveSettings {
  const o = (typeof stored === "object" && stored !== null ? stored : {}) as Record<string, unknown>;
  const b = (typeof o.branding === "object" && o.branding !== null ? o.branding : {}) as Record<string, unknown>;
  const str = (v: unknown) => (typeof v === "string" && v !== "" ? v : null);
  return {
    ...parseSettings(stored),
    eventId: typeof o.eventId === "number" ? o.eventId : null,
    eventName: str(o.eventName),
    phoneText: typeof o.phoneText === "string" ? o.phoneText : "",
    branding: { title: str(b.title), accentColor: str(b.accentColor) },
    eventType: str(o.eventType),
    designRemoteId: str(o.designRemoteId),
    theme: parseTheme(o.theme),
  };
}

// ---- form model ------------------------------------------------------------------------

/** Everything as strings, exactly what the inputs hold. Empty means "not set". */
export interface EventForm {
  name: string;
  clientName: string;
  startsAt: string;
  endsAt: string;
  layoutId: string;
  /** "" (use the default), "booth" or "mirror". */
  mode: string;
  /** "" (use the default), "strip", "video", "gif" or "boomerang". */
  experience: string;
  videoSeconds: string;
  shotsPerSession: string;
  countdownSeconds: string;
  copies: string;
  welcomeText: string;
  thanksText: string;
  phoneText: string;
  brandingTitle: string;
  accentColor: string;
  maxPrints: string;
  maxSessions: string;
  hardStop: string;
  uploadStrips: boolean;
  uploadRawPhotos: boolean;
  uploadMedia: boolean;
  uploadSessionVideo: boolean;
  /** "" or one of `EVENT_TYPES`. */
  eventType: string;
  startText: string;
  printShowSeconds: string;
  photoSlideSeconds: string;
  /** "" (use the default), "on" or "off". */
  sessionVideo: string;
  /** "" (use the default), "design" or "veko". */
  themeSource: string;
  delayBetweenShotsMs: string;
}

export const emptyForm = (layoutId = ""): EventForm => ({
  name: "",
  clientName: "",
  startsAt: "",
  endsAt: "",
  layoutId,
  mode: "",
  experience: "",
  videoSeconds: "",
  shotsPerSession: "",
  countdownSeconds: "",
  copies: "",
  welcomeText: "",
  thanksText: "",
  phoneText: "",
  brandingTitle: "",
  accentColor: "",
  maxPrints: "",
  maxSessions: "",
  hardStop: "",
  uploadStrips: true,
  uploadRawPhotos: false,
  uploadMedia: false,
  uploadSessionVideo: true,
  eventType: "",
  startText: "",
  printShowSeconds: "",
  photoSlideSeconds: "",
  sessionVideo: "",
  themeSource: "",
  delayBetweenShotsMs: "",
});

const pad = (n: number) => String(n).padStart(2, "0");

/** Unix ms -> `YYYY-MM-DDTHH:MM` in local time (what `datetime-local` inputs use). */
export function msToLocalInput(ms: number): string {
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

const LOCAL_DT = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})$/;

/** Local `YYYY-MM-DDTHH:MM` -> unix ms, or null when it is not a real date. */
export function localInputToMs(value: string): number | null {
  const m = LOCAL_DT.exec(value);
  if (!m) return null;
  const [y, mo, d, h, mi] = m.slice(1).map(Number);
  const date = new Date(y, mo - 1, d, h, mi);
  const ok = date.getFullYear() === y && date.getMonth() === mo - 1 && date.getDate() === d && h < 24 && mi < 60;
  return ok ? date.getTime() : null;
}

const optInt = (s: string): number | null => (s.trim() === "" ? null : Number(s));
const optText = (s: string): string | null => (s === "" ? null : s);

export function formToInput(f: EventForm): EventInput {
  return {
    name: f.name.trim(),
    clientName: f.clientName.trim(),
    startsAt: f.startsAt || null,
    endsAt: f.endsAt || null,
    layoutId: f.layoutId,
    overrides: {
      mode: isAppMode(f.mode) ? f.mode : null,
      experience: isExperience(f.experience) ? f.experience : null,
      videoSeconds: optInt(f.videoSeconds),
      shotsPerSession: optInt(f.shotsPerSession),
      countdownSeconds: optInt(f.countdownSeconds),
      copies: optInt(f.copies),
      welcomeText: optText(f.welcomeText),
      thanksText: optText(f.thanksText),
      phoneText: optText(f.phoneText),
      branding: { title: optText(f.brandingTitle), accentColor: optText(f.accentColor) },
      upload: { strips: f.uploadStrips, rawPhotos: f.uploadRawPhotos, media: f.uploadMedia, sessionVideo: f.uploadSessionVideo },
      startText: optText(f.startText),
      printShowSeconds: optInt(f.printShowSeconds),
      photoSlideSeconds: optInt(f.photoSlideSeconds),
      sessionVideo: f.sessionVideo === "" ? null : f.sessionVideo === "on",
      themeSource: f.themeSource === "design" || f.themeSource === "veko" ? f.themeSource : null,
      delayBetweenShotsMs: optInt(f.delayBetweenShotsMs),
    },
    maxPrints: optInt(f.maxPrints),
    maxSessions: optInt(f.maxSessions),
    hardStopAt: f.hardStop ? localInputToMs(f.hardStop) : null,
    eventType: isEventType(f.eventType) ? f.eventType : null,
  };
}

export function eventToForm(e: EventRecord): EventForm {
  const o = e.overrides;
  // Records stored before an override existed simply lack it.
  const n = (v: number | null | undefined) => (v == null ? "" : String(v));
  return {
    name: e.name,
    clientName: e.clientName,
    startsAt: e.startsAt ?? "",
    endsAt: e.endsAt ?? "",
    layoutId: e.layoutId,
    mode: o.mode ?? "",
    experience: o.experience ?? "",
    videoSeconds: n(o.videoSeconds),
    shotsPerSession: n(o.shotsPerSession),
    countdownSeconds: n(o.countdownSeconds),
    copies: n(o.copies),
    welcomeText: o.welcomeText ?? "",
    thanksText: o.thanksText ?? "",
    phoneText: o.phoneText ?? "",
    brandingTitle: o.branding.title ?? "",
    accentColor: o.branding.accentColor ?? "",
    maxPrints: n(e.maxPrints),
    maxSessions: n(e.maxSessions),
    hardStop: e.hardStopAt === null ? "" : msToLocalInput(e.hardStopAt),
    uploadStrips: o.upload?.strips ?? true,
    uploadRawPhotos: o.upload?.rawPhotos ?? false,
    uploadMedia: o.upload?.media ?? false,
    uploadSessionVideo: o.upload?.sessionVideo ?? true,
    eventType: e.eventType ?? "",
    startText: o.startText ?? "",
    printShowSeconds: n(o.printShowSeconds),
    photoSlideSeconds: n(o.photoSlideSeconds),
    sessionVideo: o.sessionVideo == null ? "" : o.sessionVideo ? "on" : "off",
    themeSource: o.themeSource ?? "",
    delayBetweenShotsMs: n(o.delayBetweenShotsMs),
  };
}

export interface FormIssue {
  key: TKey;
  params?: Record<string, string | number>;
}
export type FormErrors = Partial<Record<keyof EventForm, FormIssue>>;

const HEX = /^#[0-9a-fA-F]{6}$/;

/** Mirrors `src-tauri/src/events/model.rs`; Rust validates again on save. */
export function validateEventForm(f: EventForm): FormErrors {
  const errors: FormErrors = {};
  const len = (s: string) => [...s].length;
  const range = (field: Exclude<keyof EventForm, "uploadStrips" | "uploadRawPhotos" | "uploadMedia" | "uploadSessionVideo">, min: number, max: number) => {
    if (f[field].trim() === "") return;
    const v = Number(f[field]);
    if (!Number.isInteger(v) || v < min || v > max) errors[field] = { key: "errRange", params: { min, max } };
  };
  if (f.name.trim() === "") errors.name = { key: "errRequired" };
  else if (len(f.name) > MAX_NAME_CHARS) errors.name = { key: "errTooLong", params: { max: MAX_NAME_CHARS } };
  if (len(f.clientName) > MAX_NAME_CHARS) errors.clientName = { key: "errTooLong", params: { max: MAX_NAME_CHARS } };
  if (f.layoutId.trim() === "") errors.layoutId = { key: "errRequired" };
  if (f.startsAt && localInputToMs(f.startsAt) === null) errors.startsAt = { key: "errDate" };
  if (f.endsAt && localInputToMs(f.endsAt) === null) errors.endsAt = { key: "errDate" };
  if (!errors.startsAt && !errors.endsAt && f.startsAt && f.endsAt && f.endsAt < f.startsAt) {
    errors.endsAt = { key: "errEndBeforeStart" };
  }
  range("videoSeconds", MIN_VIDEO_SECONDS, MAX_VIDEO_SECONDS);
  range("shotsPerSession", 1, 8);
  range("countdownSeconds", 1, 10);
  range("copies", 1, 10);
  range("maxPrints", 1, MAX_LIMIT);
  range("maxSessions", 1, MAX_LIMIT);
  range("printShowSeconds", PRINT_SHOW_SECONDS.min, PRINT_SHOW_SECONDS.max);
  range("photoSlideSeconds", PHOTO_SLIDE_SECONDS.min, PHOTO_SLIDE_SECONDS.max);
  range("delayBetweenShotsMs", 0, MAX_SHOT_DELAY_MS);
  for (const field of ["welcomeText", "thanksText", "phoneText", "brandingTitle", "startText"] as const) {
    if (len(f[field]) > MAX_TEXT_CHARS) errors[field] = { key: "errTooLong", params: { max: MAX_TEXT_CHARS } };
  }
  if (f.accentColor && !HEX.test(f.accentColor)) errors.accentColor = { key: "errColor" };
  if (f.hardStop && localInputToMs(f.hardStop) === null) errors.hardStop = { key: "errDate" };
  return errors;
}

// ---- limit codes -----------------------------------------------------------------------

export type LimitCode = "event_print_limit" | "event_session_limit" | "event_hard_stop" | "fleet_locked";

const LIMIT_KEYS: Record<LimitCode, TKey> = {
  event_print_limit: "limitPrints",
  event_session_limit: "limitSessions",
  event_hard_stop: "limitHardStop",
  fleet_locked: "limitFleetLocked",
};

/** Finds a stable limit code in whatever a failed Tauri command rejected with. */
export function limitCodeFromError(err: unknown): LimitCode | null {
  const text = err instanceof Error ? err.message : String(err);
  return (Object.keys(LIMIT_KEYS) as LimitCode[]).find((c) => text.includes(c)) ?? null;
}

export const limitMessageKey = (code: LimitCode): TKey => LIMIT_KEYS[code];

// ---- Tauri calls -----------------------------------------------------------------------

export const listEvents = () => invoke<EventRecord[]>("list_events");
export const createEvent = (input: EventInput) => invoke<EventRecord>("create_event", { input });
export const updateEvent = (id: number, input: EventInput) => invoke<EventRecord>("update_event", { id, input });
/** Merges a partial override set into an event, also while it is active (quick settings). */
export const updateEventOverrides = (eventId: number, patch: EventOverridesPatch) =>
  invoke<EventRecord>("update_event_overrides", { eventId, patch });
export const activateEvent = (id: number) => invoke<EventRecord>("activate_event", { id });
/** Makes the event the active one, pausing (never finishing) the current one. */
export const switchActiveEvent = (id: number) => invoke<EventRecord>("switch_active_event", { id });
export const closeEvent = (id: number) =>
  invoke<EventRecord>("close_event", { id, tzOffsetMinutes: -new Date().getTimezoneOffset() });
export const deleteEvent = (id: number) => invoke<void>("delete_event", { id });

export async function loadEffectiveSettings(): Promise<EffectiveSettings> {
  return parseEffectiveSettings(await invoke<unknown>("get_effective_settings"));
}

export interface StartGate {
  allowed: boolean;
  reason: LimitCode | null;
}
export const getStartGate = () => invoke<StartGate>("get_start_gate");

export const startSession = () => invoke<{ id: number; eventId: number | null }>("start_session");
export const finishSession = (id: number, result: FinishPayload) => invoke<void>("finish_session", { id, result });
