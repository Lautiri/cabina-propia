import { describe, expect, it } from "vitest";
import { defaultMode, resolveLaunch } from "./launcher";

describe("resolveLaunch", () => {
  it("shows the launcher by default", () => {
    expect(resolveLaunch({ autoStartLastMode: false, lastMode: "mirror", boot: true })).toEqual({ screen: "launcher" });
  });

  it("auto-starts the remembered mode at boot", () => {
    expect(resolveLaunch({ autoStartLastMode: true, lastMode: "mirror", boot: true })).toEqual({ screen: "mode", mode: "mirror" });
    expect(resolveLaunch({ autoStartLastMode: true, lastMode: "booth", boot: true })).toEqual({ screen: "mode", mode: "booth" });
  });

  it("returning to the launcher from a mode never auto-starts again", () => {
    expect(resolveLaunch({ autoStartLastMode: true, lastMode: "mirror", boot: false })).toEqual({ screen: "launcher" });
  });

  it("falls back to the launcher when nothing valid is remembered", () => {
    for (const lastMode of [null, undefined, "", "kiosk", 3, {}]) {
      expect(resolveLaunch({ autoStartLastMode: true, lastMode, boot: true })).toEqual({ screen: "launcher" });
    }
  });
});

describe("defaultMode", () => {
  it("uses the effective mode, defaulting to booth", () => {
    expect(defaultMode("mirror")).toBe("mirror");
    expect(defaultMode(undefined)).toBe("booth");
    expect(defaultMode("nope")).toBe("booth");
  });
});
