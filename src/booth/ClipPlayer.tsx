import { useEffect, useState } from "react";
import { mediaBlobUrl } from "../lib/media/api";
import type { ClipResult } from "../lib/media/clip";

interface Props {
  clip: ClipResult;
  className?: string;
}

/** Plays a finished clip inline: muted and looping (a GIF is just an image). The blob is freed on change. */
export default function ClipPlayer({ clip, className }: Props) {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    let created: string | null = null;
    setUrl(null);
    mediaBlobUrl(clip.mediaId, clip.kind).then(
      (u) => {
        created = u;
        if (alive) setUrl(u);
        else URL.revokeObjectURL(u);
      },
      () => undefined,
    );
    return () => {
      alive = false;
      if (created) URL.revokeObjectURL(created);
    };
  }, [clip.mediaId, clip.kind]);
  if (!url) return <div className={`${className ?? ""} g-clip-loading`} aria-busy="true" />;
  return clip.kind === "gif" ? (
    <img className={className} src={url} alt="" draggable={false} />
  ) : (
    <video className={className} src={url} autoPlay muted loop playsInline />
  );
}
