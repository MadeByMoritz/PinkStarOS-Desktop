// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Turns the kit theme and the extra tokens into template values.
//!
//! Every colour, gradient and size in the generated themes comes from here,
//! so the GTK and Qt themes follow `pinkstar_kit::theme` exactly.

use pinkstar_kit::text::{MONO_FAMILY, UI_FAMILY};
use pinkstar_kit::theme::{Plastic, PlasticKind, Rgba, Theme, VisualState};

use super::spec::{color, Spec};
use super::template::{alpha, css_color, Tokens, Value};

/// The interaction states the toolkits distinguish.
pub const STATES: [(&str, VisualState); 4] = [
    (
        "normal",
        VisualState {
            hover: 0.0,
            pressed: false,
            disabled: false,
        },
    ),
    (
        "hover",
        VisualState {
            hover: 1.0,
            pressed: false,
            disabled: false,
        },
    ),
    (
        "pressed",
        VisualState {
            hover: 0.0,
            pressed: true,
            disabled: false,
        },
    ),
    (
        "disabled",
        VisualState {
            hover: 0.0,
            pressed: false,
            disabled: true,
        },
    ),
];

pub const KINDS: [(&str, PlasticKind); 4] = [
    ("button", PlasticKind::Button),
    ("accent", PlasticKind::Accent),
    ("glass", PlasticKind::Glass),
    ("thumb", PlasticKind::Thumb),
];

/// Font size in points at 96 dpi, rounded to a half point as GTK and Qt
/// font settings expect.
pub fn points(px: f32) -> f32 {
    (px * 72.0 / 96.0 * 2.0).round() / 2.0
}

fn fmt_pt(pt: f32) -> String {
    if pt.fract() == 0.0 {
        format!("{pt:.0}")
    } else {
        format!("{pt:.1}")
    }
}

fn px(v: f32) -> String {
    if v.fract() == 0.0 {
        format!("{v:.0}px")
    } else {
        format!("{v}px")
    }
}

/// CSS for one plastic surface.
pub struct PlasticCss {
    pub background: String,
    pub border: Rgba,
    pub shadow: String,
    pub color: Rgba,
    pub text_shadow: String,
}

/// The kit's plastic recipe (`Painter::plastic`) as CSS layers: the sheen
/// on the upper half over the three stop body, the gloss and shade lines
/// and the sunk shadow as inset box shadows.
pub fn plastic_css(p: &Plastic, theme: &Theme) -> PlasticCss {
    let white = theme.palette.white;
    let ink = theme.palette.ink;
    let body = format!(
        "linear-gradient(to bottom, {}, {} 50%, {})",
        css_color(p.top),
        css_color(p.mid),
        css_color(p.bottom)
    );
    let background = if p.sheen_top > 0 || p.sheen_bottom > 0 {
        format!(
            "linear-gradient(to bottom, {}, {} 50%, {} 50%), {body}",
            css_color(white.with_alpha(p.sheen_top)),
            css_color(white.with_alpha(p.sheen_bottom)),
            css_color(white.with_alpha(0)),
        )
    } else {
        body
    };
    let mut shadows = Vec::new();
    if p.sunk {
        shadows.push(format!("inset 0 1px {}", css_color(ink.with_alpha(150))));
        shadows.push(format!("inset 0 2px {}", css_color(ink.with_alpha(60))));
    }
    if p.gloss_line > 0 {
        shadows.push(format!(
            "inset 0 1px {}",
            css_color(white.with_alpha(p.gloss_line))
        ));
    }
    if p.shade_line.a > 0 {
        shadows.push(format!("inset 0 -1px {}", css_color(p.shade_line)));
    }
    let shadow = if shadows.is_empty() {
        "none".to_owned()
    } else {
        shadows.join(", ")
    };
    let text_shadow = match p.text_shadow {
        Some(c) => format!("0 1px {}", css_color(c)),
        None => "none".to_owned(),
    };
    PlasticCss {
        background,
        border: p.outline,
        shadow,
        color: p.text,
        text_shadow,
    }
}

fn insert_plastic(t: &mut Tokens, name: &str, p: &Plastic, theme: &Theme) {
    let css = plastic_css(p, theme);
    t.insert(format!("{name}-bg"), Value::Text(css.background));
    t.insert(format!("{name}-border"), Value::Color(css.border));
    t.insert(format!("{name}-shadow"), Value::Text(css.shadow));
    t.insert(format!("{name}-color"), Value::Color(css.color));
    t.insert(format!("{name}-text-shadow"), Value::Text(css.text_shadow));
    t.insert(format!("{name}-top"), Value::Color(p.top));
    t.insert(format!("{name}-mid"), Value::Color(p.mid));
    t.insert(format!("{name}-bottom"), Value::Color(p.bottom));
    t.insert(format!("{name}-sheen-top"), Value::Text(alpha(p.sheen_top)));
    t.insert(
        format!("{name}-sheen-bottom"),
        Value::Text(alpha(p.sheen_bottom)),
    );
}

