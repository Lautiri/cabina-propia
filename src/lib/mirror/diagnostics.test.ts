import { describe, expect, it } from "vitest";
import { initialDiag, MAX_LOG, reduceDiag } from "./diagnostics";
import { formatKeyList, parseKeyList, shouldForwardKey } from "./triggers";

describe("trigger diagnostics", () => {
  it("scores replace the reading and are clamped", () => {
    let s = reduceDiag(initialDiag, { type: "score", score: 0.4, present: true });
    expect(s).toMatchObject({ score: 0.4, present: true });
    s = reduceDiag(s, { type: "score", score: 7, present: false });
    expect(s).toMatchObject({ score: 1, present: false });
    expect(reduceDiag(s, { type: "score", score: -1, present: false }).score).toBe(0);
  });

  it("logs triggers newest first and caps the list", () => {
    let s = initialDiag;
    for (let i = 0; i < MAX_LOG + 5; i++) s = reduceDiag(s, { type: "trigger", source: "keyboard", at: i, detail: "Enter" });
    expect(s.log).toHaveLength(MAX_LOG);
    expect(s.log[0].at).toBe(MAX_LOG + 4);
    expect(new Set(s.log.map((e) => e.id)).size).toBe(MAX_LOG);
  });

  it("tracks the serial link only", () => {
    expect(reduceDiag(initialDiag, { type: "link", source: "serial", connected: true, detail: null }).serialConnected).toBe(true);
    expect(reduceDiag(initialDiag, { type: "link", source: "keyboard", connected: true, detail: null }).serialConnected).toBeNull();
  });
});

describe("key forwarding", () => {
  const key = (k: string, extra: object = {}) => ({ key: k, repeat: false, ctrlKey: false, altKey: false, metaKey: false, ...extra });

  it("forwards plain presses", () => {
    expect(shouldForwardKey(key("Enter"))).toBe(true);
    expect(shouldForwardKey(key(" "))).toBe(true);
  });

  it("drops auto-repeat, shortcuts and bare modifiers", () => {
    expect(shouldForwardKey(key("Enter", { repeat: true }))).toBe(false);
    expect(shouldForwardKey(key("o", { ctrlKey: true }))).toBe(false);
    expect(shouldForwardKey(key("Shift"))).toBe(false);
  });

  it("parses and formats the key list the operator types", () => {
    expect(parseKeyList(" a, Enter ,space,, F13 ")).toEqual(["a", "Enter", " ", "F13"]);
    expect(parseKeyList("")).toEqual([]);
    expect(formatKeyList([" ", "Enter"])).toBe("Space, Enter");
    expect(parseKeyList(formatKeyList([" ", "x"]))).toEqual([" ", "x"]);
  });
});
