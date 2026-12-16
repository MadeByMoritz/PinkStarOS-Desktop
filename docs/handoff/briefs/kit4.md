You are resuming this brief after interruptions. An earlier run committed the foundation of `crates/pinkstar-kit` (see `git log -- crates/pinkstar-kit`; `src/widget.rs` and anything else uncommitted there is a draft). Read what exists, keep what is good, and continue until the whole brief is done. The crate is exclusively yours; the compositor has its own `deco` module and does not depend on the kit, so remove anything in the kit that only existed for the compositor.

Binding look (overrides the color statements in the original brief below): Moritz approved the black-and-pink look of the window decorations that the compositor draws. The kit must look like it belongs to exactly those windows. Read `crates/pinkstar-comp/src/deco/theme.rs` and `titlebar.rs` for the colors, gradients, bevels and metrics and look at `dist/shots/real2.png` (and newer files in `dist/shots/`) with `view_image`. Do not edit those files. The kit is a dark theme: black and graphite surfaces, white and light grey text, pink (#FF3D81, light #FFC4D3, dark #C13A5C) as the accent for focus, selection, default button, progress, switches and the star. Plastic early-2000s feel: beveled edges with a light and a dark line, subtle vertical gradients with a gloss line, pressed states that sink in. Pink is an accent, never a flood. One theme source, one palette.

The gallery is the proof: render it to `dist/kit/` at 1x, 1.5x and 2x, include a full mock dialog (title, tabs, form with every control, list, buttons) and a mock file-manager pane so the controls are judged in context. Compare your renders critically with the window decoration; if a control looks flat, cheap or inconsistent, it is not done.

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
