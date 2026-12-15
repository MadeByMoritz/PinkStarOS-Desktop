// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Pieces every shell widget shares: the shell theme, icon references,
//! hover and press tracking, and the plastic surfaces of the panel.

use std::sync::Arc;
use std::time::Instant;

use pinkstar_kit::anim::Anim;
use pinkstar_kit::event::MouseButton;
use pinkstar_kit::geom::{IRect, Rect};
use pinkstar_kit::painter::{Fill, Painter};
use pinkstar_kit::theme::{Plastic, PlasticKind, Rgba, Theme, VisualState};
use pinkstar_kit::tiny_skia::Pixmap;
use pinkstar_kit::widget::{Response, WidgetEvent};
use pinkstar_kit::Cx;

/// Height of the panel bar.
pub const BAR_HEIGHT: f32 = 40.0;
/// Diameter of the start orb; it rises above the bar by the difference.
pub const ORB: f32 = 46.0;
/// Height of the panel surface: the orb sticks out at the top.
pub const PANEL_HEIGHT: f32 = ORB;

/// The kit theme of shell surfaces. The window colour is transparent, so
/// a layer surface only covers what its widgets paint: the orb rises over
/// the desktop, popups keep their soft shadow.
pub fn shell_theme(animations: bool) -> Theme {
    let mut t = Theme::default();
    t.palette.window = t.palette.window.with_alpha(0);
    t.animation.enabled = animations;
    t
}

/// A command a shell widget sends to its controller as
/// [`pinkstar_kit::ActionKind::Menu`].
pub fn command(kind: &str, arg: &str) -> String {
    format!("{kind}:{arg}")
}

/// Split a command back into kind and argument.
pub fn parse_command(cmd: &str) -> (&str, &str) {
    cmd.split_once(':').unwrap_or((cmd, ""))
}

/// An icon by theme name, an SVG from a file or a decoded raster image.
#[derive(Debug, Clone, PartialEq)]
pub enum IconRef {
    Named(String),
    Svg { key: String, source: Arc<str> },
    Raster(Arc<Pixmap>),
}

impl IconRef {
    pub fn named(name: &str) -> Self {
        IconRef::Named(name.to_owned())
    }
}

/// Draw an icon centred in `r`.
pub fn draw_icon(p: &mut Painter<'_>, r: Rect, icon: &IconRef, opacity: f32) {
    match icon {
        IconRef::Named(name) => p.icon(r, name, opacity),
        IconRef::Svg { key, source } => {
            if !p.resources().icons.contains(key) {
                p.resources().icons.register(key, source);
            }
            p.icon(r, key, opacity);
        }
        IconRef::Raster(pix) => {
            let side = r.w.min(r.h);
            let at = Rect::new(
                (r.x + (r.w - side) / 2.0).round(),
                (r.y + (r.h - side) / 2.0).round(),
                side,
                side,
            );
            p.image(at, pix, opacity);
        }
    }
}

/// Square of `size` centred in `r`, on whole logical pixels.
pub fn centered(r: Rect, size: f32) -> Rect {
    Rect::new(
        (r.x + (r.w - size) / 2.0).round(),
        (r.y + (r.h - size) / 2.0).round(),
        size,
        size,
    )
}

/// Hover fade and press tracking for the shell's own clickable widgets.
#[derive(Debug, Clone, Copy)]
pub struct Press {
    hover: Anim,
    armed: Option<MouseButton>,
    inside: bool,
}

impl Default for Press {
    fn default() -> Self {
        Self {
            hover: Anim::new(0.0),
            armed: None,
            inside: false,
        }
    }
}

/// What a pointer event meant for a [`Press`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pressed {
    No,
    /// Handled, nothing to report; carries the response for the kit.
    Handled(Response),
    /// A full click with this button.
    Click(MouseButton),
}

impl Press {
    pub fn hover(&self, now: Instant) -> f32 {
        self.hover.value(now)
    }

    pub fn pressed(&self) -> bool {
        self.armed == Some(MouseButton::Left) && self.inside
    }

    pub fn animating(&self, now: Instant) -> bool {
        self.hover.running(now)
    }

    pub fn event(&mut self, cx: &mut Cx<'_>, event: &WidgetEvent) -> Pressed {
        match event {
            WidgetEvent::PointerEnter | WidgetEvent::PointerLeave => {
                let to = if matches!(event, WidgetEvent::PointerEnter) {
                    1.0
                } else {
                    0.0
                };
                let fast = cx.theme().fast();
                if self.hover.set(to, cx.now(), fast) {
                    cx.animate();
                }
                cx.request_paint();
                Pressed::Handled(Response::Handled)
            }
            WidgetEvent::Press { button, .. } => {
                self.armed = Some(*button);
                self.inside = true;
                cx.request_paint();
                Pressed::Handled(Response::Capture)
            }
            WidgetEvent::PointerMove(pos) if self.armed.is_some() => {
                let inside = cx.rect().contains(*pos);
                if inside != self.inside {
                    self.inside = inside;
                    cx.request_paint();
                }
                Pressed::Handled(Response::Handled)
            }
            WidgetEvent::Release { button, inside, .. } => {
                let was = self.armed.take();
                self.inside = false;
                cx.request_paint();
                if was == Some(*button) && *inside {
                    Pressed::Click(*button)
                } else {
                    Pressed::Handled(Response::Handled)
                }
            }
            _ => Pressed::No,
        }
    }
}

