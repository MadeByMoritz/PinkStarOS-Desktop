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
