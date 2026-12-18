// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A host without a display server: keeps one app per surface and
//! composes them on a background like the compositor would, for previews,
//! measurements and tests.
//!
//! Surfaces along the bottom edge (the panel) get an app as large as the
//! screen with their content at the bottom, so the popups they open have
//! the room they get as popup surfaces on a real compositor.

use std::collections::BTreeMap;
use std::time::Instant;

use orbit_kit::event::{Event, MouseButton};
use orbit_kit::geom::{Point, Rect, Size};
use orbit_kit::tiny_skia::{Pixmap, PixmapPaint, Transform};
use orbit_kit::App;

use crate::surface::{Anchor, SurfaceId, SurfaceSpec, Surfaces};
use crate::ui::common::shell_theme;

struct Entry {
    spec: SurfaceSpec,
    app: App,
    /// Order of showing, for stacking.
    serial: u64,
}

pub struct Headless {
    screen: Size,
    scale: f32,
    animations: bool,
    surfaces: BTreeMap<SurfaceId, Entry>,
    serial: u64,
    /// Surface under the pointer, for leave events.
    hover: Option<SurfaceId>,
}

impl Headless {
    pub fn new(screen: Size, scale: f32, animations: bool) -> Self {
        Self {
            screen,
            scale,
            animations,
            surfaces: BTreeMap::new(),
            serial: 0,
            hover: None,
        }
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Size of the app backing a surface.
    fn app_size(&self, spec: &SurfaceSpec) -> Size {
        match spec.anchor {
            Anchor::BottomEdge { .. } | Anchor::TopEdge { .. } => self.screen,
            _ => spec.size,
        }
    }

    /// Logical rectangle of a surface's app on the screen.
    pub fn rect(&self, id: SurfaceId) -> Option<Rect> {
        let e = self.surfaces.get(&id)?;
        let size = e.app.surface_size();
        let (x, y) = match e.spec.anchor {
            Anchor::BottomEdge { .. } | Anchor::TopEdge { .. } => (0.0, 0.0),
            Anchor::TopCenter { gap } => (((self.screen.w - size.w) / 2.0).round(), gap),
            Anchor::BottomCenter { gap } => (
                ((self.screen.w - size.w) / 2.0).round(),
                self.screen.h - gap - size.h,
            ),
            Anchor::TopRight { margin } => (self.screen.w - size.w - margin, margin),
            Anchor::Center => (
                ((self.screen.w - size.w) / 2.0).round(),
                ((self.screen.h - size.h) / 2.0).round(),
            ),
        };
        Some(Rect::new(x, y, size.w, size.h))
    }

    /// Surfaces from bottom to top.
    fn stacking(&self) -> Vec<SurfaceId> {
        let mut ids: Vec<(bool, u64, SurfaceId)> = self
            .surfaces
            .iter()
            .map(|(id, e)| (e.spec.overlay, e.serial, *id))
            .collect();
        ids.sort();
        ids.into_iter().map(|(_, _, id)| id).collect()
    }

    /// The topmost surface that paints something at `p`.
    pub fn surface_at(&self, p: Point) -> Option<SurfaceId> {
        self.stacking().into_iter().rev().find(|id| {
            let Some(r) = self.rect(*id) else {
                return false;
            };
            if !r.contains(p) {
                return false;
            }
            // Transparent pixels let the pointer through, as input
            // regions do on the real compositor.
            let Some(e) = self.surfaces.get(id) else {
                return false;
            };
            let f = e.app.frame();
            let x = ((p.x - r.x) * self.scale) as u32;
            let y = ((p.y - r.y) * self.scale) as u32;
            f.pixel(
                x.min(f.width().saturating_sub(1)),
                y.min(f.height().saturating_sub(1)),
            )
            .is_some_and(|c| c.alpha() > 0)
        })
    }

    /// Send an event in screen coordinates to the surface under the
    /// pointer (pointer events) or to `focus` (keys).
    pub fn pointer(&mut self, p: Point, now: Instant) -> Option<SurfaceId> {
        self.render_all();
        let target = self.surface_at(p);
        if self.hover != target {
            if let Some(old) = self.hover {
                if let Some(e) = self.surfaces.get_mut(&old) {
                    e.app.handle(Event::PointerLeave, now);
                }
            }
            self.hover = target;
        }
        let id = target?;
        let r = self.rect(id)?;
        let e = self.surfaces.get_mut(&id)?;
        e.app
            .handle(Event::PointerMove(Point::new(p.x - r.x, p.y - r.y)), now);
        Some(id)
    }

    pub fn button(
        &mut self,
        p: Point,
        button: MouseButton,
        pressed: bool,
        now: Instant,
    ) -> Option<SurfaceId> {
        let id = self.pointer(p, now)?;
        let r = self.rect(id)?;
        let e = self.surfaces.get_mut(&id)?;
        e.app.handle(
            Event::PointerButton {
                pos: Point::new(p.x - r.x, p.y - r.y),
                button,
                pressed,
            },
            now,
        );
        Some(id)
    }

    pub fn click(&mut self, p: Point, button: MouseButton, now: Instant) -> Option<SurfaceId> {
        self.button(p, button, true, now);
        self.button(p, button, false, now)
    }

    pub fn event(&mut self, id: SurfaceId, event: Event, now: Instant) {
        if let Some(e) = self.surfaces.get_mut(&id) {
            e.app.handle(event, now);
        }
    }

    /// Screen position of a widget.
    pub fn widget_center(&self, id: SurfaceId, w: orbit_kit::WidgetId) -> Option<Point> {
        let r = self.rect(id)?;
        let wr = self.surfaces.get(&id)?.app.rect(w)?;
        let z = self.surfaces.get(&id)?.app.scale() / self.scale;
        Some(Point::new(
            r.x + (wr.x + wr.w / 2.0) * z,
            r.y + (wr.y + wr.h / 2.0) * z,
        ))
    }

    pub fn tick(&mut self, now: Instant) {
        for e in self.surfaces.values_mut() {
            e.app.tick(now);
        }
    }

    pub fn render_all(&mut self) {
        for e in self.surfaces.values_mut() {
            e.app.render();
        }
    }

    /// Render every surface and draw them over `background` (screen size
    /// in device pixels).
    pub fn compose(&mut self, background: &Pixmap) -> Pixmap {
        self.render_all();
        let mut out = background.clone();
        for id in self.stacking() {
            let (Some(r), Some(e)) = (self.rect(id), self.surfaces.get(&id)) else {
                continue;
            };
            out.draw_pixmap(
                (r.x * self.scale).round() as i32,
                (r.y * self.scale).round() as i32,
                e.app.frame().as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
        }
        out
    }

    /// Device pixels of the screen.
    pub fn device_size(&self) -> (u32, u32) {
        (
            (self.screen.w * self.scale).round() as u32,
            (self.screen.h * self.scale).round() as u32,
        )
    }
}

impl Surfaces for Headless {
    fn screen(&self) -> Size {
        self.screen
    }

    fn app(&mut self, id: SurfaceId) -> Option<&mut App> {
        self.surfaces.get_mut(&id).map(|e| &mut e.app)
    }

    fn show(&mut self, id: SurfaceId, spec: SurfaceSpec) -> Option<&mut App> {
        let size = self.app_size(&spec);
        if self.surfaces.contains_key(&id) {
            let e = self.surfaces.get_mut(&id)?;
            e.spec = spec;
            if e.app.surface_size() != size {
                e.app.handle(
                    Event::Resize {
                        w: size.w,
                        h: size.h,
                    },
                    Instant::now(),
                );
            }
            return Some(&mut e.app);
        }
        let app = App::new(shell_theme(self.animations), size, self.scale)?;
        self.serial += 1;
        self.surfaces.insert(
            id,
            Entry {
                spec,
                app,
                serial: self.serial,
            },
        );
        self.surfaces.get_mut(&id).map(|e| &mut e.app)
    }

    fn hide(&mut self, id: SurfaceId) {
        self.surfaces.remove(&id);
        if self.hover == Some(id) {
            self.hover = None;
        }
    }

    fn is_shown(&self, id: SurfaceId) -> bool {
        self.surfaces.contains_key(&id)
    }
}
