// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The category list on the left: tall rows with a 24 px icon, so the
//! fourteen categories read at a glance. While searching it shows the hits,
//! each with the category as a second, dimmer line.

use orbit_i18n::tr;
use orbit_kit::app::Cx;
use orbit_kit::event::{Keysym, MouseButton};
use orbit_kit::geom::{Rect, Size};
use orbit_kit::painter::{Align, Painter};
use orbit_kit::speech::Speech;
use orbit_kit::widget::{ActionKind, PaintCx, Response, Widget, WidgetEvent};

/// Row height of a plain category row.
const ROW: f32 = 32.0;
/// Row height of a hit with a second line.
const ROW_TWO: f32 = 40.0;
const ICON: f32 = 24.0;
/// Inner gap between the list edge and the rows.
const INSET: f32 = 4.0;
/// A list narrower than this shows the icons alone.
const ICONS_ONLY: f32 = 120.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub icon: String,
    pub label: String,
    /// Second line, the category of a search hit.
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Sidebar {
    items: Vec<Item>,
    selected: Option<usize>,
    hover: Option<usize>,
    placeholder: String,
}

/// The row after a navigation key, `None` for other keys.
pub fn navigate(key: Keysym, current: Option<usize>, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    let next = match key {
        Keysym::UP => current.map_or(last, |c| c.saturating_sub(1)),
        Keysym::DOWN => current.map_or(0, |c| (c + 1).min(last)),
        Keysym::HOME | Keysym::PAGE_UP => 0,
        Keysym::END | Keysym::PAGE_DOWN => last,
        _ => return None,
    };
    Some(next)
}

impl Sidebar {
    pub fn new(items: Vec<Item>, selected: Option<usize>) -> Self {
        Self {
            items,
            selected,
            hover: None,
            placeholder: String::new(),
        }
    }

    /// Text shown when there are no items (no search hits).
    pub fn placeholder(mut self, text: &str) -> Self {
        self.placeholder = text.to_owned();
        self
    }