/// Graphite plastic faded in by `amount`, like tool buttons on a bar.
pub fn faded_plastic(theme: &Theme, hover: f32, pressed: bool) -> Plastic {
    let state = VisualState {
        hover,
        pressed,
        disabled: false,
    };
    let mut look = theme.plastic(PlasticKind::Button, state);
    if !pressed {
        let a = hover.clamp(0.0, 1.0);
        look.top = look.top.fade(a);
        look.mid = look.mid.fade(a);
        look.bottom = look.bottom.fade(a);
        look.outline = look.outline.fade(a);
        look.sheen_top = (f32::from(look.sheen_top) * a) as u8;
        look.sheen_bottom = (f32::from(look.sheen_bottom) * a) as u8;
        look.gloss_line = (f32::from(look.gloss_line) * a) as u8;
    }
    look
}

/// A flat button face on the bar: invisible at rest, plastic under the
/// pointer, sunk in while pressed or switched on.
pub fn tool_face(p: &mut Painter<'_>, r: Rect, hover: f32, pressed: bool) {
    if hover <= 0.0 && !pressed {
        return;
    }
    let theme = p.theme();
    let look = faded_plastic(theme, hover, pressed);
    p.plastic(r, theme.metrics.radius, &look);
}

/// The panel bar: the dark plastic of the active title bars, with a gloss
/// line along the top and an ink outline above it.
pub fn bar_surface(p: &mut Painter<'_>, r: Rect) {
    let theme = p.theme();
    let pal = &theme.palette;
    let stops = [
        (0.0, Rgba::rgb(0x3A, 0x3A, 0x44)),
        (0.5, Rgba::rgb(0x1C, 0x1C, 0x22)),
        (1.0, pal.ink),
    ];
    p.round_rect(r, 0.0, Fill::Vertical(&stops));
    let d = p.dev(r);
    let h = p.hair();
    // Soft sheen on the upper half, like the title bars.
    p.fill_dev_gradient(
        IRect::new(d.x, d.y + h, d.w, d.h / 2),
        &[
            (0.0, pal.white.with_alpha(26)),
            (1.0, pal.white.with_alpha(0)),
        ],
    );
    p.fill_dev(IRect::new(d.x, d.y, d.w, h), pal.ink);
    p.fill_dev(IRect::new(d.x, d.y + h, d.w, h), pal.white.with_alpha(110));
}

/// A popup panel: soft shadow, raised graphite face with a bevel.
pub fn popup_surface(p: &mut Painter<'_>, r: Rect) {
    let theme = p.theme();
    p.shadow(r, theme.metrics.radius_large);
    let stops = [
        (0.0, Rgba::rgb(0x2E, 0x2E, 0x37)),
        (1.0, Rgba::rgb(0x1E, 0x1E, 0x25)),
    ];
    p.round_rect(
        r,
        theme.metrics.radius_large,
        Fill::Solid(theme.palette.ink),
    );
    let inner = r.inflate(-1.0);
    p.round_rect(
        inner,
        theme.metrics.radius_large - 1.0,
        Fill::Vertical(&stops),
    );
    let d = p.dev(inner);
    let h = p.hair();
    let c = p.px(theme.metrics.radius_large);
    p.fill_dev(
        IRect::new(d.x + c, d.y, d.w - 2 * c, h),
        theme.palette.white.with_alpha(60),
    );
}

/// The pink count bubble on the bell.
pub fn badge(p: &mut Painter<'_>, anchor: Rect, count: usize) {
    if count == 0 {
        return;
    }
    let theme = p.theme();
    let text = if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    };
    let font = pinkstar_kit::text::FontSpec {
        mono: false,
        weight: 700,
        size: 9.0,
    };
    let w = (p.measure(&text, font).ceil() + 6.0).max(14.0);
    let r = Rect::new((anchor.right() - w + 4.0).round(), anchor.y - 2.0, w, 14.0);
    let look = theme.plastic(PlasticKind::Accent, VisualState::default());
    p.plastic(r, 7.0, &look);
    p.text(
        r,
        &text,
        font,
        theme.palette.white,
        pinkstar_kit::painter::Align::Center,
    );
}
