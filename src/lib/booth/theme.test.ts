import { describe, expect, it } from "vitest";
import fixture from "../../../fixtures/theme-contract.json";
import { contrastRatio, parseTheme, resolveTheme, themeVars, VEKO_THEME, type EventTheme } from "./theme";

const custom: EventTheme = { ...VEKO_THEME, bg: "#000000", swatches: ["#000000"] };

describe("event theme", () => {
  it("VEKO matches the shared fixture and parses", () => {
    expect(VEKO_THEME).toEqual(fixture.veko);
    expect(parseTheme(fixture.veko)).toEqual(VEKO_THEME);
  });

  it.each(fixture.invalid)("rejects: $name", ({ patch }) => {
    expect(parseTheme({ ...fixture.veko, ...patch })).toBeNull();
  });

  it("rejects junk", () => {
    for (const v of [null, undefined, "x", {}, { ...VEKO_THEME, swatches: "#000000" }]) expect(parseTheme(v)).toBeNull();
  });

  it("computes WCAG contrast", () => {
    expect(contrastRatio("#000000", "#ffffff")).toBeCloseTo(21);
    expect(contrastRatio("x", "#ffffff")).toBeNull();
  });

  it("uses the design theme only when asked for and available", () => {
    expect(resolveTheme({ themeSource: "design", theme: custom })).toBe(custom);
    expect(resolveTheme({ themeSource: "veko", theme: custom })).toBe(VEKO_THEME);
    expect(resolveTheme({ themeSource: "design", theme: null })).toBe(VEKO_THEME);
  });

  it("maps a theme to CSS custom properties", () => {
    expect(themeVars(VEKO_THEME)).toEqual({
      "--th-bg": "#b80d1a",
      "--th-ink": "#ffffff",
      "--th-accent": "#16241c",
      "--th-accent-ink": "#ffffff",
      "--th-secondary": "#ffb800",
      "--th-mirror": "#e23333",
      "--th-mirror-ink": "#ffffff",
    });
  });
});
