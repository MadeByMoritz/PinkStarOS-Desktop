You are resuming this brief after an interruption. An earlier run already committed part of `crates/pinkstar-kit` (see `git log -- crates/pinkstar-kit` and the files there; `src/widget.rs` is an uncommitted draft from that run). Read what exists, keep what is good, and continue until the whole brief is done. The crate is exclusively yours now; the compositor uses its own `deco` module in `crates/pinkstar-comp` and does not depend on the kit yet, so remove anything in the kit that only existed for the compositor (for example a titlebar module) unless the kit itself needs it.

Palette update: the theme module carries two complete palettes selected at runtime, `graphite` (default: black, white and graphite greys, pink only as accent for focus rings, selection, the star, small details) and `pink` (the earlier pink-forward look: pink gradients on primary surfaces like default buttons, selected tabs and headers). Render the gallery in both palettes (`dist/kit/graphite-*.png`, `dist/kit/pink-*.png`) so they can be compared side by side. Everything else follows the original brief below.

---

# Brief: widget kit `crates/pinkstar-kit`

Your paths: `crates/pinkstar-kit/` only (plus Cargo.lock). Other agents are building `crates/pinkstar-comp` (compositor), `crates/xtask-assets` and `assets/cursors`; do not touch those, `docs/`, `dev/`, or root files. If `docs/DESIGN.md` exists, read it first and follow its design language and crate choices; if a dependency you need is not justified there, list it with a one-line reason and license in your final report instead of editing the file. If `origin/main` has no commits yet, wait a few minutes and retry; the first commit (LICENSE, Cargo.toml) is made by another agent.

References (read-only): ~/claude-work/ref/PinkStarOS/branding (colors in logos/10-brand/farben.css, star in logos/01-stern/svg), fonts already in or to be read from `assets/fonts/` in the repository (Moritz Beat = UI, Moritz Code = mono; if that directory does not exist yet, load them from ~/claude-work/ref/PinkStarOS/fonts/ttf at dev time through an env var and never hard-code that path).

## Goal
The one shared widget kit for the shell (panel, start menu, notifications, lock and login screen) and every app (file manager, settings, terminal, monitor, viewer, calculator, dialogs). Early-2000s plastic look: beveled buttons with gloss, gradients, clear focus rings, pink and stars as the motif. It must start instantly and use no CPU when idle.

## Architecture (keep it simple and direct)
- CPU rendering with tiny-skia into an ARGB buffer, text with cosmic-text (one shared FontSystem, glyph cache), SVG icons via resvg rasterised once per size and cached. Check current crate versions and licenses yourself and pin them.
- Retained widget tree with a small, explicit model: each widget implements measure/layout/paint/event; layout is row/column/stack/grid with padding, spacing, min/max and flex; logical pixels everywhere with a fractional scale factor applied at paint time so 1x, 1.25x, 1.5x and 2x are all crisp (snap edges to device pixels).
- Damage tracking: widgets mark dirty rects, only those are repainted and reported; an idle window does nothing at all, no timers. Animations (120 to 200 ms ease-out, globally switchable) run from a frame-callback driven clock and stop when finished.
- One theme source (`theme` module): colors, gradients, metrics (4 px grid), fonts and radii, used by every widget; no literals in widgets. Dark-on-light default in the PinkStarOS palette.
- Backend-independent core: input comes in as kit events (pointer, scroll, key with xkb keysym + text, focus, scale change), output is a pixel buffer plus damage. That makes everything testable headless and lets a Wayland backend (smithay-client-toolkit, wl_shm, xdg-shell and layer-shell windows, fractional-scale, cursor-shape, clipboard, drag and drop, popups) sit on top as module `wayland`. Build the Wayland backend only if you can run and verify it: when `target/release/pinkstar-comp` exists and offers a headless mode with screenshots (see `dev/` and `--help`), test against it; if not, leave the backend out completely and say so in the report. No unverified code.
- Widgets, all fully working with mouse and keyboard (Tab/Shift+Tab focus order, arrows, Enter/Space, Escape, mnemonics where usual): label, button (normal, default, toggle, icon button), checkbox, radio, switch, slider, progress bar, text field (selection, clipboard hooks, IME-ready text model, undo), multi-line text view, list view and icon grid with virtualised rows for 100k items, tree view, tabs, scroll area with styled scrollbars and wheel/touchpad smooth scrolling, splitter, menu bar, popup and context menus with submenus, combo box, dialog scaffold (title, body, button row), tooltip, separator, group box, image, spinner (rotating star).
- Drag and drop inside the kit as a generic mechanism (source, payload, drop targets with hover feedback).
- Accessibility basics: every interactive widget has a visible focus ring and a keyboard path.

## Verification you must do
- Unit tests for layout, hit-testing, focus traversal, text editing model, list virtualisation, damage accumulation, theme parsing.
- An example `gallery` that renders every widget in every state (normal, hover, pressed, focused, disabled) to PNG files under `dist/kit/` at 1x, 1.5x and 2x without any display server, plus a scripted interaction run (simulated events) that dumps frames. Look at the PNGs with `view_image` and iterate until it looks like a desktop someone designed with love in 2003: consistent spacing, clean bevels, crisp text and icons, no blurry half-pixel edges. Downscale huge sheets before viewing.
- Measure and report: time from `App::new` to first painted frame, RSS of the gallery process, repaint time for a full 1920x1080 window and for a single button hover.

Commit in small steps and push after each coherent piece.
