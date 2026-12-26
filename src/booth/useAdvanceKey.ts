import { useEffect } from "react";
import { shouldForwardKey } from "../lib/mirror/triggers";

/** The booth has no touch screen: the operator moves the session forward with the space bar. */
export function useAdvanceKey(enabled: boolean, onAdvance: () => void) {
  useEffect(() => {
    if (!enabled) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== " ") return;
      // Keeps a button that still has the focus from being pressed too.
      e.preventDefault();
      if (shouldForwardKey(e)) onAdvance();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [enabled, onAdvance]);
}
