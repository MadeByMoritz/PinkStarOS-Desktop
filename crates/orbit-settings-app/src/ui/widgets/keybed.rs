// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Scalable keyboard geometry. Painting and picking use the same rectangles.
use orbit_kit::app::Cx;
use orbit_kit::event::MouseButton;
use orbit_kit::geom::{Point, Rect, Size};
use orbit_kit::painter::{Align, Fill, Painter};
use orbit_kit::widget::{ActionKind, PaintCx, Response, Widget, WidgetEvent};
use orbit_settings::Keyboard;
use std::collections::{BTreeMap, BTreeSet};

const ROWS: [&[u32]; 6] = [
    &[1, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 87, 88, 111],
    &[41, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 124, 14],
    &[15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 43],
    &[58, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 28],
    &[42, 86, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 89, 54, 103],
    &[
        29, 125, 56, 94, 123, 57, 122, 92, 93, 100, 97, 105, 108, 106,
    ],
];
#[derive(Default)]
pub struct Keybed {
    caps: BTreeMap<u32, String>,
    changed: BTreeSet<u32>,
    pub selected: Option<u32>,
    hover: Option<u32>,
}
impl Keybed {
    pub fn mapped(&self, code: u32) -> bool {
        self.changed.contains(&code)
    }
    pub fn caption(&self, code: u32) -> Option<String> {
        self.caps.get(&code).cloned()
    }
    pub fn load(&mut self, k: &Keyboard, group: u32) {
        let jis = k
            .layouts
            .get(group as usize)
            .is_some_and(|name| name == "jp")
            || k.model.contains("jis");
        let kr = k
            .layouts
            .get(group as usize)
            .is_some_and(|name| name == "kr");
        self.caps = k.keycaps(group);
        self.caps.retain(|code, _| match code {
            89 | 92 | 93 | 94 | 124 => jis,
            86 => !jis && k.model != "pc104",
            122 | 123 => kr,
            _ => true,
        });
        self.changed = k.remap.keys().filter_map(|s| s.parse().ok()).collect();
    }
    fn keys(&self, r: Rect) -> Vec<(u32, Rect)> {
        let mut keys = Vec::new();
        let w = (r.w - 20.0).clamp(1.0, 850.0);
        let h = (r.h - 22.0) / 6.0;
        for (i, row) in ROWS.iter().enumerate() {
            let units = |code: u32| match code {
                57 => {
                    if self.caps.contains_key(&94) {
                        2.6
                    } else {
                        5.6
                    }
                }
                28 | 42 => 1.9,
                54 => 1.5,
                15 | 58 | 14 => 1.55,
                29 | 97 | 56 | 100 => 1.22,
                1 | 111 => 1.45,
                94 | 92 | 93 => 1.32,
                _ => 1.0,
            };
            let row: Vec<_> = row
                .iter()
                .copied()
                .filter(|n| self.caps.contains_key(n))
                .collect();
            let step = w / row.iter().copied().map(units).sum::<f32>().max(1.0);
            let mut x = r.x + (r.w - w) * 0.5;
            let y = r.y + 9.0 + h * i as f32 + if i == 0 { 0.0 } else { 4.0 };
            for code in row {
                let end = x + units(code) * step;
                keys.push((
                    code,
                    Rect::new(
                        x.round() + 2.0,
                        y.round() + 2.0,
                        (end.round() - x.round() - 4.0).max(1.0),
                        h.round() - 5.0,
                    ),
                ));
                x = end;
            }
        }
        keys
    }
    fn at(&self, r: Rect, pos: Point) -> Option<u32> {
        self.keys(r)
            .into_iter()
            .find(|(_, key)| key.contains(pos))
            .map(|(code, _)| code)
    }
}
impl Widget for Keybed {
    fn measure(&mut self, _: &mut Cx<'_>, avail: Size) -> Size {
        let w = if avail.w.is_finite() { avail.w } else { 620.0 };
        Size::new(w, (w * 0.42).clamp(206.0, 326.0))
    }
    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let t = p.theme().clone();
        let c = &t.palette;
        let r = cx.rect;
        p.round_rect(r, 10.0, Fill::Solid(c.ink));
        p.outline(r, 10.0, c.outline);
        for (code, rect) in self.keys(r) {
            let Some(label) = self.caps.get(&code) else {
                continue;
            };
            let selected = self.selected == Some(code);
            let hot = self.hover == Some(code);
            let special = !matches!(code,2..=13|16..=27|30..=41|43..=53|89|124);
            let face = if selected {
                c.wine.mix(c.pink, 0.42)
            } else if hot {
                c.ink.mix(c.white, 0.33)
            } else if special {
                c.ink.mix(c.white, 0.105)
            } else {
                c.ink.mix(c.white, 0.19)
            };
            let top = Rect::new(rect.x, rect.y, rect.w, rect.h - 3.0);
            p.round_rect(
                rect,
                5.0,
                Fill::Solid(if selected {
                    c.wine
                } else {
                    face.mix(c.ink, 0.65)
                }),
            );
            p.round_rect(
                top,
                4.0,
                Fill::Vertical(&[(0.0, face.mix(c.white, 0.075)), (1.0, face)]),
            );
            p.outline(
                top,
                4.0,
                if selected || hot {
                    c.pink
                } else {
                    face.mix(c.white, 0.16)
                },
            );
            let label = match label.as_str() {
                "Delete" | "DELE" => "Del",
                "Escape" | "ESC" => "Esc",
                "&&" => "&",
                "␣" => "",
                other => other,
            };
            let font = if label.chars().count() > 1 {
                t.fonts.small
            } else {
                t.fonts.ui_bold
            };
            p.push_clip(top);
            p.text(
                top,
                label,
                font,
                if selected {
                    c.white
                } else {
                    c.white.mix(c.ink, 0.08)
                },
                Align::Center,
            );
            if label.is_empty() {
                p.round_rect(
                    Rect::new(
                        top.x + top.w * 0.32,
                        top.y + top.h * 0.65,
                        top.w * 0.36,
                        2.0,
                    ),
                    1.0,
                    Fill::Solid(c.white.mix(c.ink, 0.6)),
                );
            }
            if self.changed.contains(&code) {
                p.round_rect(
                    Rect::new(top.right() - 7.0, top.y + 3.0, 4.0, 4.0),
                    2.0,
                    Fill::Solid(c.pink_light),
                );
            }
            p.pop_clip();
        }
    }
    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(code) = self.at(cx.rect(), pos) {
                    self.selected = Some(code);
                    cx.emit(ActionKind::Selected(Some(code as usize)));
                    cx.request_paint();
                }
            }
            WidgetEvent::PointerMove(pos) => {
                let hit = self.at(cx.rect(), pos);
                if self.hover != hit {
                    self.hover = hit;
                    cx.request_paint();
                }
            }
            WidgetEvent::PointerLeave => {
                self.hover = None;
                cx.request_paint();
            }
            _ => return Response::Ignored,
        }
        Response::Handled
    }
}
