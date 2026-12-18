// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The retained widget tree of one window: layout, painting into damaged
//! rectangles, event routing, keyboard focus, popups, tooltips, animations
//! and drag and drop inside the window.
//!
//! Widgets live in an arena and are addressed by [`WidgetId`]. While a
//! widget handles a call its box is taken out of the arena, so it can freely
//! reach the rest of the tree through [`Cx`] without aliasing itself.

use std::any::Any;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;

use orbit_i18n::tr;

use crate::event::{Event, ImeEvent, KeyEvent, Keysym, Modifiers, MouseButton, ScrollDelta};
use crate::geom::{Damage, IRect, Point, Rect, Size};
use crate::painter::{Painter, Resources};
use crate::speech::Speech;
use crate::text::FontSpec;
use crate::theme::Theme;
use crate::widget::{
    Action, ActionKind, Copied, CursorShape, DragPayload, FocusReason, PaintCx, Response, Widget,
    WidgetEvent, WidgetId,
};
use crate::widgets::tooltip::{DragLabel, Tooltip};

/// Two presses closer than this in time and space count as a double click.
const MULTI_CLICK_TIME: Duration = Duration::from_millis(400);
const MULTI_CLICK_DISTANCE: f32 = 4.0;
/// The pointer has to rest this long on a widget before its tooltip shows.
const TOOLTIP_DELAY: Duration = Duration::from_millis(600);
/// Tooltips open this far below the pointer, clear of the cursor image.
const TOOLTIP_OFFSET: f32 = 20.0;
/// The drag label floats this far right of and below the pointer.
const DRAG_LABEL_OFFSET: f32 = 12.0;
/// Guards against widgets that keep sending each other messages.
const DEFERRED_LIMIT: usize = 4096;
/// Size limit of native popups until the backend knows the output.
const DEFAULT_POPUP_LIMIT: Size = Size::new(4096.0, 4096.0);
/// Stand-in for "no bounds" when the compositor keeps popups on screen.
const UNBOUNDED: Rect = Rect::new(-1.0e6, -1.0e6, 2.0e6, 2.0e6);

/// Layout and state properties every widget has, independent of its type.
#[derive(Debug, Clone, PartialEq)]
pub struct Props {
    /// Share of the free space along the main axis of a flex container.
    pub flex: f32,
    pub min: Size,
    pub max: Size,
    /// Hidden widgets take no space, are not painted and get no input.
    pub hidden: bool,
    /// Disabled widgets and everything inside them get no input and paint
    /// greyed out.
    pub disabled: bool,
    pub tooltip: Option<String>,
}

impl Default for Props {
    fn default() -> Self {
        Self {
            flex: 0.0,
            min: Size::ZERO,
            max: Size::INFINITE,
            hidden: false,
            disabled: false,
            tooltip: None,
        }
    }
}

/// Where a popup opens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Placement {
    /// Below `anchor` with the left edges aligned (drop-down menus, combo
    /// boxes); above it when there is no room below.
    Below(Rect),
    /// Right of `anchor` with the top edges aligned (submenus); left of it
    /// when there is no room on the right.
    RightOf(Rect),
    /// Top-left corner at a point (context menus, tooltips), flipped at the
    /// window edges.
    At(Point),
    /// Centred in the window (message boxes).
    Center,
}

struct Node {
    widget: Option<Box<dyn Widget>>,
    parent: Option<WidgetId>,
    children: Vec<WidgetId>,
    rect: Rect,
    /// Children are clipped to this rectangle, set by the widget in layout.
    clip: Option<Rect>,
    props: Props,
    /// Last measurement: available size, result and layout generation.
    measured: Option<(Size, Size, u64)>,
}

struct Slot {
    generation: u32,
    node: Option<Node>,
}

struct Layer {
    root: WidgetId,
    owner: Option<WidgetId>,
    placement: Placement,
    /// Passive layers (tooltips) take no input and close by themselves.
    passive: bool,
    /// The popup the opening widget sits in; `None` for the window itself.
    parent: Option<WidgetId>,
    /// Content rectangle the compositor chose for a native popup.
    configured: Option<Rect>,
    /// Own frame of a native popup.
    surface: Option<PopupSurface>,
}

/// Frame and damage of a popup that is shown as a surface of its own.
struct PopupSurface {
    frame: Pixmap,
    damage: Damage,
    /// Device position of the frame's top-left pixel in window space.
    origin: (i32, i32),
    /// Transparent margin around the content for the drop shadow.
    margin: f32,
}

/// A popup as the backend needs it to create and place its surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopupInfo {
    pub id: WidgetId,
    /// Popup this one belongs to; `None` when it belongs to the window.
    pub parent: Option<WidgetId>,
    pub placement: Placement,
    /// Content rectangle in logical window coordinates.
    pub rect: Rect,
    /// Transparent margin around the content that holds the drop shadow;
    /// the surface covers `rect` grown by it.
    pub margin: f32,
    /// Takes no input (tooltips).
    pub passive: bool,
    /// The compositor has placed the popup.
    pub configured: bool,
}

impl PopupInfo {
    /// The whole surface including the shadow margin.
    pub fn surface_rect(&self) -> Rect {
        self.rect.inflate(self.margin)
    }
}

#[derive(Clone, Copy)]
struct Click {
    button: MouseButton,
    pos: Point,
    time: Instant,
    count: u32,
}

struct Drag {
    payload: DragPayload,
    /// The widget that started the drag; `None` for drags from elsewhere.
    source: Option<WidgetId>,
    pos: Point,
    target: Option<WidgetId>,
    /// The compositor runs the drag: no label inside the window.
    native: bool,
}

enum Deferred {
    Direct(WidgetId, WidgetEvent),
    /// Bubbles from the parent of the widget until a scroll area takes it.
    EnsureVisible(WidgetId),
}

pub(crate) struct Core {
    slots: Vec<Slot>,
    free: Vec<u32>,
    root: Option<WidgetId>,
    layers: Vec<Layer>,
    theme: Theme,
    res: Resources,
    zoom: f32,
    scale: f32,
    size: Size,
    damage: Damage,
    needs_layout: bool,
    layout_generation: u64,
    actions: Vec<Action>,
    deferred: VecDeque<Deferred>,
    graveyard: Vec<WidgetId>,
    focus: Option<WidgetId>,
    focus_visible: bool,
    hover: Option<WidgetId>,
    capture: Option<WidgetId>,
    pointer: Option<Point>,
    mods: Modifiers,
    window_active: bool,
    animating: Vec<WidgetId>,
    last_click: Option<Click>,
    drag: Option<Drag>,
    tooltip_pending: Option<(Instant, WidgetId)>,
    tooltip: Option<WidgetId>,
    clipboard: Option<String>,
    /// File list on the clipboard, in the format it was offered in.
    clipboard_files: Option<String>,
    /// Formats besides text of what a widget copied, until it is offered.
    clipboard_formats: Vec<(String, String)>,
    clipboard_dirty: bool,
    primary: Option<String>,
    primary_dirty: bool,
    cursor: CursorShape,
    now: Instant,
    /// Popups are separate surfaces (Wayland) instead of layers painted
    /// into the window frame.
    native_popups: bool,
    /// Area native popups have to stay inside, in window coordinates, when
    /// the kit places them itself; `None` leaves that to the compositor.
    popup_bounds: Option<Rect>,
    /// Largest size of a native popup (the output).
    popup_limit: Size,
    /// Drags are handed to the compositor.
    native_dnd: bool,
    /// A drag a widget started that the backend has not taken yet.
    drag_start: Option<DragPayload>,
    /// Blink phase of the text cursor, driven by the backend.
    caret_visible: bool,
}

/// Keys that move the focus or a cursor between items.
fn is_navigation(k: Keysym) -> bool {
    matches!(
        k,
        Keysym::UP
            | Keysym::DOWN
            | Keysym::LEFT
            | Keysym::RIGHT
            | Keysym::PAGE_UP
            | Keysym::PAGE_DOWN
            | Keysym::HOME
            | Keysym::END
    )
}

/// Device size of a logical surface size, rounded like the buffer size of
/// a fractionally scaled Wayland surface and like [`Rect::to_device`].
fn device_size(size: Size, scale: f32) -> (u32, u32) {
    let w = (size.w * scale).round().max(1.0) as u32;
    let h = (size.h * scale).round().max(1.0) as u32;
    (w, h)
}

/// The smallest logical step that is a whole number of device pixels at
/// `scale`, so native popups sized in such steps have crisp edges.
fn pixel_step(scale: f32) -> f32 {
    for step in 1..=8u8 {
        let d = f32::from(step) * scale;
        if (d - d.round()).abs() < 1.0e-3 {
            return f32::from(step);
        }
    }
    1.0
}

/// Round a logical length up to whole pixel steps.
fn snap_up(v: f32, step: f32) -> f32 {
    (v / step - 1.0e-3).ceil().max(1.0) * step
}

