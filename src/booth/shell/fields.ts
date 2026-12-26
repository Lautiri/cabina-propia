/** Which settings each module shows, and where each one is saved. */
import type { TKey } from "../../lib/booth/i18n";
import type { EventOverrides } from "../../lib/booth/events";
import { MAX_SHOT_DELAY_MS, MAX_TEXT_CHARS, PHOTO_SLIDE_SECONDS, type BoothSettings } from "../../lib/booth/settings";
import type { SharedKey } from "./overrides";

export type Control =
  | { kind: "stepper"; min: number; max: number; step?: number }
  | { kind: "number"; step?: number }
  | { kind: "text"; maxLength?: number }
  | { kind: "bool" }
  | { kind: "choice"; options: [string | number, TKey | { text: string }][] }
  | { kind: "select"; source: "camera" | "printer" | "layout" }
  | { kind: "resolution" };

/** Global setting that an event may override. */
export interface SharedField {
  key: SharedKey;
  label: TKey;
  control: Control;
}

/** Value that only exists on the event. */
export interface EventField {
  /** Also the key its validation problem is reported under. */
  id: string;
  label: TKey;
  control: Control;
  get: (o: EventOverrides) => string | boolean | null;
  set: (o: EventOverrides, value: string | boolean | null) => EventOverrides;
}

/** Booth-wide setting. */
export interface EquipmentField {
  key: Exclude<keyof BoothSettings, SharedKey>;
  label: TKey;
  control: Control;
}

export interface ModuleFields {
  shared?: SharedField[];
  eventOnly?: EventField[];
  equipment?: EquipmentField[];
}

const text = { kind: "text", maxLength: MAX_TEXT_CHARS } as const;
const bool = { kind: "bool" } as const;

const upload = (key: keyof EventOverrides["upload"], label: TKey): EventField => ({
  id: `upload.${key}`,
  label,
  control: bool,
  get: (o) => o.upload[key],
  set: (o, v) => ({ ...o, upload: { ...o.upload, [key]: v === true } }),
});

export const MODULE_FIELDS = {
  session: {
    shared: [
      { key: "countdownSeconds", label: "countdownSeconds", control: { kind: "stepper", min: 1, max: 10 } },
      { key: "shotsPerSession", label: "shotsPerSession", control: { kind: "stepper", min: 1, max: 8 } },
      { key: "delayBetweenShotsMs", label: "delayBetweenShots", control: { kind: "stepper", min: 0, max: MAX_SHOT_DELAY_MS, step: 100 } },
      { key: "photoSlideSeconds", label: "opPhotoSlideSeconds", control: { kind: "stepper", ...PHOTO_SLIDE_SECONDS } },
    ],
    equipment: [
      { key: "maxRetakes", label: "maxRetakes", control: { kind: "stepper", min: 0, max: 5 } },
      { key: "inactivityTimeoutSeconds", label: "inactivityTimeout", control: { kind: "stepper", min: 10, max: 600, step: 10 } },
      { key: "flash", label: "flash", control: bool },
    ],
  },
  video: {
    shared: [
      {
        key: "experience",
        label: "experienceLabel",
        control: {
          kind: "choice",
          options: [
            ["strip", "experienceStrip"],
            ["video", "experienceVideo"],
            ["gif", "experienceGif"],
            ["boomerang", "experienceBoomerang"],
          ],
        },
      },
      { key: "videoSeconds", label: "videoSeconds", control: { kind: "number" } },
      { key: "sessionVideo", label: "opSessionVideo", control: bool },
    ],
  },
  texts: {
    shared: [
      { key: "welcomeText", label: "welcomeText", control: text },
      { key: "startText", label: "opStartText", control: text },
      { key: "thanksText", label: "thanksText", control: text },
    ],
    eventOnly: [
      { id: "phoneText", label: "phoneText", control: text, get: (o) => o.phoneText, set: (o, v) => ({ ...o, phoneText: v as string | null }) },
    ],
    equipment: [
      {
        key: "language",
        label: "language",
        control: { kind: "choice", options: [["es", { text: "Español" }], ["en", { text: "English" }]] },
      },
    ],
  },
  appearance: {
    shared: [{ key: "themeSource", label: "opThemeSource", control: { kind: "choice", options: [["design", "opThemeDesign"], ["veko", "opThemeVeko"]] } }],
    eventOnly: [
      {
        id: "brandingTitle",
        label: "brandingTitle",
        control: text,
        get: (o) => o.branding.title,
        set: (o, v) => ({ ...o, branding: { ...o.branding, title: v as string | null } }),
      },
      {
        id: "accentColor",
        label: "accentColor",
        control: { kind: "text", maxLength: 7 },
        get: (o) => o.branding.accentColor,
        set: (o, v) => ({ ...o, branding: { ...o.branding, accentColor: v as string | null } }),
      },
    ],
  },
  printing: {
    shared: [
      { key: "copies", label: "copies", control: { kind: "stepper", min: 1, max: 10 } },
      { key: "printShowSeconds", label: "opPrintShowSeconds", control: { kind: "number" } },
    ],
    equipment: [
      { key: "printer", label: "printer", control: { kind: "select", source: "printer" } },
      { key: "layoutId", label: "opDefaultTemplate", control: { kind: "select", source: "layout" } },
      { key: "overscanPct", label: "overscan", control: { kind: "number", step: 0.1 } },
      { key: "offsetXPct", label: "offsetX", control: { kind: "number", step: 0.1 } },
      { key: "offsetYPct", label: "offsetY", control: { kind: "number", step: 0.1 } },
    ],
  },
  uploads: {
    eventOnly: [
      upload("strips", "uploadStrips"),
      upload("rawPhotos", "uploadRawPhotos"),
      upload("media", "uploadMedia"),
      upload("sessionVideo", "opUploadSessionVideo"),
    ],
  },
  camera: {
    shared: [{ key: "mode", label: "modeLabel", control: { kind: "choice", options: [["booth", "modeBooth"], ["mirror", "modeMirror"]] } }],
    equipment: [
      { key: "cameraDeviceId", label: "cameraDevice", control: { kind: "select", source: "camera" } },
      { key: "cameraWidth", label: "resolution", control: { kind: "resolution" } },
      { key: "mirrorPreview", label: "mirrorPreview", control: bool },
      { key: "autoStartLastMode", label: "autoStartLastMode", control: bool },
    ],
  },
  mirror: {},
} satisfies Record<string, ModuleFields>;

export type SettingsModuleId = keyof typeof MODULE_FIELDS;
