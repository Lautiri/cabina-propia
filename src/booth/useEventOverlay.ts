import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";

/** Data URL of the active event's design art; null without an event, a design or the command. */
export function useEventOverlay(eventId: number | null, designRemoteId: string | null): string | null {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    setUrl(null);
    if (eventId === null) return;
    invoke<string | null>("get_event_overlay", { eventId }).then(
      (u) => alive && setUrl(u || null),
      () => undefined,
    );
    return () => {
      alive = false;
    };
  }, [eventId, designRemoteId]);
  return url;
}
