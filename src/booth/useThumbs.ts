import { useEffect, useState } from "react";
import { captureThumbnailUrl } from "../lib/booth/api";

/** Lazily loads thumbnails for the given capture ids and frees them on change/unmount. */
export function useThumbs(ids: number[], maxEdge?: number): Record<number, string> {
  const [urls, setUrls] = useState<Record<number, string>>({});
  const key = ids.join(",");
  useEffect(() => {
    let alive = true;
    const created: string[] = [];
    void Promise.all(
      ids.map(async (id) => {
        try {
          const url = await captureThumbnailUrl(id, maxEdge);
          if (alive) created.push(url);
          else URL.revokeObjectURL(url);
          return [id, url] as const;
        } catch {
          return null;
        }
      }),
    ).then((pairs) => {
      if (alive) setUrls(Object.fromEntries(pairs.filter((p) => p !== null)));
    });
    return () => {
      alive = false;
      created.forEach((u) => URL.revokeObjectURL(u));
    };
  }, [key, maxEdge]);
  return urls;
}
