// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The account of the signed-in user: picture, full name and password.
//! Everything is written through AccountsService and `passwd` on the
//! worker, so a slow system service never blocks the window.

use std::path::PathBuf;
use std::sync::Arc;

use image::RgbaImage;
use pinkstar_auth::users::AVATARS;
use pinkstar_kit::geom::{Insets, Size};
use pinkstar_kit::layout::{CrossAlign, Flex, Surface};
use pinkstar_kit::widgets::{Button, ButtonKind, Image, Label, LabelStyle, TextField};
use pinkstar_kit::{Action, ActionKind, App, WidgetId};

use super::{set_disabled, set_hidden, set_text, to_image, to_pixmap, Ctx, Page};
use crate::backend::accounts::Avatar;
use crate::backend::{Done, Job};
use crate::model::crop::{self, AVATAR_SIZE};
use crate::ui::form::Builder;
use crate::ui::widgets::crop::CropView;
use crate::ui::widgets::thumbs::{Cell, ThumbGrid};

/// Logical edge of the picture at the top of the page.
const HEAD: f32 = 96.0;
/// Logical edge of a picture to choose from.
const CELL: Size = Size::new(64.0, 64.0);
/// Logical edge of the window onto a photo being cut.
const CROP_SIDE: f32 = 192.0;
/// Width of the text fields.
const FIELD: f32 = 240.0;

pub fn avatar_icon(name: &str) -> String {
    format!("avatar-{name}")
}

/// Why a full name cannot be stored: the password database separates its
/// fields with colons and the parts of the name field with commas.
pub fn name_problem(name: &str) -> Option<&'static str> {
    if name.contains([':', ',']) || name.chars().any(char::is_control) {
        Some("Der Name darf keine Doppelpunkte, Kommas oder Steuerzeichen enthalten.")
    } else {
        None
    }
}

/// What is wrong with the password fields, checked before `passwd` runs.
pub fn password_problem(current: &str, new: &str, repeat: &str) -> Option<&'static str> {
    if current.is_empty() {
        Some("Bitte das aktuelle Passwort eingeben.")
    } else if new.is_empty() {
        Some("Bitte ein neues Passwort eingeben.")
    } else if new != repeat {
        Some("Die neuen Passwörter stimmen nicht überein.")
    } else if new == current {
        Some("Das neue Passwort ist dasselbe wie das aktuelle.")
    } else {
        None
    }
}

/// The cell of the grid that shows `avatar`; pictures from files are cut
/// copies and match no cell.
fn cell_of(avatar: &Avatar) -> Option<usize> {
    match avatar {
        Avatar::Builtin(name) => AVATARS.iter().position(|a| a == name),
        Avatar::Picture(_) => None,
    }
}

fn head_image(avatar: &Avatar) -> Image {
    let fallback = || Image::icon(&avatar_icon(AVATARS[0]), HEAD);
    match avatar {
        Avatar::Builtin(name) => Image::icon(&avatar_icon(name), HEAD),
        Avatar::Picture(img) => {
            to_pixmap(img).map_or_else(fallback, |p| Image::pixmap(p, Size::new(HEAD, HEAD)))
        }
    }
}

/// The photo being cut and the widgets around it.
struct Cutting {
    path: PathBuf,
    source: Option<RgbaImage>,
}

#[derive(Debug, Clone, Copy)]
struct CropArea {
    column: WidgetId,
    slot: WidgetId,
    apply: WidgetId,
    cancel: WidgetId,
}

#[derive(Debug, Clone, Copy)]
struct Passwords {
    current: WidgetId,
    new: WidgetId,
    repeat: WidgetId,
    change: WidgetId,
}

#[derive(Default)]
pub struct Users {
    /// Pictures of the user's folder, after the built-in ones in the grid.
    files: Vec<PathBuf>,
    head: Option<WidgetId>,
    title: Option<WidgetId>,
    grid: Option<WidgetId>,
    crop: Option<CropArea>,
    view: Option<WidgetId>,
    cutting: Option<Cutting>,
    /// The picture on its way to AccountsService.
    saving: Option<Avatar>,
    name: Option<WidgetId>,
    save_name: Option<WidgetId>,
    /// The name on its way to AccountsService.
    naming: Option<String>,
    passwords: Option<Passwords>,
    changing: bool,
}

impl Users {
    fn show_head(&self, app: &mut App, cx: &Ctx<'_>) {
        let user = &cx.backend.snap.user;
        if let Some(slot) = self.head {
            for child in app.children(slot).to_vec() {
                app.remove(child);
            }
            app.add_child(slot, head_image(&user.avatar));
        }
        if let Some(id) = self.title {
            set_text(app, id, user.display_name());
        }
    }

