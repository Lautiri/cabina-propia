import { describe, expect, it } from "vitest";
import { DEFAULT_SETTINGS, parseSettings, validateSettings } from "../booth/settings";
import { DEFAULT_MIRROR, isValidRoi, mergeMirror, validateMirror } from "./settings";

const fields = (m: unknown) => validateMirror(m).map((i) => i.field);

describe("mirror settings validation", () => {
  it("defaults are valid", () => {
    expect(validateMirror(DEFAULT_MIRROR)).toEqual([]);
  });

  it("needs at least one known source", () => {
    expect(fields({ ...DEFAULT_MIRROR, sources: [] })).toEqual(["mirror.sources"]);
    expect(fields({ ...DEFAULT_MIRROR, sources: ["telepathy"] })).toEqual(["mirror.sources"]);
  });

  it("requires serial details only when serial is enabled", () => {
    expect(validateMirror({ ...DEFAULT_MIRROR, serialPort: "", serialToken: "" })).toEqual([]);
    expect(fields({ ...DEFAULT_MIRROR, sources: ["serial"], serialPort: " ", serialToken: "" })).toEqual(["mirror.serialPort", "mirror.serialToken"]);
  });

  it("requires keys only when the keyboard is enabled", () => {
    expect(fields({ ...DEFAULT_MIRROR, keys: [] })).toEqual(["mirror.keys"]);
    expect(fields({ ...DEFAULT_MIRROR, keys: [""] })).toEqual(["mirror.keys"]);
    expect(validateMirror({ ...DEFAULT_MIRROR, sources: ["presence"], keys: [] })).toEqual([]);
  });

  it("checks numeric ranges, baud rate and ROI, naming each field like Rust does", () => {
    const bad = {
      ...DEFAULT_MIRROR,
      debounceMs: 1,
      serialBaud: 1234,
      presenceSensitivity: 101,
      presenceRoi: { x: 0.9, y: 0, w: 0.5, h: 1 },
      presenceDwellMs: 5,
      presenceLeaveMs: 5,
      cooldownSeconds: 301,
    };
    expect(fields(bad)).toEqual([
      "mirror.debounceMs",
      "mirror.serialBaud",
      "mirror.presenceSensitivity",
      "mirror.presenceRoi",
      "mirror.presenceDwellMs",
      "mirror.presenceLeaveMs",
      "mirror.cooldownSeconds",
    ]);
  });

  it("rejects non-integers, NaN and wrong types", () => {
    expect(fields({ ...DEFAULT_MIRROR, debounceMs: 100.5, cooldownSeconds: Number.NaN, print: "yes" })).toEqual([
      "mirror.debounceMs",
      "mirror.cooldownSeconds",
      "mirror.print",
    ]);
    expect(fields(null)).toEqual(["mirror"]);
  });

  it("validates the ROI geometry", () => {
    expect(isValidRoi({ x: 0.25, y: 0.1, w: 0.5, h: 0.8 })).toBe(true);
    expect(isValidRoi({ x: 0, y: 0, w: 0, h: 1 })).toBe(false);
    expect(isValidRoi({ x: Number.NaN, y: 0, w: 1, h: 1 })).toBe(false);
    expect(isValidRoi(undefined)).toBe(false);
  });

  it("merges partial stored data over the defaults", () => {
    expect(mergeMirror({ cooldownSeconds: 30 })).toEqual({ ...DEFAULT_MIRROR, cooldownSeconds: 30 });
    expect(mergeMirror("garbage")).toEqual(DEFAULT_MIRROR);
  });
});

describe("launcher and mode fields inside the booth settings", () => {
  it("default to the booth with auto-start off", () => {
    expect(DEFAULT_SETTINGS.mode).toBe("booth");
    expect(DEFAULT_SETTINGS.autoStartLastMode).toBe(false);
    expect(validateSettings(DEFAULT_SETTINGS).ok).toBe(true);
  });

  it("rejects an unknown mode and a non-boolean auto-start", () => {
    const r = validateSettings({ ...DEFAULT_SETTINGS, mode: "kiosk", autoStartLastMode: "yes" });
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.issues.map((i) => i.field)).toEqual(["mode", "autoStartLastMode"]);
  });

  it("reports mirror problems and keeps stored settings from before the mirror usable", () => {
    const r = validateSettings({ ...DEFAULT_SETTINGS, mirror: { ...DEFAULT_MIRROR, sources: [] } });
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.issues.map((i) => i.field)).toEqual(["mirror"]);
    const old = { countdownSeconds: 5, language: "en" };
    const parsed = parseSettings(old);
    expect(parsed.countdownSeconds).toBe(5);
    expect(parsed.mode).toBe("booth");
    expect(parsed.mirror).toEqual(DEFAULT_MIRROR);
  });

  it("completes a partially stored mirror object with defaults", () => {
    expect(parseSettings({ mirror: { cooldownSeconds: 25 } }).mirror.cooldownSeconds).toBe(25);
    expect(parseSettings({ mirror: { cooldownSeconds: 9999 } })).toEqual(DEFAULT_SETTINGS);
  });
});
