// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The widget trait and the types widgets exchange with the [`crate::App`].

use std::any::Any;
use std::time::Instant;

use crate::app::Cx;
use crate::event::{ImeEvent, KeyEvent, Modifiers, MouseButton, ScrollDelta};
use crate::geom::{Point, Rect, Size};
use crate::painter::Painter;
use crate::speech::Speech;

/// Handle of a widget in an [`crate::App`]. Stale handles of removed widgets
/// never alias new ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WidgetId {
    pub(crate) index: u32,
    pub(crate) generation: u32,
}

/// What a widget did with an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Response {
    /// Not interested; the event bubbles to the parent.
    Ignored,
    Handled,
    /// Handled, and all pointer events go to this widget until the button
    /// is released.
    Capture,
}

impl Response {
    pub fn handled(self) -> bool {
        self != Response::Ignored
    }
}

/// File list of GTK programs: `copy` or `cut`, then one URI per line.
pub const GNOME_FILES_MIME: &str = "x-special/gnome-copied-files";
/// File list every desktop understands (RFC 2483).
pub const URI_LIST_MIME: &str = "text/uri-list";
/// File list formats in the order they are preferred for reading.
pub(crate) const FILE_MIMES: [&str; 2] = [GNOME_FILES_MIME, URI_LIST_MIME];

/// Something copied, as text and in any number of other formats.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Copied {
    /// What programs get that only paste text.
    pub text: String,
    /// MIME type and content, the most specific format first.
    pub formats: Vec<(String, String)>,
}

impl Copied {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            formats: Vec::new(),
        }
    }

    /// Add a format.
    pub fn with(mut self, mime: impl Into<String>, content: impl Into<String>) -> Self {
        self.formats.push((mime.into(), content.into()));
        self
    }

    /// The content in exactly this format.
    pub fn format(&self, mime: &str) -> Option<&str> {
        self.formats
            .iter()
            .find(|(m, _)| m == mime)
            .map(|(_, c)| c.as_str())
    }

    /// The file list in the format a reader would pick.
    pub fn files(&self) -> Option<&str> {
        FILE_MIMES.into_iter().find_map(|m| self.format(m))
    }
}

/// Data carried by a drag and drop operation inside the kit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DragPayload {
    /// Kind of data, like a MIME type (`text/uri-list`, `text/plain`).
    pub mime: String,
    pub data: String,
    /// Shown next to the pointer while dragging.
    pub label: String,
    pub icon: Option<String>,
}

/// Events delivered to a single widget.
#[derive(Debug)]
pub enum WidgetEvent {
    PointerEnter,
    PointerLeave,
    PointerMove(Point),
    Press {
        pos: Point,
        button: MouseButton,
        /// 1 for a single click, 2 for a double click, ...
        clicks: u32,
        mods: Modifiers,
    },
    Release {
        pos: Point,
        button: MouseButton,
        /// Whether the pointer is still over the widget.
        inside: bool,
    },
    Scroll {
        pos: Point,
        delta: ScrollDelta,
    },
    Key(KeyEvent),
    Ime(ImeEvent),
    FocusIn(FocusReason),
    FocusOut,
    /// Alt plus the mnemonic of this widget was typed.
    Mnemonic(char),
    /// Activate like a click: default button on Enter, programmatic.
    Activate,
    /// A message sent with [`Cx::send`].
    Message(Box<dyn Any>),
    /// A descendant got the keyboard focus and wants to be visible; scroll
    /// areas react. The rectangle is in window coordinates.
    EnsureVisible(Rect),
    /// A popup opened by this widget was closed.
    PopupClosed(WidgetId),
    DragEnter(DragPayload),
    DragMove(Point),
    DragLeave,
    Drop {
        payload: DragPayload,
        pos: Point,
    },
}

/// Why a widget got the keyboard focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusReason {
    Pointer,
    /// Tab, Shift+Tab or a mnemonic.
    Keyboard,
    /// Requested by the application or a widget.
    Program,
}

