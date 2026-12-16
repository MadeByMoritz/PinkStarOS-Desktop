// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The run dialog (Super+R): one line with history and completion.

use pinkstar_i18n::tr;
use std::path::{Path, PathBuf};

use pinkstar_kit::event::Keysym;
use pinkstar_kit::geom::{Rect, Size};
use pinkstar_kit::layout::{CrossAlign, Flex, MainAlign};
use pinkstar_kit::painter::Painter;
use pinkstar_kit::widget::{PaintCx, Response, WidgetEvent};
use pinkstar_kit::widgets::{Button, ButtonKind, Image, Label, LabelStyle, TextField};
use pinkstar_kit::{Action, ActionKind, Cx, Widget, WidgetId};

use crate::model::run::{self, RunModel, RunTarget};
use crate::surface::{Anchor, Keyboard, SurfaceId, SurfaceSpec, Surfaces};
use crate::ui::common::IconRef;
use crate::ui::rows::{ListRow, PopupFrame, RowStyle};

const SHOWN: usize = 5;

/// Catches the keys the text field does not use.
#[derive(Debug, Default)]
struct RunRoot;

impl Widget for RunRoot {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        match cx.children().first() {
            Some(&c) => cx.measure(c, avail),
            None => Size::ZERO,
        }
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        if let Some(&c) = cx.children().first() {
            cx.place(c, rect);
        }
    }

    fn paint(&mut self, _p: &mut Painter<'_>, _cx: &PaintCx) {}

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let WidgetEvent::Key(k) = event else {
            return Response::Ignored;
        };
        if !k.pressed {
            return Response::Ignored;
        }
        let cmd = match k.keysym {
            Keysym::TAB if !k.mods.shift => "tab:",
            Keysym::UP => "up:",
            Keysym::DOWN => "down:",
            Keysym::ESCAPE => "escape:",
            _ => return Response::Ignored,
        };
        cx.emit(ActionKind::Menu(cmd.into()));
        Response::Handled
    }
}

pub enum RunResult {
    Pending,
    Cancel,
    Start(RunTarget),
}

pub struct RunDialog {
    model: RunModel,
    history_path: PathBuf,
    root: WidgetId,
    field: WidgetId,
    list: WidgetId,
    ok: WidgetId,
    cancel: WidgetId,
    rows: Vec<(WidgetId, String)>,
    text: String,
}

impl RunDialog {
    pub fn open(
        s: &mut dyn Surfaces,
        history_path: &Path,
        apps: Vec<(String, String)>,
        text: &str,
    ) -> Option<RunDialog> {
        let path = std::env::var("PATH").unwrap_or_default();
        let model = RunModel::new(
            run::load_history(history_path),
            run::path_programs(&path),
            apps,
        );
        let spec = SurfaceSpec {
            size: Size::new(452.0, 300.0),
            anchor: Anchor::Center,
            keyboard: Keyboard::Exclusive,
            overlay: true,
        };
        let app = s.show(SurfaceId::Run, spec)?;
        let root = app.add(RunRoot);
        let frame = app.add_child(root, PopupFrame::new(tr("Ausführen"), 440.0));
        let col = app.add_child(frame, Flex::column().spacing(8.0));
        let top = app.add_child(col, Flex::row().spacing(12.0).cross(CrossAlign::Center));
        app.add_child(top, Image::icon("system-run", 32.0));
        app.add_child(
            top,
            Label::paragraph(tr(
                "Programm oder Befehl eingeben. Tab ergänzt, Pfeiltasten blättern im Verlauf.",
            ))
            .style(LabelStyle::Dim),
        );
        let field = app.add_child(
            col,
            TextField::new(text).placeholder(tr("Befehl")).width(392.0),
        );
        let list = app.add_child(col, Flex::column().spacing(1.0));
        app.update_props(list, |p| p.min = Size::new(0.0, 5.0 * 32.0 + 4.0));
        let buttons = app.add_child(col, Flex::row().spacing(8.0).main(MainAlign::End));
        let cancel = app.add_child(buttons, Button::new(tr("Abbrechen")));
        let ok = app.add_child(
            buttons,
            Button::new(tr("Ausführen")).kind(ButtonKind::Default),
        );
        app.set_root(root);
        app.set_focus(Some(field));
        let mut d = RunDialog {
            model,
            history_path: history_path.to_owned(),
            root,
            field,
            list,
            ok,
            cancel,
            rows: Vec::new(),
            text: text.to_owned(),
        };
        d.fill(s);
        Some(d)
    }

    fn fill(&mut self, s: &mut dyn Surfaces) {
        let items = self.model.completions(&self.text, SHOWN);
        let Some(app) = s.app(SurfaceId::Run) else {
            return;
        };
        for (id, _) in self.rows.drain(..) {
            app.remove(id);
        }
        for c in items {
            let id = app.add_child(
                self.list,
                ListRow::new(RowStyle::Item, &c).icon(IconRef::named("utilities-terminal")),
            );
            self.rows.push((id, c));
        }
    }

    fn set_text(&mut self, s: &mut dyn Surfaces, text: &str) {
        self.text = text.to_owned();
        if let Some(app) = s.app(SurfaceId::Run) {
            app.with_widget::<TextField, _>(self.field, |w, cx| w.set_text(cx, text));
        }
        self.fill(s);
    }

    fn finish(&mut self) -> RunResult {
        match self.model.target(&self.text) {
            Some(t) => {
                self.model.remember(&self.text);
                if let Err(e) = run::save_history(&self.history_path, self.model.history()) {
                    tracing::warn!(error = %e, "run history not saved");
                }
                RunResult::Start(t)
            }
            None => RunResult::Pending,
        }
    }

    pub fn action(&mut self, s: &mut dyn Surfaces, a: Action) -> RunResult {
        if a.source == self.field {
            match a.kind {
                ActionKind::TextChanged(t) => {
                    self.text = t;
                    self.fill(s);
                }
                ActionKind::Submitted(t) => {
                    self.text = t;
                    return self.finish();
                }
                _ => {}
            }
        } else if a.source == self.ok && a.kind == ActionKind::Clicked {
            return self.finish();
        } else if a.source == self.cancel && a.kind == ActionKind::Clicked {
            return RunResult::Cancel;
        } else if a.source == self.root {
            if let ActionKind::Menu(cmd) = a.kind {
                match cmd.as_str() {
                    "tab:" => {
                        let t = self.model.complete(&self.text);
                        self.set_text(s, &t);
                    }
                    "up:" | "down:" => {
                        if let Some(t) = self.model.browse(cmd == "up:") {
                            self.set_text(s, &t);
                        }
                    }
                    "escape:" => return RunResult::Cancel,
                    _ => {}
                }
            }
        } else if let Some((_, text)) = self.rows.iter().find(|(id, _)| *id == a.source) {
            if a.kind == ActionKind::Clicked {
                let t = text.clone();
                self.set_text(s, &t);
            }
        }
        RunResult::Pending
    }
}