impl Core {
    fn new(theme: Theme, size: Size, scale: f32, now: Instant) -> Self {
        let (w, h) = device_size(size, scale);
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            root: None,
            layers: Vec::new(),
            theme,
            res: Resources::new(),
            zoom: 1.0,
            scale,
            size,
            damage: Damage::new(IRect::new(0, 0, w as i32, h as i32)),
            needs_layout: true,
            layout_generation: 0,
            actions: Vec::new(),
            deferred: VecDeque::new(),
            graveyard: Vec::new(),
            focus: None,
            focus_visible: false,
            hover: None,
            capture: None,
            pointer: None,
            mods: Modifiers::NONE,
            window_active: true,
            animating: Vec::new(),
            last_click: None,
            drag: None,
            tooltip_pending: None,
            tooltip: None,
            clipboard: None,
            clipboard_files: None,
            clipboard_formats: Vec::new(),
            clipboard_dirty: false,
            primary: None,
            primary_dirty: false,
            cursor: CursorShape::Default,
            now,
            native_popups: false,
            popup_bounds: None,
            popup_limit: DEFAULT_POPUP_LIMIT,
            native_dnd: false,
            drag_start: None,
            caret_visible: true,
        }
    }

    // --- arena ---------------------------------------------------------

    fn node(&self, id: WidgetId) -> Option<&Node> {
        let slot = self.slots.get(id.index as usize)?;
        if slot.generation != id.generation {
            return None;
        }
        slot.node.as_ref()
    }

    fn node_mut(&mut self, id: WidgetId) -> Option<&mut Node> {
        let slot = self.slots.get_mut(id.index as usize)?;
        if slot.generation != id.generation {
            return None;
        }
        slot.node.as_mut()
    }

    fn alloc(&mut self, widget: Box<dyn Widget>) -> WidgetId {
        let node = Node {
            widget: Some(widget),
            parent: None,
            children: Vec::new(),
            rect: Rect::ZERO,
            clip: None,
            props: Props::default(),
            measured: None,
        };
        while let Some(index) = self.free.pop() {
            if let Some(slot) = self.slots.get_mut(index as usize) {
                slot.node = Some(node);
                return WidgetId {
                    index,
                    generation: slot.generation,
                };
            }
        }
        let index = self.slots.len() as u32;
        self.slots.push(Slot {
            generation: 0,
            node: Some(node),
        });
        WidgetId {
            index,
            generation: 0,
        }
    }

    /// Free a widget and everything inside it.
    fn free_subtree(&mut self, id: WidgetId) {
        let Some(slot) = self.slots.get_mut(id.index as usize) else {
            return;
        };
        if slot.generation != id.generation {
            return;
        }
        let Some(node) = slot.node.take() else {
            return;
        };
        slot.generation = slot.generation.wrapping_add(1);
        self.free.push(id.index);
        if let Some(parent) = node.parent.and_then(|p| self.node_mut(p)) {
            parent.children.retain(|&c| c != id);
        }
        for child in node.children {
            self.free_subtree(child);
        }
        self.forget(id);
    }

    /// Drop every reference to a widget that is gone.
    fn forget(&mut self, id: WidgetId) {
        if self.focus == Some(id) {
            self.focus = None;
        }
        if self.hover == Some(id) {
            self.hover = None;
        }
        if self.capture == Some(id) {
            self.capture = None;
        }
        if self.root == Some(id) {
            self.root = None;
        }
        if self.tooltip == Some(id) {
            self.tooltip = None;
        }
        if self.tooltip_pending.is_some_and(|(_, w)| w == id) {
            self.tooltip_pending = None;
        }
        if self.drag.as_ref().is_some_and(|d| d.source == Some(id)) {
            self.drag = None;
        } else if let Some(drag) = &mut self.drag {
            if drag.target == Some(id) {
                drag.target = None;
            }
        }
        self.animating.retain(|&w| w != id);
        self.layers.retain(|l| l.root != id);
    }

    fn parent(&self, id: WidgetId) -> Option<WidgetId> {
        self.node(id).and_then(|n| n.parent)
    }

    fn is_inside(&self, id: WidgetId, ancestor: WidgetId) -> bool {
        let mut cur = Some(id);
        while let Some(c) = cur {
            if c == ancestor {
                return true;
            }
            cur = self.parent(c);
        }
        false
    }

    /// The topmost ancestor: the window root or a popup root.
    fn top(&self, id: WidgetId) -> WidgetId {
        let mut cur = id;
        while let Some(p) = self.parent(cur) {
            cur = p;
        }
        cur
    }

    fn is_disabled(&self, id: WidgetId) -> bool {
        let mut cur = Some(id);
        while let Some(c) = cur {
            match self.node(c) {
                Some(n) if n.props.disabled => return true,
                Some(n) => cur = n.parent,
                None => return true,
            }
        }
        false
    }

    /// Hidden itself or inside something hidden.
    fn is_hidden(&self, id: WidgetId) -> bool {
        let mut cur = Some(id);
        while let Some(c) = cur {
            match self.node(c) {
                Some(n) if n.props.hidden => return true,
                Some(n) => cur = n.parent,
                None => return true,
            }
        }
        false
    }

    /// Whether the widget is in the window tree or an open popup.
    fn is_attached(&self, id: WidgetId) -> bool {
        let top = self.top(id);
        self.root == Some(top) || self.layers.iter().any(|l| l.root == top)
    }

    /// Run `f` with the widget taken out of the arena.
    fn with_widget<R>(
        &mut self,
        id: WidgetId,
        f: impl FnOnce(&mut dyn Widget, &mut Cx<'_>) -> R,
    ) -> Option<R> {
        let mut widget = self.node_mut(id)?.widget.take()?;
        let result = {
            let mut cx = Cx { core: self, id };
            f(widget.as_mut(), &mut cx)
        };
        if let Some(node) = self.node_mut(id) {
            node.widget = Some(widget);
        }
        Some(result)
    }

    fn send(&mut self, id: WidgetId, event: WidgetEvent) -> Response {
        self.with_widget(id, |w, cx| w.event(cx, event))
            .unwrap_or(Response::Ignored)
    }

    /// Deliver an event to `start` and then its ancestors until one handles
    /// it. Disabled widgets are skipped.
    fn bubble(
        &mut self,
        start: WidgetId,
        make: impl Fn() -> WidgetEvent,
    ) -> Option<(WidgetId, Response)> {
        let mut cur = Some(start);
        while let Some(id) = cur {
            if !self.is_disabled(id) {
                let r = self.send(id, make());
                if r.handled() {
                    return Some((id, r));
                }
            }
            cur = self.parent(id);
        }
        None
    }

    // --- damage --------------------------------------------------------

    /// Damage `r` (logical window coordinates) in the window frame.
    fn damage_logical(&mut self, r: Rect) {
        if r.is_empty() {
            return;
        }
        self.damage.add(r.to_device_outer(self.scale));
    }

    /// Damage `r` on the surface that shows the tree below `top`: the frame
    /// of a native popup or the window frame.
    fn damage_on(&mut self, top: WidgetId, r: Rect) {
        if r.is_empty() {
            return;
        }
        let d = r.to_device_outer(self.scale);
        let surface = self
            .layers
            .iter_mut()
            .find(|l| l.root == top)
            .and_then(|l| l.surface.as_mut());
        match surface {
            Some(s) => s
                .damage
                .add(IRect::new(d.x - s.origin.0, d.y - s.origin.1, d.w, d.h)),
            None => self.damage.add(d),
        }
    }

    /// Damage `r`, clipped by the clip rectangles of the widget's ancestors.
    fn damage_in(&mut self, id: WidgetId, r: Rect) {
        let mut r = r;
        let mut top = id;
        let mut cur = self.parent(id);
        while let Some(p) = cur {
            let Some(n) = self.node(p) else {
                break;
            };
            top = p;
            if let Some(c) = n.clip {
                r = r.intersect(&c);
            }
            cur = n.parent;
        }
        self.damage_on(top, r);
    }

    fn damage_widget(&mut self, id: WidgetId) {
        if let Some(rect) = self.node(id).map(|n| n.rect) {
            let outset = self.theme.metrics.paint_outset();
            self.damage_in(id, rect.inflate(outset));
        }
    }

    fn damage_all(&mut self) {
        self.damage.add_all();
        for s in self.layers.iter_mut().filter_map(|l| l.surface.as_mut()) {
            s.damage.add_all();
        }
    }

    fn copy(&mut self, data: Copied) {
        self.clipboard_files = data.files().map(str::to_owned);
        self.clipboard = Some(data.text);
        self.clipboard_formats = data.formats;
        self.clipboard_dirty = true;
    }

    fn invalidate_layout(&mut self) {
        self.needs_layout = true;
        self.layout_generation += 1;
    }

    // --- layout --------------------------------------------------------

    fn measure(&mut self, id: WidgetId, avail: Size) -> Size {
        self.measure_node(id, avail, false)
    }

    /// The preferred size of a widget; hidden ones measure zero unless
    /// `even_hidden`. The cache holds the size as if shown, so it serves
    /// both cases.
    fn measure_node(&mut self, id: WidgetId, avail: Size, even_hidden: bool) -> Size {
        let generation = self.layout_generation;
        let Some(node) = self.node(id) else {
            return Size::ZERO;
        };
        if node.props.hidden && !even_hidden {
            return Size::ZERO;
        }
        if let Some((a, s, g)) = node.measured {
            if g == generation && a == avail {
                return s;
            }
        }
        let (min, max) = (node.props.min, node.props.max);
        // A widget held to a width wraps its text in it, also where the
        // container has all the room in the world.
        let room = Size::new(avail.w.min(max.w), avail.h.min(max.h));
        let size = self
            .with_widget(id, |w, cx| w.measure(cx, room))
            .unwrap_or(Size::ZERO)
            .clamp(min, max);
        if let Some(node) = self.node_mut(id) {
            node.measured = Some((avail, size, generation));
        }
        size
    }

    fn place(&mut self, id: WidgetId, rect: Rect) {
        let outset = self.theme.metrics.paint_outset();
        let Some(node) = self.node_mut(id) else {
            return;
        };
        let old = node.rect;
        if node.props.hidden {
            node.rect = Rect::new(rect.x, rect.y, 0.0, 0.0);
            if !old.is_empty() {
                self.damage_in(id, old.inflate(outset));
            }
            return;
        }
        node.rect = rect;
        if old != rect {
            self.damage_in(id, old.inflate(outset));
            self.damage_in(id, rect.inflate(outset));
        }
        self.with_widget(id, |w, cx| w.layout(cx, rect));
    }

    fn layout(&mut self) {
        if !self.needs_layout {
            return;
        }
        self.needs_layout = false;
        let window = Rect::from_size(self.size);
        if let Some(root) = self.root {
            self.place(root, window);
        }
        let layers: Vec<(WidgetId, Placement, Option<Rect>)> = self
            .layers
            .iter()
            .map(|l| (l.root, l.placement, l.configured))
            .collect();
        for (root, placement, configured) in layers {
            if !self.native_popups {
                let size = self.measure(root, self.size);
                let rect = place_popup(placement, size, window);
                self.place(root, rect);
                continue;
            }
            let step = pixel_step(self.scale);
            let size = self.measure(root, self.popup_limit);
            let size = Size::new(snap_up(size.w, step), snap_up(size.h, step));
            // A popup of another size is placed anew, so it stays at its
            // anchor: one above a bar shrinks down onto it.
            let rect = match (configured, placement) {
                (Some(c), _) if c.size() == size => c,
                (_, Placement::Center) => place_popup(placement, size, window),
                (_, _) => place_popup(placement, size, self.popup_bounds.unwrap_or(UNBOUNDED)),
            };
            self.fit_surface(root, rect, step);
            self.place(root, rect);
        }
    }

    /// Size and position the frame of a native popup for its content
    /// rectangle; a frame that changes is painted anew.
    fn fit_surface(&mut self, root: WidgetId, rect: Rect, step: f32) {
        let scale = self.scale;
        let margin = snap_up(self.theme.metrics.shadow, step);
        let outer = rect.inflate(margin);
        let d = outer.to_device(scale);
        let (w, h) = device_size(outer.size(), scale);
        let Some(layer) = self.layers.iter_mut().find(|l| l.root == root) else {
            return;
        };
        let bounds = IRect::new(0, 0, w as i32, h as i32);
        match &mut layer.surface {
            Some(s) if s.frame.width() == w && s.frame.height() == h => {
                if s.origin != (d.x, d.y) || s.margin != margin {
                    s.origin = (d.x, d.y);
                    s.margin = margin;
                    s.damage.add_all();
                }
            }
            surface => {
                if let Some(frame) = Pixmap::new(w, h) {
                    let mut damage = Damage::new(bounds);
                    damage.add_all();
                    *surface = Some(PopupSurface {
                        frame,
                        damage,
                        origin: (d.x, d.y),
                        margin,
                    });
                }
            }
        }
    }

    // --- focus ---------------------------------------------------------

    fn set_focus(&mut self, new: Option<WidgetId>, reason: FocusReason) {
        if new == self.focus {
            return;
        }
        if let Some(old) = self.focus {
            self.damage_widget(old);
            self.deferred
                .push_back(Deferred::Direct(old, WidgetEvent::FocusOut));
        }
        self.focus = new;
        if let Some(id) = new {
            self.damage_widget(id);
            self.deferred
                .push_back(Deferred::Direct(id, WidgetEvent::FocusIn(reason)));
            self.deferred.push_back(Deferred::EnsureVisible(id));
        }
    }

    fn focusable(&self, id: WidgetId) -> bool {
        self.node(id)
            .and_then(|n| n.widget.as_deref())
            .is_some_and(|w| w.focusable())
    }

    /// Visible, enabled, focusable widgets below `root` in tree order.
    fn focus_order(&self, root: WidgetId, out: &mut Vec<WidgetId>) {
        let Some(node) = self.node(root) else {
            return;
        };
        if node.props.hidden || node.props.disabled {
            return;
        }
        if node.widget.as_deref().is_some_and(|w| w.focusable()) {
            out.push(root);
        }
        for &child in &node.children {
            self.focus_order(child, out);
        }
    }

    fn traverse(&mut self, root: WidgetId, forward: bool) {
        let mut order = Vec::new();
        self.focus_order(root, &mut order);
        let n = order.len();
        if n == 0 {
            return;
        }
        let current = self.focus.and_then(|f| order.iter().position(|&x| x == f));
        let next = match current {
            Some(i) if forward => (i + 1) % n,
            Some(i) => (i + n - 1) % n,
            None if forward => 0,
            None => n - 1,
        };
        self.focus_visible = true;
        self.set_focus(order.get(next).copied(), FocusReason::Keyboard);
    }

    /// Widgets below `root` whose mnemonic is `c`, in tree order.
    fn find_mnemonic(&self, root: WidgetId, c: char) -> Option<WidgetId> {
        let node = self.node(root)?;
        if node.props.hidden || node.props.disabled {
            return None;
        }
        if node.widget.as_deref().is_some_and(|w| w.has_mnemonic(c)) {
            return Some(root);
        }
        node.children
            .iter()
            .find_map(|&child| self.find_mnemonic(child, c))
    }

    fn damage_mnemonics(&mut self, root: WidgetId) {
        let Some(node) = self.node(root) else {
            return;
        };
        if node.props.hidden {
            return;
        }
        let shows = node.widget.as_deref().is_some_and(|w| w.shows_mnemonics());
        let children = node.children.clone();
        if shows {
            self.damage_widget(root);
        }
        for child in children {
            self.damage_mnemonics(child);
        }
    }

    // --- popups --------------------------------------------------------

    /// Open a popup; `near` is the widget it belongs to, which decides the
    /// parent surface of a native popup.
    fn open_popup(
        &mut self,
        widget: Box<dyn Widget>,
        owner: Option<WidgetId>,
        near: Option<WidgetId>,
        placement: Placement,
        passive: bool,
    ) -> WidgetId {
        let parent = near
            .map(|n| self.top(n))
            .filter(|t| self.layers.iter().any(|l| l.root == *t));
        let id = self.alloc(widget);
        self.layers.push(Layer {
            root: id,
            owner,
            placement,
            passive,
            parent,
            configured: None,
            surface: None,
        });
        self.invalidate_layout();
        id
    }

    /// Close a popup and every popup opened after it (submenus).
    fn close_popup(&mut self, id: WidgetId) {
        let Some(index) = self.layers.iter().position(|l| l.root == id) else {
            return;
        };
        let closed: Vec<Layer> = self.layers.drain(index..).collect();
        let outset = self.theme.metrics.paint_outset();
        for layer in closed.iter().rev() {
            if layer.surface.is_none() {
                if let Some(rect) = self.node(layer.root).map(|n| n.rect) {
                    self.damage_logical(rect.inflate(outset));
                }
            }
            let inside =
                |s: Option<WidgetId>, core: &Core| s.is_some_and(|s| core.is_inside(s, layer.root));
            if inside(self.hover, self) {
                self.hover = None;
            }
            if inside(self.capture, self) {
                self.capture = None;
            }
            if inside(self.focus, self) {
                self.focus = None;
            }
            if self.tooltip == Some(layer.root) {
                self.tooltip = None;
            }
            self.graveyard.push(layer.root);
            if let Some(owner) = layer.owner {
                self.deferred.push_back(Deferred::Direct(
                    owner,
                    WidgetEvent::PopupClosed(layer.root),
                ));
            }
        }
    }

    fn close_menus(&mut self) {
        if let Some(first) = self.layers.iter().find(|l| !l.passive).map(|l| l.root) {
            self.close_popup(first);
        }
    }

    /// Close a popup on behalf of the user and tell the application if the
    /// popup is its own.
    fn dismiss_popup(&mut self, id: WidgetId) {
        let own = |l: &&Layer| !l.passive && l.owner.is_none();
        if let Some(i) = self.layers.iter().position(|l| l.root == id) {
            let closed: Vec<WidgetId> = self.layers[i..]
                .iter()
                .filter(own)
                .map(|l| l.root)
                .collect();
            self.close_popup(id);
            for source in closed {
                self.actions.push(Action {
                    source,
                    kind: ActionKind::PopupClosed,
                });
            }
        }
    }

    fn dismiss_menus(&mut self) {
        if let Some(first) = self.layers.iter().find(|l| !l.passive).map(|l| l.root) {
            self.dismiss_popup(first);
        }
    }

    fn close_tooltip(&mut self) {
        self.tooltip_pending = None;
        if let Some(t) = self.tooltip.take() {
            self.close_popup(t);
        }
    }

    fn top_menu(&self) -> Option<WidgetId> {
        self.layers
            .iter()
            .rev()
            .find(|l| !l.passive)
            .map(|l| l.root)
    }

    fn popup_owner(&self, id: WidgetId) -> Option<WidgetId> {
        let top = self.top(id);
        self.layers
            .iter()
            .find(|l| l.root == top)
            .and_then(|l| l.owner)
    }

    // --- hit testing ---------------------------------------------------

    fn hit_node(&self, id: WidgetId, pos: Point) -> Option<WidgetId> {
        let node = self.node(id)?;
        if node.props.hidden || !node.rect.contains(pos) {
            return None;
        }
        if node.clip.is_none_or(|c| c.contains(pos)) {
            for &child in node.children.iter().rev() {
                if let Some(hit) = self.hit_node(child, pos) {
                    return Some(hit);
                }
            }
        }
        Some(id)
    }

    fn hit(&self, pos: Point) -> Option<WidgetId> {
        for layer in self.layers.iter().rev() {
            if layer.passive {
                continue;
            }
            if let Some(hit) = self.hit_node(layer.root, pos) {
                return Some(hit);
            }
        }
        self.root.and_then(|r| self.hit_node(r, pos))
    }

    fn in_menu(&self, pos: Point) -> bool {
        self.layers
            .iter()
            .any(|l| !l.passive && self.node(l.root).is_some_and(|n| n.rect.contains(pos)))
    }

    // --- input ---------------------------------------------------------

    fn set_hover(&mut self, new: Option<WidgetId>) {
        if new == self.hover {
            return;
        }
        if let Some(old) = self.hover {
            if !self.is_disabled(old) {
                self.send(old, WidgetEvent::PointerLeave);
            }
        }
        self.hover = new;
        self.close_tooltip();
        if let Some(id) = new {
            if !self.is_disabled(id) {
                self.send(id, WidgetEvent::PointerEnter);
            }
            if self.tooltip_text(id).is_some() && self.drag.is_none() && self.capture.is_none() {
                self.tooltip_pending = Some((self.now + TOOLTIP_DELAY, id));
            }
        }
    }

    /// Tooltip of the widget or the nearest ancestor that has one.
    fn tooltip_text(&self, id: WidgetId) -> Option<String> {
        let mut cur = Some(id);
        while let Some(c) = cur {
            let node = self.node(c)?;
            if let Some(t) = &node.props.tooltip {
                return Some(t.clone());
            }
            cur = node.parent;
        }
        None
    }

    fn update_cursor(&mut self, target: Option<WidgetId>, pos: Point) {
        let shape = if self.drag.is_some() {
            if self.drag.as_ref().is_some_and(|d| d.target.is_some()) {
                CursorShape::Grabbing
            } else {
                CursorShape::NotAllowed
            }
        } else {
            target
                .filter(|&t| !self.is_disabled(t))
                .and_then(|t| self.node(t))
                .and_then(|n| n.widget.as_deref())
                .map_or(CursorShape::Default, |w| w.cursor(pos))
        };
        self.cursor = shape;
    }

    fn pointer_move(&mut self, pos: Point) {
        self.pointer = Some(pos);
        if self.native_drag() {
            // Only the compositor's drag events move a native drag.
            return;
        }
        if self.drag.is_some() {
            self.drag_move(pos);
            return;
        }
        let hit = self.hit(pos);
        let hover = match self.capture {
            Some(c) => self
                .node(c)
                .is_some_and(|n| n.rect.contains(pos))
                .then_some(c),
            None => hit,
        };
        self.set_hover(hover);
        let target = self.capture.or(hit);
        if let Some(t) = target {
            if !self.is_disabled(t) {
                self.send(t, WidgetEvent::PointerMove(pos));
            }
        }
        if self.drag.is_none() {
            self.update_cursor(target, pos);
        }
    }

    fn pointer_leave(&mut self) {
        self.pointer = None;
        if self.capture.is_none() {
            self.set_hover(None);
        }
        self.close_tooltip();
        self.cursor = CursorShape::Default;
    }

    fn press(&mut self, pos: Point, button: MouseButton) {
        self.pointer = Some(pos);
        if self.native_drag() {
            // The compositor ended the drag without telling the source.
            self.drag_end();
        }
        self.close_tooltip();
        self.focus_visible = false;
        if self.top_menu().is_some() && !self.in_menu(pos) {
            // A click outside closes the menus and is used up by that, so
            // it does not also trigger whatever lies below.
            self.dismiss_menus();
            return;
        }
        let limit = match self.theme.double_click {
            Duration::ZERO => MULTI_CLICK_TIME,
            wanted => wanted,
        };
        let clicks = match self.last_click {
            Some(c)
                if c.button == button
                    && self.now.saturating_duration_since(c.time) <= limit
                    && (c.pos.x - pos.x).abs() <= MULTI_CLICK_DISTANCE
                    && (c.pos.y - pos.y).abs() <= MULTI_CLICK_DISTANCE =>
            {
                c.count + 1
            }
            _ => 1,
        };
        self.last_click = Some(Click {
            button,
            pos,
            time: self.now,
            count: clicks,
        });
        let Some(hit) = self.hit(pos) else {
            return;
        };
        if self.is_disabled(hit) {
            return;
        }
        let mut cur = Some(hit);
        while let Some(c) = cur {
            if self.focusable(c) {
                self.set_focus(Some(c), FocusReason::Pointer);
                break;
            }
            cur = self.parent(c);
        }
        let mods = self.mods;
        let result = self.bubble(hit, || WidgetEvent::Press {
            pos,
            button,
            clicks,
            mods,
        });
        if let Some((id, Response::Capture)) = result {
            self.capture = Some(id);
        }
    }

    fn release(&mut self, pos: Point, button: MouseButton) {
        self.pointer = Some(pos);
        if self.drag.is_some() && button == MouseButton::Left {
            self.drop_drag(pos);
        }
        if let Some(c) = self.capture.take() {
            let inside = self.node(c).is_some_and(|n| n.rect.contains(pos));
            self.send(
                c,
                WidgetEvent::Release {
                    pos,
                    button,
                    inside,
                },
            );
            let hit = self.hit(pos);
            self.set_hover(hit);
            self.update_cursor(hit, pos);
        } else if let Some(hit) = self.hit(pos) {
            self.bubble(hit, || WidgetEvent::Release {
                pos,
                button,
                inside: true,
            });
        }
    }

    fn scroll(&mut self, pos: Point, delta: ScrollDelta) {
        self.close_tooltip();
        if let Some(hit) = self.hit(pos) {
            self.bubble(hit, || WidgetEvent::Scroll { pos, delta });
        }
    }

    fn key(&mut self, key: KeyEvent) {
        self.close_tooltip();
        if !key.pressed {
            if let Some(f) = self.focus {
                self.send(f, WidgetEvent::Key(key));
            }
            return;
        }
        if key.keysym == Keysym::ESCAPE && self.drag.is_some() && !self.native_drag() {
            self.cancel_drag();
            return;
        }
        if let Some(f) = self.focus.filter(|id| {
            self.node(*id)
                .and_then(|n| n.widget.as_deref())
                .is_some_and(|w| w.capturing_shortcut())
        }) {
            self.send(f, WidgetEvent::Key(key));
            return;
        }
        if key.mods.alt && !key.mods.ctrl {
            if let Some(c) = key.keysym.letter() {
                let scope = self.top_menu().or(self.root);
                if let Some(target) = scope.and_then(|s| self.find_mnemonic(s, c)) {
                    self.focus_visible = true;
                    self.send(target, WidgetEvent::Mnemonic(c));
                    return;
                }
            }
        }
        if let Some(menu) = self.top_menu() {
            // Menus own the keyboard while they are open.
            // A field in a popup gets them first.
            let field = self
                .focus
                .filter(|f| *f != menu && self.is_inside(*f, menu));
            let handled = match field {
                Some(f) => self.bubble(f, || WidgetEvent::Key(key.clone())).is_some(),
                None => self.send(menu, WidgetEvent::Key(key.clone())).handled(),
            };
            if !handled && key.keysym == Keysym::ESCAPE {
                self.dismiss_popup(menu);
            } else if !handled && field.is_some() {
                self.traverse_on_tab(&key, menu);
            }
            return;
        }
        if is_navigation(key.keysym) && !self.focus_visible {
            // Moving around with the keyboard reveals where the focus is,
            // like the keyboard cues of the time.
            self.focus_visible = true;
            if let Some(f) = self.focus {
                self.damage_widget(f);
            }
        }
        let target = self.focus.or(self.root);
        if let Some(t) = target {
            if self.bubble(t, || WidgetEvent::Key(key.clone())).is_some() {
                return;
            }
        }
        if let Some(root) = self.root {
            self.traverse_on_tab(&key, root);
        }
    }

    /// Tab moves the focus among the widgets below `root`.
    fn traverse_on_tab(&mut self, key: &KeyEvent, root: WidgetId) {
        let tab = key.keysym == Keysym::TAB || key.keysym == Keysym::ISO_LEFT_TAB;
        if tab && !key.mods.ctrl && !key.mods.alt {
            let forward = !(key.mods.shift || key.keysym == Keysym::ISO_LEFT_TAB);
            self.traverse(root, forward);
        }
    }

    fn set_mods(&mut self, mods: Modifiers) {
        let alt_changed = mods.alt != self.mods.alt;
        self.mods = mods;
        if alt_changed {
            if let Some(root) = self.root {
                self.damage_mnemonics(root);
            }
            let tops: Vec<WidgetId> = self.layers.iter().map(|l| l.root).collect();
            for t in tops {
                self.damage_mnemonics(t);
            }
        }
    }

    fn ime(&mut self, ime: ImeEvent) {
        if let Some(f) = self.focus {
            self.send(f, WidgetEvent::Ime(ime));
        }
    }

    // --- drag and drop -------------------------------------------------

    fn drag_label_rect(&mut self) -> Option<Rect> {
        let drag = self.drag.as_ref().filter(|d| !d.native)?;
        let label = DragLabel::new(&drag.payload);
        let size = label.size(&mut self.res.text, &self.theme);
        Some(Rect::new(
            drag.pos.x + DRAG_LABEL_OFFSET,
            drag.pos.y + DRAG_LABEL_OFFSET,
            size.w,
            size.h,
        ))
    }

    fn damage_drag_label(&mut self) {
        if let Some(r) = self.drag_label_rect() {
            let outset = self.theme.metrics.paint_outset();
            self.damage_logical(r.inflate(outset));
        }
    }

    fn start_drag(&mut self, source: WidgetId, payload: DragPayload) {
        let pos = self.pointer.unwrap_or_default();
        self.close_tooltip();
        let native = self.native_dnd;
        if native {
            // The compositor reports the drag back once it runs it.
            self.drag_start = Some(payload.clone());
        }
        self.drag = Some(Drag {
            payload,
            source: Some(source),
            pos,
            target: None,
            native,
        });
        if !native {
            self.drag_move(pos);
        }
    }

    fn native_drag(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.native)
    }

    /// A compositor drag entered; drags of this window keep their payload.
    fn external_drag_enter(&mut self, pos: Point, payload: DragPayload) {
        self.close_tooltip();
        if self.drag.as_ref().is_none_or(|d| d.source.is_none()) {
            self.drag = Some(Drag {
                payload,
                source: None,
                pos,
                target: None,
                native: true,
            });
        }
        self.drag_move(pos);
    }

    fn external_drag_leave(&mut self) {
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        let target = drag.target.take();
        if drag.source.is_none() {
            self.drag = None;
        }
        if let Some(t) = target {
            self.send(t, WidgetEvent::DragLeave);
        }
        self.cursor = CursorShape::Default;
    }

    fn external_drop(&mut self, pos: Point, payload: DragPayload) {
        if self.drag.is_none() {
            return;
        }
        self.drag_move(pos);
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        let target = drag.target.take();
        if drag.source.is_none() {
            self.drag = None;
        }
        if let Some(t) = target {
            self.send(t, WidgetEvent::Drop { payload, pos });
        }
        self.cursor = CursorShape::Default;
    }

    /// The compositor drag this window started is over: the widget that
    /// started it still holds the pointer and gets its release.
    fn drag_end(&mut self) {
        self.drag_start = None;
        let Some(drag) = self.drag.take() else {
            return;
        };
        if let Some(t) = drag.target {
            self.send(t, WidgetEvent::DragLeave);
        }
        if let Some(c) = self.capture.take() {
            let pos = self.pointer.unwrap_or(drag.pos);
            self.send(
                c,
                WidgetEvent::Release {
                    pos,
                    button: MouseButton::Left,
                    inside: false,
                },
            );
        }
        // The pointer was away during the drag; hover what is below it now.
        let hit = self.pointer.and_then(|p| self.hit(p));
        self.set_hover(hit);
        self.cursor = CursorShape::Default;
    }

    /// The widget under `pos` or its nearest ancestor that takes the drop.
    fn drop_target(&self, pos: Point, payload: &DragPayload) -> Option<WidgetId> {
        let mut cur = self.hit(pos);
        while let Some(c) = cur {
            if !self.is_disabled(c)
                && self
                    .node(c)
                    .and_then(|n| n.widget.as_deref())
                    .is_some_and(|w| w.accepts_drop(payload))
            {
                return Some(c);
            }
            cur = self.parent(c);
        }
        None
    }

    fn drag_move(&mut self, pos: Point) {
        self.damage_drag_label();
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        drag.pos = pos;
        let payload = drag.payload.clone();
        let old = drag.target;
        let new = self.drop_target(pos, &payload);
        if new != old {
            if let Some(o) = old {
                self.send(o, WidgetEvent::DragLeave);
            }
            if let Some(n) = new {
                self.send(n, WidgetEvent::DragEnter(payload));
            }
            if let Some(d) = self.drag.as_mut() {
                d.target = new;
            }
        }
        if let Some(n) = new {
            self.send(n, WidgetEvent::DragMove(pos));
        }
        self.update_cursor(None, pos);
        self.damage_drag_label();
    }

    fn drop_drag(&mut self, pos: Point) {
        self.damage_drag_label();
        let Some(drag) = self.drag.take() else {
            return;
        };
        if let Some(target) = drag.target {
            self.send(
                target,
                WidgetEvent::Drop {
                    payload: drag.payload,
                    pos,
                },
            );
        }
        self.cursor = CursorShape::Default;
    }

    fn cancel_drag(&mut self) {
        self.damage_drag_label();
        if let Some(drag) = self.drag.take() {
            if let Some(t) = drag.target {
                self.send(t, WidgetEvent::DragLeave);
            }
        }
        self.cursor = CursorShape::Default;
    }

    // --- housekeeping --------------------------------------------------

    /// Deliver queued events, settle the layout and free closed popups.
    fn flush(&mut self) {
        let mut budget = DEFERRED_LIMIT;
        while let Some(item) = self.deferred.pop_front() {
            if budget == 0 {
                self.deferred.clear();
                break;
            }
            budget -= 1;
            match item {
                Deferred::Direct(id, event) => {
                    self.send(id, event);
                }
                Deferred::EnsureVisible(id) => {
                    self.layout();
                    let Some(rect) = self.node(id).map(|n| n.rect) else {
                        continue;
                    };
                    let outset = self.theme.metrics.focus_outset();
                    let rect = rect.inflate(outset);
                    if let Some(parent) = self.parent(id) {
                        self.bubble(parent, || WidgetEvent::EnsureVisible(rect));
                    }
                }
            }
        }
        let dead = std::mem::take(&mut self.graveyard);
        for id in dead {
            self.free_subtree(id);
        }
        if let Some(f) = self.focus {
            if !self.is_attached(f) || self.is_hidden(f) || self.is_disabled(f) {
                self.focus = None;
            }
        }
        self.layout();
    }

    fn open_tooltip(&mut self, owner: WidgetId) {
        let Some(text) = self.tooltip_text(owner) else {
            return;
        };
        let pos = self.pointer.unwrap_or_default();
        let at = Point::new(pos.x, pos.y + TOOLTIP_OFFSET);
        let id = self.open_popup(
            Box::new(Tooltip::new(text)),
            None,
            Some(owner),
            Placement::At(at),
            true,
        );
        self.tooltip = Some(id);
    }
}