/// Pointer shapes, mapped to cursor-shape-v1 by the Wayland backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorShape {
    #[default]
    Default,
    Pointer,
    Text,
    ResizeHorizontal,
    ResizeVertical,
    Grabbing,
    NotAllowed,
}

/// Something the application should react to.
#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub source: WidgetId,
    pub kind: ActionKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ActionKind {
    Clicked,
    Toggled(bool),
    ValueChanged(f64),
    TextChanged(String),
    /// Enter in a text field.
    Submitted(String),
    /// Selected index of a list, tree row, combo box, tab bar or radio group.
    Selected(Option<usize>),
    /// An item was opened (double click or Enter).
    Activated(usize),
    /// A menu entry was chosen; the string is its command.
    Menu(String),
    /// A splitter moved; the value is the size of the first pane.
    Resized(f32),
    /// Something was dropped; the index is the target row, if any.
    Dropped(DragPayload, Option<usize>),
    /// A tree node was expanded (`true`) or collapsed.
    Expanded(usize, bool),
    /// Escape in a dialog.
    Cancelled,
    /// A popup the application opened was dismissed: a click elsewhere,
    /// Escape or the compositor took it away.
    PopupClosed,
    /// A list header was clicked: sort by `column`. The application sorts
    /// its model and calls `refresh`.
    Sorted {
        column: usize,
        ascending: bool,
    },
    /// Right click or the menu key on a list, tree or grid; `pos` is in
    /// window coordinates, `row` is the item under it, if any.
    ContextMenu {
        pos: Point,
        row: Option<usize>,
    },
}

/// Read-only state for painting one widget.
#[derive(Debug, Clone, Copy)]
pub struct PaintCx {
    pub id: WidgetId,
    pub rect: Rect,
    /// The pointer is over this widget (or it has captured the pointer).
    pub hovered: bool,
    /// The widget has the keyboard focus and the window is active.
    pub focused: bool,
    /// Draw the focus ring: focused, and the keyboard was used since the
    /// last click, like the hidden focus indicators of the time.
    pub focus_visible: bool,
    /// The widget or one of its ancestors is disabled.
    pub disabled: bool,
    /// Alt is held: mnemonics are underlined.
    pub mnemonics: bool,
    pub window_active: bool,
    /// Blink phase of the text cursor; always on without a backend that
    /// blinks it.
    pub caret_visible: bool,
    pub now: Instant,
}

/// A node of the widget tree.
///
/// Coordinates are logical window coordinates. Containers measure and place
/// their children through [`Cx`]; leaves only override what they need. The
/// app paints the children of a widget after the widget itself and before
/// [`Widget::paint_over`].
pub trait Widget: Any {
    /// Preferred size for the available space (components may be infinite).
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size;

    /// Called after the widget got `rect`; containers place children here.
    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let _ = (cx, rect);
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx);

    /// Painted after the children, for scrollbars and overlays.
    fn paint_over(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let _ = (p, cx);
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let _ = (cx, event);
        Response::Ignored
    }

    /// Takes part in Tab focus traversal.
    fn capturing_shortcut(&self) -> bool {
        false
    }
    fn focusable(&self) -> bool {
        false
    }

    /// Whether Alt+`c` belongs to this widget.
    fn has_mnemonic(&self, c: char) -> bool {
        let _ = c;
        false
    }

    /// One animation step; return `true` while it is still running.
    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        let _ = (cx, now);
        false
    }

    /// Whether a drag with this payload may be dropped here.
    fn accepts_drop(&self, payload: &DragPayload) -> bool {
        let _ = payload;
        false
    }

    /// Pointer shape over `pos`.
    fn cursor(&self, pos: Point) -> CursorShape {
        let _ = pos;
        CursorShape::Default
    }

    /// Draws mnemonic underlines while Alt is held, so it is repainted when
    /// Alt goes down or up.
    fn shows_mnemonics(&self) -> bool {
        false
    }

    /// What is read aloud while the widget has the focus.
    fn speech(&self) -> Option<Speech> {
        None
    }

    /// Where the text cursor is, for placing an input method popup.
    fn ime_cursor(&self) -> Option<Rect> {
        None
    }
}
