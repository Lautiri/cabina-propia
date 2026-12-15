/** Multi-select state of the operator gallery as a pure reducer. */

export interface Selection {
  ids: ReadonlySet<number>;
  /** Last clicked item: the origin of shift-click ranges. */
  anchor: number | null;
}

export const emptySelection: Selection = { ids: new Set(), anchor: null };

export type SelectionEvent =
  | { type: "click"; id: number }
  | { type: "toggle"; id: number }
  /** `order` is the visible list, newest first. */
  | { type: "range"; id: number; order: number[] }
  | { type: "all"; order: number[] }
  | { type: "clear" }
  /** Items still present after a reload/filter/delete. */
  | { type: "prune"; present: number[] };

export function reduceSelection(s: Selection, e: SelectionEvent): Selection {
  switch (e.type) {
    case "click":
      return s.ids.size === 1 && s.ids.has(e.id) && s.anchor === e.id ? s : { ids: new Set([e.id]), anchor: e.id };
    case "toggle": {
      const ids = new Set(s.ids);
      if (!ids.delete(e.id)) ids.add(e.id);
      return { ids, anchor: e.id };
    }
    case "range": {
      const from = s.anchor === null ? -1 : e.order.indexOf(s.anchor);
      const to = e.order.indexOf(e.id);
      if (from < 0 || to < 0) {
        const ids = new Set(s.ids);
        ids.add(e.id);
        return { ids, anchor: e.id };
      }
      const [lo, hi] = from <= to ? [from, to] : [to, from];
      const ids = new Set(s.ids);
      for (const id of e.order.slice(lo, hi + 1)) ids.add(id);
      return { ids, anchor: s.anchor };
    }
    case "all":
      return { ids: new Set(e.order), anchor: e.order[0] ?? null };
    case "clear":
      return s.ids.size === 0 && s.anchor === null ? s : emptySelection;
    case "prune": {
      const present = new Set(e.present);
      const ids = new Set([...s.ids].filter((id) => present.has(id)));
      const anchor = s.anchor !== null && present.has(s.anchor) ? s.anchor : null;
      return ids.size === s.ids.size && anchor === s.anchor ? s : { ids, anchor };
    }
  }
}

export const selectedList = (s: Selection): number[] => [...s.ids];