/// Rectangle of a popup of `size` for a placement inside `window`.
fn place_popup(placement: Placement, size: Size, window: Rect) -> Rect {
    let w = size.w.min(window.w);
    let h = size.h.min(window.h);
    let (mut x, mut y) = match placement {
        Placement::Below(a) => {
            let below = a.bottom();
            let y = if below + h > window.bottom() && a.y - h >= window.y {
                a.y - h
            } else {
                below
            };
            (a.x, y)
        }
        Placement::RightOf(a) => {
            let x = if a.right() + w > window.right() && a.x - w >= window.x {
                a.x - w
            } else {
                a.right()
            };
            (x, a.y)
        }
        Placement::At(p) => {
            let x = if p.x + w > window.right() && p.x - w >= window.x {
                p.x - w
            } else {
                p.x
            };
            let y = if p.y + h > window.bottom() && p.y - h >= window.y {
                p.y - h
            } else {
                p.y
            };
            (x, y)
        }
        Placement::Center => (
            window.x + ((window.w - w) / 2.0).round(),
            window.y + ((window.h - h) / 2.0).round(),
        ),
    };
    x = x.min(window.right() - w).max(window.x);
    y = y.min(window.bottom() - h).max(window.y);
    Rect::new(x.round(), y.round(), w, h)
}

