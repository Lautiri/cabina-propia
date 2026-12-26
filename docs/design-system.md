# Design system (Veko)

Reference look the whole app must follow: warm paper background, deep green ink, red blocks, yellow highlights, pill buttons, white rounded cards, small uppercase eyebrow labels and uppercase condensed titles.

## Tokens
| Token | Value |
|---|---|
| `--paper` (app background) | `#F7F5EF` |
| `--card` | `#FFFFFF` |
| `--field` (input bg) | `#FBFAF6` |
| `--line` (borders) | `#E1DED4` |
| `--ink` (text, solid buttons) | `#16241C` |
| `--ink-2` (pressed ink) | `#2A3A31` |
| `--muted` (secondary text) | `#5B625E` |
| `--red` (blocks and large text only) | `#E23333` |
| `--accent-text` (controls and small text) | `#B80D1A` |
| `--yellow` (highlights) | `#FFB800` |
| `--coral`, `--coral-ink` | legacy aliases of `--red`, `--accent-text` |
| `--ok` | `#4C8C5A` |
| `--stage` (camera/monitor) | `#111`, radial `#2a2a2a -> #0a0a0a` |
| radius card | 18px; stage 22px; field 12px; pill 999px |
| shadow card | `0 1px 2px rgba(22,36,28,.05)`; stage `0 4px 14px rgba(22,36,28,.08)` |

Fonts (bundled, offline, via `@fontsource/anton` and `@fontsource/plus-jakarta-sans` weights 400/500/600/700/800): display = Anton, uppercase, weight 400, letter-spacing 0.3px; text = Plus Jakarta Sans.

Anton is tall: every display rule uses `line-height` >= 1.2 so accented capitals (Á, É, Ñ) are never clipped (enforced by `src/ui/tokens.test.ts`).

## Event theme
Guest screens take per-event colors from `EventTheme` (`src/lib/booth/theme.ts`), exposed as the CSS variables `--th-bg`, `--th-ink`, `--th-accent`, `--th-accent-ink`, `--th-secondary`, `--th-mirror`, `--th-mirror-ink`. Every ink on its background has contrast >= 4.5:1, except `mirrorInk` on `mirror` (>= 3:1, large bold button text only). The default is the Veko theme.

## Components (from the canvas)
- `.eyebrow`: Plus Jakarta Sans 700, 11px, letter-spacing 1.6px, uppercase, accent color.
- `.card`: white, 1px `--line` border, radius 18, padding 16/18, column gap 10, soft shadow.
- `.pill`: Plus Jakarta Sans 700 13px, radius 999, padding 10/18, border 1.5px ink, white bg, ink text. Variants `.solid` (ink bg, paper text), `.accent` (accent bg, white text).
- `.stepcircle`: 42px round ink button with +/- (for numeric steppers); numeric value shown in display font ~40px with unit "seg".
- `.field`: full width, bg `--field`, 1.5px `--line` border, radius 12, 14px text, focus outline 2px accent offset 1.
- Top bar: round back button 46px (white, 1.5px ink border), eyebrow + display title + date pill + meta text; right side action pills.
- Stage: dark rounded monitor with overlay chips (round pill, translucent black `rgba(0,0,0,.4)`): "EN VIVO" with glowing accent dot, "Foto 1 de 4"; giant display-font countdown (160px, paper color); bottom bar 58px translucent black with helper text; coral round sticker badge rotated -9deg.
- Config drawer: paper-colored overlay with header (eyebrow + display title + "Listo, cerrar" solid pill) and wrap grid of cards (width 190-340px).
- Focus: `:focus-visible` 2px accent outline, offset 2.

## Rules
- Operator console text may be small (>= 12px, headings larger); guest-facing screens: text >= 28px equivalent at 1080p, touch targets >= 64px.
- Animate only `transform` and `opacity`. Honor `prefers-reduced-motion`.
- Mirror (magic mirror, black behind glass): keep pure black background, only bright/light elements; do NOT use the paper background there. Use paper/white text + accent glows.
- UI copy language: keep the existing es-AR copy already in the app.
- No external assets at runtime (fonts, icons inline SVG).
