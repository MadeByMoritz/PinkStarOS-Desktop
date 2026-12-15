// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The SVG image of the Kvantum (Qt) theme.
//!
//! Kvantum draws a widget from up to nine SVG objects: the interior
//! `NAME-STATE` and the frame pieces `NAME-STATE-top`, `-topleft`, ... that
//! it stretches to the widget size. Every element here is described once as
//! a stack of rounded rectangles in the kit's own recipes (plastic, sunken
//! well, raised panel) and then cut into those pieces analytically, so the
//! pieces line up without clip paths (which QtSvg does not support).

use std::fmt::Write as _;

use pinkstar_kit::theme::{Plastic, PlasticKind, Rgba, Theme, VisualState};

use super::spec::{color, Spec};

/// A rectangle as `[x0, y0, x1, y1]`.
type Box4 = [f32; 4];

/// How a layer is filled.
#[derive(Debug, Clone, PartialEq)]
pub enum Paint {
    Solid(Rgba),
    /// Vertical ramp: colours at element y coordinates, linear in between.
    Ramp(Vec<(f32, Rgba)>),
    /// Horizontal ramp: colours at element x coordinates.
    HRamp(Vec<(f32, Rgba)>),
}

/// One drawing step of an element.
#[derive(Debug, Clone, PartialEq)]
pub enum Layer {
    /// A rectangle with corner radii `[tl, tr, br, bl]`, optionally with a
    /// rounded hole (rings).
    Rect {
        at: Box4,
        radii: [f32; 4],
        hole: Option<(Box4, [f32; 4])>,
        paint: Paint,
    },
    /// A free path; only for elements without frame pieces.
    Path {
        d: String,
        fill: Option<Rgba>,
        stroke: Option<(Rgba, f32)>,
    },
}

/// A complete Kvantum object: interior plus optional frame pieces.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub name: String,
    pub w: f32,
    pub h: f32,
    /// Frame widths `[top, right, bottom, left]`; all zero means a single
    /// object named `name` (indicators, check boxes).
    pub frame: [f32; 4],
    pub layers: Vec<Layer>,
}

fn rect(at: Box4, r: f32, paint: Paint) -> Layer {
    Layer::Rect {
        at,
        radii: [r; 4],
        hole: None,
        paint,
    }
}

fn ring(at: Box4, r: f32, width: f32, c: Rgba) -> Layer {
    let inner = [at[0] + width, at[1] + width, at[2] - width, at[3] - width];
    let ir = (r - width).max(0.0);
    Layer::Rect {
        at,
        radii: [r; 4],
        hole: Some((inner, [ir; 4])),
        paint: Paint::Solid(c),
    }
}

/// Straight alpha `src` over `dst`.
fn over(dst: Rgba, src: Rgba) -> Rgba {
    let sa = f32::from(src.a) / 255.0;
    let da = f32::from(dst.a) / 255.0;
    let a = sa + da * (1.0 - sa);
    if a <= 0.0 {
        return Rgba::rgb(0, 0, 0).with_alpha(0);
    }
    let ch =
        |s: u8, d: u8| ((f32::from(s) * sa + f32::from(d) * da * (1.0 - sa)) / a).round() as u8;
    Rgba {
        r: ch(src.r, dst.r),
        g: ch(src.g, dst.g),
        b: ch(src.b, dst.b),
        a: (a * 255.0).round() as u8,
    }
}

/// Three stop body over `[y0, y1]` with the sheen on the upper half,
/// sampled per pixel row.
fn plastic_ramp(p: &Plastic, y0: f32, y1: f32, white: Rgba) -> Vec<(f32, Rgba)> {
    let h = y1 - y0;
    let half = (h / 2.0).floor();
    let body = |t: f32| {
        if t < 0.5 {
            p.top.mix(p.mid, t * 2.0)
        } else {
            p.mid.mix(p.bottom, (t - 0.5) * 2.0)
        }
    };
    let mut out = Vec::new();
    let mut y = y0;
    while y <= y1 + 0.001 {
        let t = ((y - y0) / h).clamp(0.0, 1.0);
        let mut c = body(t);
        let rel = y - y0;
        if rel < half && (p.sheen_top > 0 || p.sheen_bottom > 0) {
            let s = rel / half.max(1.0);
            let a =
                f32::from(p.sheen_top) + (f32::from(p.sheen_bottom) - f32::from(p.sheen_top)) * s;
            c = over(c, white.with_alpha(a.round() as u8));
        }
        out.push((y, c));
        y += 1.0;
    }
    out
}

/// The kit's plastic (`Painter::plastic`) in a `w` x `h` element, `inset`
/// pixels from its edge.
fn plastic(p: &Plastic, w: f32, h: f32, inset: f32, r: f32, theme: &Theme) -> Vec<Layer> {
    let pal = &theme.palette;
    let o = [inset, inset, w - inset, h - inset];
    let i = [o[0] + 1.0, o[1] + 1.0, o[2] - 1.0, o[3] - 1.0];
    let ir = (r - 1.0).max(0.0);
    let corner = ir.ceil().max(1.0);
    let line = |y: f32| [i[0] + corner, y, i[2] - corner, y + 1.0];
    let mut layers = vec![
        rect(o, r, Paint::Solid(p.outline)),
        rect(i, ir, Paint::Ramp(plastic_ramp(p, i[1], i[3], pal.white))),
    ];
    if p.gloss_line > 0 {
        layers.push(rect(
            line(i[1]),
            0.0,
            Paint::Solid(pal.white.with_alpha(p.gloss_line)),
        ));
    }
    if p.shade_line.a > 0 {
        layers.push(rect(line(i[3] - 1.0), 0.0, Paint::Solid(p.shade_line)));
    }
    if p.sunk {
        layers.push(rect(line(i[1]), 0.0, Paint::Solid(pal.ink.with_alpha(150))));
        layers.push(rect(
            line(i[1] + 1.0),
            0.0,
            Paint::Solid(pal.ink.with_alpha(60)),
        ));
    }
    layers
}

/// The kit's sunken well (`Painter::sunken`).
fn sunken(face: Rgba, outline: Rgba, w: f32, h: f32, r: f32, theme: &Theme) -> Vec<Layer> {
    let pal = &theme.palette;
    let o = [0.0, 0.0, w, h];
    let i = [1.0, 1.0, w - 1.0, h - 1.0];
    let ir = (r - 1.0).max(0.0);
    let c = ir.ceil().max(1.0);
    vec![
        rect(o, r, Paint::Solid(outline)),
        rect(i, ir, Paint::Solid(face)),
        rect(
            [i[0] + c, i[1], i[2] - c, i[1] + 1.0],
            0.0,
            Paint::Solid(pal.ink.with_alpha(200)),
        ),
        rect(
            [i[0] + c, i[1] + 1.0, i[2] - c, i[1] + 2.0],
            0.0,
            Paint::Solid(pal.ink.with_alpha(70)),
        ),
        rect(
            [i[0], i[1] + c, i[0] + 1.0, i[3] - c],
            0.0,
            Paint::Solid(pal.ink.with_alpha(90)),
        ),
        rect(
            [i[0] + c, i[3] - 1.0, i[2] - c, i[3]],
            0.0,
            Paint::Solid(pal.bevel_light.with_alpha(110)),
        ),
    ]
}

