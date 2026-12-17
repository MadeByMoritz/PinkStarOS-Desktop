// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The address field: a text field that completes folder names on Tab.

use crate::text;
use std::path::PathBuf;
use std::time::Instant;

use orbit_kit::event::{KeyEvent, Keysym, Modifiers};
use orbit_kit::geom::{Point, Rect, Size};
use orbit_kit::painter::Painter;
use orbit_kit::speech::Speech;
use orbit_kit::widget::{CursorShape, DragPayload, PaintCx, Response};
use orbit_kit::widgets::{Menu, MenuCommand, MenuItem, TextField};
use orbit_kit::{ActionKind, Cx, Placement, Widget, WidgetEvent};

use crate::location;

/// Completions offered in a menu at most; more mean typing on is faster.
const MENU_MAX: usize = 16;

pub struct AddressField {
    inner: TextField,
    /// The folder relative input starts from.
    cwd: PathBuf,
    home: PathBuf,
    /// What the field showed before typing, for Escape.
    shown: String,
}

impl AddressField {
    pub fn new(home: PathBuf) -> Self {
        Self {
            inner: TextField::new("").placeholder(text::address_hint()),
            cwd: home.clone(),
            home,
            shown: String::new(),
        }
    }

    pub fn text(&self) -> &str {
        self.inner.text()
    }

    /// Show the address of the location the window moved to.
    pub fn set_location(&mut self, cx: &mut Cx<'_>, text: &str, cwd: Option<PathBuf>) {
        if let Some(cwd) = cwd {
            self.cwd = cwd;
        }
        self.shown = text.to_owned();
        self.replace(cx, text);
    }

    /// Select the whole text, so typing replaces it.
    pub fn select_all(&mut self, cx: &mut Cx<'_>) {
        self.inner.select_all(cx);
    }

    /// Put the original address back.
    pub fn reset(&mut self, cx: &mut Cx<'_>) {
        let shown = self.shown.clone();
        self.replace(cx, &shown);
    }

    /// Set the text with the caret at its end and in view.
    fn replace(&mut self, cx: &mut Cx<'_>, text: &str) {
        self.inner.set_text(cx, text);
        let end = KeyEvent::press(Keysym::END, Modifiers::NONE);
        self.inner.event(cx, WidgetEvent::Key(end));
    }

    /// Complete the folder name being typed: as far as all candidates
    /// agree, then a menu of them.
    fn complete(&mut self, cx: &mut Cx<'_>) -> Response {
        let input = self.inner.text().to_owned();
        let (texts, common) =
            location::complete(&input, &self.cwd, &self.home, location::subfolders);
        if common != input {
            self.replace(cx, &common);
            return Response::Handled;
        }
        if texts.len() < 2 {
            // Nothing more to complete: Tab moves on as usual.
            return Response::Ignored;
        }
        let items = texts
            .iter()
            .take(MENU_MAX)
            .map(|t| {
                let name = t.trim_end_matches('/').rsplit('/').next().unwrap_or(t);
                MenuItem::action(&name.replace('&', "&&"), t).icon("folder")
            })
            .collect();
        let r = cx.rect();
        cx.open_popup(
            Box::new(Menu::new(items).keyboard(true).min_width(r.w.min(320.0))),
            Placement::Below(r),
        );
        Response::Handled
    }
}

impl Widget for AddressField {
    fn speech(&self) -> Option<Speech> {
        self.inner.speech()
    }

    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        self.inner.measure(cx, avail)
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        self.inner.layout(cx, rect);
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.inner.paint(p, cx);
    }

    fn paint_over(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.inner.paint_over(p, cx);
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match &event {
            WidgetEvent::Key(k)
                if k.pressed && k.keysym == Keysym::TAB && k.mods == Modifiers::NONE =>
            {
                return self.complete(cx);
            }
            WidgetEvent::Key(k) if k.pressed && k.keysym == Keysym::ESCAPE => {
                self.reset(cx);
                cx.emit(ActionKind::Cancelled);
                return Response::Handled;
            }
            WidgetEvent::Message(msg) => {
                if let Some(MenuCommand(text)) = msg.downcast_ref::<MenuCommand>() {
                    if !text.is_empty() && location::parse(text, &self.cwd, &self.home).is_some() {
                        let text = text.clone();
                        self.replace(cx, &text);
                        return Response::Handled;
                    }
                }
            }
            _ => {}
        }
        self.inner.event(cx, event)
    }

    fn focusable(&self) -> bool {
        self.inner.focusable()
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        self.inner.animate(cx, now)
    }

    fn accepts_drop(&self, payload: &DragPayload) -> bool {
        self.inner.accepts_drop(payload)
    }

    fn cursor(&self, pos: Point) -> CursorShape {
        self.inner.cursor(pos)
    }

    fn ime_cursor(&self) -> Option<Rect> {
        self.inner.ime_cursor()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use orbit_kit::event::Event;
    use orbit_kit::layout::Flex;
    use orbit_kit::theme::Theme;
    use orbit_kit::{App, WidgetId};

    use super::*;

    fn rig(home: PathBuf) -> (App, WidgetId) {
        let mut app = App::new(Theme::default(), Size::new(480.0, 120.0), 1.0)
            .unwrap_or_else(|| panic!("no frame"));
        let root = app.add(Flex::column());
        let id = app.add_child(root, AddressField::new(home));
        app.set_root(root);
        app.render();
        app.set_focus(Some(id));
        (app, id)
    }

    fn text(app: &App, id: WidgetId) -> String {
        app.widget::<AddressField>(id)
            .map(|a| a.text().to_owned())
            .unwrap_or_default()
    }

    fn press(app: &mut App, k: Keysym) {
        app.handle(
            Event::Key(KeyEvent::press(k, Modifiers::NONE)),
            Instant::now(),
        );
    }

    #[test]
    fn tab_completes_and_escape_restores() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let home = dir.path().to_path_buf();
        for d in ["Dokumente", "Downloads", "Bilder"] {
            fs::create_dir(home.join(d)).unwrap_or_else(|e| panic!("{e}"));
        }
        let (mut app, id) = rig(home.clone());
        app.with_widget::<AddressField, _>(id, |a, cx| {
            a.set_location(cx, "~/B", Some(home.clone()))
        });
        press(&mut app, Keysym::TAB);
        assert_eq!(text(&app, id), "~/Bilder/");
        app.with_widget::<AddressField, _>(id, |a, cx| a.replace(cx, "~/Do"));
        press(&mut app, Keysym::TAB);
        // Both candidates share only "Do": a menu offers them.
        assert_eq!(text(&app, id), "~/Do");
        assert!(app.take_actions().is_empty());
        app.close_popups();
        press(&mut app, Keysym::ESCAPE);
        assert_eq!(text(&app, id), "~/B");
        let kinds: Vec<ActionKind> = app.take_actions().into_iter().map(|a| a.kind).collect();
        assert!(kinds.contains(&ActionKind::Cancelled));
    }
}