/// What a widget can do with the window while it handles a call.
pub struct Cx<'a> {
    core: &'a mut Core,
    id: WidgetId,
}

impl Cx<'_> {
    pub fn id(&self) -> WidgetId {
        self.id
    }

    pub fn parent(&self) -> Option<WidgetId> {
        self.core.parent(self.id)
    }

    /// Current rectangle of this widget in window coordinates.
    pub fn rect(&self) -> Rect {
        self.core.node(self.id).map_or(Rect::ZERO, |n| n.rect)
    }

    pub fn theme(&self) -> &Theme {
        &self.core.theme
    }

    pub fn scale(&self) -> f32 {
        self.core.scale
    }

    pub fn now(&self) -> Instant {
        self.core.now
    }

    pub fn mods(&self) -> Modifiers {
        self.core.mods
    }

    pub fn pointer(&self) -> Option<Point> {
        self.core.pointer
    }

    /// Size of the window.
    pub fn window_size(&self) -> Size {
        self.core.size
    }

    pub fn resources(&mut self) -> &mut Resources {
        &mut self.core.res
    }

    pub fn text_width(&mut self, text: &str, font: FontSpec) -> f32 {
        self.core.res.text.measure(text, font)
    }

    // --- children ------------------------------------------------------

    pub fn children(&self) -> Vec<WidgetId> {
        self.core
            .node(self.id)
            .map(|n| n.children.clone())
            .unwrap_or_default()
    }

    pub fn props(&self, id: WidgetId) -> Props {
        self.core
            .node(id)
            .map(|n| n.props.clone())
            .unwrap_or_default()
    }

    /// Preferred size of a child; hidden children measure zero.
    pub fn measure(&mut self, child: WidgetId, avail: Size) -> Size {
        self.core.measure(child, avail)
    }

    /// Preferred size of a child as if it were shown, for containers that
    /// keep room for hidden children (tab pages).
    pub fn measure_hidden(&mut self, child: WidgetId, avail: Size) -> Size {
        self.core.measure_node(child, avail, true)
    }

    /// Give a child its rectangle and let it lay out its own children.
    pub fn place(&mut self, child: WidgetId, rect: Rect) {
        self.core.place(child, rect);
    }

    pub fn child_rect(&self, child: WidgetId) -> Rect {
        self.core.node(child).map_or(Rect::ZERO, |n| n.rect)
    }

    /// Clip the children of this widget to `clip` (scroll viewports).
    pub fn set_clip(&mut self, clip: Option<Rect>) {
        if let Some(node) = self.core.node_mut(self.id) {
            node.clip = clip;
        }
    }

    /// Show or hide a child (pages of a tab view).
    /// Whether a child takes no place right now.
    pub fn is_hidden(&self, child: WidgetId) -> bool {
        self.core.node(child).is_none_or(|n| n.props.hidden)
    }

    pub fn set_hidden(&mut self, child: WidgetId, hidden: bool) {
        let changed = self.core.node_mut(child).is_some_and(|n| {
            let changed = n.props.hidden != hidden;
            n.props.hidden = hidden;
            changed
        });
        if changed {
            self.core.damage_widget(child);
            self.core.invalidate_layout();
        }
    }

    /// The tooltip of this widget, for widgets whose parts say different
    /// things. It shows anew after the usual rest.
    pub fn set_tooltip(&mut self, text: Option<String>) {
        let id = self.id;
        let Some(node) = self.core.node_mut(id) else {
            return;
        };
        if node.props.tooltip == text {
            return;
        }
        let some = text.is_some();
        node.props.tooltip = text;
        if self.core.hover == Some(id) {
            self.core.close_tooltip();
            if some && self.core.drag.is_none() && self.core.capture.is_none() {
                self.core.tooltip_pending = Some((self.core.now + TOOLTIP_DELAY, id));
            }
        }
    }

    pub fn is_disabled(&self) -> bool {
        self.core.is_disabled(self.id)
    }

    // --- repaint, layout, actions ---------------------------------------

    /// Repaint this widget, including its focus ring.
    pub fn request_paint(&mut self) {
        self.core.damage_widget(self.id);
    }

    /// Repaint part of this widget (window coordinates).
    pub fn request_paint_rect(&mut self, r: Rect) {
        self.core.damage_in(self.id, r);
    }

    /// The size of this widget may have changed.
    pub fn request_layout(&mut self) {
        self.core.damage_widget(self.id);
        self.core.invalidate_layout();
    }

    /// Report something to the application.
    pub fn emit(&mut self, kind: ActionKind) {
        let source = self.id;
        self.core.actions.push(Action { source, kind });
    }

    /// Report something on behalf of another widget; popups report for the
    /// widget that opened them.
    pub fn emit_for(&mut self, source: WidgetId, kind: ActionKind) {
        self.core.actions.push(Action { source, kind });
    }

    /// Call [`Widget::animate`] on every frame until it returns `false`.
    pub fn animate(&mut self) {
        if !self.core.animating.contains(&self.id) {
            self.core.animating.push(self.id);
        }
    }

    // --- focus ---------------------------------------------------------

    pub fn has_focus(&self) -> bool {
        self.core.focus == Some(self.id)
    }

    pub fn is_focused(&self, id: WidgetId) -> bool {
        self.core.focus == Some(id)
    }

    pub fn window_active(&self) -> bool {
        self.core.window_active
    }

    pub fn request_focus(&mut self) {
        self.core.set_focus(Some(self.id), FocusReason::Program);
    }

    /// Move the focus to another widget (labels forward to their buddy).
    pub fn focus(&mut self, id: WidgetId, reason: FocusReason) {
        if reason == FocusReason::Keyboard {
            self.core.focus_visible = true;
        }
        self.core.set_focus(Some(id), reason);
    }

    // --- popups and messages --------------------------------------------

    /// Open a popup owned by this widget; the owner gets
    /// [`WidgetEvent::PopupClosed`] when it closes.
    pub fn open_popup(&mut self, widget: Box<dyn Widget>, placement: Placement) -> WidgetId {
        let owner = Some(self.id);
        self.core.open_popup(widget, owner, owner, placement, false)
    }

    /// Close a popup and all popups opened after it.
    pub fn close_popup(&mut self, popup: WidgetId) {
        self.core.close_popup(popup);
    }

    /// Close every open menu or popup.
    pub fn close_popups(&mut self) {
        self.core.close_menus();
    }

    pub fn popup_open(&self, popup: WidgetId) -> bool {
        self.core.layers.iter().any(|l| l.root == popup)
    }

    /// The widget that opened the popup this widget is in.
    pub fn popup_owner(&self) -> Option<WidgetId> {
        self.core.popup_owner(self.id)
    }

    /// Queue a message for another widget, delivered after this call.
    pub fn send(&mut self, target: WidgetId, message: Box<dyn Any>) {
        self.core
            .deferred
            .push_back(Deferred::Direct(target, WidgetEvent::Message(message)));
    }

    /// Activate another widget as if it was clicked (default buttons).
    pub fn activate(&mut self, target: WidgetId) {
        self.core
            .deferred
            .push_back(Deferred::Direct(target, WidgetEvent::Activate));
    }

    // --- clipboard and drag and drop -------------------------------------

    pub fn set_clipboard(&mut self, text: String) {
        self.core.copy(Copied::text(text));
    }

    /// Copy something that also exists in other formats than text, such as
    /// files.
    pub fn set_clipboard_data(&mut self, data: Copied) {
        self.core.copy(data);
    }

    pub fn clipboard(&self) -> Option<String> {
        self.core.clipboard.clone()
    }

    /// The file list on the clipboard, see [`App::clipboard_files`].
    pub fn clipboard_files(&self) -> Option<String> {
        self.core.clipboard_files.clone()
    }

    /// Offer selected text as the primary selection.
    pub fn set_primary(&mut self, text: String) {
        if self.core.primary.as_deref() != Some(text.as_str()) {
            self.core.primary = Some(text);
            self.core.primary_dirty = true;
        }
    }

    /// The primary selection, for middle-click paste.
    pub fn primary(&self) -> Option<String> {
        self.core.primary.clone()
    }

    /// Start dragging `payload`; the pointer is captured by this widget.
    pub fn start_drag(&mut self, payload: DragPayload) {
        let id = self.id;
        self.core.start_drag(id, payload);
    }

    pub fn dragging(&self) -> bool {
        self.core.drag.is_some()
    }
}

/// Everything the painting pass needs besides the widgets.
#[derive(Clone, Copy)]
struct PaintState {
    focus: Option<WidgetId>,
    hover: Option<WidgetId>,
    window_active: bool,
    focus_visible: bool,
    mnemonics: bool,
    caret_visible: bool,
    now: Instant,
    outset: f32,
}

impl Core {
    fn paint_state(&self) -> PaintState {
        PaintState {
            focus: self.focus,
            hover: self.hover,
            window_active: self.window_active,
            focus_visible: self.focus_visible,
            mnemonics: self.mods.alt,
            caret_visible: self.caret_visible,
            now: self.now,
            outset: self.theme.metrics.paint_outset(),
        }
    }
}

fn slot_node(slots: &mut [Slot], id: WidgetId) -> Option<&mut Node> {
    let slot = slots.get_mut(id.index as usize)?;
    if slot.generation != id.generation {
        return None;
    }
    slot.node.as_mut()
}

fn paint_node(
    slots: &mut [Slot],
    st: &PaintState,
    p: &mut Painter<'_>,
    id: WidgetId,
    disabled: bool,
) {
    let Some(node) = slot_node(slots, id) else {
        return;
    };
    if node.props.hidden || !p.visible(node.rect.inflate(st.outset)) {
        return;
    }
    let Some(mut widget) = node.widget.take() else {
        return;
    };
    let children = std::mem::take(&mut node.children);
    let clip = node.clip;
    let disabled = disabled || node.props.disabled;
    let focused = st.focus == Some(id) && st.window_active;
    let cx = PaintCx {
        id,
        rect: node.rect,
        hovered: st.hover == Some(id),
        focused,
        focus_visible: focused && st.focus_visible,
        disabled,
        mnemonics: st.mnemonics,
        window_active: st.window_active,
        caret_visible: st.caret_visible,
        now: st.now,
    };
    widget.paint(p, &cx);
    let visible = clip.is_none_or(|c| p.visible(c));
    if visible {
        if let Some(c) = clip {
            p.push_clip(c);
        }
        for &child in &children {
            paint_node(slots, st, p, child, disabled);
        }
        if clip.is_some() {
            p.pop_clip();
        }
    }
    widget.paint_over(p, &cx);
    if let Some(node) = slot_node(slots, id) {
        node.widget = Some(widget);
        node.children = children;
    }
}

/// One window worth of widgets and the frame they paint into.
pub struct App {
    core: Core,
    frame: Pixmap,
    /// Who was read aloud last and what it said.
    read: Option<(WidgetId, Speech)>,
    words: Option<String>,
}

impl App {
    /// An empty window of `size` logical pixels at `scale`.
    pub fn new(theme: Theme, size: Size, scale: f32) -> Option<App> {
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let (w, h) = device_size(size, scale);
        let frame = Pixmap::new(w, h)?;
        let mut core = Core::new(theme, size, scale, Instant::now());
        core.damage_all();
        Some(App {
            core,
            frame,
            read: None,
            words: None,
        })
    }

    // --- tree ----------------------------------------------------------

    /// Add a widget that is not yet part of the tree.
    pub fn add(&mut self, widget: impl Widget) -> WidgetId {
        self.core.alloc(Box::new(widget))
    }

    /// Add a widget as the last child of `parent`.
    pub fn add_child(&mut self, parent: WidgetId, widget: impl Widget) -> WidgetId {
        let id = self.add(widget);
        self.append(parent, id);
        id
    }

    /// Add an already boxed widget, for trees built from tables.
    pub fn add_boxed(&mut self, widget: Box<dyn Widget>) -> WidgetId {
        self.core.alloc(widget)
    }

    /// [`App::add_child`] for an already boxed widget.
    pub fn add_boxed_child(&mut self, parent: WidgetId, widget: Box<dyn Widget>) -> WidgetId {
        let id = self.add_boxed(widget);
        self.append(parent, id);
        id
    }

    /// Move `child` to the end of `parent`'s children.
    pub fn append(&mut self, parent: WidgetId, child: WidgetId) {
        if self.core.node(parent).is_none() || self.core.is_inside(parent, child) {
            return;
        }
        if let Some(old) = self.core.parent(child) {
            if let Some(n) = self.core.node_mut(old) {
                n.children.retain(|&c| c != child);
            }
        }
        let Some(node) = self.core.node_mut(child) else {
            return;
        };
        node.parent = Some(parent);
        if let Some(p) = self.core.node_mut(parent) {
            p.children.push(child);
        }
        self.core.damage_widget(parent);
        self.core.invalidate_layout();
    }

    pub fn set_root(&mut self, root: WidgetId) {
        self.core.root = Some(root);
        self.core.invalidate_layout();
        self.core.damage_all();
    }

    pub fn root(&self) -> Option<WidgetId> {
        self.core.root
    }

    /// Remove a widget and everything inside it.
    pub fn remove(&mut self, id: WidgetId) {
        self.core.damage_widget(id);
        if let Some(parent) = self.core.parent(id) {
            self.core.damage_widget(parent);
        }
        self.core.close_popup(id);
        self.core.free_subtree(id);
        self.core.invalidate_layout();
        self.core.flush();
    }

    pub fn children(&self, id: WidgetId) -> &[WidgetId] {
        self.core.node(id).map_or(&[], |n| n.children.as_slice())
    }

    pub fn parent(&self, id: WidgetId) -> Option<WidgetId> {
        self.core.parent(id)
    }

    pub fn contains(&self, id: WidgetId) -> bool {
        self.core.node(id).is_some()
    }

    pub fn props(&self, id: WidgetId) -> Option<&Props> {
        self.core.node(id).map(|n| &n.props)
    }

