import { describe, expect, it } from "vitest";
import { errorKindKey, formatDuration, formatHour, formatPercent, formatRolls, hourlyBars } from "./stats";

describe("hourly bars", () => {
  it("scales to the busiest hour and always has 24 bars", () => {
    const hourly = Array.from({ length: 24 }, () => 0);
    hourly[20] = 10;
    hourly[21] = 5;
    const bars = hourlyBars(hourly);
    expect(bars).toHaveLength(24);
    expect(bars[20]).toEqual({ hour: 20, count: 10, pct: 100 });
    expect(bars[21].pct).toBe(50);
    expect(bars[3].pct).toBe(0);
  });

  it("handles no data and short arrays without NaN", () => {
    expect(hourlyBars(Array.from({ length: 24 }, () => 0)).every((b) => b.pct === 0)).toBe(true);
    const bars = hourlyBars([2]);
    expect(bars).toHaveLength(24);
    expect(bars[0].pct).toBe(100);
    expect(bars[5].count).toBe(0);
  });
});

describe("formatters", () => {
  it("formats percent, duration, hour and rolls", () => {
    expect(formatPercent(0.6)).toBe("60%");
    expect(formatPercent(0)).toBe("0%");
    expect(formatDuration(90)).toBe("1:30");
    expect(formatDuration(5.4)).toBe("0:05");
    expect(formatDuration(null)).toBe("-");
    expect(formatHour(9)).toBe("09:00");
    expect(formatHour(null)).toBe("-");
    expect(formatRolls(1.5)).toBe("1.5");
    expect(formatRolls(2)).toBe("2");
    expect(formatRolls(0.3333)).toBe("0.3");
  });
});

describe("error kinds", () => {
  it("maps known kinds and falls back to other", () => {
    expect(errorKindKey("camera")).toBe("errorKindCamera");
    expect(errorKindKey("print")).toBe("errorKindPrint");
    expect(errorKindKey("whatever")).toBe("errorKindUnknown");
  });
});
