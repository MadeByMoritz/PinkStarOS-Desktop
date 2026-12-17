// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The list of what was copied, over the desktop. A click or Enter takes
//! an entry, Delete forgets it, Escape or a click beside the list leaves.

use std::sync::Arc;
use std::time::SystemTime;

use orbit_i18n::tr;
use orbit_kit::app::Cx;
use orbit_kit::event::{Keysym, MouseButton, ScrollDelta};
use orbit_kit::geom::{Point, Rect, Size};
use orbit_kit::painter::{Align, Painter};
use orbit_kit::speech::Speech;
use orbit_kit::theme::Rgba;
use orbit_kit::tiny_skia::Pixmap;
use orbit_kit::widget::{ActionKind, PaintCx, Response, Widget, WidgetEvent};
use orbit_shell::ui::common::{centered, popup_surface};

use crate::store::{Entry, Kind};

const WIDTH: f32 = 440.0;
const ROW: f32 = 58.0;
const HEAD: f32 = 40.0;
const PAD: f32 = 10.0;
/// Rows shown at once.
const ROWS: usize = 7;
/// Room for the panel and the shadow.
const BELOW: f32 = 58.0;
const BUTTON: f32 = 24.0;
const THUMB: Size = Size::new(72.0, 42.0);
/// Letters of a text that can ever be seen.
const LETTERS: usize = 240;

/// An entry as it is shown.
pub struct Row {
    pub id: u64,
    icon: &'static str,
    lines: [String; 2],
    thumb: Option<Arc<Pixmap>>,
    pinned: bool,
}

impl Row {
    pub fn new(entry: &Entry) -> Self {
        let (icon, lines) = match entry.kind() {
            Kind::Text(text) => {
                let cut: String = text.trim().chars().take(LETTERS).collect();
                let mut lines = cut.lines().map(str::trim).filter(|l| !l.is_empty());
                let first = lines.next().unwrap_or_default().to_owned();
                ("edit-paste", [first, lines.collect::<Vec<_>>().join(" ")])
            }
            Kind::Files(names) => {
                let count = match names.len() {
                    1 => tr("Eine Datei").to_owned(),
                    n => orbit_i18n::tr!("{n} Dateien", n = n),
                };
                ("edit-copy", [names.join(", "), count])
            }
            Kind::Picture => ("image-x-generic", [tr("Bild").to_owned(), String::new()]),
        };
        let thumb = match entry.kind() {
            Kind::Picture => entry.picture().and_then(thumbnail),
            _ => None,
        };
        let mut lines = lines;
        if let Some((_, (w, h))) = &thumb {
            lines[1] = format!("{w} × {h}");
        }
        Self {
            id: entry.id,
            icon,
            lines,
            thumb: thumb.map(|(p, _)| p),
            pinned: entry.pinned,
        }
    }
}

/// A small picture and the size of the whole one.
fn thumbnail(data: &[u8]) -> Option<(Arc<Pixmap>, (u32, u32))> {
    let image = image::load_from_memory(data).ok()?;
    let size = (image.width(), image.height());
    // Twice as large, for screens with a scale.
    let small = image
        .thumbnail(THUMB.w as u32 * 2, THUMB.h as u32 * 2)
        .into_rgba8();
    let mut out = Pixmap::new(small.width(), small.height())?;
    for (to, from) in out.pixels_mut().iter_mut().zip(small.pixels()) {
        let [r, g, b, a] = from.0;
        *to = orbit_kit::tiny_skia::ColorU8::from_rgba(r, g, b, a).premultiply();
    }
    Some((Arc::new(out), size))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Beside,
    Head,
    Clear,
    Row(usize),
    Pin(usize),
    Remove(usize),
}

/// What the user wants, as the command of the action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wish {
    Leave,
    Clear,
    Take(u64),
    Pin(u64),
    Remove(u64),
}

impl Wish {
    fn command(&self) -> String {
        match self {
            Wish::Leave => "leave".into(),
            Wish::Clear => "clear".into(),
            Wish::Take(id) => format!("take {id}"),
            Wish::Pin(id) => format!("pin {id}"),
            Wish::Remove(id) => format!("remove {id}"),
        }
    }

