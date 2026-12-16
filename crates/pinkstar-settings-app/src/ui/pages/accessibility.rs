// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The settings that make the desktop easier to see and to use, gathered
//! in one place. They are the same values the other pages change; nothing
//! is stored twice.

use pinkstar_i18n::tr;
use pinkstar_kit::widgets::{ComboBox, Switch};
use pinkstar_kit::{Action, ActionKind, App, WidgetId};
use pinkstar_settings::{DesktopSettings, InputSettings};

use super::mouse::{cursor_index, CURSOR_SIZES};
use super::{Ctx, Page};
use crate::ui::form::Builder;
use crate::ui::theme::{font_scale_index, FONT_SCALES};

/// Repeats per second when key repeat is switched back on.
const DEFAULT_REPEAT_RATE: u32 = 25;

#[derive(Default)]
pub struct Accessibility {
    font: Option<WidgetId>,
    cursor: Option<WidgetId>,
    motion: Option<WidgetId>,
    repeat: Option<WidgetId>,
    /// The rate to restore when repeat is switched on again.
    last_rate: u32,
}

impl Page for Accessibility {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let look = cx.load::<DesktopSettings>().appearance;
        let keyboard = cx.load::<InputSettings>().keyboard;
        self.last_rate = if keyboard.repeat_rate > 0 {
            keyboard.repeat_rate
        } else {
            DEFAULT_REPEAT_RATE
        };

        let s = b.section(page, tr("Sehen"));
        let row = b.row(s, "a11y.font");
        let sizes: Vec<&str> = FONT_SCALES.iter().map(|f| tr(f.1)).collect();
        self.font = Some(b.add(
            row,
            ComboBox::new(&sizes).selected(font_scale_index(look.font_scale)),
        ));
        b.hint(
            row,
            tr("Vergrößert die Schrift in allen Programmen von PinkStarOS."),
        );

        let row = b.row(s, "a11y.cursor");
        let cursors: Vec<String> = CURSOR_SIZES
            .iter()
            .map(|(px, name)| tr!("{name} ({n} px)", name = tr(name), n = px))
            .collect();
        let current = cursor_index(cx.backend.cursor_size());
        self.cursor = Some(b.add(row, ComboBox::new(&cursors).selected(current).width(200.0)));

        let row = b.row(s, "a11y.motion");
        self.motion = Some(b.add(row, Switch::new("").on(!look.animations)));
        b.hint(
            row,
            tr("Schaltet die Animationen von Fenstern, Menüs und Schaltern ab."),
        );

        let s = b.section(page, tr("Tippen"));
        let row = b.row(s, "a11y.repeat");
        self.repeat = Some(b.add(row, Switch::new("").on(keyboard.repeat_rate > 0)));
        b.hint(
            row,
            tr("Ausgeschaltet schreibt eine gehaltene Taste ihr Zeichen nur einmal. Verzögerung und Geschwindigkeit stehen unter „Tastatur und Tastenkürzel“."),
        );
    }

    fn action(&mut self, _app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        match &a.kind {
            ActionKind::Selected(Some(i)) if src == self.font => {
                if let Some(&(f, _)) = FONT_SCALES.get(*i) {
                    cx.save_desktop(|d| d.appearance.font_scale = f);
                }
            }
            ActionKind::Selected(Some(i)) if src == self.cursor => {
                if let Some(&(size, _)) = CURSOR_SIZES.get(*i) {
                    let result = cx.backend.set_cursor_size(size);
                    cx.fail(result);
                }
            }
            ActionKind::Toggled(on) if src == self.motion => {
                let animations = !*on;
                cx.save_desktop(|d| d.appearance.animations = animations);
            }
            ActionKind::Toggled(on) if src == self.repeat => {
                let rate = if *on { self.last_rate } else { 0 };
                cx.save::<InputSettings>(|s| s.keyboard.repeat_rate = rate);
            }
            _ => return false,
        }
        true
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}
}
