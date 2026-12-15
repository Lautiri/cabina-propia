/** Mirrors `src-tauri/src/booth/mirror.rs`; Rust stays the source of truth on save. */

export type AppMode = "booth" | "mirror";
export type TriggerKind = "keyboard" | "serial" | "presence";

export const APP_MODES: readonly AppMode[] = ["booth", "mirror"];
export const TRIGGER_KINDS: readonly TriggerKind[] = ["keyboard", "serial", "presence"];
export const BAUD_RATES = [1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200] as const;

/** Region of interest as fractions of the frame, in the orientation the operator sees. */
export interface Roi {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface MirrorSettings {
  sources: TriggerKind[];
  /** `KeyboardEvent.key` values that count as the button. */
  keys: string[];
  debounceMs: number;
  serialPort: string;
  serialBaud: number;
  serialToken: string;
  presenceSensitivity: number;
  presenceRoi: Roi;
  presenceDwellMs: number;
  presenceLeaveMs: number;
  /** Seconds after a session during which new triggers are ignored. */
  cooldownSeconds: number;
  print: boolean;
  posePrompts: boolean;
  sound: boolean;
}

export const FULL_ROI: Roi = { x: 0, y: 0, w: 1, h: 1 };

export const DEFAULT_MIRROR: MirrorSettings = {
  sources: ["keyboard"],
  keys: [" ", "Enter"],
  debounceMs: 300,
  serialPort: "",
  serialBaud: 9600,
  serialToken: "TRIGGER",
  presenceSensitivity: 50,
  presenceRoi: FULL_ROI,
  presenceDwellMs: 800,
  presenceLeaveMs: 3000,
  cooldownSeconds: 10,
  print: false,
  posePrompts: true,
  sound: true,
};

export const isAppMode = (v: unknown): v is AppMode => typeof v === "string" && (APP_MODES as readonly string[]).includes(v);

const inRange = (v: unknown, min: number, max: number): v is number =>
  typeof v === "number" && Number.isInteger(v) && v >= min && v <= max;

export function isValidRoi(r: unknown): r is Roi {
  if (typeof r !== "object" || r === null) return false;
  const { x, y, w, h } = r as Record<string, unknown>;
  if (![x, y, w, h].every((n) => typeof n === "number" && Number.isFinite(n))) return false;
  const [rx, ry, rw, rh] = [x, y, w, h] as number[];
  return rx >= 0 && ry >= 0 && rw >= 0.05 && rh >= 0.05 && rx + rw <= 1.0001 && ry + rh <= 1.0001;
}

export interface MirrorIssue {
  /** Same dotted names Rust reports, e.g. `mirror.keys`. */
  field: string;
  message: string;
}

/** Returns every problem; an empty list means valid. Serial and keyboard fields only matter when enabled. */
export function validateMirror(input: unknown): MirrorIssue[] {
  if (typeof input !== "object" || input === null) return [{ field: "mirror", message: "must be an object" }];
  const m = input as Record<string, unknown>;
  const issues: MirrorIssue[] = [];
  const bad = (field: string, message: string) => issues.push({ field: `mirror.${field}`, message });
  const sources = Array.isArray(m.sources) ? m.sources : null;
  if (!sources || sources.length === 0 || !sources.every((s) => (TRIGGER_KINDS as readonly unknown[]).includes(s))) {
    bad("sources", "choose at least one trigger source");
  }
  const has = (k: TriggerKind) => sources?.includes(k) ?? false;
  const keys = Array.isArray(m.keys) ? m.keys : null;
  if (has("keyboard") && (!keys || keys.length === 0 || !keys.every((k) => typeof k === "string" && k.length > 0 && [...k].length <= 32))) {
    bad("keys", "needs 1+ keys of up to 32 characters");
  }
  if (!inRange(m.debounceMs, 50, 5000)) bad("debounceMs", "must be between 50 and 5000");
  if (has("serial")) {
    if (typeof m.serialPort !== "string" || m.serialPort.trim() === "") bad("serialPort", "is required for the serial source");
    if (typeof m.serialToken !== "string" || m.serialToken.trim() === "" || [...m.serialToken].length > 64) {
      bad("serialToken", "must be 1 to 64 characters");
    }
  }
  if (!(BAUD_RATES as readonly unknown[]).includes(m.serialBaud)) bad("serialBaud", "unsupported baud rate");
  if (!inRange(m.presenceSensitivity, 0, 100)) bad("presenceSensitivity", "must be between 0 and 100");
  if (!isValidRoi(m.presenceRoi)) bad("presenceRoi", "must stay inside the frame");
  if (!inRange(m.presenceDwellMs, 100, 10_000)) bad("presenceDwellMs", "must be between 100 and 10000");
  if (!inRange(m.presenceLeaveMs, 500, 60_000)) bad("presenceLeaveMs", "must be between 500 and 60000");
  if (!inRange(m.cooldownSeconds, 0, 300)) bad("cooldownSeconds", "must be at most 300");
  for (const f of ["print", "posePrompts", "sound"] as const) {
    if (typeof m[f] !== "boolean") bad(f, "must be true or false");
  }
  return issues;
}

/** Stored (possibly partial) mirror settings merged over the defaults. */
export function mergeMirror(stored: unknown): MirrorSettings {
  if (typeof stored !== "object" || stored === null) return DEFAULT_MIRROR;
  return { ...DEFAULT_MIRROR, ...(stored as object) };
}
