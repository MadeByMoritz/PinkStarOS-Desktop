// SPDX-License-Identifier: LicenseRef-MOL-1.0
use super::{content::Content, Viewer};
use pinkstar_i18n::{language, mark, tr, Language};
use pinkstar_kit::{
    event::{Keysym, Modifiers},
    geom::{Insets, Size},
    layout::{Flex, Wrap},
    widgets::{Button, ImageCanvas, Label, LabelStyle, Shortcuts},
    Action, ActionKind, App, WidgetId,
};

const TOOLS: &[(&str, &str, &str)] = &[
    ("open", "document-open", mark("Öffnen")),
    ("prev", "go-previous", mark("Vorheriges Bild")),
    ("next", "go-next", mark("Nächstes Bild")),
    ("fit", "view-restore", mark("Einpassen")),
    ("actual", "zoom-original", mark("Originalgröße")),
    ("left", "object-rotate-left", mark("Nach links drehen")),
    ("right", "object-rotate-right", mark("Nach rechts drehen")),
    (
        "mirror",
        "object-flip-horizontal",
        mark("Waagerecht spiegeln"),
    ),
    ("flip", "object-flip-vertical", mark("Senkrecht spiegeln")),
    ("save", "document-save", mark("Speichern")),
    ("copy", "edit-copy", mark("Kopieren")),
    ("delete", "edit-delete", mark("In den Papierkorb")),
    ("undo", "edit-undo", mark("Löschen rückgängig machen")),
    ("play", "media-playback-pause", mark("Animation anhalten")),
    ("slides", "x-office-presentation", mark("Diaschau starten")),
    ("info", "dialog-information", mark("Bilddaten")),
    ("full", "view-fullscreen", mark("Vollbild")),
];

fn shortcuts() -> Shortcuts {
    let mut s = Shortcuts::new();
    for (k, c) in [
        (Keysym::UP, "louder"),
        (Keysym::DOWN, "quieter"),
        (Keysym::LEFT, "back"),
        (Keysym::RIGHT, "forward"),
        (Keysym::DELETE, "delete"),
        (Keysym::ESCAPE, "escape"),
        (Keysym::SPACE, "play"),
        (Keysym(0xffc8), "full"),
        (Keysym(0xffc2), "slides"),
    ] {
        s = s.key(k, Modifiers::NONE, c);
    }
    for (k, c) in [('o', "open"), ('s', "save"), ('z', "undo"), ('c', "copy")] {
        s = s.key(Keysym(k as u32), Modifiers::CTRL, c)
    }
    s.text("f", "full")
        .text("F", "full")
        .text("i", "info")
        .text("r", "right")
        .text("m", "mirror")
        .text("1", "actual")
        .text("0", "fit")
}

pub struct Widgets {
    pub controls: super::media::Controls,
    foot: WidgetId,
    pub content: WidgetId,
    bar: WidgetId,
    buttons: Vec<WidgetId>,
    info: WidgetId,
    details: WidgetId,
    status: WidgetId,
    confirm: WidgetId,
    cancel: WidgetId,
}
impl Widgets {
    pub fn build(app: &mut App) -> Self {
        let gap = app.theme().metrics.spacing;
        let root = app.add(shortcuts());
        let col = app.add_child(root, Flex::column());
        let bar = app.add_child(col, Wrap::new().padding(Insets::all(gap / 2.)));
        let buttons = TOOLS
            .iter()
            .map(|(_, icon, _)| app.add_child(bar, Button::tool(icon)))
            .collect();
        let body = app.add_child(col, Flex::row());
        app.update_props(body, |p| p.flex = 1.);
        let content = app.add_child(body, Content(ImageCanvas::new(), None));
        app.update_props(content, |p| p.flex = 1.);
        let info = app.add_child(body, Flex::column().padding(Insets::all(gap)));
        app.update_props(info, |p| {
            p.min = Size::new(gap * 24., 0.);
            p.max.w = gap * 30.;
        });
        let details = app.add_child(info, Label::paragraph(""));
        let controls = super::media::Controls::build(app, col);
        let foot = app.add_child(col, Flex::row().spacing(gap).padding(Insets::all(gap)));
        let status = app.add_child(foot, Label::new("").style(LabelStyle::Dim));
        app.update_props(status, |p| p.flex = 1.);
        let confirm = app.add_child(foot, Button::new(tr("Überschreiben")));
        let cancel = app.add_child(foot, Button::new(tr("Abbrechen")));
        app.set_root(root);
        Self {
            controls,
            foot,
            content,
            bar,
            buttons,
            info,
            details,
            status,
            confirm,
            cancel,
        }
    }
    pub fn command(&self, a: &Action) -> Option<String> {
        match &a.kind {
            ActionKind::Menu(c) => Some(c.clone()),
            ActionKind::Clicked if a.source == self.confirm => Some("confirm".into()),
            ActionKind::Clicked if a.source == self.cancel => Some("cancel".into()),
            ActionKind::Clicked => self
                .buttons
                .iter()
                .position(|b| *b == a.source)
                .map(|i| TOOLS[i].0.into()),
            _ => None,
        }
    }
}