/// The kit's raised panel (`Painter::raised`): square, light top and left,
/// dark bottom and right.
fn raised(face: Rgba, w: f32, h: f32, theme: &Theme) -> Vec<Layer> {
    let pal = &theme.palette;
    vec![
        rect([0.0, 0.0, w, h], 0.0, Paint::Solid(pal.outline)),
        rect([1.0, 1.0, w - 1.0, h - 1.0], 0.0, Paint::Solid(face)),
        rect([1.0, 1.0, w - 1.0, 2.0], 0.0, Paint::Solid(pal.bevel_light)),
        rect([1.0, 1.0, 2.0, h - 1.0], 0.0, Paint::Solid(pal.bevel_light)),
        rect(
            [2.0, h - 2.0, w - 1.0, h - 1.0],
            0.0,
            Paint::Solid(pal.bevel_dark),
        ),
        rect(
            [w - 2.0, 2.0, w - 1.0, h - 1.0],
            0.0,
            Paint::Solid(pal.bevel_dark),
        ),
    ]
}

fn sliced(name: &str, w: f32, h: f32, frame: f32, layers: Vec<Layer>) -> Element {
    Element {
        name: name.to_owned(),
        w,
        h,
        frame: [frame; 4],
        layers,
    }
}

fn single(name: &str, w: f32, h: f32, layers: Vec<Layer>) -> Element {
    Element {
        name: name.to_owned(),
        w,
        h,
        frame: [0.0; 4],
        layers,
    }
}

const NORMAL: VisualState = VisualState {
    hover: 0.0,
    pressed: false,
    disabled: false,
};
const HOVER: VisualState = VisualState {
    hover: 1.0,
    pressed: false,
    disabled: false,
};
const PRESSED: VisualState = VisualState {
    hover: 0.0,
    pressed: true,
    disabled: false,
};
const DISABLED: VisualState = VisualState {
    hover: 0.0,
    pressed: false,
    disabled: true,
};

/// Kvantum's states with the kit state each one shows.
const KV_STATES: [(&str, VisualState); 4] = [
    ("normal", NORMAL),
    ("focused", HOVER),
    ("pressed", PRESSED),
    ("disabled", DISABLED),
];

fn triangle(dir: &str, cx: f32, cy: f32, c: Rgba) -> Layer {
    // Painter::arrow: 4 px from base to tip, 8 px wide.
    let d = match dir {
        "up" => format!(
            "M{} {}L{} {}L{} {}Z",
            cx - 4.0,
            cy + 2.0,
            cx + 4.0,
            cy + 2.0,
            cx,
            cy - 2.0
        ),
        "left" => format!(
            "M{} {}L{} {}L{} {}Z",
            cx + 2.0,
            cy - 4.0,
            cx + 2.0,
            cy + 4.0,
            cx - 2.0,
            cy
        ),
        "right" => format!(
            "M{} {}L{} {}L{} {}Z",
            cx - 2.0,
            cy - 4.0,
            cx - 2.0,
            cy + 4.0,
            cx + 2.0,
            cy
        ),
        _ => format!(
            "M{} {}L{} {}L{} {}Z",
            cx - 4.0,
            cy - 2.0,
            cx + 4.0,
            cy - 2.0,
            cx,
            cy + 2.0
        ),
    };
    Layer::Path {
        d,
        fill: Some(c),
        stroke: None,
    }
}

fn check_mark(x: f32, y: f32, s: f32, c: Rgba) -> Layer {
    // Painter::check_mark in an s x s square.
    Layer::Path {
        d: format!(
            "M{} {}L{} {}L{} {}",
            x + s * 0.2,
            y + s * 0.52,
            x + s * 0.42,
            y + s * 0.74,
            x + s * 0.8,
            y + s * 0.26
        ),
        fill: None,
        stroke: Some((c, s * 0.16)),
    }
}

fn transparent(name: &str, w: f32, h: f32) -> Element {
    single(
        name,
        w,
        h,
        vec![rect(
            [0.0, 0.0, w, h],
            0.0,
            Paint::Solid(Rgba::rgb(0, 0, 0).with_alpha(0)),
        )],
    )
}