/// All template tokens.
pub fn collect(theme: &Theme, spec: &Spec) -> Tokens {
    let mut t = Tokens::new();
    let p = &theme.palette;
    let m = &theme.metrics;
    let colors = [
        ("pink", p.pink),
        ("pink-light", p.pink_light),
        ("pink-dark", p.pink_dark),
        ("wine", p.wine),
        ("ink", p.ink),
        ("white", p.white),
        ("window", p.window),
        ("chrome-top", p.chrome_top),
        ("chrome-bottom", p.chrome_bottom),
        ("panel", p.panel),
        ("field", p.field),
        ("field-alt", p.field_alt),
        ("outline", p.outline),
        ("outline-hover", p.outline_hover),
        ("bevel-light", p.bevel_light),
        ("bevel-dark", p.bevel_dark),
        ("raised-top", p.raised_top),
        ("raised-mid", p.raised_mid),
        ("raised-bottom", p.raised_bottom),
        ("glass-top", p.glass_top),
        ("glass-mid", p.glass_mid),
        ("glass-bottom", p.glass_bottom),
        ("text", p.text),
        ("text-dim", p.text_dim),
        ("text-disabled", p.text_disabled),
        ("text-on-glass", p.text_on_glass),
        ("selection-text", p.selection_text),
        ("selection-inactive", p.selection_inactive),
        ("focus", p.focus),
        ("hover", p.hover),
        ("tooltip", p.tooltip),
        ("shadow", p.shadow),
        // Derived exactly as the kit widgets derive them.
        ("field-disabled", p.field.mix(p.window, 0.5)),
        ("well-hover", p.field.mix(p.bevel_light, 0.35)),
        (
            "well-pressed",
            p.field.mix(p.bevel_light, 0.35).mix(p.ink, 0.5),
        ),
        ("text-selection", p.pink.mix(p.pink_dark, 0.35)),
        ("tab-rest-top", p.window.mix(p.raised_mid, 0.35)),
        (
            "tab-hover-top",
            p.window.mix(p.raised_mid, 0.35).mix(p.raised_top, 0.6),
        ),
        ("tab-rest-bottom", p.window.mix(p.ink, 0.3)),
        ("tab-top", p.panel.mix(p.white, 0.08)),
        ("focus-ring", p.focus.with_alpha(230)),
    ];
    for (name, c) in colors {
        t.insert(name.to_owned(), Value::Color(c));
    }
    for (kind_name, kind) in KINDS {
        for (state_name, state) in STATES {
            let plastic = theme.plastic(kind, state);
            insert_plastic(
                &mut t,
                &format!("{kind_name}-{state_name}"),
                &plastic,
                theme,
            );
        }
    }
    insert_plastic(&mut t, "selection", &theme.selection(true), theme);
    insert_plastic(
        &mut t,
        "selection-unfocused",
        &theme.selection(false),
        theme,
    );

    let sizes = [
        ("radius", m.radius),
        ("radius-large", m.radius_large),
        ("radius-small", (m.radius - 2.0).max(1.0)),
        ("radius-check", 2.0),
        ("control-height", m.control_height),
        // GTK sizes the content box: the outline takes one pixel each side.
        ("control-inner", m.control_height - 2.0),
        ("control-padding", m.control_padding),
        ("button-min-width", m.button_min_width),
        (
            "button-min-inner",
            m.button_min_width - 2.0 - 2.0 * m.control_padding,
        ),
        ("padding", m.padding),
        ("spacing", m.spacing),
        ("spacing-small", m.spacing_small),
        ("row-height", m.row_height),
        ("indent", m.indent),
        ("scrollbar", m.scrollbar),
        ("focus-width", m.focus_width),
        ("focus-gap", m.focus_gap),
        ("focus-radius", m.radius + m.focus_gap + m.focus_width),
        ("check-size", m.check_size),
        ("switch-width", m.switch_width),
        ("switch-height", m.switch_height),
        ("switch-knob", m.switch_height - 4.0),
        ("slider-thumb", m.slider_thumb),
        ("slider-track", m.slider_track),
        ("progress-height", m.progress_height),
        ("progress-inner", m.progress_height - 4.0),
        // The fill sits 2 px inside the well (ProgressBar::paint), outline included.
        ("progress-fill", m.progress_height - 6.0),
        ("menu-item-height", m.menu_item_height),
        ("menu-min-width", m.menu_min_width),
        ("tab-height", m.tab_height),
        ("accent-line", m.accent_line),
        ("splitter", m.splitter),
        ("icon-small", m.icon_small),
        ("icon-large", m.icon_large),
        ("shadow-size", m.shadow),
    ];
    for (name, v) in sizes {
        t.insert(name.to_owned(), Value::Text(px(v)));
    }

    let f = &theme.fonts;
    let size = fmt_pt(points(f.ui.size));
    t.insert("font-family".into(), Value::Text(UI_FAMILY.into()));
    t.insert("mono-family".into(), Value::Text(MONO_FAMILY.into()));
    t.insert("font-size".into(), Value::Text(format!("{size}pt")));
    t.insert("font-size-pt".into(), Value::Text(size.clone()));
    t.insert(
        "font-small".into(),
        Value::Text(format!("{}pt", fmt_pt(points(f.small.size)))),
    );
    t.insert(
        "font-heading".into(),
        Value::Text(format!("{}pt", fmt_pt(points(f.heading.size)))),
    );
    t.insert(
        "font-name".into(),
        Value::Text(format!("{UI_FAMILY} {size}")),
    );
    t.insert(
        "mono-name".into(),
        Value::Text(format!("{MONO_FAMILY} {size}")),
    );
    t.insert(
        "transition".into(),
        Value::Text(format!("{}ms", theme.fast().as_millis())),
    );

    let meta = &spec.theme;
    t.insert("theme-name".into(), Value::Text(meta.name.clone()));
    t.insert("theme-comment".into(), Value::Text(meta.comment.clone()));
    t.insert("icon-theme".into(), Value::Text(meta.icon_theme.clone()));
    t.insert(
        "cursor-theme".into(),
        Value::Text(meta.cursor_theme.clone()),
    );
    t.insert(
        "cursor-size".into(),
        Value::Text(meta.cursor_size.to_string()),
    );

    // Plain numbers for formats without units (Kvantum).
    for (name, v) in [
        ("splitter-num", m.splitter),
        ("scrollbar-num", m.scrollbar),
        ("slider-track-num", m.slider_track),
        ("slider-half-num", m.slider_track / 2.0),
        ("slider-thumb-num", m.slider_thumb),
        ("check-size-num", m.check_size),
        ("spacing-num", m.spacing),
        ("spacing-small-num", m.spacing_small),
        ("padding-num", m.padding),
        ("control-height-num", m.control_height),
        ("button-min-width-num", m.button_min_width),
        ("tab-height-num", m.tab_height),
        ("row-height-num", m.row_height),
        ("menu-item-height-num", m.menu_item_height),
        ("wbutton-size-num", spec.titlebar.button_size as f32),
    ] {
        t.insert(
            name.to_owned(),
            Value::Text(format!("{}", v.round() as i64)),
        );
    }

    let tb = &spec.titlebar;
    let tb_top = color(&tb.top);
    let tb_mid = color(&tb.mid);
    let tb_bottom = color(&tb.bottom);
    let white = p.white;
    // The compositor's title bar: three stop graphite, a soft sheen on the
    // upper half and the gloss line along the top.
    t.insert(
        "titlebar-bg".into(),
        Value::Text(format!(
            "linear-gradient(to bottom, {}, {} 50%), linear-gradient(to bottom, {}, {} 50%, {})",
            css_color(white.with_alpha(40)),
            css_color(white.with_alpha(0)),
            css_color(tb_top),
            css_color(tb_mid),
            css_color(tb_bottom)
        )),
    );
    t.insert(
        "titlebar-gloss".into(),
        Value::Color(white.with_alpha(tb.gloss)),
    );
    t.insert(
        "titlebar-gloss-inactive".into(),
        Value::Color(white.with_alpha(tb.gloss_inactive)),
    );
    t.insert(
        "titlebar-text-inactive".into(),
        Value::Color(color(&tb.text_inactive)),
    );
    t.insert("titlebar-height".into(), Value::Text(px(tb.height as f32)));
    // Content height inside the 2 px accent line and the 1 px top edge.
    t.insert(
        "titlebar-inner".into(),
        Value::Text(px((tb.height - tb.accent_line - 1) as f32)),
    );
    t.insert(
        "titlebar-accent".into(),
        Value::Text(px(tb.accent_line as f32)),
    );
    t.insert(
        "wbutton-size".into(),
        Value::Text(px(tb.button_size as f32)),
    );
    t.insert(
        "wbutton-inner".into(),
        Value::Text(px((tb.button_size - 2) as f32)),
    );
    t.insert(
        "wbutton-spacing".into(),
        Value::Text(px(tb.button_spacing as f32)),
    );
    t.insert(
        "wbutton-margin".into(),
        Value::Text(px(tb.button_margin as f32)),
    );
    t.insert(
        "wbutton-radius".into(),
        Value::Text(px(tb.button_radius as f32)),
    );
    let (b_top, b_mid, b_bottom) = (
        color(&tb.button_top),
        color(&tb.button_mid),
        color(&tb.button_bottom),
    );
    let gloss = |top: u8, bottom: u8| {
        format!(
            "linear-gradient(to bottom, {}, {} 50%, {} 50%)",
            css_color(white.with_alpha(top)),
            css_color(white.with_alpha(bottom)),
            css_color(white.with_alpha(0))
        )
    };
    let body = |a: Rgba, b: Rgba, c: Rgba| {
        format!(
            "linear-gradient(to bottom, {}, {} 50%, {})",
            css_color(a),
            css_color(b),
            css_color(c)
        )
    };
    let lift = |c: Rgba, f: f32| c.mix(white, f);
    t.insert(
        "wbutton-bg".into(),
        Value::Text(format!(
            "{}, {}",
            gloss(70, 8),
            body(b_top, b_mid, b_bottom)
        )),
    );
    t.insert(
        "wbutton-hover-bg".into(),
        Value::Text(format!(
            "{}, {}",
            gloss(70, 8),
            body(lift(b_top, 0.2), lift(b_mid, 0.15), lift(b_bottom, 0.1))
        )),
    );
    t.insert(
        "wbutton-pressed-bg".into(),
        Value::Text(body(b_bottom, b_mid, b_top)),
    );
    let hot_top = color(&tb.close_hot_top);
    t.insert(
        "wclose-hot-bg".into(),
        Value::Text(format!(
            "{}, {}",
            gloss(130, 30),
            body(hot_top, p.pink, p.pink_dark)
        )),
    );
    t.insert(
        "wclose-pressed-bg".into(),
        Value::Text(body(p.pink_dark, p.pink, hot_top)),
    );
    t.insert("glyph-shadow".into(), Value::Color(p.ink.with_alpha(200)));
    let st = &spec.status;
    for (name, value) in [
        ("success", &st.success),
        ("warning", &st.warning),
        ("error", &st.error),
        ("link", &st.link),
        ("link-visited", &st.link_visited),
    ] {
        t.insert(name.to_owned(), Value::Color(color(value)));
    }
    t.insert("alpha-glyph-shadow".into(), Value::Text(alpha(200)));
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn tokens() -> Tokens {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/themes/tokens.toml");
        match Spec::load(&path) {
            Ok(spec) => collect(&Theme::default(), &spec),
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn colours_come_from_the_kit() {
        let t = tokens();
        let theme = Theme::default();
        assert_eq!(t.get("pink"), Some(&Value::Color(theme.palette.pink)));
        assert_eq!(t.get("window"), Some(&Value::Color(theme.palette.window)));
        assert_eq!(t.get("radius"), Some(&Value::Text("4px".into())));
        assert_eq!(t.get("control-inner"), Some(&Value::Text("22px".into())));
    }

    #[test]
    fn plastic_layers_follow_the_recipe() {
        let theme = Theme::default();
        let p = theme.plastic(PlasticKind::Button, STATES[0].1);
        let css = plastic_css(&p, &theme);
        assert!(css
            .background
            .starts_with("linear-gradient(to bottom, rgba(255, 255, 255,"));
        assert!(css.background.contains(&css_color(p.mid)));
        assert!(css.shadow.contains("inset 0 1px"));
        let pressed = plastic_css(&theme.plastic(PlasticKind::Button, STATES[2].1), &theme);
        assert!(pressed.shadow.starts_with("inset 0 1px rgba(11, 11, 15"));
    }

    #[test]
    fn every_kind_and_state_has_tokens() {
        let t = tokens();
        for (kind, _) in KINDS {
            for (state, _) in STATES {
                for part in ["bg", "border", "shadow", "color", "text-shadow"] {
                    let key = format!("{kind}-{state}-{part}");
                    assert!(t.contains_key(&key), "{key}");
                }
            }
        }
    }

    #[test]
    fn font_points() {
        assert_eq!(points(13.0), 10.0);
        assert_eq!(points(11.0), 8.5);
        assert_eq!(fmt_pt(10.0), "10");
        assert_eq!(fmt_pt(8.5), "8.5");
    }
}
