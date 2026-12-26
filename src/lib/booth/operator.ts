/** Hidden operator access: corner taps or a keyboard shortcut, then a PIN with lockout. */

export const CORNER_SIZE_PX = 120;
export const TAPS_REQUIRED = 5;
export const TAP_WINDOW_MS = 3000;

export const isTopLeftCorner = (x: number, y: number) => x >= 0 && y >= 0 && x < CORNER_SIZE_PX && y < CORNER_SIZE_PX;

/** Pure tap counter: keeps only recent taps and reports when the required count is reached. */
export function registerCornerTap(taps: number[], now: number): { taps: number[]; open: boolean } {
  const recent = [...taps.filter((t) => now - t <= TAP_WINDOW_MS), now];
  return recent.length >= TAPS_REQUIRED ? { taps: [], open: true } : { taps: recent, open: false };
}

export const isOperatorShortcut = (e: { ctrlKey: boolean; shiftKey: boolean; key: string }) =>
  e.ctrlKey && e.shiftKey && e.key.toLowerCase() === "o";

/** Seconds the PIN pad stays locked after `failures` consecutive wrong PINs. */
export function pinLockSeconds(failures: number): number {
  if (failures >= 10) return 120;
  if (failures >= 5) return 30;
  return 0;
}

/** Failed PIN attempts of this run. Kept here so closing and reopening the pad cannot reset the lockout. */
export const pinAttempts = { failures: 0, lockedUntil: 0 };

export function resetPinAttempts() {
  pinAttempts.failures = 0;
  pinAttempts.lockedUntil = 0;
}
