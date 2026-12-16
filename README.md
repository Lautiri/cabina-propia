# Tauri + React + Typescript

This template should help get you started developing with Tauri, React and Typescript in Vite.

## Recommended IDE Setup

- [VS Code](https://code.visualstudio.com/) + [Tauri](https://marketplace.visualstudio.com/items?itemName=tauri-apps.tauri-vscode) + [rust-analyzer](https://marketplace.visualstudio.com/items?itemName=rust-lang.rust-analyzer)

## Visual design

The look of the app (tokens, fonts, components, motion rules) is defined in [docs/design-system.md](docs/design-system.md); shared tokens live in `src/ui/tokens.css`.

Screens covered by the redesign:

- Operator console (`src/booth/operator.css`).
- Kiosk guest flow (`src/booth/guest.css`, classes prefixed `g-`): idle, countdown, capture, review, processing, thanks, error.
- Magic mirror guest screen (`src/mirror/mirror.css`): pure black background (black reads as mirror behind the glass), paper-white type with coral glow, giant countdown, a bright-frame capture flash, and a QR on a small white card. Idle, greeting, pose and countdown, capture, processing, result, thanks and error states.
