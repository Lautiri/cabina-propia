/** Quick settings on the waiting screen: the editable subset and a debounced, serialized saver. */
import type { BoothSettings, ThemeSource } from "./settings";

export interface QuickChanges {
  welcomeText?: string;
  startText?: string;
  countdownSeconds?: number;
  shotsPerSession?: number;
  delayBetweenShotsMs?: number;
  printShowSeconds?: number;
  photoSlideSeconds?: number;
  sessionVideo?: boolean;
  themeSource?: ThemeSource;
}

export const QUICK_SAVE_DELAY_MS = 500;

/** Event override patch: an emptied text falls back to the global value instead of being stored. */
export function toEventPatch(changes: QuickChanges) {
  const patch: { [K in keyof QuickChanges]?: BoothSettings[K] | null } = { ...changes };
  for (const key of ["welcomeText", "startText"] as const) {
    if (changes[key] !== undefined && changes[key].trim() === "") patch[key] = null;
  }
  return patch;
}

export function createQuickSaver(
  save: (changes: QuickChanges) => Promise<unknown>,
  on: { onSaved: () => void; onError: (e: unknown) => void },
  delayMs = QUICK_SAVE_DELAY_MS,
) {
  let pending: QuickChanges = {};
  let timer: ReturnType<typeof setTimeout> | null = null;
  let chain: Promise<void> = Promise.resolve();

  function flush(): Promise<void> {
    if (timer) clearTimeout(timer);
    timer = null;
    chain = chain.then(async () => {
      const changes = pending;
      if (Object.keys(changes).length === 0) return;
      pending = {};
      try {
        await save(changes);
        on.onSaved();
      } catch (e) {
        // Kept so the next change retries it; newer values win.
        pending = { ...changes, ...pending };
        on.onError(e);
      }
    });
    return chain;
  }

  return {
    change(changes: QuickChanges) {
      pending = { ...pending, ...changes };
      if (timer) clearTimeout(timer);
      timer = setTimeout(() => void flush(), delayMs);
    },
    flush,
  };
}
