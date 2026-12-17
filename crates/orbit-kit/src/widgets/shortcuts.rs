// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Window wide keyboard shortcuts.

use crate::app::Cx;
use crate::event::{KeyEvent, Keysym, Modifiers};
use crate::geom::{Rect, Size};
use crate::painter::Painter;
use crate::widget::{ActionKind, PaintCx, Response, Widget, WidgetEvent};

#[derive(Debug, Clone, PartialEq)]
enum Trigger {
    Key(Keysym, Modifiers),
    /// Typed text, whatever keys produce it (`+` differs between layouts).
    Text(String),
}

/// A transparent container around one child that turns keys nobody inside
/// took into [`ActionKind::Menu`] commands, so menus, tool bars and keys
/// share one command handler.
///
/// Keys reach it after the focused widget and its ancestors passed on
/// them, so text fields keep their own keys.
#[derive(Debug, Clone, Default)]
pub struct Shortcuts {
    bindings: Vec<(Trigger, String)>,
}

impl Shortcuts {
    pub fn new() -> Self {
        Self::default()
    }

    /// `keysym` with exactly these modifiers. Letters match in either
    /// case, so Ctrl+O matches also with Caps Lock.
    pub fn key(mut self, keysym: Keysym, mods: Modifiers, command: &str) -> Self {
        self.bindings
            .push((Trigger::Key(keysym, mods), command.to_owned()));
        self
    }

    /// Typed `text` without Ctrl or Alt, like `+` or `1`.
    pub fn text(mut self, text: &str, command: &str) -> Self {
        self.bindings
            .push((Trigger::Text(text.to_owned()), command.to_owned()));
        self
    }

    /// The command bound to a key press, if any.
    pub fn command(&self, k: &KeyEvent) -> Option<&str> {
        if !k.pressed {
            return None;
        }
        let norm = |s: Keysym| s.letter().map_or(s.0, u32::from);
        // Shift is part of what a typed character means, not a modifier.
        let plain = !k.mods.ctrl && !k.mods.alt && !k.mods.logo;
        self.bindings.iter().find_map(|(t, c)| {
            let hit = match t {
                Trigger::Key(sym, mods) => {
                    norm(*sym) == norm(k.keysym)
                        && mods.ctrl == k.mods.ctrl
                        && mods.alt == k.mods.alt
                        && mods.shift == k.mods.shift
                        && mods.logo == k.mods.logo
                }
                Trigger::Text(text) => plain && k.text.as_deref() == Some(text.as_str()),
            };
            hit.then_some(c.as_str())
        })
    }
}

impl Widget for Shortcuts {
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
        match self.command(&k) {
            Some(c) => {
                let c = c.to_owned();
                cx.emit(ActionKind::Menu(c));
                Response::Handled
            }
            None => Response::Ignored,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::field::TextField;
    use crate::widgets::testkit::{key, kinds, typed, Clock};
    use crate::App;

    #[test]
    fn unhandled_keys_become_commands() {
        let mut app = App::new(crate::theme::Theme::default(), Size::new(200.0, 40.0), 1.0)
            .unwrap_or_else(|| panic!("frame"));
        let root = app.add(
            Shortcuts::new()
                .key(Keysym(0xffc8), Modifiers::NONE, "vollbild")
                .key(Keysym(0x6f), Modifiers::CTRL, "öffnen")
                .text("+", "größer"),
        );
        let field = app.add_child(root, TextField::new(""));
        app.set_root(root);
        app.render();
        let mut t = Clock::new();
        key(&mut app, Keysym(0xffc8), Modifiers::NONE, t.tick());
        key(
            &mut app,
            Keysym(0x4f),
            Modifiers {
                shift: false,
                ..Modifiers::CTRL
            },
            t.tick(),
        );
        typed(&mut app, "+", t.tick());
        assert_eq!(
            kinds(&mut app),
            ["vollbild", "öffnen", "größer"].map(|c| ActionKind::Menu(c.into()))
        );
        // With the focus in a text field, typing stays there.
        app.set_focus(Some(field));
        typed(&mut app, "+", t.tick());
        assert!(kinds(&mut app)
            .iter()
            .all(|k| !matches!(k, ActionKind::Menu(_))));
    }
}