    pub fn of(action: &ActionKind) -> Option<Self> {
        let ActionKind::Menu(command) = action else {
            return None;
        };
        let (verb, id) = match command.split_once(' ') {
            Some((verb, id)) => (verb, id.parse().ok()?),
            None => (command.as_str(), 0),
        };
        Some(match verb {
            "take" => Wish::Take(id),
            "pin" => Wish::Pin(id),
            "remove" => Wish::Remove(id),
            "clear" => Wish::Clear,
            _ => Wish::Leave,
        })
    }
}

pub struct Board {
    rows: Vec<Row>,
    chosen: usize,
    /// First row shown.
    top: usize,
    hover: Spot,
}

impl Board {
    pub fn new(rows: Vec<Row>) -> Self {
        Self {
            rows,
            chosen: 0,
            top: 0,
            hover: Spot::Beside,
        }
    }

    pub fn set_rows(&mut self, cx: &mut Cx<'_>, rows: Vec<Row>) {
        self.rows = rows;
        self.choose(cx, self.chosen);
        cx.request_paint();
    }

    fn shown(&self) -> usize {
        self.rows.len().clamp(1, ROWS)
    }

    fn panel(&self, area: Rect) -> Rect {
        let h = HEAD + self.shown() as f32 * ROW + PAD;
        let w = WIDTH.min(area.w - 16.0);
        Rect::new(
            (area.x + (area.w - w) / 2.0).round(),
            (area.bottom() - BELOW - h).max(area.y + 8.0).round(),
            w,
            h,
        )
    }

    fn row_rect(&self, area: Rect, i: usize) -> Rect {
        let p = self.panel(area);
        Rect::new(
            p.x + 6.0,
            p.y + HEAD + i.saturating_sub(self.top) as f32 * ROW,
            p.w - 12.0,
            ROW - 4.0,
        )
    }

    /// The two buttons of a row: pin and forget.
    fn buttons(row: Rect) -> [Rect; 2] {
        let y = row.y + (row.h - BUTTON) / 2.0;
        [2.0, 1.0].map(|n| Rect::new(row.right() - n * (BUTTON + 4.0) - 2.0, y, BUTTON, BUTTON))
    }

    fn clear_rect(&self, area: Rect) -> Rect {
        let p = self.panel(area);
        Rect::new(p.right() - BUTTON - 12.0, p.y + 8.0, BUTTON, BUTTON)
    }

    fn spot(&self, area: Rect, at: Point) -> Spot {
        if !self.panel(area).contains(at) {
            return Spot::Beside;
        }
        if self.clear_rect(area).contains(at) && !self.rows.is_empty() {
            return Spot::Clear;
        }
        let last = (self.top + ROWS).min(self.rows.len());
        for i in self.top..last {
            let row = self.row_rect(area, i);
            if row.contains(at) {
                let [pin, remove] = Self::buttons(row);
                return match () {
                    () if pin.contains(at) => Spot::Pin(i),
                    () if remove.contains(at) => Spot::Remove(i),
                    () => Spot::Row(i),
                };
            }
        }
        Spot::Head
    }

    fn choose(&mut self, cx: &mut Cx<'_>, i: usize) {
        self.chosen = i.min(self.rows.len().saturating_sub(1));
        let most = self.rows.len().saturating_sub(ROWS);
        self.top = self
            .top
            .clamp((self.chosen + 1).saturating_sub(ROWS), self.chosen)
            .min(most);
        cx.request_paint();
    }

    fn scroll(&mut self, cx: &mut Cx<'_>, rows: isize) {
        let most = self.rows.len().saturating_sub(ROWS);
        self.top = self.top.saturating_add_signed(rows).min(most);
        cx.request_paint();
    }

    fn wish(&self, cx: &mut Cx<'_>, make: fn(u64) -> Wish, i: usize) {
        if let Some(row) = self.rows.get(i) {
            cx.emit(ActionKind::Menu(make(row.id).command()));
        }
    }
}

