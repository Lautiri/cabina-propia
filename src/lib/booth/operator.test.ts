import { describe, expect, it } from "vitest";
import { CORNER_SIZE_PX, isOperatorShortcut, isTopLeftCorner, pinLockSeconds, registerCornerTap } from "./operator";

describe("corner tap gesture", () => {
  it("opens on the fifth tap within the window", () => {
    let taps: number[] = [];
    let open = false;
    for (let i = 0; i < 5; i++) ({ taps, open } = registerCornerTap(taps, 1000 + i * 400));
    expect(open).toBe(true);
    expect(taps).toEqual([]);
  });

  it("does not open when taps are too slow", () => {
    let taps: number[] = [];
    let open = false;
    for (let i = 0; i < 5; i++) ({ taps, open } = registerCornerTap(taps, i * 1500));
    expect(open).toBe(false);
  });

  it("four taps are not enough", () => {
    let taps: number[] = [];
    let open = false;
    for (let i = 0; i < 4; i++) ({ taps, open } = registerCornerTap(taps, i * 100));
    expect(open).toBe(false);
  });

  it("detects the top-left corner only", () => {
    expect(isTopLeftCorner(5, 5)).toBe(true);
    expect(isTopLeftCorner(CORNER_SIZE_PX - 1, CORNER_SIZE_PX - 1)).toBe(true);
    expect(isTopLeftCorner(CORNER_SIZE_PX, 5)).toBe(false);
    expect(isTopLeftCorner(5, CORNER_SIZE_PX)).toBe(false);
  });
});

describe("keyboard shortcut", () => {
  it("is Ctrl+Shift+O, case-insensitive", () => {
    expect(isOperatorShortcut({ ctrlKey: true, shiftKey: true, key: "O" })).toBe(true);
    expect(isOperatorShortcut({ ctrlKey: true, shiftKey: true, key: "o" })).toBe(true);
    expect(isOperatorShortcut({ ctrlKey: true, shiftKey: false, key: "o" })).toBe(false);
    expect(isOperatorShortcut({ ctrlKey: false, shiftKey: true, key: "O" })).toBe(false);
  });
});

describe("PIN lockout", () => {
  it("locks after 5 consecutive failures and grows", () => {
    expect(pinLockSeconds(4)).toBe(0);
    expect(pinLockSeconds(5)).toBe(30);
    expect(pinLockSeconds(6)).toBe(30);
    expect(pinLockSeconds(10)).toBe(120);
  });
});