    /// Change the properties of a widget; layout and paint follow.
    pub fn update_props(&mut self, id: WidgetId, f: impl FnOnce(&mut Props)) {
        let Some(node) = self.core.node_mut(id) else {
            return;
        };
        let before = node.props.clone();
        f(&mut node.props);
        if node.props == before {
            return;
        }
        let parent = node.parent;
        self.core.damage_widget(id);
        if let Some(p) = parent {
            self.core.damage_widget(p);
        }
        self.core.invalidate_layout();
        self.core.flush();
    }

    /// Builder style shortcut for [`App::update_props`].
    pub fn with_props(&mut self, id: WidgetId, f: impl FnOnce(&mut Props)) -> WidgetId {
        self.update_props(id, f);
        id
    }

    pub fn rect(&self, id: WidgetId) -> Option<Rect> {
        self.core.node(id).map(|n| n.rect)
    }

    /// A widget of a known type.
    pub fn widget<T: Widget>(&self, id: WidgetId) -> Option<&T> {
        let w: &dyn Any = self.core.node(id)?.widget.as_deref()?;
        w.downcast_ref::<T>()
    }

    /// Change a widget of a known type; it can request paint or layout
    /// through the context.
    pub fn with_widget<T: Widget, R>(
        &mut self,
        id: WidgetId,
        f: impl FnOnce(&mut T, &mut Cx<'_>) -> R,
    ) -> Option<R> {
        let result = self
            .core
            .with_widget(id, |w, cx| {
                let any: &mut dyn Any = w;
                any.downcast_mut::<T>().map(|t| f(t, cx))
            })
            .flatten();
        self.core.flush();
        result
    }

    /// Open a popup owned by the application (context menus).
    pub fn open_popup(&mut self, widget: impl Widget, placement: Placement) -> WidgetId {
        let id = self
            .core
            .open_popup(Box::new(widget), None, None, placement, false);
        self.core.flush();
        id
    }

    /// Open an application popup that belongs to the popup `near` sits in,
    /// so a native popup gets the right parent surface.
    pub fn open_popup_near(
        &mut self,
        widget: impl Widget,
        near: WidgetId,
        placement: Placement,
    ) -> WidgetId {
        let id = self
            .core
            .open_popup(Box::new(widget), None, Some(near), placement, false);
        self.core.flush();
        id
    }

    /// Close one popup and every popup opened after it.
    pub fn close_popup(&mut self, id: WidgetId) {
        self.core.close_popup(id);
        self.core.flush();
    }

    /// Like [`App::close_popup`] when the compositor or the user took the
    /// popup away: the application gets [`ActionKind::PopupClosed`].
    pub fn dismiss_popup(&mut self, id: WidgetId) {
        self.core.dismiss_popup(id);
        self.core.flush();
    }

    // --- native popups -------------------------------------------------

    /// Show popups as surfaces of their own instead of painting them into
    /// the window frame. Open popups close.
    pub fn set_native_popups(&mut self, native: bool) {
        if native == self.core.native_popups {
            return;
        }
        if let Some(first) = self.core.layers.first().map(|l| l.root) {
            self.core.close_popup(first);
        }
        self.core.native_popups = native;
        self.core.flush();
    }

    pub fn native_popups(&self) -> bool {
        self.core.native_popups
    }

    /// Area in window coordinates native popups must stay inside when the
    /// compositor does not keep them on screen (popups of layer surfaces).
    pub fn set_popup_bounds(&mut self, bounds: Option<Rect>) {
        if bounds != self.core.popup_bounds {
            self.core.popup_bounds = bounds;
            self.core.needs_layout = true;
        }
    }

    /// Largest size of a native popup, normally the output size.
    pub fn set_popup_limit(&mut self, limit: Size) {
        let limit = Size::new(limit.w.max(1.0), limit.h.max(1.0));
        if limit != self.core.popup_limit {
            self.core.popup_limit = limit;
            self.core.invalidate_layout();
        }
    }

    /// Open popups from bottom to top, laid out.
    pub fn popups(&mut self) -> Vec<PopupInfo> {
        self.core.layout();
        let core = &self.core;
        core.layers
            .iter()
            .map(|l| PopupInfo {
                id: l.root,
                parent: l.parent,
                placement: l.placement,
                rect: core.node(l.root).map_or(Rect::ZERO, |n| n.rect),
                margin: l.surface.as_ref().map_or(0.0, |s| s.margin),
                passive: l.passive,
                configured: l.configured.is_some(),
            })
            .collect()
    }

    /// The compositor placed a native popup with its content at `origin`
    /// (logical window coordinates).
    pub fn configure_popup(&mut self, id: WidgetId, origin: Point) {
        let Some(size) = self.core.node(id).map(|n| n.rect.size()) else {
            return;
        };
        let Some(layer) = self.core.layers.iter_mut().find(|l| l.root == id) else {
            return;
        };
        let rect = Rect::new(origin.x, origin.y, size.w, size.h);
        if layer.configured != Some(rect) {
            layer.configured = Some(rect);
            self.core.needs_layout = true;
        }
    }

    /// Paint everything damaged in a native popup since its last frame and
    /// return the repainted rectangles in frame pixels.
    pub fn render_popup(&mut self, id: WidgetId) -> Vec<IRect> {
        self.core.layout();
        let st = self.core.paint_state();
        let Core {
            layers,
            slots,
            res,
            theme,
            scale,
            ..
        } = &mut self.core;
        let Some(surface) = layers
            .iter_mut()
            .find(|l| l.root == id)
            .and_then(|l| l.surface.as_mut())
        else {
            return Vec::new();
        };
        let rects = surface.damage.take();
        if rects.is_empty() {
            return rects;
        }
        res.text.next_frame();
        let (ox, oy) = surface.origin;
        for &r in &rects {
            // Fresh pixmaps are transparent, which the shadow margin needs.
            let Some(mut layer) = Pixmap::new(r.w as u32, r.h as u32) else {
                continue;
            };
            {
                let mut p = Painter::new(&mut layer, (ox + r.x, oy + r.y), *scale, theme, res);
                paint_node(slots, &st, &mut p, id, false);
            }
            blit(&mut surface.frame, &layer, r.x, r.y);
        }
        rects
    }

    /// The frame of a native popup.
    pub fn popup_frame(&self, id: WidgetId) -> Option<&Pixmap> {
        self.core
            .layers
            .iter()
            .find(|l| l.root == id)
            .and_then(|l| l.surface.as_ref())
            .map(|s| &s.frame)
    }

    /// Whether a native popup has something to paint.
    pub fn popup_needs_frame(&self, id: WidgetId) -> bool {
        self.core
            .layers
            .iter()
            .find(|l| l.root == id)
            .and_then(|l| l.surface.as_ref())
            .is_some_and(|s| !s.damage.is_empty())
    }

    pub fn close_popups(&mut self) {
        self.core.close_menus();
        self.core.flush();
    }

    /// Number of open popups including tooltips.
    pub fn popup_count(&self) -> usize {
        self.core.layers.len()
    }

    // --- state ---------------------------------------------------------

    pub fn theme(&self) -> &Theme {
        &self.core.theme
    }

    /// Paint the whole window on the next render, for a buffer that holds
    /// none of the earlier frames.
    pub fn repaint_all(&mut self) {
        self.core.damage_all();
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.core.theme = theme;
        self.core.invalidate_layout();
        self.core.damage_all();
    }

    pub fn resources(&mut self) -> &mut Resources {
        &mut self.core.res
    }

    pub(crate) fn content_zoom(&self) -> f32 {
        self.core.zoom
    }

    /// Convert layout units to the surface coordinates used by xdg_positioner.
    pub(crate) fn surface_popups(&mut self) -> Vec<PopupInfo> {
        let z = self.core.zoom;
        let rect = |r: Rect| Rect::new(r.x * z, r.y * z, r.w * z, r.h * z);
        let mut infos = self.popups();
        for p in &mut infos {
            p.rect = rect(p.rect);
            p.margin *= z;
            p.placement = match p.placement {
                Placement::At(a) => Placement::At(Point::new(a.x * z, a.y * z)),
                Placement::Below(a) => Placement::Below(rect(a)),
                Placement::RightOf(a) => Placement::RightOf(rect(a)),
                Placement::Center => Placement::Center,
            };
        }
        infos
    }

    pub fn surface_size(&self) -> Size {
        let c = &self.core;
        Size::new(c.size.w * c.zoom, c.size.h * c.zoom)
    }

    /// Scale content independently of the compositor's surface coordinates.
    pub fn set_content_zoom(&mut self, zoom: f32) {
        if !zoom.is_finite() || zoom <= 0.0 || self.core.zoom == zoom {
            return;
        }
        let size = self.surface_size();
        self.core.scale *= zoom / self.core.zoom;
        self.core.zoom = zoom;
        self.core.size = Size::new(size.w / zoom, size.h / zoom);
        self.resize_frame();
    }

    pub fn size(&self) -> Size {
        self.core.size
    }

    pub fn scale(&self) -> f32 {
        self.core.scale
    }

    pub fn capturing_shortcut(&self) -> bool {
        self.core
            .focus
            .and_then(|id| self.core.node(id))
            .and_then(|n| n.widget.as_deref())
            .is_some_and(|w| w.capturing_shortcut())
    }
    pub fn focus(&self) -> Option<WidgetId> {
        self.core.focus
    }

    pub fn set_focus(&mut self, id: Option<WidgetId>) {
        self.core.set_focus(id, FocusReason::Program);
        self.core.flush();
    }

    pub fn hover(&self) -> Option<WidgetId> {
        self.core.hover
    }

    pub fn cursor(&self) -> CursorShape {
        self.core.cursor
    }

    /// Where the focused widget's text cursor is, for input methods.
    pub fn ime_cursor(&self) -> Option<Rect> {
        let f = self.core.focus?;
        self.core.node(f)?.widget.as_deref()?.ime_cursor()
    }

    /// Whether the focused widget takes text input.
    pub fn wants_text_input(&self) -> bool {
        self.ime_cursor().is_some()
    }

    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.core.actions)
    }

    /// Text copied by a widget since the last call, to offer as the
    /// selection of the seat.
    pub fn take_clipboard(&mut self) -> Option<String> {
        self.take_copied().map(|c| c.text)
    }

    /// Like [`App::take_clipboard`], with every format of what was copied.
    pub fn take_copied(&mut self) -> Option<Copied> {
        if !self.core.clipboard_dirty {
            return None;
        }
        self.core.clipboard_dirty = false;
        Some(Copied {
            text: self.core.clipboard.clone()?,
            formats: std::mem::take(&mut self.core.clipboard_formats),
        })
    }

    /// Put text on the clipboard from application code (a Copy command).
    pub fn copy(&mut self, text: String) {
        self.core.copy(Copied::text(text));
    }

    /// Clipboard text as last offered by the seat, for a Paste command.
    pub fn clipboard(&self) -> Option<String> {
        self.core.clipboard.clone()
    }

    /// Text of the current selection of the seat, for pasting.
    pub fn set_clipboard_contents(&mut self, text: Option<String>) {
        self.core.clipboard = text;
        self.core.clipboard_dirty = false;
    }

    /// The file list on the clipboard: the content of
    /// `x-special/gnome-copied-files` when the source offers it (it tells a
    /// cut from a copy), else of `text/uri-list`.
    pub fn clipboard_files(&self) -> Option<String> {
        self.core.clipboard_files.clone()
    }

    /// File list of the current selection of the seat, for pasting.
    pub fn set_clipboard_files(&mut self, files: Option<String>) {
        self.core.clipboard_files = files;
    }

    /// Text a widget selected since the last call, to offer as the primary
    /// selection (middle-click paste).
    pub fn take_primary(&mut self) -> Option<String> {
        if !self.core.primary_dirty {
            return None;
        }
        self.core.primary_dirty = false;
        self.core.primary.clone()
    }

    /// Text of the current primary selection of the seat.
    pub fn set_primary_contents(&mut self, text: Option<String>) {
        self.core.primary = text;
        self.core.primary_dirty = false;
    }

    // --- text cursor blinking --------------------------------------------

    /// Show or hide the text cursor of the focused widget; the backend
    /// blinks it while the window is active.
    pub fn set_caret_visible(&mut self, visible: bool) {
        if visible == self.core.caret_visible {
            return;
        }
        self.core.caret_visible = visible;
        if let (Some(f), Some(caret)) = (self.core.focus, self.ime_cursor()) {
            self.core.damage_in(f, caret.inflate(1.0));
        }
    }

    pub fn caret_visible(&self) -> bool {
        self.core.caret_visible
    }

    // --- drags run by the compositor --------------------------------------

    /// Hand drags to the compositor; the backend then reports them back
    /// with the drag events of [`Event`].
    pub fn set_native_dnd(&mut self, native: bool) {
        self.core.native_dnd = native;
    }

    /// A drag a widget started, for the backend to start at the compositor.
    pub fn take_drag_start(&mut self) -> Option<DragPayload> {
        self.core.drag_start.take()
    }

    /// Whether a widget under the drag would take the drop.
    pub fn drag_target_accepts(&self) -> bool {
        self.core.drag.as_ref().is_some_and(|d| d.target.is_some())
    }

    /// The label shown next to the pointer during a drag, painted with its
    /// offset from the pointer into a transparent image, and the logical
    /// size of that image.
    pub fn render_drag_icon(&mut self, payload: &DragPayload) -> Option<(Pixmap, Size)> {
        let core = &mut self.core;
        let label = DragLabel::new(payload);
        let size = label.size(&mut core.res.text, &core.theme);
        let margin = core.theme.metrics.shadow;
        let step = pixel_step(core.scale);
        let logical = Size::new(
            snap_up(DRAG_LABEL_OFFSET + size.w + margin, step),
            snap_up(DRAG_LABEL_OFFSET + size.h + margin, step),
        );
        let (w, h) = device_size(logical, core.scale);
        let mut pixmap = Pixmap::new(w, h)?;
        {
            let mut p = Painter::new(&mut pixmap, (0, 0), core.scale, &core.theme, &mut core.res);
            label.paint(&mut p, Point::new(DRAG_LABEL_OFFSET, DRAG_LABEL_OFFSET));
        }
        Some((pixmap, logical))
    }

    // --- events and frames ---------------------------------------------

    pub fn handle(&mut self, event: Event, now: Instant) {
        let z = self.core.zoom;
        let point = |p: Point| Point::new(p.x / z, p.y / z);
        let event = match event {
            Event::PointerMove(pos) => Event::PointerMove(point(pos)),
            Event::PointerButton {
                pos,
                button,
                pressed,
            } => Event::PointerButton {
                pos: point(pos),
                button,
                pressed,
            },
            Event::Scroll { pos, delta } => Event::Scroll {
                pos: point(pos),
                delta,
            },
            Event::DragEnter { pos, payload } => Event::DragEnter {
                pos: point(pos),
                payload,
            },
            Event::DragMove(pos) => Event::DragMove(point(pos)),
            Event::Drop { pos, payload } => Event::Drop {
                pos: point(pos),
                payload,
            },
            Event::Scale(s) => Event::Scale(s * z),
            Event::Resize { w, h } => Event::Resize { w: w / z, h: h / z },
            e => e,
        };
        self.core.now = now;
        let core = &mut self.core;
        match event {
            Event::PointerMove(pos) => core.pointer_move(pos),
            Event::PointerLeave => core.pointer_leave(),
            Event::PointerButton {
                pos,
                button,
                pressed: true,
            } => core.press(pos, button),
            Event::PointerButton {
                pos,
                button,
                pressed: false,
            } => core.release(pos, button),
            Event::Scroll { pos, delta } => core.scroll(pos, delta),
            Event::Key(key) => core.key(key),
            Event::Modifiers(mods) => core.set_mods(mods),
            Event::Ime(ime) => core.ime(ime),
            Event::WindowFocus(active) => {
                if core.window_active != active {
                    core.window_active = active;
                    if !active {
                        core.dismiss_menus();
                        core.close_tooltip();
                        if !core.native_drag() {
                            core.cancel_drag();
                        }
                    }
                    // Selections turn graphite and the caret hides.
                    if let Some(f) = core.focus {
                        core.damage_widget(f);
                    }
                }
            }
            Event::Scale(scale) => {
                if scale > 0.0 && (scale - core.scale).abs() > f32::EPSILON {
                    core.scale = scale;
                    self.resize_frame();
                }
            }
            Event::Resize { w, h } => {
                let size = Size::new(w.max(1.0), h.max(1.0));
                if size != self.core.size {
                    self.core.size = size;
                    self.resize_frame();
                }
            }
            Event::DragEnter { pos, payload } => core.external_drag_enter(pos, payload),
            Event::DragMove(pos) => {
                if core.drag.is_some() {
                    core.drag_move(pos);
                }
            }
            Event::DragLeave => core.external_drag_leave(),
            Event::Drop { pos, payload } => core.external_drop(pos, payload),
            Event::DragEnd => core.drag_end(),
        }
        self.core.flush();
    }

    /// Collects the words for a new focus or a changed state.
    fn read_aloud(&mut self) {
        if !self.core.theme.speak || !self.core.window_active {
            self.read = None;
            return;
        }
        let menu = self.core.top_menu().filter(|id| self.speech(*id).is_some());
        let Some(id) = menu.or(self.core.focus) else {
            return;
        };
        let Some(now) = self.speech(id) else {
            return;
        };
        let words = match &self.read {
            Some((last, old)) if *last == id => {
                if *old == now {
                    return;
                }
                if now.edited {
                    crate::speech::change(&old.state, &now.state)
                } else {
                    now.state.clone()
                }
            }
            _ => {
                let name = if now.name.is_empty() {
                    self.label_of(id)
                } else {
                    now.name.clone()
                };
                let off = self.core.is_disabled(id).then(|| tr("Nicht verfügbar"));
                crate::speech::join([&name, now.kind, &now.state, off.unwrap_or_default()])
            }
        };
        self.read = Some((id, now));
        if !words.is_empty() {
            self.words = Some(words);
        }
    }

    fn speech(&self, id: WidgetId) -> Option<Speech> {
        self.core.node(id)?.widget.as_ref()?.speech()
    }

    /// The label in front of a widget: the nearest one before it in the
    /// same row, or else its tooltip.
    fn label_of(&self, id: WidgetId) -> String {
        const LEVELS: usize = 4;
        let mut at = id;
        for _ in 0..LEVELS {
            let Some(parent) = self.parent(at) else {
                break;
            };
            let children = self.children(parent);
            let index = children.iter().position(|c| *c == at).unwrap_or(0);
            let is_label = |id: &WidgetId| self.widget::<crate::widgets::Label>(*id).is_some();
            // Labels on both sides name the ends of a slider, not itself.
            let ends = at == id
                && children.get(index + 1).is_some_and(is_label)
                && index.checked_sub(1).is_some_and(|i| is_label(&children[i]));
            let label = children[..if ends { 0 } else { index }]
                .iter()
                .filter(|c| !self.core.is_hidden(**c))
                .filter_map(|c| self.widget::<crate::widgets::Label>(*c))
                .map(|l| l.text())
                .filter(|t| !t.is_empty())
                .last();
            if let Some(label) = label {
                return label.to_owned();
            }
            at = parent;
        }
        self.core.tooltip_text(id).unwrap_or_default()
    }

    /// Texts of a small window, as for a question: all of its labels.
    pub fn labels_aloud(&self) -> String {
        const MOST: usize = 4;
        let mut found = Vec::new();
        let mut open: Vec<WidgetId> = self.root().into_iter().collect();
        while let Some(id) = open.pop() {
            if self.core.is_hidden(id) {
                continue;
            }
            if let Some(label) = self.widget::<crate::widgets::Label>(id) {
                found.push(label.text());
            }
            open.extend(self.children(id).iter().rev());
        }
        if found.len() > MOST {
            return String::new();
        }
        crate::speech::join(found)
    }

    /// Has `text` read aloud, for what no focus tells.
    pub fn announce(&mut self, text: &str) {
        if self.core.theme.speak && !text.is_empty() {
            self.words = Some(text.to_owned());
        }
    }

    /// What is to be read aloud since the last call.
    pub fn take_words(&mut self) -> Option<String> {
        self.read_aloud();
        self.words.take()
    }

    fn resize_frame(&mut self) {
        let (w, h) = device_size(self.core.size, self.core.scale);
        if let Some(frame) = Pixmap::new(w, h) {
            self.frame = frame;
        }
        self.core
            .damage
            .set_bounds(IRect::new(0, 0, w as i32, h as i32));
        self.core.invalidate_layout();
        self.core.damage_all();
    }

    /// Advance animations and timers to `now`.
    pub fn tick(&mut self, now: Instant) {
        self.core.now = now;
        if let Some((deadline, owner)) = self.core.tooltip_pending {
            if now >= deadline {
                self.core.tooltip_pending = None;
                self.core.open_tooltip(owner);
            }
        }
        let running = std::mem::take(&mut self.core.animating);
        for id in running {
            let more = self
                .core
                .with_widget(id, |w, cx| w.animate(cx, now))
                .unwrap_or(false);
            if more && !self.core.animating.contains(&id) {
                self.core.animating.push(id);
            }
        }
        self.core.flush();
    }

    /// Whether [`App::render`] has something to do or animations run.
    pub fn needs_frame(&self) -> bool {
        !self.core.damage.is_empty() || self.core.needs_layout || !self.core.animating.is_empty()
    }

    pub fn animating(&self) -> bool {
        !self.core.animating.is_empty()
    }

    /// The next time [`App::tick`] has to run even without input.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.core.tooltip_pending.map(|(t, _)| t)
    }

    /// Paint everything damaged since the last frame and return the
    /// repainted device rectangles.
    pub fn render(&mut self) -> Vec<IRect> {
        self.core.layout();
        let rects = self.core.damage.take();
        if rects.is_empty() {
            return rects;
        }
        self.core.res.text.next_frame();
        let st = self.core.paint_state();
        let core = &mut self.core;
        let mut roots: Vec<WidgetId> = core.root.into_iter().collect();
        if !core.native_popups {
            roots.extend(core.layers.iter().map(|l| l.root));
        }
        let drag = core
            .drag
            .as_ref()
            .filter(|d| !d.native)
            .map(|d| (d.payload.clone(), d.pos));
        for &r in &rects {
            let Some(mut layer) = Pixmap::new(r.w as u32, r.h as u32) else {
                continue;
            };
            layer.fill(core.theme.palette.window.to_skia());
            {
                let mut p = Painter::new(
                    &mut layer,
                    (r.x, r.y),
                    core.scale,
                    &core.theme,
                    &mut core.res,
                );
                for &root in &roots {
                    paint_node(&mut core.slots, &st, &mut p, root, false);
                }
                if let Some((payload, pos)) = &drag {
                    let label = DragLabel::new(payload);
                    label.paint(
                        &mut p,
                        Point::new(pos.x + DRAG_LABEL_OFFSET, pos.y + DRAG_LABEL_OFFSET),
                    );
                }
            }
            blit(&mut self.frame, &layer, r.x, r.y);
        }
        rects
    }

    /// The complete current frame.
    pub fn frame(&self) -> &Pixmap {
        &self.frame
    }
}

