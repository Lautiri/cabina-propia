import { describe, expect, it } from "vitest";
import { defaultTemplate, type Layer } from "../booth/template";
import { duplicateLayer, newPhoto, newText } from "./layers";
import { canRedo, canUndo, editorReducer, initEditor, isDirty, type EditorAction, type EditorState } from "./reducer";

const start = () => initEditor(defaultTemplate());
const run = (s: EditorState, ...actions: EditorAction[]) => actions.reduce(editorReducer, s);
const layer = (s: EditorState, id: string) => s.doc.layers.find((l) => l.id === id) as Layer;
const ids = (s: EditorState) => s.doc.layers.map((l) => l.id);
const photos = (s: EditorState) => s.doc.layers.flatMap((l) => (l.type === "photo" ? [l.photo] : []));

describe("editor reducer", () => {
  it("starts clean with nothing to undo", () => {
    const s = start();
    expect([isDirty(s), canUndo(s), canRedo(s), s.selected]).toEqual([false, false, false, null]);
  });

  it("selects without creating history", () => {
    const s = run(start(), { type: "select", id: "photo-2" });
    expect(s.selected).toBe("photo-2");
    expect(canUndo(s)).toBe(false);
  });

  it("undoes and redoes a change and tracks dirtiness", () => {
    const changed = run(start(), { type: "patch", id: "photo-1", patch: { x: 10 } });
    expect(isDirty(changed)).toBe(true);
    const undone = run(changed, { type: "undo" });
    expect(layer(undone, "photo-1").x).toBe(45);
    expect(isDirty(undone)).toBe(false);
    expect(layer(run(undone, { type: "redo" }), "photo-1").x).toBe(10);
  });

  it("drops the redo stack on a new change", () => {
    const s = run(start(), { type: "patch", id: "photo-1", patch: { x: 1 } }, { type: "undo" }, { type: "patch", id: "photo-1", patch: { x: 2 } });
    expect(canRedo(s)).toBe(false);
  });

  it("ignores changes that change nothing", () => {
    expect(canUndo(run(start(), { type: "patch", id: "photo-1", patch: { x: 45 } }))).toBe(false);
    expect(canUndo(run(start(), { type: "patch", id: "nope", patch: { x: 1 } }))).toBe(false);
  });

  it("folds one gesture into one undo step", () => {
    const drag = (opacity: number): EditorAction => ({ type: "patch", id: "photo-1", patch: { opacity }, gesture: "opacity:photo-1" });
    const s = run(start(), drag(0.8), drag(0.6), drag(0.4), { type: "endGesture" }, drag(0.2));
    const once = run(s, { type: "undo" });
    expect(layer(once, "photo-1").opacity).toBe(0.4);
    expect(layer(run(once, { type: "undo" }), "photo-1").opacity).toBe(1);
  });

  it("adds text on top and selects it, photo boxes go under the design", () => {
    const s = run(start(), { type: "add", layer: newText("t", "Hi") });
    expect(ids(s).slice(-1)[0]).toBe("t");
    expect(s.selected).toBe("t");
    const p = run(s, { type: "add", layer: newPhoto("p", s.doc) });
    expect(ids(p).indexOf("p")).toBe(ids(p).indexOf("design") - 1);
    expect(layer(p, "p")).toMatchObject({ type: "photo", photo: 3 });
  });

  it("does not add beyond the layer limit", () => {
    let s = start();
    for (let i = 0; i < 70; i++) s = run(s, { type: "add", layer: newText(`t${i}`, "x") });
    expect(s.doc.layers).toHaveLength(60);
  });

  it("duplicates above the source with an offset", () => {
    const base = start();
    const copy = duplicateLayer(base.doc, layer(base, "photo-1"), "c");
    const s = run(base, { type: "add", layer: copy, above: "photo-1" });
    expect(ids(s).indexOf("c")).toBe(ids(s).indexOf("photo-1") + 1);
    expect(layer(s, "c")).toMatchObject({ x: 69, y: 99, photo: 3, locked: false });
  });

  it("renumbers the photos when a photo box is deleted", () => {
    const s = run(start(), { type: "select", id: "photo-2" }, { type: "delete", id: "photo-2" });
    expect(photos(s)).toEqual([0, 1]);
    expect(s.selected).toBeNull();
    expect(photos(run(s, { type: "undo" }))).toEqual([0, 1, 2]);
  });

  it("reorders within bounds", () => {
    const s = run(start(), { type: "reorder", id: "photo-1", by: 1 });
    expect(ids(s).slice(1, 3)).toEqual(["photo-2", "photo-1"]);
    expect(canUndo(run(start(), { type: "reorder", id: "design", by: 1 }))).toBe(false);
  });

  it("sets the background color, creating the layer when missing", () => {
    const s = run(start(), { type: "background", color: "#000000" });
    expect(layer(s, "background")).toMatchObject({ color: "#000000" });
    const without = run(start(), { type: "delete", id: "background" }, { type: "background", color: "#111111" });
    expect(without.doc.layers[0]).toMatchObject({ type: "background", color: "#111111", locked: true });
  });

  it("drops the selection when undo removes the selected layer", () => {
    const s = run(start(), { type: "add", layer: newText("t", "Hi") }, { type: "undo" });
    expect(s.selected).toBeNull();
  });

  it("is clean after saving, and stays dirty if edited while saving", () => {
    const changed = run(start(), { type: "patch", id: "photo-1", patch: { x: 10 } });
    const sent = changed.doc;
    const returned = structuredClone(sent);
    expect(isDirty(run(changed, { type: "saved", sent, doc: returned }))).toBe(false);
    const later = run(changed, { type: "patch", id: "photo-1", patch: { x: 20 } }, { type: "saved", sent, doc: returned });
    expect(isDirty(later)).toBe(true);
    expect(layer(later, "photo-1").x).toBe(20);
  });

  it("load replaces the document and clears history", () => {
    const s = run(start(), { type: "patch", id: "photo-1", patch: { x: 1 } }, { type: "load", doc: defaultTemplate() });
    expect([isDirty(s), canUndo(s)]).toEqual([false, false]);
  });
});
