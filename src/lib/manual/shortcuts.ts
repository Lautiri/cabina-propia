/** Keyboard-first console: one table drives both the key handler and the visible shortcut hints. */

export type ConsoleAction = "shoot" | "reprint" | "delete" | "selectAll" | "clear" | "favorite" | "qr" | "recompose" | "undo";

interface Shortcut {
  action: ConsoleAction;
  /** Shown on screen. */
  label: string;
  match: (k: KeyInfo) => boolean;
}

export interface KeyInfo {
  key: string;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  metaKey: boolean;
  /** Focus is in an input/select/textarea. */
  typing: boolean;
}

const plain = (k: KeyInfo) => !k.ctrlKey && !k.altKey && !k.metaKey;

export const SHORTCUTS: Shortcut[] = [
  { action: "shoot", label: "Space", match: (k) => plain(k) && (k.key === " " || k.key === "Enter") },
  { action: "reprint", label: "P", match: (k) => plain(k) && k.key.toLowerCase() === "p" },
  { action: "recompose", label: "R", match: (k) => plain(k) && k.key.toLowerCase() === "r" },
  { action: "qr", label: "Q", match: (k) => plain(k) && k.key.toLowerCase() === "q" },
  { action: "favorite", label: "F", match: (k) => plain(k) && k.key.toLowerCase() === "f" },
  { action: "delete", label: "Del", match: (k) => plain(k) && k.key === "Delete" },
  { action: "selectAll", label: "Ctrl+A", match: (k) => k.ctrlKey && !k.altKey && k.key.toLowerCase() === "a" },
  { action: "undo", label: "Ctrl+Z", match: (k) => k.ctrlKey && !k.altKey && k.key.toLowerCase() === "z" },
  { action: "clear", label: "Esc", match: (k) => k.key === "Escape" },
];

export function actionForKey(k: KeyInfo): ConsoleAction | null {
  for (const s of SHORTCUTS) {
    if (!s.match(k)) continue;
    // Letters and Space belong to the field while typing; Escape always works.
    if (k.typing && s.action !== "clear") return null;
    return s.action;
  }
  return null;
}
