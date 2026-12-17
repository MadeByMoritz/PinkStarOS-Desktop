// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Dialog layout: a body over a row of equally wide buttons, with Enter
//! for the default button and Escape for cancelling.

use crate::app::Cx;
use crate::event::Keysym;
use crate::geom::{Rect, Size};
use crate::painter::Painter;
use crate::widget::{ActionKind, PaintCx, Response, Widget, WidgetEvent};
use crate::widgets::tooltip::grid_up;

/// The content of a dialog window: the first child is the body, the other
/// children are the buttons, right-aligned in a row below it, all as wide
/// as the widest one.
///
/// Enter anywhere inside activates the default button unless the focused
/// widget takes Enter itself (text areas, lists). Escape activates the
/// cancel button, or reports [`ActionKind::Cancelled`] when there is none.
#[derive(Debug, Clone, Default)]
pub struct Dialog {
    default_button: Option<usize>,
    cancel_button: Option<usize>,
}

impl Dialog {
    pub fn new() -> Self {
        Self::default()
    }

    /// The button Enter activates, counted among the buttons from 0.
    pub fn default_button(mut self, index: usize) -> Self {
        self.default_button = Some(index);
        self
    }

    /// The button Escape activates, counted among the buttons from 0.
    pub fn cancel_button(mut self, index: usize) -> Self {
        self.cancel_button = Some(index);
        self
    }

    /// Width of every button and height of the button row.
    fn buttons(&self, cx: &mut Cx<'_>) -> (f32, f32) {
        let m = cx.theme().metrics.clone();
        let mut size = Size::new(m.button_min_width, m.control_height);
        for &c in cx.children().iter().skip(1) {
            let s = cx.measure(c, Size::new(f32::INFINITY, f32::INFINITY));
            size = Size::new(size.w.max(s.w), size.h.max(s.h));
        }
        (grid_up(size.w, m.grid), size.h)
    }

    fn activate_button(&self, cx: &mut Cx<'_>, index: Option<usize>) -> bool {
        let Some(id) = index.and_then(|i| cx.children().get(i + 1).copied()) else {
            return false;
        };
        if cx.props(id).disabled {
            // A disabled default button means Enter does nothing, not that
            // it falls through to somewhere else.
            return true;
        }
        cx.activate(id);
        true
    }
}