    /// Back to the cell of the stored picture.
    fn reselect(&self, app: &mut App, cx: &Ctx<'_>) {
        let cell = cell_of(&cx.backend.snap.user.avatar);
        if let Some(id) = self.grid {
            app.with_widget::<ThumbGrid, _>(id, |w, wcx| {
                if w.current() != cell {
                    w.select(wcx, cell);
                }
            });
        }
    }

    fn close_crop(&mut self, app: &mut App) {
        if let Some(view) = self.view.take() {
            app.remove(view);
        }
        if let Some(c) = self.crop {
            set_hidden(app, c.column, true);
        }
        self.cutting = None;
    }

    fn save_picture(&mut self, cx: &mut Ctx<'_>, avatar: Avatar, image: &RgbaImage) {
        match crop::encode_png(image) {
            Ok(png) => {
                cx.out.jobs.push(Job::Picture {
                    login: cx.backend.snap.user.login.clone(),
                    png,
                });
                self.saving = Some(avatar);
            }
            Err(e) => cx.note(format!("Benutzerbild nicht gespeichert: {e}")),
        }
    }

    fn choose(&mut self, app: &mut App, cx: &mut Ctx<'_>, index: usize) {
        self.close_crop(app);
        if let Some(&name) = AVATARS.get(index) {
            let image = app
                .resources()
                .icons
                .get(&avatar_icon(name), AVATAR_SIZE)
                .and_then(to_image);
            match image {
                Some(img) => self.save_picture(cx, Avatar::Builtin(name), &img),
                None => cx.note("Das Bild ist nicht verfügbar."),
            }
        } else if let Some(path) = self.files.get(index - AVATARS.len()) {
            cx.out.jobs.push(Job::CropSource(path.clone()));
            self.cutting = Some(Cutting {
                path: path.clone(),
                source: None,
            });
        }
    }

    fn open_crop(&mut self, app: &mut App, image: RgbaImage) {
        let (Some(c), Some(pixmap)) = (self.crop, to_pixmap(&image)) else {
            return;
        };
        self.view = Some(app.add_child(c.slot, CropView::new(pixmap, CROP_SIDE)));
        set_hidden(app, c.column, false);
        if let Some(cut) = &mut self.cutting {
            cut.source = Some(image);
        }
        app.set_focus(self.view);
    }

    fn apply_crop(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let area = self
            .view
            .and_then(|v| app.widget::<CropView>(v))
            .map(CropView::crop);
        let source = self.cutting.take().and_then(|c| c.source);
        if let (Some(area), Some(source)) = (area, source) {
            let image = crop::render(&source, area, AVATAR_SIZE);
            self.save_picture(cx, Avatar::Picture(Arc::new(image.clone())), &image);
        }
        self.close_crop(app);
    }

    fn name_text(&self, app: &App) -> String {
        self.name
            .and_then(|id| app.widget::<TextField>(id))
            .map(|w| w.text().trim().to_owned())
            .unwrap_or_default()
    }

    fn update_save_name(&self, app: &mut App, cx: &Ctx<'_>) {
        let changed = self.name_text(app) != cx.backend.snap.user.real_name.trim();
        if let Some(id) = self.save_name {
            set_disabled(app, id, !changed || self.naming.is_some());
        }
    }

    fn save_name(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let name = self.name_text(app);
        if self.naming.is_some() || name == cx.backend.snap.user.real_name.trim() {
            return;
        }
        if let Some(problem) = name_problem(&name) {
            cx.note(problem);
            return;
        }
        cx.out.jobs.push(Job::RealName {
            login: cx.backend.snap.user.login.clone(),
            name: name.clone(),
        });
        self.naming = Some(name);
        self.update_save_name(app, cx);
    }

    fn password_texts(&self, app: &App) -> Option<(String, String, String)> {
        let p = self.passwords?;
        let text = |id| {
            app.widget::<TextField>(id)
                .map(|w| w.text().to_owned())
                .unwrap_or_default()
        };
        Some((text(p.current), text(p.new), text(p.repeat)))
    }

    fn lock_passwords(&self, app: &mut App) {
        if let Some(p) = self.passwords {
            for id in [p.current, p.new, p.repeat, p.change] {
                set_disabled(app, id, self.changing);
            }
        }
    }

    fn change_password(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let Some((current, new, repeat)) = self.password_texts(app) else {
            return;
        };
        if self.changing {
            return;
        }
        if let Some(problem) = password_problem(&current, &new, &repeat) {
            cx.note(problem);
            return;
        }
        cx.out.jobs.push(Job::Password { current, new });
        self.changing = true;
        self.lock_passwords(app);
    }
}

