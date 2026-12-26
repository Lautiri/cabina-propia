/** Document state with undo and redo. Selection is not part of history. */
import { MAX_LAYERS, STRIP_HEIGHT, STRIP_WIDTH, type Layer, type TemplateDoc } from "../booth/template";

export const MAX_HISTORY = 100;

/** Any subset of the properties a layer of some type can hold. */
export type LayerPatch = Partial<Omit<Layer, "id" | "type">> &
  Partial<{ color: string; photo: number; radius: number; text: string; font: "anton" | "jakarta"; fontSize: number }>;

export interface EditorState {
  doc: TemplateDoc;
  /** What is stored in the booth. */
  saved: TemplateDoc;
  past: TemplateDoc[];
  future: TemplateDoc[];
  selected: string | null;
  /** Key of the running gesture: further patches with it extend the same undo step. */
  gesture: string | null;
}

export type EditorAction =
  | { type: "load"; doc: TemplateDoc }
  | { type: "select"; id: string | null }
  | { type: "patch"; id: string; patch: LayerPatch; gesture?: string }
  | { type: "endGesture" }
  | { type: "add"; layer: Layer; above?: string }
  | { type: "delete"; id: string }
  | { type: "reorder"; id: string; by: 1 | -1 }
  | { type: "background"; color: string; gesture?: string }
  | { type: "undo" }
  | { type: "redo" }
  | { type: "saved"; sent: TemplateDoc; doc: TemplateDoc };

export const initEditor = (doc: TemplateDoc): EditorState => ({ doc, saved: doc, past: [], future: [], selected: null, gesture: null });

export const isDirty = (s: EditorState) => s.doc !== s.saved;
export const canUndo = (s: EditorState) => s.past.length > 0;
export const canRedo = (s: EditorState) => s.future.length > 0;

function commit(s: EditorState, layers: Layer[], gesture: string | null = null): EditorState {
  const extends_ = gesture !== null && gesture === s.gesture;
  return {
    ...s,
    doc: { ...s.doc, layers },
    past: extends_ ? s.past : [...s.past.slice(1 - MAX_HISTORY), s.doc],
    future: [],
    gesture,
  };
}

const keepSelection = (s: EditorState): EditorState =>
  s.selected && !s.doc.layers.some((l) => l.id === s.selected) ? { ...s, selected: null } : s;

/** Closes the gap a removed photo number leaves. */
function renumber(layers: Layer[], removed: Layer): Layer[] {
  if (removed.type !== "photo" || layers.some((l) => l.type === "photo" && l.photo === removed.photo)) return layers;
  return layers.map((l) => (l.type === "photo" && l.photo > removed.photo ? { ...l, photo: l.photo - 1 } : l));
}

export function editorReducer(s: EditorState, a: EditorAction): EditorState {
  const { layers } = s.doc;
  switch (a.type) {
    case "load":
      return initEditor(a.doc);
    case "select":
      return { ...s, selected: a.id, gesture: null };
    case "endGesture":
      return s.gesture === null ? s : { ...s, gesture: null };
    case "patch": {
      const current = layers.find((l) => l.id === a.id);
      if (!current || Object.entries(a.patch).every(([k, v]) => current[k as keyof Layer] === v)) return s;
      return commit(s, layers.map((l) => (l === current ? ({ ...l, ...a.patch } as Layer) : l)), a.gesture ?? null);
    }
    case "add": {
      if (layers.length >= MAX_LAYERS) return s;
      // A new photo box goes under the event design, which frames the photos.
      const anchor = a.above
        ? layers.findIndex((l) => l.id === a.above) + 1
        : a.layer.type === "photo"
          ? layers.findIndex((l) => l.type === "design")
          : -1;
      const next = [...layers];
      next.splice(anchor < 0 ? layers.length : anchor, 0, a.layer);
      return { ...commit(s, next), selected: a.layer.id };
    }
    case "delete": {
      const removed = layers.find((l) => l.id === a.id);
      if (!removed) return s;
      return keepSelection(commit(s, renumber(layers.filter((l) => l !== removed), removed)));
    }
    case "reorder": {
      const from = layers.findIndex((l) => l.id === a.id);
      const to = from + a.by;
      if (from < 0 || to < 0 || to >= layers.length) return s;
      const next = [...layers];
      [next[from], next[to]] = [next[to], next[from]];
      return commit(s, next);
    }
    case "background": {
      const current = layers.find((l) => l.type === "background");
      if (current) return editorReducer(s, { type: "patch", id: current.id, patch: { color: a.color }, gesture: a.gesture });
      const created: Layer = {
        id: "background",
        name: "Background",
        x: 0,
        y: 0,
        w: STRIP_WIDTH,
        h: STRIP_HEIGHT,
        rotation: 0,
        opacity: 1,
        visible: true,
        locked: true,
        type: "background",
        color: a.color,
      };
      return commit(s, [created, ...layers], a.gesture ?? null);
    }
    case "undo": {
      const doc = s.past[s.past.length - 1];
      if (!doc) return s;
      return keepSelection({ ...s, doc, past: s.past.slice(0, -1), future: [s.doc, ...s.future], gesture: null });
    }
    case "redo": {
      const [doc, ...future] = s.future;
      if (!doc) return s;
      return keepSelection({ ...s, doc, past: [...s.past, s.doc], future, gesture: null });
    }
    case "saved": {
      // Keep edits made while the save was in flight; they stay unsaved.
      if (s.doc !== a.sent) return { ...s, saved: a.sent };
      return keepSelection({ ...s, doc: a.doc, saved: a.doc, gesture: null });
    }
  }
}
