import { describe, expect, it } from "vitest";
import { defaultFilters, hasActiveFilters, toGalleryFilter } from "./filters";

const NOW = Date.UTC(2026, 0, 1, 15, 30);

describe("console filters", () => {
  it("defaults mean no restriction beyond the active event", () => {
    const f = toGalleryFilter(defaultFilters, { now: NOW, eventId: 4, tzOffsetMinutes: 0 });
    expect(f).toEqual({ scope: 4, view: "active" });
    expect(hasActiveFilters(defaultFilters)).toBe(false);
  });

  it("no event means the whole gallery of the booth", () => {
    expect(toGalleryFilter(defaultFilters, { now: NOW, eventId: null, tzOffsetMinutes: 0 }).scope).toBe("all");
  });

  it("time presets resolve against the clock and the operator's timezone", () => {
    const last = toGalleryFilter({ ...defaultFilters, range: "hour" }, { now: NOW, eventId: 1, tzOffsetMinutes: 0 });
    expect(last).toMatchObject({ fromMs: NOW - 3_600_000 });
    // Buenos Aires is UTC-3 (offset 180 as in Date#getTimezoneOffset): local midnight is 03:00Z.
    const today = toGalleryFilter({ ...defaultFilters, range: "today" }, { now: NOW, eventId: 1, tzOffsetMinutes: 180 });
    expect(today.fromMs).toBe(Date.UTC(2026, 0, 1, 3, 0));
  });

  it("tri-state flags only appear when set, and the trash flips the view", () => {
    const f = toGalleryFilter(
      { ...defaultFilters, printed: "no", uploaded: "yes", failed: "yes", favorite: true, source: "manual", layoutId: "L1", trash: true },
      { now: NOW, eventId: 1, tzOffsetMinutes: 0 },
    );
    expect(f).toEqual({ scope: 1, view: "trash", printed: false, uploaded: true, failed: true, favorite: true, source: "manual", layoutId: "L1" });
  });

  it("custom ranges pass through", () => {
    const f = toGalleryFilter({ ...defaultFilters, range: "custom", fromMs: 5, toMs: 9 }, { now: NOW, eventId: 1, tzOffsetMinutes: 0 });
    expect([f.fromMs, f.toMs]).toEqual([5, 9]);
  });
});