impl Page for Users {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        *self = Users {
            files: cx.backend.pictures(),
            ..Users::default()
        };
        let user = cx.backend.snap.user.clone();

        let s = b.section(page, "Konto");
        let head = b.add(s, Flex::row().spacing(16.0).cross(CrossAlign::Center));
        let frame = b.add(
            head,
            Flex::row()
                .padding(Insets::all(2.0))
                .surface(Surface::Sunken),
        );
        self.head = Some(frame);
        let names = b.add(head, Flex::column().spacing(4.0));
        self.title = Some(b.add(names, Label::new("").style(LabelStyle::Heading)));
        b.add(
            names,
            Label::new(&format!("Anmeldename: {}", user.login)).style(LabelStyle::Dim),
        );
        self.show_head(b.app, cx);

        let row = b.row(s, "user.avatar");
        let mut cells: Vec<Cell> = AVATARS
            .iter()
            .map(|name| Cell {
                label: String::new(),
                icon: Some(avatar_icon(name)),
                // Twice the cell, so the pictures stay sharp on 2x screens.
                picture: b
                    .app
                    .resources()
                    .icons
                    .get(&avatar_icon(name), (CELL.w * 2.0) as u32)
                    .cloned()
                    .map(Arc::new),
            })
            .collect();
        cells.extend(self.files.iter().map(|p| Cell {
            label: String::new(),
            icon: Some("image-x-generic".into()),
            picture: cx.pictures.get(p),
        }));
        self.grid = Some(b.add(
            row,
            ThumbGrid::new(cells, CELL, false).selected(cell_of(&user.avatar)),
        ));
        let missing = cx.pictures.missing(&self.files);
        if !missing.is_empty() {
            cx.out.jobs.push(Job::Squares(missing));
        }
        b.hint(
            row,
            "Eigene Fotos kommen aus dem Ordner Bilder; ein Klick öffnet den Zuschnitt.",
        );
        let column = b.add(row, Flex::column().spacing(8.0).cross(CrossAlign::Start));
        let slot = b.add(column, Flex::row());
        b.hint(
            column,
            "Ziehen verschiebt das Foto, das Mausrad vergrößert.",
        );
        let line = b.line(column);
        let apply = b.add(line, Button::new("Übernehmen").kind(ButtonKind::Default));
        let cancel = b.add(line, Button::new("Abbrechen"));
        b.app.update_props(column, |p| p.hidden = true);
        self.crop = Some(CropArea {
            column,
            slot,
            apply,
            cancel,
        });

        let row = b.row(s, "user.name");
        let line = b.line(row);
        self.name = Some(
            b.add(
                line,
                TextField::new(&user.real_name)
                    .placeholder("Vor- und Nachname")
                    .width(FIELD),
            ),
        );
        self.save_name = Some(b.add(line, Button::new("Speichern")));
        b.hint(row, "Erscheint bei der Anmeldung und im Startmenü.");
        self.update_save_name(b.app, cx);

