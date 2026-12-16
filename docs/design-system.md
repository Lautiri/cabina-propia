# Design system (source: user's Claude Design canvas "Sesión en vivo — Panel de cabina")

Reference look the whole app must follow. Warm paper background, deep green ink, coral accent, pill buttons, white rounded cards, small uppercase eyebrow labels, heavy display type for titles and numbers.

## Tokens
| Token | Value |
|---|---|
| `--paper` (app background) | `#F5F2E9` |
| `--card` | `#FFFFFF` |
| `--field` (input bg) | `#FAF8F2` |
| `--line` (borders) | `#E8E2D0` |
| `--ink` (text, solid buttons) | `#16201A` |
| `--ink-2` (pressed ink) | `#2A362E` |
| `--muted` (secondary text) | `#6B6B63` (must stay >= 4.5:1 on paper/card; darken if not) |
| `--accent` | `#E2543C` |
| `--ok` | `#4C8C5A` |
| `--stage` (camera/monitor) | `#111`, radial `#2a2a2a -> #0a0a0a` |
| radius card | 18px; stage 22px; field 12px; pill 999px |
| shadow card | `0 1px 2px rgba(23,32,26,.05)`; stage `0 4px 14px rgba(23,32,26,.08)` |

Fonts (bundle locally, offline, via `@fontsource/archivo-black` and `@fontsource/inter` weights 400/500/600/700/800): display = Archivo Black (letter-spacing -0.5px), text = Inter.

## Components (from the canvas)
- `.eyebrow`: Inter 700, 11px, letter-spacing 1.6px, uppercase, accent color.
- `.card`: white, 1px `--line` border, radius 18, padding 16/18, column gap 10, soft shadow.
- `.pill`: Inter 700 13px, radius 999, padding 10/18, border 1.5px ink, white bg, ink text. Variants `.solid` (ink bg, paper text), `.accent` (accent bg, white text).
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
