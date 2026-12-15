/** Paged gallery list as a pure reducer: keyset pages are appended, stale answers are dropped. */

export interface Cursor {
  createdAt: string;
  id: number;
}

export interface GalleryItem {
  id: number;
  rootId: number;
  version: number;
  eventId: number | null;
  sessionId: number | null;
  layoutId: string;
  source: string;
  path: string;
  previewPath: string;
  width: number;
  height: number;
  createdAt: string;
  favorite: boolean;
  hiddenAt: number | null;
  printedCopies: number;
  uploadState: string | null;
  hasFailure: boolean;
}

export interface GalleryState {
  items: GalleryItem[];
  next: Cursor | null;
  /** True once the last page arrived. */
  done: boolean;
  loading: boolean;
  error: string | null;
  /** Bumped on every filter change; answers carrying an older value are ignored. */
  generation: number;
}

export const initialGallery: GalleryState = { items: [], next: null, done: false, loading: false, error: null, generation: 0 };

export type GalleryEvent =
  | { type: "loading" }
  | { type: "reset" }
  | { type: "page"; generation: number; items: GalleryItem[]; next: Cursor | null }
  | { type: "failed"; generation: number; message: string }
  | { type: "patch"; ids: number[]; changes: Partial<GalleryItem> }
  | { type: "remove"; ids: number[] };

export function reduceGallery(s: GalleryState, e: GalleryEvent): GalleryState {
  switch (e.type) {
    case "loading":
      return s.loading ? s : { ...s, loading: true, error: null };
    case "reset":
      return { ...initialGallery, generation: s.generation + 1 };
    case "page": {
      if (e.generation !== s.generation) return s;
      const seen = new Set(s.items.map((i) => i.id));
      const items = [...s.items, ...e.items.filter((i) => !seen.has(i.id))];
      return { ...s, items, next: e.next, done: e.next === null, loading: false, error: null };
    }
    case "failed":
      return e.generation !== s.generation ? s : { ...s, loading: false, error: e.message };
    case "patch": {
      const ids = new Set(e.ids);
      return { ...s, items: s.items.map((i) => (ids.has(i.id) ? { ...i, ...e.changes } : i)) };
    }
    case "remove": {
      const ids = new Set(e.ids);
      return { ...s, items: s.items.filter((i) => !ids.has(i.id)) };
    }
  }
}
