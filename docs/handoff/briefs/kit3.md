You are resuming this brief after an interruption. An earlier run committed the foundation of `crates/pinkstar-kit` (see `git log -- crates/pinkstar-kit`; `src/widget.rs` is an uncommitted draft). Read what exists, keep what is good, and continue until the whole brief is done. The crate is exclusively yours; the compositor has its own `deco` module and does not depend on the kit yet, so remove anything in the kit that only existed for the compositor.

The look was rejected and replaced. The design language below is binding and overrides every color, metric and style statement in the original brief further down and in docs/DESIGN.md (another agent updates that file). One theme source, one palette. The gallery is the proof: render it at 1x, 1.5x and 2x to `dist/kit/`, include a full mock dialog (title, tabs, form with every control, list, buttons) and a mock file-manager pane so the controls are judged in context, and compare your renders critically against the depth recipe: if a control looks flat, it is not done.

# PinkStar Glass: binding design language (replaces every earlier color/metric rule)

Moritz rejected the first look as flat "standard Linux". The target is the richness of Windows 7 Aero combined with Mac OS X Aqua (2001 to 2009): real depth, glass, gel, gloss, soft shadows, generous sizes. Chrome is dark graphite glass, content areas are light, pink is the accent (star, default-button glow, selection, progress, focus), never a flood. It must look original, not a copy of either system: no Microsoft or Apple artwork, glyphs or layouts traced.

## Depth recipe (every raised surface uses all of these)
1. Outer edge: 1 px dark line, rgba(0,0,0,0.55 to 0.8).
2. Inner edge: 1 px light line just inside, rgba(255,255,255,0.45 to 0.7) on top and left, weaker on bottom and right.
3. Body: vertical multi-stop gradient with a sharp gloss split near 50 % (upper half clearly lighter, lower half darker with a slight brightening toward the bottom edge), not a plain two-stop ramp.
4. Gloss: a separate translucent white overlay on the upper part with a curved or sharp lower boundary.
5. Soft ambient shadow below (pre-rendered nine-patch, radius 12 to 20 px for windows and menus, 1 to 3 px for controls).
6. States: hover adds a soft colored inner glow and brightens; pressed inverts the gradient and adds an inner shadow; focus adds a 2 px soft pink outer glow; disabled desaturates and flattens gloss but keeps the edges.
Corners are rounded and anti-aliased; all edges snapped to device pixels; everything rendered at the output scale (no upscaling of 1x bitmaps), gradients dithered if banding shows.

## Windows (compositor decoration)
- Glass frame all around: title bar 30 px, side and bottom glass 7 px, outer radius 8 px on all four corners, client area set into the glass with a 1 px dark line and 1 px light line around it.
- Glass: translucent dark graphite tint (active about rgba(24,24,32,0.70), inactive lighter and more transparent rgba(60,60,72,0.50)) over the blurred backdrop, plus diagonal light streaks and a top gloss band. Blur is a cached GPU downsample blur that is only recomputed where content behind changed; where blur is unavailable (software renderer) fall back to a more opaque tint with the same gloss. Active windows get a 18 px soft shadow, inactive 10 px.
- Title: app icon 16 px, text 13 px semibold white with a soft dark glow behind it for legibility on glass.
- Caption buttons: a joined glass strip hanging from the top edge at the right, minimize 29x20, maximize 27x20, close 47x20, bottom corners rounded 4 px, each with the depth recipe; close is a red-pink gel (#E8456A to #A3122F) and glows on hover, the others are neutral glass that glows white on hover. Glyphs are white, 1.5 px strokes, with a dark soft shadow.
- A thin pink light line (1 px, #FF3D81 at 60 %) under the title bar marks the active window; nothing else in the frame is pink.

## Controls (widget kit)
- Window and dialog background #F0F0F3, text #0B0B0F, secondary text #6E6E7E. Dark variants only for shell surfaces (panel, start menu, lock screen), which are glass like the window frame.
- Base metrics: control height 26 px, default font 13 px (Moritz Beat), spacing on a 4 px grid, corner radius 4 px for buttons and fields, 3 px for small parts. Larger and airier than the first attempt.
- Push button: depth recipe in light grey-white glass (#FDFDFD to #E9E9EC upper half, #DADADF to #CFCFD6 lower half), border #7A7A86. Hover: soft pink inner glow. Default button: slow pulsing pink glow (Aqua style, 1.2 s cycle, stops when animations are off). Pressed: darker, inner shadow.
- Check box and radio: 15 px glass wells with inset shadow; the check mark and radio dot are glossy graphite, pink when focused.
- Slider: recessed groove with inner shadow, glossy round gel thumb. Progress bar: recessed track, glossy pink gel fill with a moving highlight sweep; indeterminate variant.
- Scroll bars: 15 px recessed track, glossy graphite gel thumb with grip lines, arrow buttons.
- Text field: white, inset top shadow, 1 px border #8E8E9A, pink glow when focused.
- Tabs: raised glass tabs, selected tab merges with the page and is brighter. Group box with etched double line.
- Lists, trees, icon grids: selection and hover are rounded glass highlights (pale pink gradient #FFE3EC to #FFC4D3 with 1 px #FF8FB0 border; hover is the same at 40 %), column headers are small glass bars.
- Menus and popups: light panel with soft shadow, 1 px border, 4 px radius, items highlighted with the glass selection; left icon column tinted slightly darker. Tooltips: pale panel with shadow.
- Spinner: rotating glossy PinkStar star.

## Shell (panel, start menu)
- Panel: 40 px dark glass bar with top light edge; task buttons are glass tiles (icon 24 px plus title) that glow on hover and show a lit frame when active.
- Start button: 46 px glossy graphite glass sphere with the pink star inside, overlapping the panel top by a few pixels, glowing on hover.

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
