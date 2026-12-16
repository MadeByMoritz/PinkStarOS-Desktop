// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The outermost widget of a dialog: keys nobody inside wanted become
//! commands, the same as in the file manager.

use pinkstar_files_app::ui::keys;
use pinkstar_kit::geom::{Rect, Size};
use pinkstar_kit::painter::Painter;
use pinkstar_kit::widget::{PaintCx, Response};
use pinkstar_kit::{ActionKind, Cx, Widget, WidgetEvent};

/// Enter outside of buttons and lists: the default button.
pub const ACCEPT: &str = "accept";

#[derive(Debug, Default)]
pub struct Shell;

impl Widget for Shell {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        match cx.children().first() {
            Some(&c) => cx.measure(c, avail),
            None => Size::ZERO,
        }
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        for c in cx.children() {
            cx.place(c, rect);
        }
    }

    fn paint(&mut self, _p: &mut Painter<'_>, _cx: &PaintCx) {}

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let WidgetEvent::Key(k) = event else {
            return Response::Ignored;
        };
        let plain = !k.mods.ctrl && !k.mods.alt && !k.mods.logo;
        let command = if k.pressed && plain && k.keysym.is_enter() {
            Some(ACCEPT)
        } else {
            keys::command(&k)
        };
        match command {
            Some(c) => {
                cx.emit(ActionKind::Menu(c.to_owned()));
                Response::Handled
            }
            None => Response::Ignored,
        }
    }
}
