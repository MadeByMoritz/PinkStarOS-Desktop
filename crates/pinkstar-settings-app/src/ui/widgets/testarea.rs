// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A field to try the pointer on: it names the last click or scroll, so
//! speed, button order and scroll direction can be felt right after a
//! change.

use pinkstar_kit::app::Cx;
use pinkstar_kit::event::{MouseButton, ScrollDelta};
use pinkstar_kit::geom::Size;
use pinkstar_kit::painter::{Align, Painter};
use pinkstar_kit::widget::{PaintCx, Response, Widget, WidgetEvent};

const HEIGHT: f32 = 96.0;
const MAX_WIDTH: f32 = 420.0;

/// What the pointer did last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    Nothing,
    Left,
    Double,
    Middle,
    Right,
    ScrollUp,
    ScrollDown,
}

/// The texts of the field, in the user's language, in the order of
/// [`Seen`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Texts(pub [String; 7]);

#[derive(Debug, Clone)]
pub struct TestArea {
    texts: Texts,
    seen: Seen,
}

/// What a press means.
pub fn press(button: MouseButton, clicks: u32) -> Seen {
    match button {
        MouseButton::Left if clicks >= 2 => Seen::Double,
        MouseButton::Left => Seen::Left,
        MouseButton::Middle => Seen::Middle,
        MouseButton::Right => Seen::Right,
    }
}

/// What a scroll step means; positive is towards the user.
pub fn scroll(y: f32) -> Option<Seen> {
    if y > 0.0 {
        Some(Seen::ScrollDown)
    } else if y < 0.0 {
        Some(Seen::ScrollUp)
    } else {
        None
    }
}

impl TestArea {
    pub fn new(texts: Texts) -> Self {
        Self {
            texts,
            seen: Seen::Nothing,
        }
    }

    pub fn seen(&self) -> Seen {
        self.seen
    }

    fn text(&self) -> &str {
        let i = match self.seen {
            Seen::Nothing => 0,
            Seen::Left => 1,
            Seen::Double => 2,
            Seen::Middle => 3,
            Seen::Right => 4,
            Seen::ScrollUp => 5,
            Seen::ScrollDown => 6,
        };
        self.texts.0.get(i).map_or("", String::as_str)
    }

    fn show(&mut self, cx: &mut Cx<'_>, seen: Seen) {
        if self.seen != seen {
            self.seen = seen;
            cx.request_paint();
        }
    }
}

impl Widget for TestArea {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        let w = if avail.w.is_finite() {
            avail.w.min(MAX_WIDTH)
        } else {
            MAX_WIDTH
        };
        Size::new(w, HEIGHT)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme().clone();
        let (pal, m, fonts) = (&theme.palette, &theme.metrics, &theme.fonts);
        p.sunken(cx.rect, m.radius, pal.field);
        let (font, color) = if self.seen == Seen::Nothing {
            (fonts.ui, pal.text_dim)
        } else {
            (fonts.ui_bold, pal.text)
        };
        p.text(cx.rect, self.text(), font, color, Align::Center);
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::Press { button, clicks, .. } => {
                self.show(cx, press(button, clicks));
                Response::Handled
            }
            WidgetEvent::Scroll { delta, .. } => {
                let y = match delta {
                    ScrollDelta::Lines { y, .. } | ScrollDelta::Pixels { y, .. } => y,
                };
                if let Some(seen) = scroll(y) {
                    self.show(cx, seen);
                }
                // Handled, so trying the wheel does not scroll the page away.
                Response::Handled
            }
            WidgetEvent::PointerLeave => {
                self.show(cx, Seen::Nothing);
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presses_and_scrolls_are_named() {
        assert_eq!(press(MouseButton::Left, 1), Seen::Left);
        assert_eq!(press(MouseButton::Left, 2), Seen::Double);
        assert_eq!(press(MouseButton::Right, 2), Seen::Right);
        assert_eq!(press(MouseButton::Middle, 1), Seen::Middle);
        assert_eq!(scroll(1.0), Some(Seen::ScrollDown));
        assert_eq!(scroll(-0.5), Some(Seen::ScrollUp));
        assert_eq!(scroll(0.0), None);
    }

    #[test]
    fn every_state_has_its_text() {
        let texts = Texts(["a", "b", "c", "d", "e", "f", "g"].map(str::to_owned));
        let mut area = TestArea::new(texts);
        assert_eq!(area.text(), "a");
        area.seen = Seen::ScrollDown;
        assert_eq!(area.text(), "g");
        assert_eq!(area.seen(), Seen::ScrollDown);
    }
}
