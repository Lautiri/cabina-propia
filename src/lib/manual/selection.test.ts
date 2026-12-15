import { describe, expect, it } from "vitest";
import { emptySelection, reduceSelection, selectedList, type Selection, type SelectionEvent } from "./selection";

const order = [10, 9, 8, 7, 6, 5];
const run = (events: SelectionEvent[], from: Selection = emptySelection) => events.reduce(reduceSelection, from);

describe("console selection reducer", () => {
  it("a plain click selects only that item and anchors the range", () => {
    const s = run([{ type: "click", id: 9 }, { type: "click", id: 7 }]);
    expect(selectedList(s)).toEqual([7]);
    expect(s.anchor).toBe(7);
  });

  it("toggle adds and removes without touching the rest", () => {
    const s = run([{ type: "toggle", id: 9 }, { type: "toggle", id: 7 }, { type: "toggle", id: 9 }]);
    expect(selectedList(s)).toEqual([7]);
  });

  it("shift-click selects the visible range from the anchor in either direction", () => {
    const down = run([{ type: "click", id: 9 }, { type: "range", id: 6, order }]);
    expect(selectedList(down).sort((a, b) => b - a)).toEqual([9, 8, 7, 6]);
    const up = run([{ type: "click", id: 6 }, { type: "range", id: 9, order }]);
    expect(selectedList(up).sort((a, b) => b - a)).toEqual([9, 8, 7, 6]);
    expect(up.anchor).toBe(6);
  });

  it("a range keeps the earlier ctrl-selection and falls back to a single click without an anchor", () => {
    const s = run([{ type: "click", id: 10 }, { type: "toggle", id: 6 }, { type: "range", id: 8, order }]);
    expect(selectedList(s).sort((a, b) => b - a)).toEqual([10, 8, 7, 6]);
    expect(selectedList(run([{ type: "range", id: 8, order }]))).toEqual([8]);
  });

  it("an anchor that scrolled out of the list makes the range a plain click", () => {
    const s = run([{ type: "click", id: 99 }, { type: "range", id: 8, order }]);
    expect(selectedList(s)).toEqual([99, 8]);
  });

  it("select all and clear", () => {
    const all = run([{ type: "all", order }]);
    expect(all.ids.size).toBe(6);
    expect(run([{ type: "clear" }], all)).toEqual(emptySelection);
  });

  it("prune drops ids that left the list (deleted, filtered out) and an orphaned anchor", () => {
    const s = run([{ type: "click", id: 9 }, { type: "range", id: 8, order }, { type: "prune", present: [8, 7] }]);
    expect(selectedList(s)).toEqual([8]);
    expect(s.anchor).toBeNull();
  });

  it("returns the same object when nothing changes, so React skips the render", () => {
    const s = run([{ type: "toggle", id: 1 }]);
    expect(reduceSelection(s, { type: "prune", present: [1, 2] })).toBe(s);
    expect(reduceSelection(emptySelection, { type: "clear" })).toBe(emptySelection);
  });
});