/// A text that ends in "…" when it is too long.
fn fit(p: &mut Painter<'_>, text: &str, font: orbit_kit::text::FontSpec, width: f32) -> String {
    if p.measure(text, font) <= width {
        return text.to_owned();
    }
    let letters: Vec<char> = text.chars().collect();
    let (mut low, mut high) = (0, letters.len());
    while low < high {
        let middle = (low + high).div_ceil(2);
        let cut: String = letters[..middle].iter().chain(['…'].iter()).collect();
        if p.measure(&cut, font) <= width {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    letters[..low].iter().chain(['…'].iter()).collect()
}

impl Widget for Board {
    fn speech(&self) -> Option<Speech> {
        let state = self.rows.get(self.chosen).map(|r| r.lines.join(" "));
        Some(Speech::new(
            "",
            tr("Zwischenablage"),
            state.unwrap_or_default(),
        ))
    }

    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        avail
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme().clone();
        let pal = &theme.palette;
        let panel = self.panel(cx.rect);
        popup_surface(p, panel);
        let head = Rect::new(panel.x + 16.0, panel.y + 8.0, panel.w - 60.0, 24.0);
        p.text(
            head,
            tr("Zwischenablage"),
            theme.fonts.heading,
            pal.text,
            Align::Start,
        );
        if self.rows.is_empty() {
            let r = Rect::new(panel.x, panel.y + HEAD, panel.w, ROW);
            p.text(
                r,
                tr("Noch nichts kopiert"),
                theme.fonts.ui,
                pal.text_dim,
                Align::Center,
            );
            return;
        }
        let button = |p: &mut Painter<'_>, r: Rect, icon: &str, hot: bool, opacity: f32| {
            if hot {
                p.round_rect(
                    r,
                    4.0,
                    orbit_kit::painter::Fill::Solid(pal.white.with_alpha(30)),
                );
            }
            p.icon(centered(r, 16.0), icon, opacity);
        };
        button(
            p,
            self.clear_rect(cx.rect),
            "edit-clear",
            self.hover == Spot::Clear,
            1.0,
        );
        let last = (self.top + ROWS).min(self.rows.len());
        for i in self.top..last {
            let r = self.row_rect(cx.rect, i);
            let here =
                matches!(self.hover, Spot::Row(n) | Spot::Pin(n) | Spot::Remove(n) if n == i);
            if i == self.chosen {
                p.row_selection(r, 4.0, &theme.row_selection(true, true), false, false);
            } else if here {
                p.round_rect(r, 4.0, orbit_kit::painter::Fill::Solid(pal.hover));
            }
            let row = &self.rows[i];
            let mut x = r.x + 10.0;
            match &row.thumb {
                Some(t) => {
                    let k = (THUMB.w / t.width() as f32).min(THUMB.h / t.height() as f32);
                    let (w, h) = (t.width() as f32 * k, t.height() as f32 * k);
                    let at = Rect::new(
                        (x + (THUMB.w - w) / 2.0).round(),
                        (r.y + (r.h - h) / 2.0).round(),
                        w.round(),
                        h.round(),
                    );
                    p.image(at, t, 1.0);
                    x += THUMB.w + 10.0;
                }
                None => {
                    p.icon(
                        Rect::new(x, r.y + (r.h - 24.0) / 2.0, 24.0, 24.0),
                        row.icon,
                        0.9,
                    );
                    x += 34.0;
                }
            }
            let buttons = Self::buttons(r);
            let width = buttons[0].x - 8.0 - x;
            let (one, two) = (theme.fonts.ui, theme.fonts.small);
            let first = fit(p, &row.lines[0], one, width);
            let second = fit(p, &row.lines[1], two, width);
            let both = !second.is_empty();
            let y = if both { r.y + 7.0 } else { r.y };
            let h = if both { 22.0 } else { r.h };
            p.text(
                Rect::new(x, y, width, h),
                &first,
                one,
                pal.text,
                Align::Start,
            );
            if both {
                let at = Rect::new(x, r.y + 28.0, width, 18.0);
                p.text(at, &second, two, pal.text_dim, Align::Start);
            }
            if here || row.pinned || i == self.chosen {
                let icon = if row.pinned { "starred" } else { "non-starred" };
                button(p, buttons[0], icon, self.hover == Spot::Pin(i), 1.0);
            }
            if here || i == self.chosen {
                button(
                    p,
                    buttons[1],
                    "edit-delete",
                    self.hover == Spot::Remove(i),
                    1.0,
                );
            }
        }
        // How far down the list is.
        if self.rows.len() > ROWS {
            let all = ROWS as f32 * ROW - 4.0;
            let part = ROWS as f32 / self.rows.len() as f32;
            let at = self.top as f32 / self.rows.len() as f32;
            let bar = Rect::new(
                panel.right() - 5.0,
                panel.y + HEAD + at * all,
                3.0,
                part * all,
            );
            let color: Rgba = pal.white.with_alpha(70);
            p.round_rect(bar, 1.5, orbit_kit::painter::Fill::Solid(color));
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let area = cx.rect();
        match event {
            WidgetEvent::PointerMove(at) => {
                let spot = self.spot(area, at);
                if spot != self.hover {
                    self.hover = spot;
                    cx.request_paint();
                }
            }
            WidgetEvent::PointerLeave => {
                self.hover = Spot::Beside;
                cx.request_paint();
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => match self.spot(area, pos) {
                Spot::Beside => cx.emit(ActionKind::Menu(Wish::Leave.command())),
                Spot::Head => {}
                Spot::Clear => cx.emit(ActionKind::Menu(Wish::Clear.command())),
                Spot::Row(i) => self.wish(cx, Wish::Take, i),
                Spot::Pin(i) => self.wish(cx, Wish::Pin, i),
                Spot::Remove(i) => self.wish(cx, Wish::Remove, i),
            },
            WidgetEvent::Press { pos, .. } => {
                if self.spot(area, pos) == Spot::Beside {
                    cx.emit(ActionKind::Menu(Wish::Leave.command()));
                }
            }
            WidgetEvent::Scroll { delta, .. } => {
                let down = match delta {
                    ScrollDelta::Lines { y, .. } => y,
                    ScrollDelta::Pixels { y, .. } => y / ROW,
                };
                if down != 0.0 {
                    self.scroll(cx, if down > 0.0 { 1 } else { -1 });
                }
            }
            WidgetEvent::Key(k) if k.pressed => match k.keysym {
                Keysym::UP => self.choose(cx, self.chosen.saturating_sub(1)),
                Keysym::DOWN => self.choose(cx, self.chosen + 1),
                Keysym::PAGE_UP => self.choose(cx, self.chosen.saturating_sub(ROWS)),
                Keysym::PAGE_DOWN => self.choose(cx, self.chosen + ROWS),
                Keysym::HOME => self.choose(cx, 0),
                Keysym::END => self.choose(cx, usize::MAX),
                Keysym::RETURN | Keysym::KP_ENTER => self.wish(cx, Wish::Take, self.chosen),
                Keysym::DELETE => self.wish(cx, Wish::Remove, self.chosen),
                Keysym::ESCAPE => cx.emit(ActionKind::Menu(Wish::Leave.command())),
                _ => {}
            },
            _ => return Response::Ignored,
        }
        Response::Handled
    }

    fn focusable(&self) -> bool {
        true
    }
}

/// For the order of entries: pinned ones first, then by age.
pub fn rows(entries: &[Entry]) -> Vec<Row> {
    let mut list: Vec<&Entry> = entries.iter().collect();
    list.sort_by_key(|e| {
        let age = SystemTime::now().duration_since(e.at).unwrap_or_default();
        (!e.pinned, age)
    });
    list.into_iter().map(Row::new).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wishes_go_there_and_back() {
        for w in [
            Wish::Leave,
            Wish::Clear,
            Wish::Take(7),
            Wish::Pin(8),
            Wish::Remove(9),
        ] {
            assert_eq!(Wish::of(&ActionKind::Menu(w.command())), Some(w));
        }
        assert_eq!(Wish::of(&ActionKind::Clicked), None);
    }

    #[test]
    fn a_text_shows_its_first_lines() {
        let mut store = crate::store::Store::default();
        let text = "\n  Erste Zeile\n\n\tzweite\ndritte\n";
        store.add(
            vec![("text/plain".into(), Arc::from(text.as_bytes()))],
            true,
        );
        let row = &rows(store.entries())[0];
        assert_eq!(row.lines, ["Erste Zeile", "zweite dritte"]);
    }
}