/// All elements of the theme.
pub fn elements(theme: &Theme, spec: &Spec) -> Vec<Element> {
    let pal = &theme.palette;
    let m = &theme.metrics;
    let r = m.radius;
    let mut out = Vec::new();

    // Push buttons, tool buttons and combo boxes: 24 px graphite plastic.
    for (state, vs) in KV_STATES {
        let p = theme.plastic(PlasticKind::Button, vs);
        out.push(sliced(
            &format!("button-{state}"),
            32.0,
            24.0,
            4.0,
            plastic(&p, 32.0, 24.0, 0.0, r, theme),
        ));
    }
    // A checked toggle stays pressed and shows the pink line above the
    // bottom outline (Button::paint).
    let mut toggled = plastic(
        &theme.plastic(PlasticKind::Button, PRESSED),
        32.0,
        24.0,
        0.0,
        r,
        theme,
    );
    toggled.push(rect([r, 21.0, 32.0 - r, 23.0], 0.0, Paint::Solid(pal.pink)));
    out.push(sliced("button-toggled", 32.0, 24.0, 4.0, toggled));
    // Default button: the pink ring just inside the outline.
    out.push(sliced(
        "button-default",
        32.0,
        24.0,
        4.0,
        vec![ring(
            [1.0, 1.0, 31.0, 23.0],
            r - 1.0,
            1.0,
            pal.pink.with_alpha(220),
        )],
    ));
    // Keyboard focus of buttons, check boxes and sliders: the kit's 2 px
    // pink ring, drawn on the edge since Kvantum cannot paint outside.
    out.push(sliced(
        "button-focus",
        32.0,
        24.0,
        4.0,
        vec![ring(
            [0.0, 0.0, 32.0, 24.0],
            r,
            2.0,
            pal.focus.with_alpha(230),
        )],
    ));
    out.push(sliced(
        "focus",
        16.0,
        16.0,
        2.0,
        vec![ring(
            [0.0, 0.0, 16.0, 16.0],
            2.0,
            2.0,
            pal.focus.with_alpha(230),
        )],
    ));
    out.push(transparent("button-default-indicator", 4.0, 4.0));
    // Tab titles keep only the underline (no focus frame).
    out.push(sliced(
        "tab-focus",
        16.0,
        16.0,
        2.0,
        vec![rect(
            [0.0, 0.0, 16.0, 16.0],
            0.0,
            Paint::Solid(pal.ink.with_alpha(0)),
        )],
    ));

    // Line edits: sunken well; with focus a pink ring.
    let well = |face: Rgba, outline: Rgba| sunken(face, outline, 32.0, 24.0, r, theme);
    out.push(sliced(
        "lineedit-normal",
        32.0,
        24.0,
        4.0,
        well(pal.field, pal.outline),
    ));
    let mut focused = well(pal.field, pal.outline);
    focused.push(ring(
        [0.0, 0.0, 32.0, 24.0],
        r,
        2.0,
        pal.focus.with_alpha(230),
    ));
    out.push(sliced("lineedit-focused", 32.0, 24.0, 4.0, focused));
    out.push(sliced(
        "lineedit-disabled",
        32.0,
        24.0,
        4.0,
        well(
            pal.field.mix(pal.window, 0.5),
            pal.outline.mix(pal.window, 0.35),
        ),
    ));

    // Spin buttons: small plastic keys.
    for (state, vs) in KV_STATES {
        let p = theme.plastic(PlasticKind::Button, vs);
        out.push(sliced(
            &format!("spin-{state}"),
            16.0,
            24.0,
            4.0,
            plastic(&p, 16.0, 24.0, 0.0, r, theme),
        ));
    }

    // Arrows for combo boxes, menus, tool buttons, spin boxes.
    for dir in ["up", "down", "left", "right"] {
        for (state, c) in [
            ("normal", pal.text),
            ("focused", pal.white),
            ("pressed", pal.white),
            ("toggled", pal.white),
            ("disabled", pal.text_disabled),
        ] {
            out.push(single(
                &format!("arrow-{dir}-{state}"),
                16.0,
                16.0,
                vec![triangle(dir, 8.0, 8.0, c)],
            ));
        }
        for (state, c) in [
            ("normal", pal.text),
            ("focused", pal.white),
            ("disabled", pal.text_disabled),
        ] {
            out.push(single(
                &format!("marrow-{dir}-{state}"),
                16.0,
                16.0,
                vec![triangle(dir, 8.0, 8.0, c)],
            ));
        }
    }
    // Spin box symbols: plus and minus, as on the kit's +/- keys.
    for (state, c) in [
        ("normal", pal.text),
        ("focused", pal.white),
        ("pressed", pal.white),
        ("toggled", pal.white),
        ("disabled", pal.text_disabled),
    ] {
        let plus = rect([4.0, 7.0, 12.0, 9.0], 0.0, Paint::Solid(c));
        let bar = rect([7.0, 4.0, 9.0, 12.0], 0.0, Paint::Solid(c));
        out.push(single(
            &format!("sarrow-plus-{state}"),
            16.0,
            16.0,
            vec![plus.clone(), bar],
        ));
        out.push(single(
            &format!("sarrow-minus-{state}"),
            16.0,
            16.0,
            vec![plus],
        ));
        for dir in ["up", "down", "left", "right"] {
            out.push(single(
                &format!("sarrow-{dir}-{state}"),
                16.0,
                16.0,
                vec![triangle(dir, 8.0, 8.0, c)],
            ));
        }
        // Combo box arrow with the etched line before it.
        out.push(single(
            &format!("carrow-{state}"),
            20.0,
            16.0,
            vec![
                rect([0.0, 0.0, 1.0, 16.0], 0.0, Paint::Solid(pal.bevel_dark)),
                rect([1.0, 0.0, 2.0, 16.0], 0.0, Paint::Solid(pal.bevel_light)),
                triangle("down", 12.0, 8.0, c),
            ],
        ));
    }
    // Sort arrows of list headers are pink.
    for (state, c) in [
        ("normal", pal.pink),
        ("focused", pal.pink),
        ("pressed", pal.pink),
        ("disabled", pal.text_disabled),
    ] {
        out.push(single(
            &format!("sort-up-{state}"),
            16.0,
            16.0,
            vec![triangle("up", 8.0, 8.0, c)],
        ));
        out.push(single(
            &format!("sort-down-{state}"),
            16.0,
            16.0,
            vec![triangle("down", 8.0, 8.0, c)],
        ));
    }
    // Tree expanders: right when closed, down when open.
    for (state, c) in [
        ("normal", pal.text_dim),
        ("focused", pal.pink),
        ("pressed", pal.pink),
        ("disabled", pal.text_disabled),
    ] {
        out.push(single(
            &format!("tree-plus-{state}"),
            16.0,
            16.0,
            vec![triangle("right", 8.0, 8.0, c)],
        ));
        out.push(single(
            &format!("tree-minus-{state}"),
            16.0,
            16.0,
            vec![triangle("down", 8.0, 8.0, c)],
        ));
    }

    // Check boxes and radio buttons (CheckBox::paint, Radio::paint).
    let s = m.check_size;
    let well_face = |vs: VisualState| {
        if vs.disabled {
            return pal.field.mix(pal.window, 0.5);
        }
        let lit = pal.field.mix(pal.bevel_light, 0.35 * vs.hover);
        if vs.pressed {
            lit.mix(pal.ink, 0.5)
        } else {
            lit
        }
    };
    let indicator_well = |vs: VisualState, radius: f32| {
        let outline = if vs.disabled {
            pal.outline.mix(pal.window, 0.35)
        } else if vs.hover > 0.0 {
            pal.outline_hover
        } else {
            pal.outline
        };
        let mut l = sunken(well_face(vs), outline, s, s, radius, theme);
        l.push(rect(
            [1.0, 1.0, s - 1.0, s - 1.0],
            (radius - 1.0).max(0.0),
            Paint::Ramp(vec![
                (1.0, pal.ink.with_alpha(110)),
                (s / 2.0, pal.ink.with_alpha(0)),
            ]),
        ));
        l
    };
    for (state, vs) in KV_STATES {
        let base = indicator_well(vs, 2.0);
        out.push(single(&format!("checkbox-{state}"), s, s, base.clone()));
        let mut checked = base.clone();
        if vs.disabled {
            checked.push(check_mark(2.0, 2.0, s - 4.0, pal.text_disabled));
        } else {
            checked.push(check_mark(2.0, 3.0, s - 4.0, pal.wine));
            checked.push(check_mark(2.0, 2.0, s - 4.0, pal.pink));
        }
        out.push(single(&format!("checkbox-checked-{state}"), s, s, checked));
        let mut tri = base;
        let dash = if vs.disabled {
            pal.text_disabled
        } else {
            pal.pink
        };
        tri.push(rect([4.0, 7.0, s - 4.0, 9.0], 1.0, Paint::Solid(dash)));
        out.push(single(&format!("checkbox-tristate-{state}"), s, s, tri));

        let rbase = indicator_well(vs, s / 2.0);
        out.push(single(&format!("radio-{state}"), s, s, rbase.clone()));
        let mut rchecked = rbase;
        let dot = theme.plastic(
            PlasticKind::Accent,
            if vs.disabled { DISABLED } else { NORMAL },
        );
        rchecked.extend(plastic(&dot, s, s, 4.0, (s - 8.0) / 2.0, theme));
        out.push(single(&format!("radio-checked-{state}"), s, s, rchecked));
    }
    // In menus: a bare pink check mark or dot, white on the hot item.
    for (state, c) in [
        ("normal", pal.pink),
        ("focused", pal.white),
        ("disabled", pal.text_disabled),
    ] {
        out.push(transparent(&format!("menu-checkbox-{state}"), s, s));
        out.push(transparent(&format!("menu-radio-{state}"), s, s));
        out.push(single(
            &format!("menu-checkbox-checked-{state}"),
            s,
            s,
            vec![check_mark(2.0, 2.0, s - 4.0, c)],
        ));
        out.push(single(
            &format!("menu-checkbox-tristate-{state}"),
            s,
            s,
            vec![rect([4.0, 7.0, s - 4.0, 9.0], 1.0, Paint::Solid(c))],
        ));
        out.push(single(
            &format!("menu-radio-checked-{state}"),
            s,
            s,
            vec![rect([5.0, 5.0, 11.0, 11.0], 3.0, Paint::Solid(c))],
        ));
    }

    // Slider groove, drawn vertically as Kvantum expects; the filled part
    // is the pink plastic with its gradient across the groove.
    let t = m.slider_track;
    let groove = vec![
        rect([0.0, 0.0, t, 32.0], t / 2.0, Paint::Solid(pal.outline)),
        rect(
            [1.0, 1.0, t - 1.0, 31.0],
            t / 2.0 - 1.0,
            Paint::Solid(pal.field),
        ),
        rect(
            [1.0, t / 2.0, 2.0, 32.0 - t / 2.0],
            0.0,
            Paint::Solid(pal.ink.with_alpha(200)),
        ),
        rect(
            [t - 2.0, t / 2.0, t - 1.0, 32.0 - t / 2.0],
            0.0,
            Paint::Solid(pal.bevel_light.with_alpha(110)),
        ),
    ];
    out.push(sliced("slider-normal", t, 32.0, t / 2.0, groove));
    let accent = theme.plastic(PlasticKind::Accent, NORMAL);
    let across = |p: &Plastic| {
        let ramp = plastic_ramp(p, 1.0, t - 1.0, pal.white);
        vec![
            rect([0.0, 0.0, t, 32.0], t / 2.0, Paint::Solid(p.outline)),
            rect([1.0, 1.0, t - 1.0, 31.0], t / 2.0 - 1.0, Paint::HRamp(ramp)),
        ]
    };
    out.push(sliced("slider-toggled", t, 32.0, t / 2.0, across(&accent)));
    out.push(sliced(
        "slider-toggled-disabled",
        t,
        32.0,
        t / 2.0,
        across(&theme.plastic(PlasticKind::Accent, DISABLED)),
    ));
    out.push(single(
        "slider-tick-normal",
        5.0,
        1.0,
        vec![rect([0.0, 0.0, 5.0, 1.0], 0.0, Paint::Solid(pal.text_dim))],
    ));
    let thumb = m.slider_thumb;
    for (state, vs) in KV_STATES {
        let g = theme.plastic(PlasticKind::Glass, vs);
        out.push(single(
            &format!("slidercursor-{state}"),
            thumb,
            thumb,
            plastic(&g, thumb, thumb, 0.0, r, theme),
        ));
    }

    // Progress bar: sunken well, pink plastic 2 px inside.
    let ph = m.progress_height;
    out.push(sliced(
        "progress-normal",
        32.0,
        ph,
        4.0,
        sunken(pal.field, pal.outline, 32.0, ph, r, theme),
    ));
    for (state, vs) in [
        ("normal", NORMAL),
        ("focused", NORMAL),
        ("disabled", DISABLED),
    ] {
        let p = theme.plastic(PlasticKind::Accent, vs);
        out.push(sliced(
            &format!("progress-pattern-{state}"),
            32.0,
            ph,
            4.0,
            plastic(&p, 32.0, ph, 2.0, (r - 2.0).max(1.0), theme),
        ));
    }

    // Scroll bars, vertical: the field coloured track with a dark seam at
    // the content side, plastic thumb and arrow keys (Scroller::paint).
    let sb = m.scrollbar;
    out.push(Element {
        name: "sgroove-normal".into(),
        w: sb,
        h: 32.0,
        frame: [0.0, 0.0, 0.0, 2.0],
        layers: vec![
            rect([0.0, 0.0, sb, 32.0], 0.0, Paint::Solid(pal.field)),
            rect([0.0, 0.0, 1.0, 32.0], 0.0, Paint::Solid(pal.outline)),
            rect(
                [1.0, 0.0, 2.0, 32.0],
                0.0,
                Paint::Solid(pal.ink.with_alpha(90)),
            ),
        ],
    });
    for (state, vs) in [
        ("normal", NORMAL),
        ("focused", HOVER),
        ("pressed", HOVER),
        ("disabled", DISABLED),
    ] {
        let p = theme.plastic(PlasticKind::Thumb, vs);
        out.push(sliced(
            &format!("sslider-{state}"),
            sb,
            32.0,
            4.0,
            plastic(&p, sb, 32.0, 1.0, 3.0, theme),
        ));
    }
    let ridge = |vertical: bool| {
        // Painter::grip: three 6 px ridges, light over dark, 3 px apart.
        let mut l = Vec::new();
        for k in 0..3 {
            let o = 1.0 + 3.0 * k as f32;
            if vertical {
                l.push(rect(
                    [o, 2.0, o + 1.0, 8.0],
                    0.0,
                    Paint::Solid(pal.white.with_alpha(70)),
                ));
                l.push(rect(
                    [o + 1.0, 2.0, o + 2.0, 8.0],
                    0.0,
                    Paint::Solid(pal.ink.with_alpha(180)),
                ));
            } else {
                l.push(rect(
                    [2.0, o, 8.0, o + 1.0],
                    0.0,
                    Paint::Solid(pal.white.with_alpha(70)),
                ));
                l.push(rect(
                    [2.0, o + 1.0, 8.0, o + 2.0],
                    0.0,
                    Paint::Solid(pal.ink.with_alpha(180)),
                ));
            }
        }
        l
    };
    for state in ["normal", "focused", "pressed"] {
        out.push(single(&format!("grip-{state}"), 10.0, 10.0, ridge(false)));
        out.push(single(
            &format!("splitter-grip-{state}"),
            10.0,
            10.0,
            ridge(true),
        ));
    }
    for (state, vs) in KV_STATES {
        let p = theme.plastic(PlasticKind::Button, vs);
        for dir in ["up", "down", "left", "right"] {
            let mut l = plastic(&p, sb, sb, 1.0, 2.0, theme);
            let shift = if vs.pressed { 1.0 } else { 0.0 };
            l.push(triangle(dir, sb / 2.0 + shift, sb / 2.0 + shift, p.text));
            out.push(single(&format!("scroll-{dir}-{state}"), sb, sb, l));
        }
    }

    // Tabs (TabView::paint, Painter::tab): resting tabs sit back, the
    // selected one joins the page. Instead of the kit's focus ring the
    // selected title gets a pink underline that fades upwards behind it.
    let th = m.tab_height;
    let tab = |top: Rgba, bottom_stop: (f32, Rgba), extra: Vec<Layer>| {
        let w = 40.0;
        let mut l = vec![
            Layer::Rect {
                at: [0.0, 0.0, w, th],
                radii: [r, r, 0.0, 0.0],
                hole: None,
                paint: Paint::Solid(pal.outline),
            },
            Layer::Rect {
                at: [1.0, 1.0, w - 1.0, th],
                radii: [r - 1.0, r - 1.0, 0.0, 0.0],
                hole: None,
                paint: Paint::Ramp(vec![
                    (1.0, top),
                    (1.0 + (th - 1.0) * bottom_stop.0, bottom_stop.1),
                    (th, bottom_stop.1),
                ]),
            },
            rect(
                [r, 1.0, w - r, 2.0],
                0.0,
                Paint::Solid(pal.white.with_alpha(60)),
            ),
            rect([1.0, r, 2.0, th], 0.0, Paint::Solid(pal.bevel_light)),
            rect([w - 2.0, r, w - 1.0, th], 0.0, Paint::Solid(pal.bevel_dark)),
        ];
        l.extend(extra);
        Element {
            name: String::new(),
            w,
            h: th,
            frame: [r, r, 0.0, r],
            layers: l,
        }
    };
    let rest_top = pal.window.mix(pal.raised_mid, 0.35);
    let rest_bottom = pal.window.mix(pal.ink, 0.3);
    let mut e = tab(rest_top, (1.0, rest_bottom), Vec::new());
    e.name = "tab-normal".into();
    out.push(e);
    let mut e = tab(
        rest_top.mix(pal.raised_top, 0.6),
        (1.0, rest_bottom),
        Vec::new(),
    );
    e.name = "tab-focused".into();
    out.push(e);
    // Text box of a 28 px tab: about 6..22; underline at its foot, glow
    // up to half the text height.
    let glow = vec![
        rect(
            [r, 14.0, 40.0 - r, 22.0],
            0.0,
            Paint::Ramp(vec![
                (14.0, pal.pink.with_alpha(0)),
                (22.0, pal.pink.with_alpha(153)),
            ]),
        ),
        rect([r, 22.0, 40.0 - r, 24.0], 0.0, Paint::Solid(pal.pink)),
    ];
    let mut e = tab(pal.panel.mix(pal.white, 0.08), (0.6, pal.panel), glow);
    e.name = "tab-toggled".into();
    out.push(e);
    out.push(sliced(
        "tabframe-normal",
        16.0,
        16.0,
        2.0,
        raised(pal.panel, 16.0, 16.0, theme),
    ));
    for (state, c) in [
        ("normal", pal.text_dim),
        ("focused", pal.pink),
        ("pressed", pal.pink_dark),
        ("disabled", pal.text_disabled),
    ] {
        out.push(single(
            &format!("tab-close-{state}"),
            16.0,
            16.0,
            vec![Layer::Path {
                d: "M5 5L11 11M11 5L5 11".into(),
                fill: None,
                stroke: Some((c, 2.0)),
            }],
        ));
    }
    out.push(transparent("tab-tear", 2.0, 16.0));

    // Menus, menu bars, tool bars, headers.
    out.push(sliced(
        "menu-normal",
        16.0,
        16.0,
        2.0,
        raised(pal.panel, 16.0, 16.0, theme),
    ));
    out.push(sliced(
        "tooltip-normal",
        16.0,
        16.0,
        2.0,
        raised(pal.tooltip, 16.0, 16.0, theme),
    ));
    let sel = theme.selection(true);
    for state in ["focused", "pressed", "toggled"] {
        out.push(sliced(
            &format!("menuitem-{state}"),
            32.0,
            24.0,
            4.0,
            plastic(&sel, 32.0, 24.0, 0.0, r - 1.0, theme),
        ));
    }
    out.push(single(
        "menuitem-separator",
        32.0,
        7.0,
        vec![
            rect([0.0, 3.0, 32.0, 4.0], 0.0, Paint::Solid(pal.bevel_dark)),
            rect([0.0, 4.0, 32.0, 5.0], 0.0, Paint::Solid(pal.bevel_light)),
        ],
    ));
    for state in ["normal", "focused"] {
        out.push(single(
            &format!("menuitem-tearoff-{state}"),
            20.0,
            8.0,
            vec![rect([0.0, 3.0, 12.0, 5.0], 0.0, Paint::Solid(pal.text_dim))],
        ));
    }
    let chrome = |h: f32| {
        vec![
            rect(
                [0.0, 0.0, 32.0, h],
                0.0,
                Paint::Ramp(vec![(0.0, pal.chrome_top), (h, pal.chrome_bottom)]),
            ),
            rect([0.0, h - 1.0, 32.0, h], 0.0, Paint::Solid(pal.bevel_dark)),
        ]
    };
    out.push(Element {
        name: "menubar-normal".into(),
        w: 32.0,
        h: 24.0,
        frame: [0.0, 0.0, 1.0, 0.0],
        layers: chrome(24.0),
    });
    out.push(Element {
        name: "toolbar-normal".into(),
        w: 32.0,
        h: 32.0,
        frame: [0.0, 0.0, 1.0, 0.0],
        layers: chrome(32.0),
    });
    out.push(single(
        "toolbar-separator",
        4.0,
        16.0,
        vec![
            rect([1.0, 0.0, 2.0, 16.0], 0.0, Paint::Solid(pal.bevel_dark)),
            rect([2.0, 0.0, 3.0, 16.0], 0.0, Paint::Solid(pal.bevel_light)),
        ],
    ));
    out.push(single("toolbar-handle", 8.0, 10.0, ridge(true)));
    let hover_btn = theme.plastic(PlasticKind::Button, HOVER);
    out.push(sliced(
        "menubaritem-focused",
        32.0,
        24.0,
        4.0,
        plastic(&hover_btn, 32.0, 24.0, 0.0, r, theme),
    ));
    let mut open = plastic(
        &theme.plastic(PlasticKind::Button, PRESSED),
        32.0,
        24.0,
        0.0,
        r,
        theme,
    );
    open.push(rect([r, 21.0, 32.0 - r, 23.0], 0.0, Paint::Solid(pal.pink)));
    out.push(sliced("menubaritem-pressed", 32.0, 24.0, 4.0, open.clone()));
    out.push(sliced("menubaritem-toggled", 32.0, 24.0, 4.0, open));

    // List headers (ListView::paint_header).
    for (state, lit) in [
        ("normal", None),
        ("focused", Some(pal.white.with_alpha(16))),
        ("pressed", Some(pal.ink.with_alpha(70))),
    ] {
        let mut l = vec![rect(
            [0.0, 0.0, 32.0, 24.0],
            0.0,
            Paint::Ramp(vec![(0.0, pal.chrome_top), (24.0, pal.chrome_bottom)]),
        )];
        if let Some(c) = lit {
            l.push(rect([0.0, 0.0, 32.0, 24.0], 0.0, Paint::Solid(c)));
        }
        l.push(rect(
            [0.0, 0.0, 32.0, 1.0],
            0.0,
            Paint::Solid(pal.white.with_alpha(28)),
        ));
        l.push(rect(
            [0.0, 23.0, 32.0, 24.0],
            0.0,
            Paint::Solid(pal.outline),
        ));
        out.push(Element {
            name: format!("header-{state}"),
            w: 32.0,
            h: 24.0,
            frame: [1.0, 2.0, 1.0, 0.0],
            layers: l,
        });
    }
    out.push(single(
        "header-separator",
        2.0,
        24.0,
        vec![
            rect([0.0, 4.0, 1.0, 20.0], 0.0, Paint::Solid(pal.bevel_dark)),
            rect([1.0, 4.0, 2.0, 20.0], 0.0, Paint::Solid(pal.bevel_light)),
        ],
    ));

    // List and tree items: hover tint, pink plastic selection; graphite in
    // inactive windows like the kit's selection without focus.
    out.push(single(
        "itemview-focused",
        32.0,
        24.0,
        vec![rect(
            [0.0, 0.0, 32.0, 24.0],
            0.0,
            Paint::Solid(pal.white.with_alpha(28)),
        )],
    ));
    for state in ["pressed", "toggled"] {
        out.push(sliced(
            &format!("itemview-{state}"),
            32.0,
            24.0,
            4.0,
            plastic(&sel, 32.0, 24.0, 0.0, r - 2.0, theme),
        ));
    }
    let unsel = theme.selection(false);
    out.push(sliced(
        "itemview-toggled-inactive",
        32.0,
        24.0,
        4.0,
        plastic(&unsel, 32.0, 24.0, 0.0, r - 2.0, theme),
    ));

    // Frames around views (sunken) and group boxes (etched).
    out.push(Element {
        name: "common-normal".into(),
        w: 16.0,
        h: 16.0,
        frame: [2.0; 4],
        layers: vec![
            ring([0.0, 0.0, 16.0, 16.0], 2.0, 1.0, pal.outline),
            // The inner shadow along the top and left edge of a sunken well.
            Layer::Rect {
                at: [1.0, 1.0, 15.0, 15.0],
                radii: [1.0; 4],
                hole: Some(([2.0, 2.0, 15.0, 15.0], [0.0; 4])),
                paint: Paint::Solid(pal.ink.with_alpha(90)),
            },
        ],
    });
    out.push(Element {
        name: "group-normal".into(),
        w: 32.0,
        h: 32.0,
        frame: [4.0; 4],
        layers: vec![
            ring(
                [1.0, 1.0, 32.0, 32.0],
                3.0,
                1.0,
                pal.bevel_light.with_alpha(160),
            ),
            ring([0.0, 0.0, 31.0, 31.0], 3.0, 1.0, pal.bevel_dark),
        ],
    });

    // Splitter handle: transparent, a light tint under the pointer.
    for (state, a) in [("normal", 0u8), ("focused", 16), ("pressed", 28)] {
        out.push(single(
            &format!("splitter-{state}"),
            8.0,
            16.0,
            vec![rect(
                [0.0, 0.0, 8.0, 16.0],
                0.0,
                Paint::Solid(pal.white.with_alpha(a)),
            )],
        ));
    }
    out.push(single(
        "sizegrip-normal",
        12.0,
        12.0,
        (0..3)
            .flat_map(|k| {
                let o = 4.0 * k as f32;
                vec![
                    rect(
                        [10.0 - o, 8.0, 11.0 - o, 9.0],
                        0.0,
                        Paint::Solid(pal.bevel_light),
                    ),
                    rect(
                        [8.0, 10.0 - o, 9.0, 11.0 - o],
                        0.0,
                        Paint::Solid(pal.bevel_light),
                    ),
                ]
            })
            .collect(),
    ));
    out.push(single(
        "sizegrip-focused",
        12.0,
        12.0,
        vec![rect([8.0, 8.0, 11.0, 11.0], 0.0, Paint::Solid(pal.pink))],
    ));

    // Dials: a round well with a glass knob.
    out.push(single(
        "dial",
        64.0,
        64.0,
        vec![
            rect([0.0, 0.0, 64.0, 64.0], 32.0, Paint::Solid(pal.outline)),
            rect([1.0, 1.0, 63.0, 63.0], 31.0, Paint::Solid(pal.field)),
        ],
    ));
    out.push(transparent("dial-notches", 64.0, 64.0));
    out.push(single(
        "dial-handle",
        12.0,
        12.0,
        plastic(
            &theme.plastic(PlasticKind::Glass, NORMAL),
            12.0,
            12.0,
            0.0,
            6.0,
            theme,
        ),
    ));

    // Dock widgets and MDI title bars like the compositor's frames.
    out.push(sliced(
        "dock-normal",
        16.0,
        16.0,
        2.0,
        raised(pal.window, 16.0, 16.0, theme),
    ));
    let tb = &spec.titlebar;
    let tb_ramp = Paint::Ramp(vec![
        (0.0, color(&tb.top)),
        (14.0, color(&tb.mid)),
        (28.0, color(&tb.bottom)),
    ]);
    for (state, line) in [("normal", pal.ink), ("focused", pal.pink)] {
        out.push(Element {
            name: format!("titlebar-{state}"),
            w: 32.0,
            h: 28.0,
            frame: [1.0, 0.0, 2.0, 0.0],
            layers: vec![
                rect([0.0, 0.0, 32.0, 28.0], 0.0, tb_ramp.clone()),
                rect(
                    [0.0, 0.0, 32.0, 1.0],
                    0.0,
                    Paint::Solid(pal.white.with_alpha(tb.gloss)),
                ),
                rect([0.0, 26.0, 32.0, 28.0], 0.0, Paint::Solid(line)),
            ],
        });
    }
    let bs = tb.button_size as f32;
    let wb = |hot: bool, pressed: bool| {
        let (top, mid, bottom, outline) = if hot {
            (color(&tb.close_hot_top), pal.pink, pal.pink_dark, pal.wine)
        } else {
            (
                color(&tb.button_top),
                color(&tb.button_mid),
                color(&tb.button_bottom),
                pal.ink,
            )
        };
        let (top, bottom) = if pressed {
            (bottom, top)
        } else {
            (top, bottom)
        };
        let p = Plastic {
            outline,
            top,
            mid,
            bottom,
            sheen_top: if pressed {
                0
            } else if hot {
                130
            } else {
                70
            },
            sheen_bottom: if pressed {
                0
            } else if hot {
                30
            } else {
                8
            },
            gloss_line: 0,
            shade_line: pal.ink.with_alpha(0),
            text: pal.white,
            text_shadow: None,
            sunk: false,
        };
        plastic(&p, bs, bs, 0.0, tb.button_radius as f32, theme)
    };
    let glyph = |name: &str, c: Rgba| -> Vec<Layer> {
        let shadow = pal.ink.with_alpha(200);
        let mut l = Vec::new();
        for (dy, col) in [(1.0, shadow), (0.0, c)] {
            match name {
                "minimize" => l.push(rect(
                    [6.0, 12.0 + dy, 14.0, 14.0 + dy],
                    0.0,
                    Paint::Solid(col),
                )),
                "maximize" => l.push(Layer::Path {
                    d: format!(
                        "M6 {a}H14V{b}H6ZM7 {c}V{d}H13V{c}Z",
                        a = 6.0 + dy,
                        b = 14.0 + dy,
                        c = 8.0 + dy,
                        d = 13.0 + dy
                    ),
                    fill: Some(col),
                    stroke: None,
                }),
                "restore" => l.push(Layer::Path {
                    d: format!(
                        "M8 {a}H15V{b}H14V{c}H8ZM5 {d}H12V{e}H5ZM6 {f}V{g}H11V{f}Z",
                        a = 5.0 + dy,
                        b = 12.0 + dy,
                        c = 7.0 + dy,
                        d = 8.0 + dy,
                        e = 15.0 + dy,
                        f = 10.0 + dy,
                        g = 14.0 + dy
                    ),
                    fill: Some(col),
                    stroke: None,
                }),
                _ => l.push(Layer::Path {
                    d: format!(
                        "M6.5 {a}L13.5 {b}M13.5 {a}L6.5 {b}",
                        a = 6.5 + dy,
                        b = 13.5 + dy
                    ),
                    fill: None,
                    stroke: Some((col, 2.0)),
                }),
            }
        }
        l
    };
    for name in ["minimize", "maximize", "restore", "close", "shade"] {
        let shape = if name == "shade" { "minimize" } else { name };
        for (state, hot, pressed, c) in [
            ("normal", false, false, pal.white),
            ("focused", name == "close", false, pal.white),
            ("pressed", name == "close", true, pal.white),
            ("disabled", false, false, color(&tb.text_inactive)),
        ] {
            let mut l = wb(hot, pressed);
            l.extend(glyph(shape, c));
            out.push(single(&format!("mdi-{name}-{state}"), bs, bs, l));
        }
    }
    out.push(transparent("mdi-menu-normal", bs, bs));
    out
}