impl Viewer {
    fn details(&self) -> String {
        let Some(d) = &self.decoded else {
            return String::new();
        };
        let m = &d.metadata;
        let (w, h) = self.orientation.apply_size(d.full_size);
        let mut text = format!("{}\n{w} × {h} px", tr("Größe"));
        let camera = [m.make.as_deref(), m.model.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        if !camera.is_empty() {
            text += &format!("\n\n{}\n{camera}", tr("Kamera"))
        }
        if let Some(date) = m.taken.as_deref() {
            let parts: Vec<_> = date.split([':', ' ']).collect();
            if let [y, mo, d, h, min, s] = parts.as_slice() {
                let day = if language() == Language::German {
                    format!("{d}.{mo}.{y}")
                } else {
                    format!("{y}-{mo}-{d}")
                };
                text += &format!("\n\n{}\n{day} {h}:{min}:{s}", tr("Aufnahme"))
            }
        }
        if let Some(t) = m.exposure_time {
            let mut v = t.to_string();
            if language() == Language::German {
                v = v.replace('.', ",")
            }
            text += &format!("\n\n{}\n{v} s", tr("Belichtung"))
        }
        text
    }
    pub fn refresh(&self, rt: &mut pinkstar_kit::wayland::Runtime) {
        let title = tr("Bildbetrachter");
        let name = self
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        let caption = if name.is_empty() {
            title.to_owned()
        } else {
            format!("{name} – {title}")
        };
        rt.set_title(self.win, &caption);
        let Some(app) = rt.ui(self.win) else { return };
        let w = &self.widgets;
        app.update_props(w.controls.root, |p| {
            p.hidden = self.media.as_ref().is_none_or(|m| m.hidden)
        });
        app.update_props(w.foot, |p| p.hidden = self.full && self.media.is_some());
        if let Some(m) = &self.media {
            w.controls.labels(app, m)
        }
        app.update_props(w.bar, |p| p.hidden = self.full);
        app.update_props(w.info, |p| p.hidden = !self.info);
        app.with_widget::<Label, _>(w.details, |l, cx| l.set_text(cx, &self.details()));
        let status = match self.confirm {
            Some(false) => tr("Original überschreiben?").to_owned(),
            Some(true) => tr("Mit Qualitätsverlust überschreiben?").to_owned(),
            _ if self.busy => tr("Datei wird bearbeitet …").to_owned(),
            _ if self.message.is_some() => self.message.map(tr).unwrap_or_default().into(),
            _ if self.orientation != Default::default() => {
                tr("Änderungen nicht gespeichert").into()
            }
            _ if self.path.is_none() => tr("Bild öffnen oder hierher ziehen").into(),
            _ => name.into_owned(),
        };
        app.with_widget::<Label, _>(w.status, |l, cx| l.set_text(cx, &status));
        for (id, s) in [
            (w.confirm, tr("Überschreiben")),
            (w.cancel, tr("Abbrechen")),
        ] {
            app.update_props(id, |p| p.hidden = self.confirm.is_none());
            app.with_widget::<Button, _>(id, |b, cx| b.set_label(cx, s));
        }
        for (&id, &(cmd, icon, tip)) in w.buttons.iter().zip(TOOLS) {
            let (icon, tip) = match cmd {
                "play" if self.paused => ("media-playback-start", tr("Animation starten")),
                "slides" if self.slides.is_some() => {
                    ("media-playback-stop", tr("Diaschau beenden"))
                }
                _ => (icon, tr(tip)),
            };
            app.update_props(id, |p| {
                p.tooltip = Some(tip.into());
                p.disabled = self.busy
                    || self.confirm.is_some()
                    || match cmd {
                        "undo" => self.undo.is_none(),
                        "save" => self.rendering || self.orientation == Default::default(),
                        "play" => self.media.is_none() && self.frames.len() < 2,
                        "prev" | "next" | "slides" => {
                            self.folder.as_ref().is_none_or(|f| f.entries().len() < 2)
                        }
                        "open" | "full" | "info" => false,
                        "delete" | "copy" => self.path.is_none(),
                        _ => self.decoded.is_none(),
                    };
            });
            app.with_widget::<Button, _>(id, |b, cx| b.set_icon(cx, icon));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinkstar_kit::event::KeyEvent;
    #[test]
    fn bindings() {
        let keys = shortcuts();
        for (k, cmd) in [
            (Keysym::UP, "louder"),
            (Keysym::DOWN, "quieter"),
            (Keysym::LEFT, "back"),
            (Keysym::RIGHT, "forward"),
            (Keysym::DELETE, "delete"),
            (Keysym::SPACE, "play"),
            (Keysym(0xffc8), "full"),
        ] {
            assert_eq!(
                keys.command(&KeyEvent::press(k, Modifiers::NONE)),
                Some(cmd)
            );
        }
        assert_eq!(keys.command(&KeyEvent::typed('f')), Some("full"));
        assert_eq!(
            keys.command(&KeyEvent::press(Keysym::Z, Modifiers::CTRL)),
            Some("undo")
        );
    }
}
