/** Guest screen colors. Mirrors `src-tauri/src/events/theme.rs`; both load `fixtures/theme-contract.json`. */
import type { ThemeSource } from "./settings";

export interface EventTheme {
  bg: string;
  ink: string;
  accent: string;
  accentInk: string;
  secondary: string;
  mirror: string;
  mirrorInk: string;
  swatches: string[];
}

/** Contrast for normal text on its background (WCAG AA). */
export const MIN_TEXT_CONTRAST = 4.5;
/** The mirror pair is only used for large bold button text. */
export const MIN_LARGE_TEXT_CONTRAST = 3;
export const MAX_SWATCHES = 8;

export const VEKO_THEME: EventTheme = {
  bg: "#b80d1a",
  ink: "#ffffff",
  accent: "#16241c",
  accentInk: "#ffffff",
  secondary: "#ffb800",
  mirror: "#e23333",
  mirrorInk: "#ffffff",
  swatches: ["#e23333", "#ffb800", "#16241c"],
};

const HEX = /^#[0-9a-fA-F]{6}$/;
const isColor = (v: unknown): v is string => typeof v === "string" && HEX.test(v);

function luminance(hex: string): number {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const s = parseInt(hex.slice(i, i + 2), 16) / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** WCAG contrast ratio (1..21) of two `#rrggbb` colors; null when either is not a color. */
export function contrastRatio(a: string, b: string): number | null {
  if (!isColor(a) || !isColor(b)) return null;
  const [x, y] = [luminance(a), luminance(b)];
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}

/** A complete, readable theme, or null. */
export function parseTheme(v: unknown): EventTheme | null {
  if (typeof v !== "object" || v === null) return null;
  const t = v as EventTheme;
  const colors = [t.bg, t.ink, t.accent, t.accentInk, t.secondary, t.mirror, t.mirrorInk];
  if (!colors.every(isColor)) return null;
  if (!Array.isArray(t.swatches) || t.swatches.length > MAX_SWATCHES || !t.swatches.every(isColor)) return null;
  const readable = (ink: string, bg: string, min: number) => (contrastRatio(ink, bg) as number) >= min;
  return readable(t.ink, t.bg, MIN_TEXT_CONTRAST) &&
    readable(t.accentInk, t.accent, MIN_TEXT_CONTRAST) &&
    readable(t.mirrorInk, t.mirror, MIN_LARGE_TEXT_CONTRAST)
    ? t
    : null;
}

/** The theme the guest flow runs with: the event design's when selected and available, Veko otherwise. */
export function resolveTheme(flow: { themeSource: ThemeSource; theme: EventTheme | null }): EventTheme {
  return flow.themeSource === "design" && flow.theme ? flow.theme : VEKO_THEME;
}

/** CSS custom properties to spread on the guest screen root. */
export function themeVars(theme: EventTheme) {
  return {
    "--th-bg": theme.bg,
    "--th-ink": theme.ink,
    "--th-accent": theme.accent,
    "--th-accent-ink": theme.accentInk,
    "--th-secondary": theme.secondary,
    "--th-mirror": theme.mirror,
    "--th-mirror-ink": theme.mirrorInk,
  } as const;
}
