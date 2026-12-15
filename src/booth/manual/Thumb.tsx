import { useEffect, useRef, useState } from "react";
import { getThumb } from "../../lib/manual/api";
import { createLimiter } from "../../lib/manual/limiter";

/** At most 4 thumbnail requests in flight, however fast the operator scrolls. */
const limit = createLimiter(4);
const MAX_CACHED = 800;
/** path -> blob URL, least recently used first. */
const cache = new Map<string, string>();

function remember(path: string, url: string) {
  cache.delete(path);
  cache.set(path, url);
  while (cache.size > MAX_CACHED) {
    const [oldest, oldUrl] = cache.entries().next().value as [string, string];
    cache.delete(oldest);
    URL.revokeObjectURL(oldUrl);
  }
}

interface Props {
  path: string;
  alt: string;
}

/** Lazy thumbnail: nothing is requested until the card is near the viewport, and requests for cards that scrolled away are skipped. */
export default function Thumb({ path, alt }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const [url, setUrl] = useState<string | null>(() => cache.get(path) ?? null);
  const near = useRef(false);

  useEffect(() => {
    const cached = cache.get(path);
    if (cached) {
      remember(path, cached);
      setUrl(cached);
      return;
    }
    setUrl(null);
    let alive = true;
    const load = () => {
      void limit
        .run(
          async () => {
            const blob = await getThumb(path);
            return URL.createObjectURL(blob);
          },
          { cancelled: () => !alive || !near.current },
        )
        .then((u) => {
          if (!u) return;
          remember(path, u);
          if (alive) setUrl(u);
        })
        .catch(() => undefined);
    };
    const el = ref.current;
    if (!el) return;
    const io = new IntersectionObserver(
      (entries) => {
        near.current = entries.some((e) => e.isIntersecting);
        if (near.current) load();
      },
      { rootMargin: "400px" },
    );
    io.observe(el);
    return () => {
      alive = false;
      io.disconnect();
    };
  }, [path]);

  return <div ref={ref} className="man-thumb">{url ? <img src={url} alt={alt} draggable={false} /> : <span className="man-thumb-ph" />}</div>;
}
