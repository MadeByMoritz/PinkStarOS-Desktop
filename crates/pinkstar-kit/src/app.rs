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

use crate::event::{Event, ImeEvent, KeyEvent, Keysym, Modifiers, MouseButton, ScrollDelta};
use crate::geom::{Damage, IRect, Point, Rect, Size};
use crate::painter::{Painter, Resources};
use crate::text::FontSpec;
use crate::theme::Theme;
use crate::widget::{
    Action, ActionKind, CursorShape, DragPayload, FocusReason, PaintCx, Response, Widget,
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
    source: WidgetId,
    pos: Point,
    target: Option<WidgetId>,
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
    clipboard_dirty: bool,
    cursor: CursorShape,
    now: Instant,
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

/// Device size of a logical surface size.
fn device_size(size: Size, scale: f32) -> (u32, u32) {
    let w = (size.w * scale).ceil().max(1.0) as u32;
    let h = (size.h * scale).ceil().max(1.0) as u32;
    (w, h)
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
            clipboard_dirty: false,
            cursor: CursorShape::Default,
            now,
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
        if self.drag.as_ref().is_some_and(|d| d.source == id) {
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

    fn damage_logical(&mut self, r: Rect) {
        if r.is_empty() {
            return;
        }
        self.damage.add(r.to_device_outer(self.scale));
    }

    /// Damage `r`, clipped by the clip rectangles of the widget's ancestors.
    fn damage_in(&mut self, id: WidgetId, r: Rect) {
        let mut r = r;
        let mut cur = self.parent(id);
        while let Some(p) = cur {
            let Some(n) = self.node(p) else {
                break;
            };
            if let Some(c) = n.clip {
                r = r.intersect(&c);
            }
            cur = n.parent;
        }
        self.damage_logical(r);
    }

    fn damage_widget(&mut self, id: WidgetId) {
        if let Some(rect) = self.node(id).map(|n| n.rect) {
            let outset = self.theme.metrics.paint_outset();
            self.damage_in(id, rect.inflate(outset));
        }
    }

    fn damage_all(&mut self) {
        self.damage.add_all();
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
        let size = self
            .with_widget(id, |w, cx| w.measure(cx, avail))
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
        let layers: Vec<(WidgetId, Placement)> =
            self.layers.iter().map(|l| (l.root, l.placement)).collect();
        for (root, placement) in layers {
            let size = self.measure(root, self.size);
            let rect = place_popup(placement, size, window);
            self.place(root, rect);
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

    fn traverse(&mut self, forward: bool) {
        let Some(root) = self.root else {
            return;
        };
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

    fn open_popup(
        &mut self,
        widget: Box<dyn Widget>,
        owner: Option<WidgetId>,
        placement: Placement,
        passive: bool,
    ) -> WidgetId {
        let id = self.alloc(widget);
        self.layers.push(Layer {
            root: id,
            owner,
            placement,
            passive,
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
            if let Some(rect) = self.node(layer.root).map(|n| n.rect) {
                self.damage_logical(rect.inflate(outset));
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
        self.close_tooltip();
        self.focus_visible = false;
        if self.top_menu().is_some() && !self.in_menu(pos) {
            // A click outside closes the menus and is used up by that, so
            // it does not also trigger whatever lies below.
            self.close_menus();
            return;
        }
        let clicks = match self.last_click {
            Some(c)
                if c.button == button
                    && self.now.saturating_duration_since(c.time) <= MULTI_CLICK_TIME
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
        if key.keysym == Keysym::ESCAPE && self.drag.is_some() {
            self.cancel_drag();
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
            let handled = self.send(menu, WidgetEvent::Key(key.clone())).handled();
            if !handled && key.keysym == Keysym::ESCAPE {
                self.close_popup(menu);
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
        let tab = key.keysym == Keysym::TAB || key.keysym == Keysym::ISO_LEFT_TAB;
        if tab && !key.mods.ctrl && !key.mods.alt {
            let forward = !(key.mods.shift || key.keysym == Keysym::ISO_LEFT_TAB);
            self.traverse(forward);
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
        let drag = self.drag.as_ref()?;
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
        self.drag = Some(Drag {
            payload,
            source,
            pos,
            target: None,
        });
        self.drag_move(pos);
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
        let id = self.open_popup(Box::new(Tooltip::new(text)), None, Placement::At(at), true);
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
        self.core.open_popup(widget, owner, placement, false)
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
        self.core.clipboard = Some(text);
        self.core.clipboard_dirty = true;
    }

    pub fn clipboard(&self) -> Option<String> {
        self.core.clipboard.clone()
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
    now: Instant,
    outset: f32,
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
}

impl App {
    /// An empty window of `size` logical pixels at `scale`.
    pub fn new(theme: Theme, size: Size, scale: f32) -> Option<App> {
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let (w, h) = device_size(size, scale);
        let frame = Pixmap::new(w, h)?;
        let mut core = Core::new(theme, size, scale, Instant::now());
        core.damage_all();
        Some(App { core, frame })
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
            .open_popup(Box::new(widget), None, placement, false);
        self.core.flush();
        id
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

    pub fn size(&self) -> Size {
        self.core.size
    }

    pub fn scale(&self) -> f32 {
        self.core.scale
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
        if !self.core.clipboard_dirty {
            return None;
        }
        self.core.clipboard_dirty = false;
        self.core.clipboard.clone()
    }

    /// Text of the current selection of the seat, for pasting.
    pub fn set_clipboard_contents(&mut self, text: Option<String>) {
        self.core.clipboard = text;
        self.core.clipboard_dirty = false;
    }

    // --- events and frames ---------------------------------------------

    pub fn handle(&mut self, event: Event, now: Instant) {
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
                        core.close_menus();
                        core.close_tooltip();
                        core.cancel_drag();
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
        }
        self.core.flush();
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
        let core = &mut self.core;
        let st = PaintState {
            focus: core.focus,
            hover: core.hover,
            window_active: core.window_active,
            focus_visible: core.focus_visible,
            mnemonics: core.mods.alt,
            now: core.now,
            outset: core.theme.metrics.paint_outset(),
        };
        let roots: Vec<WidgetId> = core
            .root
            .into_iter()
            .chain(core.layers.iter().map(|l| l.root))
            .collect();
        let drag = core.drag.as_ref().map(|d| (d.payload.clone(), d.pos));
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
                    if self.drag && !cx.dragging() {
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
}
