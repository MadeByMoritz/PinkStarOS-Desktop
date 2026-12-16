// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The window of one authentication. It lies over everything and holds the
//! keyboard, so nothing else sees the password being typed.

use pinkstar_auth::Secret;
use pinkstar_i18n::tr;
use pinkstar_kit::geom::Size;
use pinkstar_kit::layout::{CrossAlign, Flex, MainAlign};
use pinkstar_kit::widgets::{Button, ButtonKind, ComboBox, Dialog, Image, Label, LabelStyle};
use pinkstar_kit::{Action, ActionKind, App, WidgetId};
use pinkstar_lock::password::PasswordField;
use pinkstar_shell::ui::rows::PopupFrame;

use crate::model::{Note, View};

pub const SIZE: Size = Size::new(480.0, 400.0);
const WIDTH: f32 = 460.0;
/// Beside the icon, inside the padding of the dialog.
const TEXT_WIDTH: f32 = 364.0;
/// The password field is as high as on the lock screen.
const FIELD_HEIGHT: f32 = 36.0;

/// What the user did.
pub enum Input {
    Answer(Secret),
    User(usize),
    Cancel,
}

pub struct AuthDialog {
    users: Option<WidgetId>,
    field: WidgetId,
    note: WidgetId,
    caps: WidgetId,
    ok: WidgetId,
    cancel: WidgetId,
}

impl AuthDialog {
    pub fn build(app: &mut App, v: &View) -> Self {
        if let Some(old) = app.root() {
            app.remove(old);
        }
        let root = app.add(
            Flex::column()
                .main(MainAlign::Center)
                .cross(CrossAlign::Center),
        );
        let frame = app.add_child(root, PopupFrame::new("", WIDTH).padding(0.0));
        let dialog = app.add_child(frame, Dialog::new().default_button(1).cancel_button(0));
        let top = app.add_child(dialog, Flex::row().spacing(16.0).cross(CrossAlign::Start));
        let icon = if v.icon.is_empty() {
            "dialog-password"
        } else {
            v.icon.as_str()
        };
        app.add_child(top, Image::icon(icon, 48.0));
        let col = app.add_child(top, Flex::column().spacing(8.0).cross(CrossAlign::Stretch));
        // A fixed width: the height of the dialog follows from the lines the
        // texts need in it.
        app.update_props(col, |p| {
            p.min.w = TEXT_WIDTH;
            p.max.w = TEXT_WIDTH;
        });
        app.add_child(
            col,
            Label::new(tr("Passwort erforderlich")).style(LabelStyle::Heading),
        );
        app.add_child(col, Label::paragraph(&v.message));
        app.add_child(col, Label::paragraph(&v.detail).style(LabelStyle::Dim));
        let users = if v.users.len() > 1 {
            Some(app.add_child(
                col,
                ComboBox::new(&v.users).selected(v.user).width(TEXT_WIDTH),
            ))
        } else {
            if let Some(name) = v.users.first() {
                app.add_child(col, Label::new(name).style(LabelStyle::Bold));
            }
            None
        };
        let field = app.add_child(col, PasswordField::new().placeholder(tr("Passwort")));
        app.update_props(field, |p| p.min = Size::new(0.0, FIELD_HEIGHT));
        let note = app.add_child(col, Label::paragraph(""));
        let caps = app.add_child(
            col,
            Label::new(tr("Die Feststelltaste ist an.")).style(LabelStyle::Dim),
        );
        app.update_props(caps, |p| p.hidden = true);
        let cancel = app.add_child(dialog, Button::new(tr("Abbrechen")));
        let ok = app.add_child(
            dialog,
            Button::new(tr("Bestätigen")).kind(ButtonKind::Default),
        );
        app.set_root(root);
        let this = Self {
            users,
            field,
            note,
            caps,
            ok,
            cancel,
        };
        this.update(app, v);
        app.set_focus(Some(field));
        this
    }

    /// The question or what PAM said changed.
    pub fn update(&self, app: &mut App, v: &View) {
        let asking = v.question.is_some();
        if let Some((text, echo)) = &v.question {
            // PAM's own "Password:" says nothing the dialog does not.
            let custom = text.trim_end_matches([':', ' ']);
            let usual = custom.is_empty() || matches!(custom, "Password" | "Passwort");
            let text = if usual { tr("Passwort") } else { custom };
            app.with_widget::<PasswordField, _>(self.field, |f, cx| {
                f.set_placeholder(cx, text);
                f.set_echo(cx, *echo);
            });
        }
        let note = match (&v.note, asking) {
            (Some(Note::Info(t) | Note::Error(t)), _) => t.as_str(),
            (None, false) => tr("Wird geprüft …"),
            (None, true) => "",
        };
        app.with_widget::<Label, _>(self.note, |l, cx| l.set_text(cx, note));
        app.update_props(self.note, |p| p.hidden = note.is_empty());
        let controls = [self.ok, self.cancel, self.field];
        for id in controls.into_iter().chain(self.users) {
            app.update_props(id, |p| p.disabled = !asking);
        }
        if asking {
            app.set_focus(Some(self.field));
        }
    }

    pub fn action(&self, app: &mut App, a: &Action) -> Option<Input> {
        match a.kind {
            ActionKind::Clicked if a.source == self.cancel => Some(Input::Cancel),
            ActionKind::Clicked if a.source == self.ok || a.source == self.field => app
                .with_widget::<PasswordField, _>(self.field, |f, cx| f.take(cx))
                .map(Input::Answer),
            ActionKind::Selected(Some(i)) if Some(a.source) == self.users => {
                app.with_widget::<PasswordField, _>(self.field, |f, cx| f.clear(cx));
                Some(Input::User(i))
            }
            ActionKind::Toggled(on) if a.source == self.field => {
                app.update_props(self.caps, |p| p.hidden = !on);
                None
            }
            _ => None,
        }
    }
}