impl Widget for Dialog {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let m = cx.theme().metrics.clone();
        let count = cx.children().len().saturating_sub(1);
        let (bw, bh) = self.buttons(cx);
        let row = if count > 0 {
            Size::new(
                count as f32 * bw + (count - 1) as f32 * m.spacing,
                bh + m.padding,
            )
        } else {
            Size::ZERO
        };
        let inner = Size::new(
            (avail.w - 2.0 * m.padding).max(0.0),
            (avail.h - 2.0 * m.padding - row.h).max(0.0),
        );
        let body = match cx.children().first() {
            Some(&c) => cx.measure(c, inner),
            None => Size::ZERO,
        };
        Size::new(
            body.w.max(row.w) + 2.0 * m.padding,
            body.h + row.h + 2.0 * m.padding,
        )
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let m = cx.theme().metrics.clone();
        let kids = cx.children();
        let inner = rect.inflate(-m.padding);
        let count = kids.len().saturating_sub(1);
        let (bw, bh) = self.buttons(cx);
        let row_h = if count > 0 { bh + m.padding } else { 0.0 };
        if let Some(&body) = kids.first() {
            let h = (inner.h - row_h).max(0.0);
            cx.place(body, Rect::new(inner.x, inner.y, inner.w, h));
        }
        let y = inner.bottom() - bh;
        let mut x =
            inner.right() - (count as f32 * bw + count.saturating_sub(1) as f32 * m.spacing);
        for &c in kids.iter().skip(1) {
            cx.place(c, Rect::new(x.round(), y, bw, bh));
            x += bw + m.spacing;
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let window = p.theme().palette.window;
        p.fill_rect(cx.rect, window);
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let WidgetEvent::Key(k) = event else {
            return Response::Ignored;
        };
        if !k.pressed || k.mods.alt || k.mods.ctrl {
            return Response::Ignored;
        }
        if k.keysym.is_enter() && self.activate_button(cx, self.default_button) {
            return Response::Handled;
        }
        if k.keysym == Keysym::ESCAPE {
            if !self.activate_button(cx, self.cancel_button) {
                cx.emit(ActionKind::Cancelled);
            }
            return Response::Handled;
        }
        Response::Ignored
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::event::Modifiers;
    use crate::widget::{Action, WidgetId};
    use crate::widgets::button::{Button, ButtonKind};
    use crate::widgets::field::TextField;
    use crate::widgets::testkit::{app_with, key, Clock};

    struct View {
        app: App,
        field: WidgetId,
        buttons: Vec<WidgetId>,
    }

    fn setup(dialog: Dialog) -> View {
        let (mut app, id) = app_with(dialog, Size::new(480.0, 200.0));
        let field = app.add_child(id, TextField::new(""));
        let buttons = vec![
            app.add_child(id, Button::new("OK").kind(ButtonKind::Default)),
            app.add_child(id, Button::new("Abbrechen")),
            app.add_child(id, Button::new("Übernehmen und schließen")),
        ];
        app.render();
        app.set_focus(Some(field));
        View {
            app,
            field,
            buttons,
        }
    }

    fn clicked(app: &mut App) -> Vec<WidgetId> {
        app.take_actions()
            .into_iter()
            .filter(|a| a.kind == ActionKind::Clicked)
            .map(|a: Action| a.source)
            .collect()
    }

    #[test]
    fn buttons_line_up_right_with_one_width() {
        let v = setup(Dialog::new());
        let rects: Vec<Rect> = v
            .buttons
            .iter()
            .map(|&b| v.app.rect(b).unwrap_or_else(|| panic!("no rect")))
            .collect();
        let w = rects[0].w;
        assert!(w >= 80.0 && w % 4.0 == 0.0);
        assert!(rects.iter().all(|r| r.w == w && r.y == rects[0].y));
        assert_eq!(rects[2].right(), 480.0 - 12.0);
        assert_eq!(rects[2].bottom(), 200.0 - 12.0);
        assert_eq!(rects[1].x, rects[0].right() + 8.0);
        let body = v.app.rect(v.field).unwrap_or_else(|| panic!("no body"));
        assert_eq!((body.x, body.y, body.w), (12.0, 12.0, 456.0));
        assert!(body.bottom() <= rects[0].y - 12.0);
    }

    #[test]
    fn enter_and_escape_press_the_buttons() {
        let mut v = setup(Dialog::new().default_button(0).cancel_button(1));
        let mut t = Clock::new();
        key(&mut v.app, Keysym::RETURN, Modifiers::NONE, t.tick());
        assert_eq!(clicked(&mut v.app), [v.buttons[0]]);
        key(&mut v.app, Keysym::ESCAPE, Modifiers::NONE, t.tick());
        assert_eq!(clicked(&mut v.app), [v.buttons[1]]);
        // A disabled default button swallows Enter.
        let ok = v.buttons[0];
        v.app.update_props(ok, |p| p.disabled = true);
        key(&mut v.app, Keysym::RETURN, Modifiers::NONE, t.tick());
        assert_eq!(clicked(&mut v.app), []);
    }

    #[test]
    fn escape_without_a_cancel_button_reports_cancelled() {
        let mut v = setup(Dialog::new());
        let mut t = Clock::new();
        key(&mut v.app, Keysym::ESCAPE, Modifiers::NONE, t.tick());
        let kinds: Vec<ActionKind> = v.app.take_actions().into_iter().map(|a| a.kind).collect();
        assert_eq!(kinds, [ActionKind::Cancelled]);
        // Enter without a default button is left to others.
        key(&mut v.app, Keysym::RETURN, Modifiers::NONE, t.tick());
        assert_eq!(clicked(&mut v.app), []);
    }
}
