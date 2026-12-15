import { describe, expect, it } from "vitest";
import { DEFAULT_SETTINGS, SCHEMA_VERSION, parseSettings, validateSettings } from "./settings";

describe("booth settings", () => {
  it("defaults validate and carry the schema version", () => {
    expect(validateSettings(DEFAULT_SETTINGS)).toEqual({ ok: true, value: DEFAULT_SETTINGS });
    expect(DEFAULT_SETTINGS.schemaVersion).toBe(SCHEMA_VERSION);
  });

  it("reports every invalid field with its name", () => {
    const r = validateSettings({ ...DEFAULT_SETTINGS, countdownSeconds: 0, copies: 11, language: "fr" });
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.issues.map((i) => i.field)).toEqual(["countdownSeconds", "copies", "language"]);
  });

  it("rejects wrong types and non-finite numbers", () => {
    const r = validateSettings({ ...DEFAULT_SETTINGS, flash: "yes", overscanPct: Number.NaN, welcomeText: 4 });
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.issues.map((i) => i.field)).toEqual(["flash", "overscanPct", "welcomeText"]);
  });

  it("rejects non-integers where integers are required", () => {
    const r = validateSettings({ ...DEFAULT_SETTINGS, shotsPerSession: 2.5 });
    expect(r.ok).toBe(false);
  });

  it("enforces boundaries inclusively", () => {
    expect(validateSettings({ ...DEFAULT_SETTINGS, countdownSeconds: 10, shotsPerSession: 1, maxRetakes: 0 }).ok).toBe(true);
    expect(validateSettings({ ...DEFAULT_SETTINGS, countdownSeconds: 11 }).ok).toBe(false);
    expect(validateSettings({ ...DEFAULT_SETTINGS, offsetXPct: -10, offsetYPct: 10 }).ok).toBe(true);
    expect(validateSettings({ ...DEFAULT_SETTINGS, offsetXPct: -10.1 }).ok).toBe(false);
    expect(validateSettings({ ...DEFAULT_SETTINGS, inactivityTimeoutSeconds: 9 }).ok).toBe(false);
  });

  it("limits guest texts to 80 characters", () => {
    expect(validateSettings({ ...DEFAULT_SETTINGS, welcomeText: "a".repeat(80) }).ok).toBe(true);
    expect(validateSettings({ ...DEFAULT_SETTINGS, welcomeText: "a".repeat(81) }).ok).toBe(false);
  });

  it("parseSettings fills missing fields with defaults and falls back when stored data is invalid", () => {
    expect(parseSettings({ countdownSeconds: 5 }).countdownSeconds).toBe(5);
    expect(parseSettings({ countdownSeconds: 5 }).shotsPerSession).toBe(DEFAULT_SETTINGS.shotsPerSession);
    expect(parseSettings({ countdownSeconds: 99 })).toEqual(DEFAULT_SETTINGS);
    expect(parseSettings(null)).toEqual(DEFAULT_SETTINGS);
    expect(parseSettings("junk")).toEqual(DEFAULT_SETTINGS);
  });
});