/// The complete SVG document.
pub fn svg(theme: &Theme, spec: &Spec) -> Result<String, String> {
    let elements = elements(theme, spec);
    let mut body = String::new();
    let mut defs = String::new();
    let mut gradients = 0usize;
    let (mut x, mut y, mut row_h, mut width) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for e in &elements {
        if x + e.w > 1024.0 && x > 0.0 {
            x = 0.0;
            y += row_h + 8.0;
            row_h = 0.0;
        }
        render(e, x, y, &mut body, &mut defs, &mut gradients)?;
        x += e.w + 8.0;
        row_h = row_h.max(e.h);
        width = width.max(x);
    }
    let height = y + row_h;
    let mut out = String::new();
    let _ = writeln!(out, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    let _ = writeln!(out, "<!-- SPDX-License-Identifier: LicenseRef-MOL-1.0 -->");
    let _ = writeln!(
        out,
        "<!-- Generated by `xtask-assets themes` from the kit theme; do not edit. -->"
    );
    let _ = writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">"
    );
    let _ = writeln!(out, "<defs>\n{defs}</defs>");
    out.push_str(&body);
    out.push_str("</svg>\n");
    Ok(out)
}

fn hex(c: Rgba) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

fn opacity(c: Rgba) -> String {
    let v = (f32::from(c.a) / 255.0 * 1000.0).round() / 1000.0;
    format!("{v}")
}