        let s = b.section(page, "Passwort");
        let row = b.row(s, "user.password");
        let fields = b.add(row, Flex::column().spacing(8.0));
        let field = |b: &mut Builder<'_>, placeholder: &str| {
            b.add(
                fields,
                TextField::new("")
                    .placeholder(placeholder)
                    .password(true)
                    .width(FIELD),
            )
        };
        let current = field(b, "Aktuelles Passwort");
        let new = field(b, "Neues Passwort");
        let repeat = field(b, "Neues Passwort wiederholen");
        let change = b.add(
            fields,
            Button::new("Passwort ändern").kind(ButtonKind::Default),
        );
        b.hint(row, "Gilt für die Anmeldung und die Bildschirmsperre.");
        self.passwords = Some(Passwords {
            current,
            new,
            repeat,
            change,
        });
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        let crop = self.crop;
        let pw = self.passwords;
        match &a.kind {
            ActionKind::Selected(Some(i)) if src == self.grid => self.choose(app, cx, *i),
            ActionKind::Clicked if src == crop.map(|c| c.apply) => self.apply_crop(app, cx),
            ActionKind::Clicked if src == crop.map(|c| c.cancel) => {
                self.close_crop(app);
                self.reselect(app, cx);
            }
            ActionKind::TextChanged(_) if src == self.name => self.update_save_name(app, cx),
            ActionKind::Submitted(_) if src == self.name => self.save_name(app, cx),
            ActionKind::Clicked if src == self.save_name => self.save_name(app, cx),
            ActionKind::Submitted(_) if src == pw.map(|p| p.current) => {
                app.set_focus(pw.map(|p| p.new));
            }
            ActionKind::Submitted(_) if src == pw.map(|p| p.new) => {
                app.set_focus(pw.map(|p| p.repeat));
            }
            ActionKind::Submitted(_) if src == pw.map(|p| p.repeat) => {
                self.change_password(app, cx);
            }
            ActionKind::Clicked if src == pw.map(|p| p.change) => self.change_password(app, cx),
            _ => return false,
        }
        true
    }

    fn refresh(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        // The account arrives completed from AccountsService after the
        // first frame; only the parts that show it change.
        self.show_head(app, cx);
        if self.naming.is_none() {
            let name = cx.backend.snap.user.real_name.clone();
            if let Some(id) = self.name {
                app.with_widget::<TextField, _>(id, |w, wcx| {
                    if w.text() != name {
                        w.set_text(wcx, &name);
                    }
                });
            }
            self.update_save_name(app, cx);
        }
        if self.saving.is_none() && self.cutting.is_none() {
            self.reselect(app, cx);
        }
    }

    fn done(&mut self, app: &mut App, cx: &mut Ctx<'_>, done: &Done) {
        match done {
            Done::Square(path, _) => {
                let picture = cx.pictures.get(path);
                if let (Some(i), Some(id)) = (self.files.iter().position(|p| p == path), self.grid)
                {
                    app.with_widget::<ThumbGrid, _>(id, |w, wcx| {
                        w.set_picture(wcx, AVATARS.len() + i, picture);
                    });
                }
            }
            Done::CropSource(path, result) => {
                if self.cutting.as_ref().is_none_or(|c| &c.path != path) {
                    return;
                }
                match result {
                    Ok(img) => self.open_crop(app, img.clone()),
                    Err(e) => {
                        self.cutting = None;
                        cx.note(format!("Das Foto lässt sich nicht öffnen: {e}"));
                        self.reselect(app, cx);
                    }
                }
            }
            Done::Picture(result) => {
                let saving = self.saving.take();
                match (result, saving) {
                    (Ok(()), Some(avatar)) => {
                        cx.backend.snap.user.avatar = avatar;
                        self.show_head(app, cx);
                        cx.note("Das Benutzerbild ist gespeichert.");
                    }
                    (Ok(()), None) => {}
                    (Err(e), _) => {
                        cx.note(format!("Benutzerbild nicht gespeichert: {e}"));
                        self.reselect(app, cx);
                    }
                }
            }
            Done::RealName(result) => {
                let naming = self.naming.take();
                match (result, naming) {
                    (Ok(()), Some(name)) => {
                        cx.backend.snap.user.real_name = name;
                        self.show_head(app, cx);
                        cx.note("Der Name ist gespeichert.");
                    }
                    (Ok(()), None) => {}
                    (Err(e), _) => cx.note(format!("Name nicht gespeichert: {e}")),
                }
                self.update_save_name(app, cx);
            }
            Done::Password(outcome) => {
                self.changing = false;
                self.lock_passwords(app);
                cx.note(outcome.message());
                if outcome.is_success() {
                    if let Some(p) = self.passwords {
                        for id in [p.current, p.new, p.repeat] {
                            app.with_widget::<TextField, _>(id, |w, wcx| w.set_text(wcx, ""));
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_with_field_separators_are_refused() {
        assert!(name_problem("Kim Beispiel").is_none());
        assert!(name_problem("Jörg Müller-Lüdenscheidt").is_none());
        assert!(name_problem("Kim, Raum 4").is_some());
        assert!(name_problem("a:b").is_some());
        assert!(name_problem("Kim\nBeispiel").is_some());
    }

    #[test]
    fn passwords_are_checked_before_passwd_runs() {
        assert!(password_problem("", "neu", "neu").is_some());
        assert!(password_problem("alt", "", "").is_some());
        assert_eq!(
            password_problem("alt", "neu", "neu2"),
            Some("Die neuen Passwörter stimmen nicht überein.")
        );
        assert!(password_problem("alt", "alt", "alt").is_some());
        assert!(password_problem("alt", "neu", "neu").is_none());
    }

    #[test]
    fn built_in_pictures_have_a_cell() {
        assert_eq!(cell_of(&Avatar::Builtin(AVATARS[3])), Some(3));
        let photo = Avatar::Picture(Arc::new(RgbaImage::new(1, 1)));
        assert_eq!(cell_of(&photo), None);
        assert_eq!(avatar_icon("cat"), "avatar-cat");
    }
}
