import { describe, expect, it } from "vitest";
import { actionForKey, SHORTCUTS } from "./shortcuts";

const key = (k: string, over: Partial<Parameters<typeof actionForKey>[0]> = {}) => ({ key: k, ctrlKey: false, shiftKey: false, altKey: false, metaKey: false, typing: false, ...over });

describe("console shortcuts", () => {
  it("maps the documented keys", () => {
    expect(actionForKey(key(" "))).toBe("shoot");
    expect(actionForKey(key("Enter"))).toBe("shoot");
    expect(actionForKey(key("p"))).toBe("reprint");
    expect(actionForKey(key("Delete"))).toBe("delete");
    expect(actionForKey(key("a", { ctrlKey: true }))).toBe("selectAll");
    expect(actionForKey(key("Escape"))).toBe("clear");
    expect(actionForKey(key("f"))).toBe("favorite");
    expect(actionForKey(key("q"))).toBe("qr");
    expect(actionForKey(key("r"))).toBe("recompose");
    expect(actionForKey(key("z", { ctrlKey: true }))).toBe("undo");
  });

  it("is silent while typing in a field, except Escape", () => {
    expect(actionForKey(key("p", { typing: true }))).toBeNull();
    expect(actionForKey(key("Escape", { typing: true }))).toBe("clear");
  });

  it("ignores unknown keys and stray modifiers", () => {
    expect(actionForKey(key("x"))).toBeNull();
    expect(actionForKey(key("p", { ctrlKey: true }))).toBeNull();
  });

  it("every action advertises a label so the shortcut is visible", () => {
    expect(new Set(SHORTCUTS.map((s) => s.action)).size).toBe(SHORTCUTS.length);
    for (const s of SHORTCUTS) expect(s.label.length).toBeGreaterThan(0);
  });
});
