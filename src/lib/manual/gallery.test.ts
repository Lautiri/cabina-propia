import { describe, expect, it } from "vitest";
import { initialGallery, reduceGallery, type GalleryItem, type GalleryState } from "./gallery";

const item = (id: number, over: Partial<GalleryItem> = {}): GalleryItem => ({
  id,
  rootId: id,
  version: 1,
  eventId: 1,
  sessionId: null,
  layoutId: "L",
  source: "guest",
  path: `p${id}.jpg`,
  previewPath: `pp${id}.jpg`,
  width: 10,
  height: 10,
  createdAt: "2026-01-01 10:00:00",
  favorite: false,
  hiddenAt: null,
  printedCopies: 0,
  uploadState: null,
  hasFailure: false,
  ...over,
});
const run = (events: Parameters<typeof reduceGallery>[1][], from: GalleryState = initialGallery) => events.reduce(reduceGallery, from);

describe("gallery paging reducer", () => {
  it("appends pages in order and stops asking when the last page arrives", () => {
    const s = run([
      { type: "loading" },
      { type: "page", generation: 0, items: [item(3), item(2)], next: { createdAt: "t", id: 2 } },
      { type: "loading" },
      { type: "page", generation: 0, items: [item(1)], next: null },
    ]);
    expect(s.items.map((i) => i.id)).toEqual([3, 2, 1]);
    expect(s.done).toBe(true);
    expect(s.loading).toBe(false);
  });

  it("never duplicates an item that a refresh already delivered", () => {
    const s = run([{ type: "page", generation: 0, items: [item(3), item(2)], next: { createdAt: "t", id: 2 } }, { type: "page", generation: 0, items: [item(2), item(1)], next: null }]);
    expect(s.items.map((i) => i.id)).toEqual([3, 2, 1]);
  });

  it("a filter change starts a new generation and drops answers to the old one", () => {
    const s = run([
      { type: "page", generation: 0, items: [item(3)], next: { createdAt: "t", id: 3 } },
      { type: "reset" },
      { type: "page", generation: 0, items: [item(2)], next: null },
    ]);
    expect(s.generation).toBe(1);
    expect(s.items).toEqual([]);
    expect(s.loading).toBe(false);
    const fresh = reduceGallery(s, { type: "page", generation: 1, items: [item(9)], next: null });
    expect(fresh.items.map((i) => i.id)).toEqual([9]);
  });

  it("patches and removes items without a reload", () => {
    const s = run([
      { type: "page", generation: 0, items: [item(3), item(2)], next: null },
      { type: "patch", ids: [2], changes: { favorite: true } },
      { type: "remove", ids: [3] },
    ]);
    expect(s.items.map((i) => [i.id, i.favorite])).toEqual([[2, true]]);
  });

  it("a failed page keeps what is shown and allows a retry", () => {
    const s = run([{ type: "page", generation: 0, items: [item(1)], next: { createdAt: "t", id: 1 } }, { type: "loading" }, { type: "failed", generation: 0, message: "boom" }]);
    expect(s.error).toBe("boom");
    expect(s.loading).toBe(false);
    expect(s.items).toHaveLength(1);
    expect(s.done).toBe(false);
  });
});
