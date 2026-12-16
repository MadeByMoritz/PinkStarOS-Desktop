// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The settings dialog: the common values of `komet.toml` as controls.
//! Colours stay in the file; the dialog says where it is.

use std::path::PathBuf;

use pinkstar_kit::geom::{Insets, Size};
use pinkstar_kit::layout::{Flex, Grid};
use pinkstar_kit::wayland::{Runtime, Window, WindowDesc};
use pinkstar_kit::widgets::{
    Button, ButtonKind, CheckBox, ComboBox, Dialog, Label, LabelStyle, SpinBox, TextField,
};
use pinkstar_kit::{ActionKind, App, WidgetId};

use crate::config::{
    self, Config, PromptStyle, Shape, FONT_SIZE_RANGE, MAX_SCROLLBACK, OPACITY_RANGE,
};
use crate::strings::{fill, texts};

/// App id of the dialog. It differs from the terminal's, because the
/// compositor shows windows with that id translucent.
pub const SETTINGS_APP_ID: &str = "komet-settings";

#[derive(Debug, Clone, Copy)]
struct Ids {
    family: WidgetId,
    size: WidgetId,
    scrollback: WidgetId,
    shape: WidgetId,
    blink: WidgetId,
    bell: WidgetId,
    opacity: WidgetId,
    prompt: WidgetId,
    error: WidgetId,
    ok: WidgetId,
    cancel: WidgetId,
}

/// An open settings dialog.
pub struct SettingsDialog {
    window: Window,
}

impl SettingsDialog {
    pub fn window(&self) -> Window {
        self.window
    }

    /// Opens the dialog for `config`. OK writes the file at `path` and
    /// hands the new configuration to `apply`.
    pub fn open(
        rt: &mut Runtime,
        config: &Config,
        path: Option<PathBuf>,
        mut apply: impl FnMut(&mut Runtime, Config) + 'static,
    ) -> Option<SettingsDialog> {
        let t = texts();
        let mut ids = None;
        let title = format!("{} – {}", t.settings_title, t.app_name);
        let desc = WindowDesc::toplevel(&title, SETTINGS_APP_ID, Size::new(460.0, 420.0));
        let hint = path
            .as_ref()
            .map(|p| fill(t.settings_file_hint, &p.display().to_string()))
            .unwrap_or_default();
        let window = rt
            .open_window(desc, |app| ids = Some(build(app, config, &hint)))
            .map_err(|e| tracing::error!("settings not opened: {e}"))
            .ok()?;
        let ids = ids?;
        let base = config.clone();
        rt.on_action(window, move |rt, action| {
            let confirm = action.source == ids.ok && action.kind == ActionKind::Clicked;
            let cancel = (action.source == ids.cancel && action.kind == ActionKind::Clicked)
                || action.kind == ActionKind::Cancelled;
            if cancel {
                rt.close_window(window);
                return;
            }
            if !confirm {
                return;
            }
            let Some(new) = rt.ui(window).map(|app| read(app, &ids, &base)) else {
                return;
            };
            if let Some(path) = &path {
                if let Err(e) = config::save(path, &new) {
                    let message = fill(texts().settings_save_failed, &e.to_string());
                    if let Some(app) = rt.ui(window) {
                        app.with_widget::<Label, _>(ids.error, |l, cx| l.set_text(cx, &message));
                    }
                    return;
                }
            }
            rt.close_window(window);
            apply(rt, new);
        });
        Some(SettingsDialog { window })
    }
}

fn build(app: &mut App, config: &Config, hint: &str) -> Ids {
    let t = texts();
    let root = app.add(Dialog::new().default_button(0).cancel_button(1));
    let body = app.add_child(root, Flex::column().spacing(12.0).padding(Insets::all(4.0)));
    app.add_child(
        body,
        Label::new(t.settings_title).style(LabelStyle::Heading),
    );
    let grid = app.add_child(body, Grid::new(2).spacing(16.0, 8.0).stretch(1));
    app.add_child(grid, Label::new(t.settings_font));
    let family = app.add_child(grid, TextField::new(&config.font.family));
    app.add_child(grid, Label::new(t.settings_font_size));
    let size = app.add_child(
        grid,
        SpinBox::new(
            f64::from(FONT_SIZE_RANGE.0),
            f64::from(FONT_SIZE_RANGE.1),
            f64::from(config.font.size),
        )
        .step(0.5)
        .decimals(1)
        .suffix(" pt"),
    );
    app.add_child(grid, Label::new(t.settings_scrollback));
    let scrollback = app.add_child(
        grid,
        SpinBox::new(0.0, MAX_SCROLLBACK as f64, config.scrollback.lines as f64).step(1000.0),
    );
    app.add_child(grid, Label::new(t.settings_cursor));
    let shapes = [
        t.settings_cursor_block,
        t.settings_cursor_underline,
        t.settings_cursor_bar,
    ];
    let selected = match config.cursor.shape {
        Shape::Block => 0,
        Shape::Underline => 1,
        Shape::Bar => 2,
    };
    let shape = app.add_child(grid, ComboBox::new(&shapes).selected(selected));
    app.add_child(grid, Label::new(t.settings_opacity));
    let opacity = app.add_child(
        grid,
        SpinBox::new(
            f64::from(OPACITY_RANGE.0) * 100.0,
            f64::from(OPACITY_RANGE.1) * 100.0,
            f64::from(config.window.opacity) * 100.0,
        )
        .step(5.0)
        .suffix(" %"),
    );
    app.add_child(grid, Label::new(t.settings_prompt));
    let styles = [t.prompt_pinkstar, t.prompt_classic, t.prompt_system];
    let style = PromptStyle::ALL
        .iter()
        .position(|s| *s == config.shell.style())
        .unwrap_or(0);
    let prompt = app.add_child(grid, ComboBox::new(&styles).selected(style));
    let blink = app.add_child(
        body,
        CheckBox::new(t.settings_cursor_blink).checked(config.cursor.blink),
    );
    let bell = app.add_child(
        body,
        CheckBox::new(t.settings_bell).checked(config.bell.visual),
    );
    app.add_child(body, Label::paragraph(hint).style(LabelStyle::Dim));
    let error = app.add_child(body, Label::paragraph(""));
    let ok = app.add_child(root, Button::new(t.settings_ok).kind(ButtonKind::Default));
    let cancel = app.add_child(root, Button::new(t.settings_cancel));
    app.set_root(root);
    app.set_focus(Some(family));
    Ids {
        family,
        size,
        scrollback,
        shape,
        blink,
        bell,
        opacity,
        prompt,
        error,
        ok,
        cancel,
    }
}