fn num(v: f32) -> String {
    let v = (v * 1000.0).round() / 1000.0;
    format!("{v}")
}

/// The nine regions of an element: `(suffix, region)`.
fn pieces(e: &Element) -> Vec<(&'static str, Box4)> {
    let [t, r, b, l] = e.frame;
    if e.frame == [0.0; 4] {
        return vec![("", [0.0, 0.0, e.w, e.h])];
    }
    let xs = [0.0, l, e.w - r, e.w];
    let ys = [0.0, t, e.h - b, e.h];
    let names = [
        ["-topleft", "-top", "-topright"],
        ["-left", "", "-right"],
        ["-bottomleft", "-bottom", "-bottomright"],
    ];
    let mut out = Vec::new();
    for (row, row_names) in names.iter().enumerate() {
        for (col, suffix) in row_names.iter().enumerate() {
            let region = [xs[col], ys[row], xs[col + 1], ys[row + 1]];
            if region[2] > region[0] && region[3] > region[1] {
                out.push((*suffix, region));
            }
        }
    }
    out
}

fn intersect(a: Box4, b: Box4) -> Option<Box4> {
    let r = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    (r[2] > r[0] && r[3] > r[1]).then_some(r)
}

/// Path of `at` clipped to `region`; a corner stays round only where the
/// clipped rectangle still has the original corner. Errors when an arc
/// would be cut, so every element keeps its arcs inside corner pieces.
fn clipped_path(
    at: Box4,
    radii: [f32; 4],
    region: Box4,
    ox: f32,
    oy: f32,
) -> Result<Option<(String, Box4)>, String> {
    let Some(c) = intersect(at, region) else {
        return Ok(None);
    };
    let keep = [
        c[0] == at[0] && c[1] == at[1],
        c[2] == at[2] && c[1] == at[1],
        c[2] == at[2] && c[3] == at[3],
        c[0] == at[0] && c[3] == at[3],
    ];
    let mut rr = [0.0f32; 4];
    for k in 0..4 {
        if radii[k] > 0.0 {
            let full = [
                (at[0], at[1]),
                (at[2], at[1]),
                (at[2], at[3]),
                (at[0], at[3]),
            ][k];
            // The arc's square must lie in the clipped rectangle or miss it.
            let sq = match k {
                0 => [full.0, full.1, full.0 + radii[k], full.1 + radii[k]],
                1 => [full.0 - radii[k], full.1, full.0, full.1 + radii[k]],
                2 => [full.0 - radii[k], full.1 - radii[k], full.0, full.1],
                _ => [full.0, full.1 - radii[k], full.0 + radii[k], full.1],
            };
            if keep[k] {
                if sq[0] < c[0] - 0.001
                    || sq[1] < c[1] - 0.001
                    || sq[2] > c[2] + 0.001
                    || sq[3] > c[3] + 0.001
                {
                    return Err(format!("corner arc {k} does not fit into piece {region:?}"));
                }
                rr[k] = radii[k];
            } else if intersect(sq, c).is_some() {
                return Err(format!("corner arc {k} is cut by piece {region:?}"));
            }
        }
    }
    let (x0, y0, x1, y1) = (c[0] + ox, c[1] + oy, c[2] + ox, c[3] + oy);
    let mut d = String::new();
    let _ = write!(d, "M{} {}", num(x0 + rr[0]), num(y0));
    let _ = write!(d, "H{}", num(x1 - rr[1]));
    if rr[1] > 0.0 {
        let _ = write!(
            d,
            "A{0} {0} 0 0 1 {1} {2}",
            num(rr[1]),
            num(x1),
            num(y0 + rr[1])
        );
    }
    let _ = write!(d, "V{}", num(y1 - rr[2]));
    if rr[2] > 0.0 {
        let _ = write!(
            d,
            "A{0} {0} 0 0 1 {1} {2}",
            num(rr[2]),
            num(x1 - rr[2]),
            num(y1)
        );
    }
    let _ = write!(d, "H{}", num(x0 + rr[3]));
    if rr[3] > 0.0 {
        let _ = write!(
            d,
            "A{0} {0} 0 0 1 {1} {2}",
            num(rr[3]),
            num(x0),
            num(y1 - rr[3])
        );
    }
    let _ = write!(d, "V{}", num(y0 + rr[0]));
    if rr[0] > 0.0 {
        let _ = write!(
            d,
            "A{0} {0} 0 0 1 {1} {2}",
            num(rr[0]),
            num(x0 + rr[0]),
            num(y0)
        );
    }
    d.push('Z');
    Ok(Some((d, c)))
}