/// Copy an opaque layer into the frame at device position (x, y).
fn blit(frame: &mut Pixmap, layer: &Pixmap, x: i32, y: i32) {
    let fw = frame.width() as usize;
    let lw = layer.width() as usize;
    let rows = layer.height() as usize;
    let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
        return;
    };
    let fh = frame.height() as usize;
    let w = lw.min(fw.saturating_sub(x));
    let src = layer.data();
    let dst = frame.data_mut();
    for row in 0..rows.min(fh.saturating_sub(y)) {
        let s = row * lw * 4;
        let d = ((y + row) * fw + x) * 4;
        if let (Some(from), Some(to)) = (src.get(s..s + w * 4), dst.get_mut(d..d + w * 4)) {
            to.copy_from_slice(from);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use crate::layout::Flex;

    type Log = Rc<RefCell<Vec<String>>>;

    struct Probe {
        name: &'static str,
        size: Size,
        log: Log,
        focusable: bool,
        capture: bool,
        mnemonic: Option<char>,
        frames: u32,
        drop: bool,
        drag: bool,
        pressed: bool,
    }

    impl Probe {
        fn new(name: &'static str, log: &Log) -> Self {
            Self {
                name,
                size: Size::new(100.0, 20.0),
                log: log.clone(),
                focusable: false,
                capture: false,
                mnemonic: None,
                frames: 0,
                drop: false,
                drag: false,
                pressed: false,
            }
        }

        fn focusable(mut self) -> Self {
            self.focusable = true;
            self
        }

        fn note(&self, what: &str) {
            self.log
                .borrow_mut()
                .push(format!("{}:{}", self.name, what));
        }
    }

    impl Widget for Probe {
        fn measure(&mut self, _cx: &mut Cx<'_>, _avail: Size) -> Size {
            self.size
        }

        fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
            p.fill_rect(cx.rect, crate::theme::colors::PINK);
        }

        fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
            match event {
                WidgetEvent::PointerEnter => self.note("enter"),
                WidgetEvent::PointerLeave => self.note("leave"),
                WidgetEvent::PointerMove(_) => {
                    if self.drag && self.pressed && !cx.dragging() {
                        cx.start_drag(DragPayload {
                            mime: "text/plain".into(),
                            data: self.name.into(),
                            label: self.name.into(),
                            icon: None,
                        });
                    }
                    return Response::Ignored;
                }
                WidgetEvent::Press { clicks, .. } => {
                    self.pressed = true;
                    self.note(&format!("press{clicks}"));
                    if self.frames > 0 {
                        cx.animate();
                    }
                    return if self.capture {
                        Response::Capture
                    } else {
                        Response::Handled
                    };
                }
                WidgetEvent::Release { inside, .. } => {
                    self.pressed = false;
                    self.note(if inside { "release-in" } else { "release-out" })
                }
                WidgetEvent::FocusIn(_) => self.note("focus-in"),
                WidgetEvent::FocusOut => self.note("focus-out"),
                WidgetEvent::Mnemonic(c) => self.note(&format!("mnemonic-{c}")),
                WidgetEvent::PopupClosed(_) => self.note("popup-closed"),
                WidgetEvent::Message(m) => {
                    if let Some(s) = m.downcast_ref::<&str>() {
                        self.note(&format!("message-{s}"));
                    }
                }
                WidgetEvent::Key(k) => {
                    if k.keysym == Keysym::RETURN {
                        self.note("enter-key");
                        cx.send(cx.id(), Box::new("self"));
                    } else {
                        return Response::Ignored;
                    }
                }
                WidgetEvent::DragEnter(_) => self.note("drag-enter"),
                WidgetEvent::DragLeave => self.note("drag-leave"),
                WidgetEvent::Drop { payload, .. } => self.note(&format!("drop-{}", payload.data)),
                _ => return Response::Ignored,
            }
            Response::Handled
        }

        fn focusable(&self) -> bool {
            self.focusable
        }

        fn has_mnemonic(&self, c: char) -> bool {
            self.mnemonic == Some(c)
        }

        fn animate(&mut self, cx: &mut Cx<'_>, _now: Instant) -> bool {
            self.frames = self.frames.saturating_sub(1);
            self.note("frame");
            cx.request_paint();
            self.frames > 0
        }

        fn accepts_drop(&self, _payload: &DragPayload) -> bool {
            self.drop
        }
    }

    fn log() -> Log {
        Rc::new(RefCell::new(Vec::new()))
    }

    fn take(log: &Log) -> Vec<String> {
        std::mem::take(&mut *log.borrow_mut())
    }

    /// A 200x100 window with a column of probes `a` at y 0 and `b` at y 20.
    fn window(log: &Log, a: Probe, b: Probe) -> (App, WidgetId, WidgetId) {
        let mut app = App::new(Theme::default(), Size::new(200.0, 100.0), 1.0)
            .unwrap_or_else(|| panic!("frame"));
        let root = app.add(Flex::column().cross(crate::layout::CrossAlign::Start));
        let ia = app.add_child(root, a);
        let ib = app.add_child(root, b);
        app.set_root(root);
        app.render();
        let _ = log;
        (app, ia, ib)
    }

    fn click(app: &mut App, x: f32, y: f32, now: Instant) {
        let pos = Point::new(x, y);
        app.handle(Event::PointerMove(pos), now);
        app.handle(
            Event::PointerButton {
                pos,
                button: MouseButton::Left,
                pressed: true,
            },
            now,
        );
        app.handle(
            Event::PointerButton {
                pos,
                button: MouseButton::Left,
                pressed: false,
            },
            now,
        );
    }

    fn key(app: &mut App, keysym: Keysym, mods: Modifiers, now: Instant) {
        app.handle(Event::Key(KeyEvent::press(keysym, mods)), now);
    }

    #[test]
    fn lays_out_children_in_a_column() {
        let l = log();
        let (app, a, b) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        assert_eq!(app.rect(a), Some(Rect::new(0.0, 0.0, 100.0, 20.0)));
        assert_eq!(app.rect(b), Some(Rect::new(0.0, 20.0, 100.0, 20.0)));
    }

    #[test]
    fn repaint_all_damages_the_whole_frame() {
        let l = log();
        let (mut app, _, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        assert!(app.render().is_empty());
        app.repaint_all();
        let (w, h) = (app.frame().width() as i32, app.frame().height() as i32);
        assert_eq!(app.render(), [IRect::new(0, 0, w, h)]);
    }

    #[test]
    fn hover_press_and_release_reach_the_widget() {
        let l = log();
        let (mut app, _, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        let t = Instant::now();
        click(&mut app, 10.0, 5.0, t);
        app.handle(Event::PointerMove(Point::new(10.0, 25.0)), t);
        assert_eq!(
            take(&l),
            ["a:enter", "a:press1", "a:release-in", "a:leave", "b:enter"]
        );
    }

    #[test]
    fn capture_keeps_the_pointer_until_release() {
        let l = log();
        let mut a = Probe::new("a", &l);
        a.capture = true;
        let (mut app, _, _) = window(&l, a, Probe::new("b", &l));
        let t = Instant::now();
        let left = MouseButton::Left;
        app.handle(Event::PointerMove(Point::new(5.0, 5.0)), t);
        app.handle(
            Event::PointerButton {
                pos: Point::new(5.0, 5.0),
                button: left,
                pressed: true,
            },
            t,
        );
        app.handle(Event::PointerMove(Point::new(5.0, 25.0)), t);
        app.handle(
            Event::PointerButton {
                pos: Point::new(5.0, 25.0),
                button: left,
                pressed: false,
            },
            t,
        );
        assert_eq!(
            take(&l),
            ["a:enter", "a:press1", "a:leave", "a:release-out", "b:enter"]
        );
    }

    #[test]
    fn counts_double_clicks() {
        let l = log();
        let (mut app, _, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        let t = Instant::now();
        click(&mut app, 10.0, 5.0, t);
        click(&mut app, 11.0, 5.0, t + Duration::from_millis(200));
        click(&mut app, 11.0, 5.0, t + Duration::from_millis(1000));
        let presses: Vec<_> = take(&l)
            .into_iter()
            .filter(|e| e.contains("press"))
            .collect();
        assert_eq!(presses, ["a:press1", "a:press2", "a:press1"]);
    }

    #[test]
    fn tab_moves_focus_and_skips_disabled_widgets() {
        let l = log();
        let (mut app, a, b) = window(
            &l,
            Probe::new("a", &l).focusable(),
            Probe::new("b", &l).focusable(),
        );
        let t = Instant::now();
        key(&mut app, Keysym::TAB, Modifiers::NONE, t);
        assert_eq!(app.focus(), Some(a));
        key(&mut app, Keysym::TAB, Modifiers::NONE, t);
        assert_eq!(app.focus(), Some(b));
        key(&mut app, Keysym::TAB, Modifiers::SHIFT, t);
        assert_eq!(app.focus(), Some(a));
        assert_eq!(
            take(&l),
            [
                "a:focus-in",
                "a:focus-out",
                "b:focus-in",
                "b:focus-out",
                "a:focus-in"
            ]
        );
        app.update_props(b, |p| p.disabled = true);
        key(&mut app, Keysym::TAB, Modifiers::NONE, t);
        assert_eq!(app.focus(), Some(a));
        app.update_props(a, |p| p.hidden = true);
        assert_eq!(app.focus(), None);
    }

    #[test]
    fn click_focuses_and_keys_bubble_to_the_focus() {
        let l = log();
        let (mut app, _, b) = window(
            &l,
            Probe::new("a", &l).focusable(),
            Probe::new("b", &l).focusable(),
        );
        let t = Instant::now();
        click(&mut app, 5.0, 25.0, t);
        assert_eq!(app.focus(), Some(b));
        take(&l);
        key(&mut app, Keysym::RETURN, Modifiers::NONE, t);
        assert_eq!(take(&l), ["b:enter-key", "b:message-self"]);
    }

    #[test]
    fn alt_letter_triggers_the_mnemonic() {
        let l = log();
        let mut b = Probe::new("b", &l);
        b.mnemonic = Some('d');
        let (mut app, _, _) = window(&l, Probe::new("a", &l), b);
        key(&mut app, Keysym(0x44), Modifiers::ALT, Instant::now());
        assert_eq!(take(&l), ["b:mnemonic-d"]);
    }

    #[test]
    fn popups_take_input_and_close_on_outside_press() {
        let l = log();
        let (mut app, a, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        let t = Instant::now();
        let popup = app.core.open_popup(
            Box::new(Probe::new("p", &l)),
            Some(a),
            Some(a),
            Placement::At(Point::new(50.0, 50.0)),
            false,
        );
        app.core.flush();
        assert_eq!(app.rect(popup), Some(Rect::new(50.0, 50.0, 100.0, 20.0)));
        click(&mut app, 60.0, 55.0, t);
        assert_eq!(take(&l), ["p:enter", "p:press1", "p:release-in"]);
        // Outside: the popup closes and the press is used up.
        click(&mut app, 5.0, 5.0, t + Duration::from_secs(1));
        let events = take(&l);
        assert!(events.contains(&"a:popup-closed".to_string()), "{events:?}");
        assert!(
            !events.iter().any(|e| e.starts_with("a:press")),
            "{events:?}"
        );
        assert_eq!(app.popup_count(), 0);
        assert!(!app.contains(popup));
    }

    #[test]
    fn escape_closes_the_top_popup_and_its_children() {
        let l = log();
        let (mut app, _, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        let first = app.open_popup(Probe::new("p", &l), Placement::Center);
        let _second = app.open_popup(
            Probe::new("q", &l),
            Placement::RightOf(Rect::new(0.0, 0.0, 10.0, 10.0)),
        );
        assert_eq!(app.popup_count(), 2);
        key(&mut app, Keysym::ESCAPE, Modifiers::NONE, Instant::now());
        assert_eq!(app.popup_count(), 1);
        app.with_widget::<Probe, _>(first, |_, cx| cx.close_popup(cx.id()));
        assert_eq!(app.popup_count(), 0);
    }

    #[test]
    fn losing_the_window_focus_closes_popups() {
        let l = log();
        let (mut app, _, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        let t = Instant::now();
        app.handle(Event::WindowFocus(true), t);
        app.open_popup(Probe::new("p", &l), Placement::Center);
        assert_eq!(app.popup_count(), 1);
        // Another window got the keyboard, as when the compositor ignores
        // the grab and the user clicks elsewhere.
        app.handle(Event::WindowFocus(false), t);
        assert_eq!(app.popup_count(), 0);
    }

    #[test]
    fn popup_placement_flips_and_clamps() {
        let window = Rect::new(0.0, 0.0, 200.0, 100.0);
        let size = Size::new(80.0, 40.0);
        let below = place_popup(
            Placement::Below(Rect::new(10.0, 10.0, 50.0, 20.0)),
            size,
            window,
        );
        assert_eq!(below, Rect::new(10.0, 30.0, 80.0, 40.0));
        let flipped = place_popup(
            Placement::Below(Rect::new(10.0, 70.0, 50.0, 20.0)),
            size,
            window,
        );
        assert_eq!(flipped, Rect::new(10.0, 30.0, 80.0, 40.0));
        let left = place_popup(
            Placement::RightOf(Rect::new(150.0, 0.0, 40.0, 20.0)),
            size,
            window,
        );
        assert_eq!(left, Rect::new(70.0, 0.0, 80.0, 40.0));
        let clamped = place_popup(Placement::At(Point::new(190.0, 95.0)), size, window);
        assert_eq!(clamped, Rect::new(110.0, 55.0, 80.0, 40.0));
        let centred = place_popup(Placement::Center, size, window);
        assert_eq!(centred, Rect::new(60.0, 30.0, 80.0, 40.0));
    }

    #[test]
    fn damage_is_limited_to_what_changed() {
        let l = log();
        let (mut app, a, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        assert!(app.render().is_empty());
        assert!(!app.needs_frame());
        app.with_widget::<Probe, _>(a, |_, cx| cx.request_paint());
        let rects = app.render();
        let outset = app.theme().metrics.paint_outset() as i32;
        assert_eq!(rects, vec![IRect::new(0, 0, 100 + outset, 20 + outset)]);
        let px = app
            .frame()
            .pixel(10, 10)
            .map(|c| (c.red(), c.green(), c.blue()));
        assert_eq!(px, Some((0xFF, 0x3D, 0x81)));
        let bg = app
            .frame()
            .pixel(150, 90)
            .map(|c| (c.red(), c.green(), c.blue()));
        let w = app.theme().palette.window;
        assert_eq!(bg, Some((w.r, w.g, w.b)));
    }

    #[test]
    fn renders_at_fractional_scale() {
        let l = log();
        let (mut app, _, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        app.handle(Event::Scale(1.5), Instant::now());
        let rects = app.render();
        assert_eq!(rects, vec![IRect::new(0, 0, 300, 150)]);
        assert_eq!(app.frame().width(), 300);
        let edge = app.frame().pixel(149, 5).map(|c| c.red());
        let outside = app.frame().pixel(150, 5).map(|c| c.red());
        assert_eq!(edge, Some(0xFF));
        assert_eq!(outside, Some(app.theme().palette.window.r));
    }

    #[test]
    fn tooltip_opens_after_the_delay_and_closes_on_move() {
        let l = log();
        let (mut app, a, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        app.update_props(a, |p| p.tooltip = Some("Hilfe".into()));
        let t = Instant::now();
        app.handle(Event::PointerMove(Point::new(5.0, 5.0)), t);
        assert_eq!(app.next_deadline(), Some(t + TOOLTIP_DELAY));
        app.tick(t + Duration::from_millis(300));
        assert_eq!(app.popup_count(), 0);
        app.tick(t + TOOLTIP_DELAY);
        assert_eq!(app.popup_count(), 1);
        app.handle(
            Event::PointerMove(Point::new(5.0, 25.0)),
            t + Duration::from_secs(1),
        );
        assert_eq!(app.popup_count(), 0);
        assert_eq!(app.next_deadline(), None);
    }

    #[test]
    fn animations_run_until_done() {
        let l = log();
        let mut a = Probe::new("a", &l);
        a.frames = 3;
        let (mut app, _, _) = window(&l, a, Probe::new("b", &l));
        let t = Instant::now();
        click(&mut app, 5.0, 5.0, t);
        take(&l);
        let mut frames = 0;
        while app.animating() && frames < 10 {
            app.tick(t + Duration::from_millis(16 * (frames + 1)));
            app.render();
            frames += 1;
        }
        assert_eq!(frames, 3);
        assert_eq!(take(&l), ["a:frame", "a:frame", "a:frame"]);
        assert!(!app.needs_frame());
    }

    #[test]
    fn drag_and_drop_inside_the_window() {
        let l = log();
        let mut a = Probe::new("a", &l);
        a.drag = true;
        a.capture = true;
        let mut b = Probe::new("b", &l);
        b.drop = true;
        let (mut app, _, _) = window(&l, a, b);
        let t = Instant::now();
        let left = MouseButton::Left;
        app.handle(Event::PointerMove(Point::new(5.0, 5.0)), t);
        app.handle(
            Event::PointerButton {
                pos: Point::new(5.0, 5.0),
                button: left,
                pressed: true,
            },
            t,
        );
        app.handle(Event::PointerMove(Point::new(5.0, 8.0)), t);
        assert_eq!(app.cursor(), CursorShape::NotAllowed);
        app.handle(Event::PointerMove(Point::new(5.0, 25.0)), t);
        assert_eq!(app.cursor(), CursorShape::Grabbing);
        app.handle(
            Event::PointerButton {
                pos: Point::new(5.0, 25.0),
                button: left,
                pressed: false,
            },
            t,
        );
        let events = take(&l);
        assert!(events.contains(&"b:drag-enter".to_string()), "{events:?}");
        assert!(events.contains(&"b:drop-a".to_string()), "{events:?}");
        assert!(events.contains(&"a:release-out".to_string()), "{events:?}");
    }

    #[test]
    fn keys_reach_the_focused_widget_of_a_popup() {
        let l = log();
        let (mut app, _, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        let t = Instant::now();
        let p = app.open_popup(
            crate::layout::Flex::column(),
            Placement::At(Point::new(60.0, 60.0)),
        );
        let field = app.add_child(p, crate::widgets::TextField::new(""));
        app.set_focus(Some(field));
        app.handle(Event::Key(KeyEvent::typed('x')), t);
        let text = app
            .widget::<crate::widgets::TextField>(field)
            .map(|f| f.text().to_owned());
        assert_eq!(text.as_deref(), Some("x"));
        key(&mut app, Keysym::ESCAPE, Modifiers::NONE, t);
        assert!(!app.contains(p));
    }

    #[test]
    fn a_width_limit_wraps_text_inside_a_row() {
        let l = log();
        let (mut app, _, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        let row = app.add(crate::layout::Flex::row());
        let text = "viele Worte, die in keine schmale Spalte passen";
        let label = app.add_child(row, crate::widgets::Label::paragraph(text));
        let height = |app: &mut App| {
            app.core
                .measure(row, Size::new(f32::INFINITY, f32::INFINITY))
                .h
        };
        let line = height(&mut app);
        app.update_props(label, |p| p.max.w = 80.0);
        assert!(height(&mut app) > 2.0 * line);
    }

    #[test]
    fn dismissed_popups_are_reported() {
        let l = log();
        let (mut app, _, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        let t = Instant::now();
        let open = |app: &mut App| {
            let at = Placement::At(Point::new(60.0, 60.0));
            app.open_popup(Probe::new("p", &l), at)
        };
        let closed = |p| Action {
            source: p,
            kind: ActionKind::PopupClosed,
        };
        let p = open(&mut app);
        click(&mut app, 5.0, 5.0, t);
        assert_eq!(app.take_actions(), [closed(p)]);
        let p = open(&mut app);
        key(&mut app, Keysym::ESCAPE, Modifiers::NONE, t);
        assert_eq!(app.take_actions(), [closed(p)]);
        let p = open(&mut app);
        app.dismiss_popup(p);
        assert_eq!(app.take_actions(), [closed(p)]);
        // The application knows about popups it closes itself.
        let p = open(&mut app);
        app.close_popup(p);
        assert!(app.take_actions().is_empty());
    }

    #[test]
    fn removed_widgets_do_not_alias_new_ones() {
        let l = log();
        let (mut app, a, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        app.remove(a);
        assert!(!app.contains(a));
        let c = app.add(Probe::new("c", &l));
        assert_eq!(c.index, a.index);
        assert_ne!(c, a);
        assert!(app.widget::<Probe>(a).is_none());
        assert_eq!(app.widget::<Probe>(c).map(|p| p.name), Some("c"));
        assert_eq!(app.children(app.root().unwrap_or(c)).len(), 1);
    }

    fn press_at(app: &mut App, x: f32, y: f32, pressed: bool, now: Instant) {
        app.handle(
            Event::PointerButton {
                pos: Point::new(x, y),
                button: MouseButton::Left,
                pressed,
            },
            now,
        );
    }

    fn text_payload(data: &str) -> DragPayload {
        DragPayload {
            mime: "text/plain".into(),
            data: data.into(),
            label: data.into(),
            icon: None,
        }
    }

    #[test]
    fn pixel_steps_make_whole_device_pixels() {
        assert_eq!(pixel_step(1.0), 1.0);
        assert_eq!(pixel_step(1.5), 2.0);
        assert_eq!(pixel_step(1.25), 4.0);
        assert_eq!(pixel_step(2.0), 1.0);
        assert_eq!(pixel_step(1.1), 1.0);
        assert_eq!(snap_up(13.0, 2.0), 14.0);
        assert_eq!(snap_up(14.0, 2.0), 14.0);
        assert_eq!(snap_up(0.0, 4.0), 4.0);
    }

    #[test]
    fn frame_size_rounds_like_wayland_buffers() {
        let app = App::new(Theme::default(), Size::new(641.0, 10.0), 1.25)
            .unwrap_or_else(|| panic!("frame"));
        assert_eq!(app.frame().width(), 801);
        assert_eq!(app.frame().height(), 13);
    }

    #[test]
    fn a_popup_above_a_bar_shrinks_onto_it() {
        use crate::layout::Flex;
        let l = log();
        let (mut app, a, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        app.set_native_popups(true);
        app.set_popup_bounds(Some(Rect::new(0.0, -700.0, 200.0, 780.0)));
        let bar = Point::new(10.0, 60.0);
        let p = app.open_popup_near(Flex::column(), a, Placement::At(bar));
        let rows: Vec<_> = (0..3)
            .map(|_| app.add_child(p, Probe::new("row", &l)))
            .collect();
        let tall = app.popups()[0].rect;
        assert_eq!((tall.h, tall.bottom()), (60.0, 60.0));
        app.configure_popup(p, Point::new(tall.x, tall.y));
        app.remove(rows[0]);
        let short = app.popups()[0].rect;
        assert_eq!((short.h, short.bottom()), (40.0, 60.0));
        // What the compositor answers counts again.
        app.configure_popup(p, Point::new(short.x + 5.0, short.y));
        assert_eq!(app.popups()[0].rect.x, short.x + 5.0);
    }

    #[test]
    fn panel_zoom_converts_popup_geometry_and_anchor_once() {
        let l = log();
        let (mut app, a, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        app.set_native_popups(true);
        app.set_content_zoom(48.0 / 36.0);
        let anchor = Rect::new(90.0, 30.0, 30.0, 15.0);
        app.open_popup_near(Probe::new("p", &l), a, Placement::Below(anchor));
        let layout = app.popups()[0].rect;
        let surface = &app.surface_popups()[0];
        assert_eq!(surface.rect.x, layout.x * (48.0 / 36.0));
        assert_eq!(surface.rect.w, layout.w * (48.0 / 36.0));
        assert!(
            matches!(surface.placement, Placement::Below(r) if r == Rect::new(120.0,40.0,40.0,20.0))
        );
    }

    #[test]
    fn native_popups_paint_into_frames_of_their_own() {
        let l = log();
        let (mut app, a, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        app.set_native_popups(true);
        // Near the bottom edge: native popups may leave the window.
        let anchor = Rect::new(10.0, 90.0, 50.0, 10.0);
        let p = app.open_popup_near(Probe::new("p", &l), a, Placement::Below(anchor));
        let info = app.popups();
        assert_eq!(info.len(), 1);
        assert_eq!(info[0].parent, None);
        assert_eq!(info[0].rect, Rect::new(10.0, 100.0, 100.0, 20.0));
        assert_eq!(info[0].margin, 4.0);
        assert_eq!(info[0].surface_rect(), Rect::new(6.0, 96.0, 108.0, 28.0));
        assert!(!info[0].configured);
        assert!(app.render().is_empty(), "the window frame stays untouched");
        assert_eq!(app.render_popup(p), [IRect::new(0, 0, 108, 28)]);
        let frame = app.popup_frame(p).unwrap_or_else(|| panic!("popup frame"));
        let corner = frame.pixel(0, 0).map(|c| c.alpha());
        let inside = frame.pixel(50, 14).map(|c| (c.red(), c.alpha()));
        assert_eq!(corner, Some(0), "the margin is transparent");
        assert_eq!(inside, Some((0xff, 0xff)), "the content is opaque pink");
        assert!(app.render_popup(p).is_empty());

        // The compositor flips it above the anchor.
        app.configure_popup(p, Point::new(10.0, 70.0));
        assert_eq!(app.popups()[0].rect, Rect::new(10.0, 70.0, 100.0, 20.0));
        assert!(app.popups()[0].configured);
        assert_eq!(app.render_popup(p), [IRect::new(0, 0, 108, 28)]);

        // Repaints inside the popup stay in its frame.
        app.with_widget::<Probe, _>(p, |_, cx| cx.request_paint());
        assert!(app.render().is_empty());
        assert!(!app.render_popup(p).is_empty());

        app.close_popup(p);
        assert_eq!(app.popup_count(), 0);
        assert!(app.render().is_empty(), "closing needs no repaint below");
        assert!(app.popup_frame(p).is_none());
    }

    #[test]
    fn native_popups_know_their_parent_and_snap_to_device_pixels() {
        let l = log();
        let (mut app, a, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        app.handle(Event::Scale(1.5), Instant::now());
        app.set_native_popups(true);
        let mut odd = Probe::new("p", &l);
        odd.size = Size::new(101.0, 21.0);
        let p = app.open_popup_near(odd, a, Placement::At(Point::new(20.0, 20.0)));
        let q = app
            .with_widget::<Probe, _>(p, |_, cx| {
                let anchor = cx.rect();
                cx.open_popup(Box::new(Probe::new("q", &l)), Placement::RightOf(anchor))
            })
            .unwrap_or_else(|| panic!("submenu"));
        let info = app.popups();
        assert_eq!(info.len(), 2);
        assert_eq!(info[0].rect.size(), Size::new(102.0, 22.0));
        assert_eq!(info[1].id, q);
        assert_eq!(info[1].parent, Some(p));
        assert_eq!(info[1].rect.x, info[0].rect.right());
        app.render_popup(p);
        let frame = app.popup_frame(p).map(|f| (f.width(), f.height()));
        assert_eq!(frame, Some((165, 45)));
        // Closing the parent closes the submenu too.
        app.close_popup(p);
        assert_eq!(app.popup_count(), 0);
    }

    #[test]
    fn layer_surfaces_bound_their_popups() {
        let l = log();
        let (mut app, a, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        app.set_native_popups(true);
        // A bar at the bottom of a 400 px high output.
        app.set_popup_bounds(Some(Rect::new(0.0, -300.0, 400.0, 400.0)));
        let anchor = Rect::new(0.0, 80.0, 40.0, 20.0);
        app.open_popup_near(Probe::new("p", &l), a, Placement::Below(anchor));
        assert_eq!(app.popups()[0].rect, Rect::new(0.0, 60.0, 100.0, 20.0));
    }

    #[test]
    fn drops_from_other_applications_reach_the_target() {
        let l = log();
        let mut b = Probe::new("b", &l);
        b.drop = true;
        let (mut app, _, _) = window(&l, Probe::new("a", &l), b);
        app.set_native_dnd(true);
        let t = Instant::now();
        let over_b = Point::new(5.0, 25.0);
        app.handle(
            Event::DragEnter {
                pos: over_b,
                payload: text_payload(""),
            },
            t,
        );
        assert!(app.drag_target_accepts());
        app.handle(Event::DragMove(Point::new(5.0, 5.0)), t);
        assert!(!app.drag_target_accepts());
        app.handle(Event::DragMove(over_b), t);
        app.handle(
            Event::Drop {
                pos: over_b,
                payload: text_payload("x"),
            },
            t,
        );
        assert!(!app.drag_target_accepts());
        app.handle(
            Event::DragEnter {
                pos: over_b,
                payload: text_payload(""),
            },
            t,
        );
        app.handle(Event::DragLeave, t);
        assert!(app.render().is_empty(), "no drag label inside the window");
        assert_eq!(
            take(&l),
            [
                "b:drag-enter",
                "b:drag-leave",
                "b:drag-enter",
                "b:drop-x",
                "b:drag-enter",
                "b:drag-leave"
            ]
        );
    }

    #[test]
    fn native_drags_go_through_the_compositor() {
        let l = log();
        let mut a = Probe::new("a", &l);
        a.drag = true;
        a.capture = true;
        let mut b = Probe::new("b", &l);
        b.drop = true;
        let (mut app, _, _) = window(&l, a, b);
        app.set_native_dnd(true);
        let t = Instant::now();
        app.handle(Event::PointerMove(Point::new(5.0, 5.0)), t);
        press_at(&mut app, 5.0, 5.0, true, t);
        app.handle(Event::PointerMove(Point::new(5.0, 9.0)), t);
        let start = app.take_drag_start();
        assert_eq!(start.map(|p| p.data), Some("a".to_string()));
        assert_eq!(app.take_drag_start(), None);
        app.handle(Event::PointerLeave, t);
        let over_b = Point::new(5.0, 25.0);
        app.handle(
            Event::DragEnter {
                pos: over_b,
                payload: text_payload(""),
            },
            t,
        );
        assert!(app.render().is_empty(), "the compositor shows the label");
        app.handle(
            Event::Drop {
                pos: over_b,
                payload: text_payload("a"),
            },
            t,
        );
        app.handle(Event::DragEnd, t);
        let events = take(&l);
        assert!(events.contains(&"b:drop-a".to_string()), "{events:?}");
        assert!(events.contains(&"a:release-out".to_string()), "{events:?}");
        // The pointer works normally again.
        app.handle(Event::PointerMove(Point::new(5.0, 5.0)), t);
        assert_eq!(take(&l), ["a:enter"]);
    }

    #[test]
    fn drag_icon_holds_the_label_at_its_offset() {
        let l = log();
        let (mut app, _, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        let (icon, size) = app
            .render_drag_icon(&text_payload("Datei"))
            .unwrap_or_else(|| panic!("icon"));
        assert_eq!(
            (icon.width() as f32, icon.height() as f32),
            (size.w, size.h)
        );
        assert_eq!(icon.pixel(0, 0).map(|c| c.alpha()), Some(0));
        let label = icon.pixel(DRAG_LABEL_OFFSET as u32 + 4, DRAG_LABEL_OFFSET as u32 + 4);
        assert_eq!(label.map(|c| c.alpha()), Some(0xff));
    }

    #[test]
    fn primary_selection_is_offered_once() {
        let l = log();
        let (mut app, a, _) = window(&l, Probe::new("a", &l), Probe::new("b", &l));
        app.with_widget::<Probe, _>(a, |_, cx| cx.set_primary("eins".into()));
        assert_eq!(app.take_primary().as_deref(), Some("eins"));
        assert_eq!(app.take_primary(), None);
        // The same text again is no new offer.
        app.with_widget::<Probe, _>(a, |_, cx| cx.set_primary("eins".into()));
        assert_eq!(app.take_primary(), None);
        app.set_primary_contents(Some("zwei".into()));
        let seen = app.with_widget::<Probe, _>(a, |_, cx| cx.primary());
        assert_eq!(seen.flatten().as_deref(), Some("zwei"));
        assert_eq!(app.take_primary(), None);
    }
}

#[cfg(test)]
mod reader_tests {
    use super::*;
    use crate::layout::Flex;
    use crate::widgets::testkit::{key, typed, Clock};
    use crate::widgets::{Button, Label, ListView, Switch, TextField, VecModel, VecRow};

    fn window() -> (App, WidgetId) {
        let theme = Theme {
            speak: true,
            ..Theme::default()
        };
        let app = App::new(theme, Size::new(400.0, 400.0), 1.0);
        let mut app = app.unwrap_or_else(|| panic!("no window"));
        let root = app.add(Flex::column());
        app.set_root(root);
        app.handle(Event::WindowFocus(true), Instant::now());
        (app, root)
    }

    #[test]
    fn the_focus_is_read_with_its_label_and_state() {
        let (mut app, root) = window();
        let row = app.add_child(root, Flex::row());
        app.add_child(row, Label::new("Mausrad umkehren"));
        let switch = app.add_child(row, Switch::new(""));
        let button = app.add_child(root, Button::new("&Schließen"));
        let mut clock = Clock::new();
        app.set_focus(Some(switch));
        assert_eq!(
            app.take_words().as_deref(),
            Some("Mausrad umkehren, Schalter, Aus")
        );
        assert_eq!(app.take_words(), None);
        key(&mut app, Keysym::SPACE, Modifiers::default(), clock.tick());
        assert_eq!(app.take_words().as_deref(), Some("An"));
        key(&mut app, Keysym::TAB, Modifiers::default(), clock.tick());
        assert_eq!(app.focus(), Some(button));
        assert_eq!(app.take_words().as_deref(), Some("Schließen, Knopf"));
    }

    #[test]
    fn rows_and_typed_letters_are_read() {
        let (mut app, root) = window();
        let rows = vec![VecRow::new(&["Musik", "3 GiB"]), VecRow::new(&["Bilder"])];
        let list = app.add_child(root, ListView::new(VecModel::new(rows)));
        let field = app.add_child(root, TextField::new("").password(true));
        let mut clock = Clock::new();
        app.set_focus(Some(list));
        app.take_words();
        key(&mut app, Keysym::END, Modifiers::default(), clock.tick());
        assert_eq!(app.take_words().as_deref(), Some("Bilder"));
        app.set_focus(Some(field));
        app.take_words();
        typed(&mut app, "x", clock.tick());
        // Nobody hears a password.
        assert_eq!(app.take_words().as_deref(), Some("*"));
    }

    #[test]
    fn the_ends_of_a_slider_are_not_its_name() {
        let (mut app, root) = window();
        let row = app.add_child(root, Flex::row());
        app.add_child(row, Label::new("Tempo"));
        let line = app.add_child(row, Flex::row());
        app.add_child(line, Label::new("Langsam"));
        let slider = app.add_child(line, crate::widgets::Slider::new(0.0, 4.0, 1.0));
        app.add_child(line, Label::new("Schnell"));
        app.set_focus(Some(slider));
        assert_eq!(app.take_words().as_deref(), Some("Tempo, Regler, 25 %"));
    }

    #[test]
    fn nothing_is_collected_unless_wanted() {
        let (mut app, root) = window();
        app.set_theme(Theme::default());
        let button = app.add_child(root, Button::new("Gut"));
        app.set_focus(Some(button));
        assert_eq!(app.take_words(), None);
    }
}