/// The configuration the controls describe; everything the dialog does
/// not show is kept from `base`.
fn read(app: &App, ids: &Ids, base: &Config) -> Config {
    let mut c = base.clone();
    if let Some(f) = app.widget::<TextField>(ids.family) {
        let family = f.text().trim();
        if !family.is_empty() {
            c.font.family = family.to_owned();
        }
    }
    if let Some(s) = app.widget::<SpinBox>(ids.size) {
        c.font.size = (s.value() as f32).clamp(FONT_SIZE_RANGE.0, FONT_SIZE_RANGE.1);
    }
    if let Some(s) = app.widget::<SpinBox>(ids.scrollback) {
        c.scrollback.lines = (s.value().max(0.0) as usize).min(MAX_SCROLLBACK);
    }
    if let Some(b) = app.widget::<ComboBox>(ids.shape) {
        c.cursor.shape = match b.selection() {
            Some(1) => Shape::Underline,
            Some(2) => Shape::Bar,
            _ => Shape::Block,
        };
    }
    if let Some(b) = app.widget::<ComboBox>(ids.prompt) {
        let chosen = b.selection().and_then(|i| PromptStyle::ALL.get(i).copied());
        // Leave an unanswered first-start question unanswered unless the
        // user picked something else here.
        if chosen != Some(base.shell.style()) || base.shell.prompt.is_some() {
            c.shell.prompt = chosen.or(base.shell.prompt);
        }
    }
    if let Some(b) = app.widget::<CheckBox>(ids.blink) {
        c.cursor.blink = b.is_checked();
    }
    if let Some(b) = app.widget::<CheckBox>(ids.bell) {
        c.bell.visual = b.is_checked();
    }
    if let Some(s) = app.widget::<SpinBox>(ids.opacity) {
        c.window.opacity = ((s.value() / 100.0) as f32).clamp(OPACITY_RANGE.0, OPACITY_RANGE.1);
    }
    c
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use pinkstar_kit::theme::Theme;

    #[test]
    fn controls_show_the_configuration_and_read_back_unchanged() {
        let mut config = Config::default();
        config.font.size = 13.5;
        config.cursor.shape = Shape::Bar;
        config.cursor.blink = false;
        config.window.opacity = 0.8;
        config.colors.background = Some("#000000".into());
        let mut app = App::new(Theme::default(), Size::new(460.0, 420.0), 1.0).unwrap();
        let ids = build(&mut app, &config, "Hinweis");
        app.render();
        assert_eq!(read(&app, &ids, &config), config);
    }

    #[test]
    fn changed_controls_change_the_configuration() {
        let config = Config::default();
        let mut app = App::new(Theme::default(), Size::new(460.0, 420.0), 1.0).unwrap();
        let ids = build(&mut app, &config, "");
        app.with_widget::<SpinBox, _>(ids.size, |s, cx| s.set_value(cx, 16.0));
        app.with_widget::<ComboBox, _>(ids.shape, |c, cx| c.set_selected(cx, Some(1)));
        app.with_widget::<CheckBox, _>(ids.bell, |c, cx| c.set_checked(cx, false));
        app.with_widget::<ComboBox, _>(ids.prompt, |c, cx| c.set_selected(cx, Some(2)));
        app.with_widget::<TextField, _>(ids.family, |f, cx| f.set_text(cx, "  "));
        let new = read(&app, &ids, &config);
        assert_eq!(new.font.size, 16.0);
        assert_eq!(new.cursor.shape, Shape::Underline);
        assert!(!new.bell.visual);
        assert_eq!(new.shell.prompt, Some(PromptStyle::System));
        assert_eq!(
            new.font.family, config.font.family,
            "an empty family is ignored"
        );
    }
}