/// Gradient stops of a ramp over `[from, to]`, as offsets in `0..=1`.
fn slice(ramp: &[(f32, Rgba)], from: f32, to: f32) -> Vec<(f32, Rgba)> {
    let at = |v: f32| {
        let Some(first) = ramp.first() else {
            return Rgba::rgb(0, 0, 0);
        };
        if v <= first.0 {
            return first.1;
        }
        for w in ramp.windows(2) {
            let (a, b) = (w[0], w[1]);
            if v <= b.0 {
                let t = if b.0 > a.0 {
                    (v - a.0) / (b.0 - a.0)
                } else {
                    1.0
                };
                return a.1.mix(b.1, t);
            }
        }
        ramp.last().map_or(first.1, |l| l.1)
    };
    let span = (to - from).max(0.001);
    let mut stops = vec![(0.0, at(from))];
    for &(v, c) in ramp {
        if v > from && v < to {
            stops.push(((v - from) / span, c));
        }
    }
    stops.push((1.0, at(to)));
    stops
}

fn render(
    e: &Element,
    ox: f32,
    oy: f32,
    body: &mut String,
    defs: &mut String,
    gradients: &mut usize,
) -> Result<(), String> {
    let sliced = e.frame != [0.0; 4];
    for (suffix, region) in pieces(e) {
        let _ = writeln!(body, "<g id=\"{}{}\">", e.name, suffix);
        // An invisible rectangle pins the bounds Kvantum reads to the piece.
        let _ = writeln!(
            body,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#000000\" fill-opacity=\"0\"/>",
            num(region[0] + ox),
            num(region[1] + oy),
            num(region[2] - region[0]),
            num(region[3] - region[1])
        );
        for layer in &e.layers {
            match layer {
                Layer::Rect {
                    at,
                    radii,
                    hole,
                    paint,
                } => {
                    let Some((mut d, bounds)) = clipped_path(*at, *radii, region, ox, oy)
                        .map_err(|m| format!("{}{suffix}: {m}", e.name))?
                    else {
                        continue;
                    };
                    if let Some((h, hr)) = hole {
                        if let Some((hd, _)) = clipped_path(*h, *hr, region, ox, oy)
                            .map_err(|m| format!("{}{suffix}: {m}", e.name))?
                        {
                            d.push_str(&hd);
                        }
                    }
                    let fill = match paint {
                        Paint::Solid(c) => {
                            format!("fill=\"{}\" fill-opacity=\"{}\"", hex(*c), opacity(*c))
                        }
                        Paint::Ramp(ramp) | Paint::HRamp(ramp) => {
                            let vertical = matches!(paint, Paint::Ramp(_));
                            let (from, to) = if vertical {
                                (bounds[1], bounds[3])
                            } else {
                                (bounds[0], bounds[2])
                            };
                            *gradients += 1;
                            let id = format!("g{gradients}");
                            let (x2, y2) = if vertical { (0, 1) } else { (1, 0) };
                            let _ = writeln!(defs, "<linearGradient id=\"{id}\" x1=\"0\" y1=\"0\" x2=\"{x2}\" y2=\"{y2}\">");
                            for (off, c) in slice(ramp, from, to) {
                                let _ = writeln!(
                                    defs,
                                    "<stop offset=\"{}\" stop-color=\"{}\" stop-opacity=\"{}\"/>",
                                    num(off.clamp(0.0, 1.0)),
                                    hex(c),
                                    opacity(c)
                                );
                            }
                            defs.push_str("</linearGradient>\n");
                            format!("fill=\"url(#{id})\"")
                        }
                    };
                    let _ = writeln!(body, "<path d=\"{d}\" {fill} fill-rule=\"evenodd\"/>");
                }
                Layer::Path { d, fill, stroke } => {
                    if sliced {
                        return Err(format!(
                            "{}: free paths need an element without frame",
                            e.name
                        ));
                    }
                    let fill = match fill {
                        Some(c) => format!("fill=\"{}\" fill-opacity=\"{}\"", hex(*c), opacity(*c)),
                        None => "fill=\"none\"".to_owned(),
                    };
                    let stroke = match stroke {
                        Some((c, w)) => format!(
                            " stroke=\"{}\" stroke-opacity=\"{}\" stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"",
                            hex(*c),
                            opacity(*c),
                            num(*w)
                        ),
                        None => String::new(),
                    };
                    let _ = writeln!(
                        body,
                        "<path transform=\"translate({} {})\" d=\"{d}\" {fill}{stroke}/>",
                        num(ox),
                        num(oy)
                    );
                }
            }
        }
        body.push_str("</g>\n");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn spec() -> Spec {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/themes/tokens.toml");
        match Spec::load(&path) {
            Ok(s) => s,
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn every_element_slices_cleanly() {
        let svg = svg(&Theme::default(), &spec());
        let Ok(svg) = svg else {
            panic!("{svg:?}");
        };
        for id in [
            "button-normal-topleft",
            "button-toggled",
            "lineedit-focused-right",
            "tab-toggled-top",
            "checkbox-checked-normal",
            "radio-checked-focused",
            "slider-toggled-bottomleft",
            "sslider-pressed-left",
            "mdi-close-focused",
            "focus-top",
        ] {
            assert!(svg.contains(&format!("id=\"{id}\"")), "{id}");
        }
        let doc = crate::svg::Document::parse(&svg, Path::new("kvantum.svg"), None);
        assert!(doc.is_ok());
    }

    #[test]
    fn ids_are_unique() {
        let els = elements(&Theme::default(), &spec());
        let mut names: Vec<_> = els.iter().map(|e| e.name.clone()).collect();
        names.sort();
        let before = names.len();
        names.dedup();
        assert_eq!(before, names.len());
    }

    #[test]
    fn arcs_must_not_be_cut() {
        let cut = clipped_path(
            [0.0, 0.0, 10.0, 10.0],
            [4.0; 4],
            [0.0, 0.0, 2.0, 10.0],
            0.0,
            0.0,
        );
        assert!(cut.is_err());
        let ok = clipped_path(
            [0.0, 0.0, 10.0, 10.0],
            [4.0; 4],
            [0.0, 0.0, 4.0, 4.0],
            0.0,
            0.0,
        );
        assert!(matches!(ok, Ok(Some((ref d, _))) if d.contains('A')));
        let miss = clipped_path(
            [0.0, 0.0, 10.0, 10.0],
            [4.0; 4],
            [20.0, 0.0, 24.0, 4.0],
            0.0,
            0.0,
        );
        assert!(matches!(miss, Ok(None)));
    }

    #[test]
    fn ramp_slices_interpolate() {
        let black = Rgba::rgb(0, 0, 0);
        let white = Rgba::rgb(255, 255, 255);
        let s = slice(&[(0.0, black), (10.0, white)], 5.0, 10.0);
        assert_eq!(s.first().map(|s| s.1), Some(black.mix(white, 0.5)));
        assert_eq!(s.last().map(|s| s.1), Some(white));
        assert_eq!(over(black, white.with_alpha(0)), black);
        assert_eq!(over(black, white), white);
    }
}
