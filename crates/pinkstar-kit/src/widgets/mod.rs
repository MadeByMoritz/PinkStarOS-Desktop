// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The widgets of the kit and the press and hover logic they share.

use std::time::Instant;

use crate::anim::Anim;
use crate::app::Cx;
use crate::event::{KeyEvent, Keysym, MouseButton};
use crate::theme::VisualState;
use crate::widget::{FocusReason, Response, WidgetEvent};

pub mod button;
pub mod calendar;
pub mod canvas;
pub mod chart;
pub mod check;
pub mod color;
pub mod combo;
pub mod dialog;
pub mod dialogs;
pub mod edit;
pub mod field;
pub mod grid;
pub mod label;
pub mod list;
pub mod menu;
pub mod misc;
pub mod model;
pub mod scroll;
pub mod shortcuts;
pub mod slider;
pub mod spin;
pub mod split;
pub mod tabs;
pub mod tooltip;
pub mod tree;

#[cfg(test)]
pub(crate) mod testkit;

pub use button::{Button, ButtonKind};
pub use calendar::{Calendar, Date};
pub use canvas::{ImageCanvas, ZoomPan};
pub use chart::{Chart, ChartRange};
pub use check::{CheckBox, Radio, RadioGroup, Switch};
pub use color::ColorField;
pub use combo::ComboBox;
pub use dialog::Dialog;
pub use dialogs::{AboutDialog, AboutInfo, MessageDialog, MessageKind};
pub use edit::EditBuffer;
pub use field::{TextArea, TextField};
pub use grid::IconGrid;
pub use label::{Label, LabelStyle};
pub use list::{Column, ListView};
pub use menu::{Menu, MenuBar, MenuCommand, MenuItem};
pub use misc::{GroupBox, Image, Separator, Spinner};
pub use model::{natural_cmp, ListModel, Selection, VecModel, VecRow};
pub use scroll::{ScrollArea, ScrollPolicy, Scroller};
pub use shortcuts::Shortcuts;
pub use slider::{ProgressBar, Slider};
pub use spin::{NumberFormat, SpinBox};
pub use split::Splitter;
pub use tabs::Tabs;
pub use tooltip::Tooltip;
pub use tree::{TreeItem, TreeView};

/// Outcome of [`Clickable::event`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Click {
    /// The event was not for a clickable widget.
    Ignored,
    /// Handled without activation; the response to give back.
    Handled(Response),
    /// The widget was clicked, by pointer, Space, Enter or mnemonic.
    Activated,
}

/// Hover fade and press tracking of buttons, check boxes and the like.
///
/// A press arms the widget and captures the pointer; it shows pressed only
/// while the pointer stays inside and activates on release inside. Space
/// presses on key down and activates on key up, Enter activates at once.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Clickable {
    hover: Anim,
    armed: bool,
    inside: bool,
    key_down: bool,
    /// Enter activates too; off for widgets inside forms where Enter means
    /// the default button.
    pub enter: bool,
}

impl Default for Clickable {
    fn default() -> Self {
        Self {
            hover: Anim::new(0.0),
            armed: false,
            inside: false,
            key_down: false,
            enter: false,
        }
    }
}

impl Clickable {
    pub(crate) fn visual(&self, now: Instant, disabled: bool) -> VisualState {
        VisualState {
            hover: self.hover.value(now),
            pressed: (self.armed && self.inside) || self.key_down,
            disabled,
        }
    }

    fn fade(&mut self, cx: &mut Cx<'_>, to: f32) {
        let duration = cx.theme().fast();
        if self.hover.set(to, cx.now(), duration) {
            cx.animate();
        }
        cx.request_paint();
    }

    pub(crate) fn event(&mut self, cx: &mut Cx<'_>, event: &WidgetEvent) -> Click {
        match event {
            WidgetEvent::PointerEnter => {
                self.fade(cx, 1.0);
                Click::Handled(Response::Handled)
            }
            WidgetEvent::PointerLeave => {
                self.fade(cx, 0.0);
                Click::Handled(Response::Handled)
            }
            WidgetEvent::Press {
                button: MouseButton::Left,
                ..
            } => {
                self.armed = true;
                self.inside = true;
                cx.request_paint();
                Click::Handled(Response::Capture)
            }
            WidgetEvent::PointerMove(pos) if self.armed => {
                let inside = cx.rect().contains(*pos);
                if inside != self.inside {
                    self.inside = inside;
                    cx.request_paint();
                }
                Click::Handled(Response::Handled)
            }
            WidgetEvent::Release {
                button: MouseButton::Left,
                inside,
                ..
            } => {
                let was = self.armed;
                self.armed = false;
                self.inside = false;
                cx.request_paint();
                if was && *inside {
                    Click::Activated
                } else {
                    Click::Handled(Response::Handled)
                }
            }
            WidgetEvent::Key(k) if k.keysym == Keysym::SPACE && !k.mods.ctrl && !k.mods.alt => {
                if k.pressed {
                    if !self.key_down {
                        self.key_down = true;
                        cx.request_paint();
                    }
                    Click::Handled(Response::Handled)
                } else if self.key_down {
                    self.key_down = false;
                    cx.request_paint();
                    Click::Activated
                } else {
                    Click::Handled(Response::Handled)
                }
            }
            WidgetEvent::Key(k) if self.enter && k.pressed && k.keysym.is_enter() => {
                Click::Activated
            }
            WidgetEvent::FocusOut => {
                if self.key_down {
                    self.key_down = false;
                    cx.request_paint();
                }
                Click::Handled(Response::Handled)
            }
            WidgetEvent::Activate => Click::Activated,
            WidgetEvent::Mnemonic(_) => {
                let id = cx.id();
                cx.focus(id, FocusReason::Keyboard);
                Click::Activated
            }
            _ => Click::Ignored,
        }
    }

    /// One frame of the hover fade.
    pub(crate) fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        self.hover.running(now)
    }
}

/// Whether a key asks for the context menu: the menu key or Shift+F10.
pub(crate) fn wants_menu(k: &KeyEvent) -> bool {
    k.keysym == Keysym::MENU || (k.keysym == Keysym::F10 && k.mods.shift)
}
