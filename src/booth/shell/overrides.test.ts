import { describe, expect, it } from "vitest";
import { emptyForm, formToInput } from "../../lib/booth/events";
import { DEFAULT_SETTINGS } from "../../lib/booth/settings";
import { diffOverrides, scopeIssues } from "./overrides";

const base = formToInput(emptyForm("10X15-1")).overrides;

describe("diffOverrides", () => {
  it("is empty when nothing changed", () => {
    expect(diffOverrides(base, { ...base })).toEqual({});
  });

  it("keeps only changed keys, including nested ones, and null to clear", () => {
    const before = { ...base, copies: 2 };
    const after = { ...before, copies: null, startText: "Dale", branding: { ...base.branding, title: "Boda" }, upload: { ...base.upload, media: true } };
    expect(diffOverrides(before, after)).toEqual({ copies: null, startText: "Dale", branding: { title: "Boda" }, upload: { media: true } });
  });
});

describe("scopeIssues", () => {
  it("reports invalid global values", () => {
    expect(Object.keys(scopeIssues({ ...DEFAULT_SETTINGS, countdownSeconds: 99 }, base))).toEqual(["countdownSeconds"]);
  });

  it("validates event values with the same rules, plus colors and event-only texts", () => {
    const issues = scopeIssues(DEFAULT_SETTINGS, {
      ...base,
      copies: Number.NaN,
      phoneText: "x".repeat(81),
      branding: { title: null, accentColor: "red" },
    });
    expect(Object.keys(issues).sort()).toEqual(["accentColor", "copies", "phoneText"]);
  });
});