    pub fn set_placeholder(&mut self, cx: &mut Cx<'_>, text: &str) {
        self.placeholder = text.to_owned();
        cx.request_paint();
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn set_items(&mut self, cx: &mut Cx<'_>, items: Vec<Item>, selected: Option<usize>) {
        self.items = items;
        self.selected = selected.filter(|&s| s < self.items.len());
        self.hover = None;
        cx.request_layout();
        cx.request_paint();
    }

    pub fn select(&mut self, cx: &mut Cx<'_>, index: Option<usize>) {
        let index = index.filter(|&i| i < self.items.len());
        if self.selected != index {
            self.selected = index;
            cx.request_paint();
        }
    }

    fn row_height(&self) -> f32 {
        if self.items.iter().any(|i| i.detail.is_some()) {
            ROW_TWO
        } else {
            ROW
        }
    }

    fn row_rect(&self, area: Rect, index: usize) -> Rect {
        let h = self.row_height();
        Rect::new(
            area.x + INSET,
            area.y + INSET + index as f32 * h,
            (area.w - 2.0 * INSET).max(0.0),
            h,
        )
    }

    fn row_at(&self, area: Rect, y: f32) -> Option<usize> {
        let rel = y - area.y - INSET;
        if rel < 0.0 {
            return None;
        }
        let i = (rel / self.row_height()) as usize;
        (i < self.items.len()).then_some(i)
    }

    /// What the icon under the pointer stands for, where there is no name.
    fn name(&self, cx: &mut Cx<'_>) {
        let name = self
            .hover
            .filter(|_| cx.rect().w < ICONS_ONLY)
            .and_then(|i| self.items.get(i))
            .map(|i| i.label.clone());
        cx.set_tooltip(name);
    }

    fn pick(&mut self, cx: &mut Cx<'_>, index: usize) {
        self.select(cx, Some(index));
        cx.emit(ActionKind::Selected(Some(index)));
    }
}

impl Widget for Sidebar {
    fn speech(&self) -> Option<Speech> {
        let item = self.selected.and_then(|i| self.items.get(i));
        let state = match item {
            Some(i) => match &i.detail {
                Some(detail) => format!("{}, {detail}", i.label),
                None => i.label.clone(),
            },
            None if self.items.is_empty() => self.placeholder.clone(),
            None => String::new(),
        };
        Some(Speech::new("", tr("Seiten"), state))
    }

    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        let h = 2.0 * INSET + self.items.len().max(1) as f32 * self.row_height();
        Size::new(avail.w.min(280.0), h)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme().clone();
        let (pal, m, fonts) = (&theme.palette, &theme.metrics, &theme.fonts);
        let area = cx.rect;
        if self.items.is_empty() {
            let r = Rect::new(area.x + 12.0, area.y + INSET, area.w - 24.0, ROW);
            p.text(r, &self.placeholder, fonts.ui, pal.text_dim, Align::Start);
            return;
        }
        for (i, item) in self.items.iter().enumerate() {
            let r = self.row_rect(area, i);
            if !p.visible(r) {
                continue;
            }
            let selected = self.selected == Some(i);
            if selected {
                let look = theme.row_selection(cx.focused, cx.window_active);
                p.row_selection(r, m.radius, &look, false, false);
            } else if self.hover == Some(i) && !cx.disabled {
                p.round_rect(r, m.radius, orbit_kit::painter::Fill::Solid(pal.hover));
            }
            let strip = area.w < ICONS_ONLY;
            let inset = if strip {
                ((r.w - ICON) / 2.0).round()
            } else {
                8.0
            };
            let icon = Rect::new(r.x + inset, r.y + ((r.h - ICON) / 2.0).round(), ICON, ICON);
            p.icon(icon, &item.icon, if cx.disabled { 0.5 } else { 1.0 });
            let tx = icon.right() + 8.0;
            let text_rect =
                |top: f32, h: f32| Rect::new(tx, top, (r.right() - tx - 8.0).max(0.0), h);
            let color = if selected {
                pal.selection_text
            } else {
                pal.text
            };
            match &item.detail {
                _ if strip => {}
                Some(detail) => {
                    p.text(
                        text_rect(r.y + 3.0, 18.0),
                        &item.label,
                        fonts.ui,
                        color,
                        Align::Start,
                    );
                    p.text(
                        text_rect(r.y + 21.0, 16.0),
                        detail,
                        fonts.small,
                        pal.text_dim,
                        Align::Start,
                    );
                }
                None => p.text(
                    text_rect(r.y, r.h),
                    &item.label,
                    fonts.ui,
                    color,
                    Align::Start,
                ),
            }
            if selected && cx.focus_visible {
                p.focus_ring(r, m.radius);
            }
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let area = cx.rect();
        match event {
            WidgetEvent::PointerMove(pos) => {
                let h = self.row_at(area, pos.y);
                if h != self.hover {
                    self.hover = h;
                    self.name(cx);
                    cx.request_paint();
                }
                Response::Handled
            }
            WidgetEvent::PointerLeave => {
                if self.hover.take().is_some() {
                    self.name(cx);
                    cx.request_paint();
                }
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(i) = self.row_at(area, pos.y) {
                    self.pick(cx, i);
                }
                Response::Handled
            }
            WidgetEvent::Key(k) if k.pressed => {
                match navigate(k.keysym, self.selected, self.items.len()) {
                    Some(i) => {
                        self.pick(cx, i);
                        Response::Handled
                    }
                    None => Response::Ignored,
                }
            }
            WidgetEvent::FocusIn(_) | WidgetEvent::FocusOut => {
                cx.request_paint();
                Response::Ignored
            }
            _ => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_move_within_the_list() {
        assert_eq!(navigate(Keysym::DOWN, None, 3), Some(0));
        assert_eq!(navigate(Keysym::DOWN, Some(2), 3), Some(2));
        assert_eq!(navigate(Keysym::UP, Some(0), 3), Some(0));
        assert_eq!(navigate(Keysym::UP, None, 3), Some(2));
        assert_eq!(navigate(Keysym::END, Some(0), 3), Some(2));
        assert_eq!(navigate(Keysym::HOME, Some(2), 3), Some(0));
        assert_eq!(navigate(Keysym::SPACE, Some(1), 3), None);
        assert_eq!(navigate(Keysym::DOWN, None, 0), None);
    }

    #[test]
    fn rows_are_hit_by_their_band() {
        let items = (0..3)
            .map(|i| Item {
                icon: String::new(),
                label: format!("{i}"),
                detail: None,
            })
            .collect();
        let s = Sidebar::new(items, None);
        let area = Rect::new(0.0, 0.0, 200.0, 200.0);
        assert_eq!(s.row_at(area, 2.0), None);
        assert_eq!(s.row_at(area, INSET + 1.0), Some(0));
        assert_eq!(s.row_at(area, INSET + ROW + 1.0), Some(1));
        assert_eq!(s.row_at(area, INSET + 3.0 * ROW + 1.0), None);
    }
}
