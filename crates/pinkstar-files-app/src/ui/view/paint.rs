// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Painting of the folder view.

use std::path::Path;
use std::sync::Arc;
use std::time::SystemTime;

use pinkstar_files::sys::LocalDateTime;
use pinkstar_kit::geom::{IRect, Insets, Point, Rect};
use pinkstar_kit::painter::{Align, Direction, Fill, Painter};
use pinkstar_kit::widget::PaintCx;

use super::{
    break_name, column_title, key_column, FileView, HeaderPart, HeaderPress, Listing, CELL_PAD,
    COLUMN_COUNT, EXPANDED_LINES, ICON_PAD, NAME_LINES, PAD, PLATE_PAD, PLATE_PAD_Y, SORT_ARROW,
};
use crate::entry::Entry;
use crate::state::ViewMode;
use crate::text::format;
use crate::thumbs::{self, Request};
use crate::ui::icons;

/// Thumbnails only replace icons this large or larger.
const THUMB_MIN: f32 = 48.0;

/// `path` with the home folder written as `~`.
pub fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Ok(rest) if home != Path::new("/") => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

/// Text of a details cell.
fn cell_text(
    view: &FileView,
    e: &Entry,
    column: usize,
    now: Option<&LocalDateTime>,
) -> Option<Arc<str>> {
    let date = |t: Option<LocalDateTime>| {
        let t = t?;
        Some(Arc::from(match now {
            Some(n) => format::date_relative(&t, n),
            None => format::date_full(&t),
        }))
    };
    match column {
        1 if e.dir_like => None,
        1 => Some(Arc::from(format::size(e.size))),
        2 => match (&e.trash, view.listing()) {
            (Some(t), _) => t
                .item
                .original_path
                .parent()
                .map(|p| Arc::from(tilde(p, &view.deps.home).as_str())),
            (None, Listing::Search) => e
                .location()
                .map(|p| Arc::from(tilde(p, &view.deps.home).as_str())),
            (None, _) => Some(view.deps.describe.borrow_mut().describe(&e.mime)),
        },
        3 => match &e.trash {
            Some(t) => date(t.deleted),
            None => date(e.modified.and_then(format::local)),
        },
        _ => None,
    }
}

impl FileView {
    pub(super) fn paint_view(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        p.sunken(cx.rect, m.radius, pal.field);
        match self.mode {
            ViewMode::Details => {
                self.paint_rows(p, cx);
                self.paint_header(p, cx);
            }
            ViewMode::Icons => self.paint_icons(p, cx),
        }
        if self.model.is_empty() && !self.placeholder.is_empty() {
            let view = self.scroller.view();
            let top = match self.mode {
                ViewMode::Details => view.y + self.row_h,
                ViewMode::Icons => view.y + 4.0 * PAD,
            };
            let r = Rect::new(view.x, top, view.w, self.row_h);
            p.text(
                r,
                &self.placeholder,
                theme.fonts.ui,
                pal.text_dim,
                Align::Center,
            );
        }
    }

    pub(super) fn paint_overlay(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let pal = &theme.palette;
        let radius = theme.metrics.radius;
        if let Some(band) = &self.band {
            let view = self.scroller.view();
            let off = self.scroller.offset(cx.now);
            let r = band
                .rect()
                .translate(view.x - off.x, view.y - off.y)
                .intersect(&view);
            if !r.is_empty() {
                p.fill_rect(r, pal.white.with_alpha(28));
                p.outline(r, 0.0, pal.pink_light.with_alpha(220));
            }
        }
        self.scroller.paint(p, cx.now, cx.disabled);
        if self.drop_target == Some(None) {
            p.drop_highlight(cx.rect, radius);
        }
        if cx.focused && cx.focus_visible && self.rename.is_none() {
            p.focus_ring(cx.rect, radius);
        }
        self.paint_rename(p, cx);
    }

    /// The icon of an entry, by name.
    fn icon_name(&self, p: &mut Painter<'_>, e: &Entry) -> Arc<str> {
        let mut icons = self.deps.icons.borrow_mut();
        let res = p.resources();
        icons.for_entry(e, self.dir.as_deref(), &mut |n| res.icons.contains(n))
    }

    /// Whether an entry is drawn faded: hidden, or cut and not pasted yet.
    fn faded(&self, e: &Entry) -> bool {
        e.hidden || (!self.cut.is_empty() && self.cut.contains(e.os_name()))
    }

    fn paint_rows(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let view = self.scroller.view();
        let off = self.scroller.offset(cx.now);
        let rh = self.row_h;
        let first = (off.y / rh).floor().max(0.0) as usize;
        let end = ((off.y + view.h) / rh).ceil().max(0.0) as usize;
        p.push_clip(view);
        // Stripes run on below the last row, so a short folder still reads
        // as a table.
        for i in (first..end).filter(|i| i % 2 == 1) {
            let y = view.y + i as f32 * rh - off.y;
            p.fill_rect(Rect::new(view.x, y, view.w, rh), pal.field_alt);
        }
        let spans = self.spans(off.x);
        let font = theme.fonts.ui;
        let look = theme.row_selection(cx.focused, cx.window_active);
        let now = format::local(SystemTime::now());
        let range = self.visible(off);
        let rows = self.rows_view();
        p.push_clip(rows);
        for i in range {
            let Some(e) = self.model.get(i) else {
                continue;
            };
            let row = Rect::new(
                view.x - off.x,
                view.y + i as f32 * rh - off.y,
                self.rows_width().min(rows.w + off.x),
                rh,
            );
            let selected = self.model.is_selected(i);
            if selected {
                // Neighbouring selected rows join into one pane.
                let above = i > 0 && self.model.is_selected(i - 1);
                let below = self.model.is_selected(i + 1);
                let r = row.inset(Insets::xy(1.0, 0.0));
                p.row_selection(r, m.radius - 1.0, &look, above, below);
            } else if self.hover == Some(i) && self.press.is_none() && self.band.is_none() {
                p.fill_rect(row, pal.hover);
            }
            if self.drop_target == Some(Some(i)) {
                p.drop_highlight(row.inset(Insets::xy(1.0, 0.0)), m.radius - 2.0);
            }
            let faded = self.faded(e);
            let (color, shadow) = if selected {
                (look.text, look.text_shadow)
            } else if faded {
                (pal.text_dim, None)
            } else {
                (pal.text, None)
            };
            for (c, &(x, w)) in spans.iter().enumerate() {
                if x > view.right() || x + w < view.x {
                    continue;
                }
                let mut left = x + CELL_PAD;
                if c == 0 {
                    let s = m.icon_small;
                    let ir = Rect::new(x + ICON_PAD, row.y + ((rh - s) / 2.0).round(), s, s);
                    let name = self.icon_name(p, e);
                    p.icon(ir, &name, if faded { 0.5 } else { 1.0 });
                    left = ir.right() + ICON_PAD;
                    let editing = self.rename.as_ref().is_some_and(|r| r.pos == i);
                    if !editing {
                        let cell = Rect::new(left, row.y, (x + w - CELL_PAD - left).max(0.0), rh);
                        p.text_shadowed(cell, &e.name, font, color, shadow, Align::Start);
                    }
                    continue;
                }
                let Some(text) = cell_text(self, e, c, now.as_ref()) else {
                    continue;
                };
                let align = if c == 1 { Align::End } else { Align::Start };
                let cell = Rect::new(left, row.y, (x + w - CELL_PAD - left).max(0.0), rh);
                let tone = if selected { color } else { pal.text_dim };
                p.text_shadowed(cell, &text, font, tone, shadow, align);
            }
            if cx.focused && cx.focus_visible && self.model.current() == Some(i) {
                let ring = if selected {
                    pal.white.with_alpha(150)
                } else {
                    pal.pink_light
                };
                p.outline(row.inset(Insets::xy(1.0, 0.0)), m.radius - 2.0, ring);
            }
        }
        p.pop_clip();
        p.pop_clip();
    }

    fn paint_header(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let h = self.header;
        if h.h <= 0.0 {
            return;
        }
        let theme = p.theme();
        let pal = &theme.palette;
        let off = self.scroller.offset(cx.now);
        p.push_clip(h);
        p.fill_gradient(h, &theme.chrome_stops());
        let d = p.dev(h);
        let hair = p.hair();
        p.fill_dev(IRect::new(d.x, d.y, d.w, hair), pal.white.with_alpha(28));
        p.fill_dev(IRect::new(d.x, d.bottom() - hair, d.w, hair), pal.outline);
        let font = theme.fonts.ui;
        let sort = self.model.sort();
        let sorted_column = key_column(sort.key);
        for (i, &(x, w)) in self.spans(off.x).iter().enumerate() {
            let section = Rect::new(x, h.y, w, h.h - 1.0);
            let pressed = matches!(
                self.header_press,
                Some(HeaderPress::Section { column, inside: true }) if column == i
            );
            if pressed {
                p.fill_rect(section, pal.ink.with_alpha(70));
            } else if self.header_hover == Some(HeaderPart::Section(i))
                && self.header_press.is_none()
            {
                p.fill_rect(section, pal.white.with_alpha(16));
            }
            let arrow = if i == sorted_column { SORT_ARROW } else { 0.0 };
            let shift = if pressed { 1.0 } else { 0.0 };
            let title = Rect::new(
                x + CELL_PAD + shift,
                h.y + shift,
                (w - 2.0 * CELL_PAD - arrow).max(0.0),
                h.h - 1.0,
            );
            let align = if i == 1 { Align::End } else { Align::Start };
            p.text_shadowed(
                title,
                column_title(i, self.listing()),
                font,
                pal.text,
                Some(pal.ink.with_alpha(180)),
                align,
            );
            if i == sorted_column {
                let a = Rect::new(
                    x + w - CELL_PAD - SORT_ARROW + 4.0 + shift,
                    h.y + shift,
                    SORT_ARROW,
                    h.h - 1.0,
                );
                let dir = if sort.descending {
                    Direction::Down
                } else {
                    Direction::Up
                };
                p.arrow(a, dir, 4.0, pal.pink);
            }
            if i + 1 < COLUMN_COUNT {
                p.etched_v(x + w - 1.0, h.y + 4.0, h.h - 9.0);
            }
        }
        p.pop_clip();
    }

    fn paint_icons(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let font = theme.fonts.ui;
        let view = self.scroller.view();
        let off = self.scroller.offset(cx.now);
        let items = self.visible(off);
        let room = self.text_room();
        // Names are broken for two lines only: breaking further costs
        // measurements for every row scrolled into view.
        for i in items.clone() {
            let Some(e) = self.model.get(i) else {
                continue;
            };
            if !self.names.contains_key(&e.name) {
                let lines = break_name(&e.name, room, NAME_LINES, &mut |s| p.measure(s, font));
                self.names.insert(e.name.clone(), lines);
            }
        }
        // The current entry shows its whole name over the cells below, so
        // it is painted last.
        let expanded = self
            .model
            .current()
            .filter(|&c| cx.focused && self.model.is_selected(c) && items.contains(&c))
            .filter(|&c| self.rename.as_ref().is_none_or(|r| r.pos != c));
        if let Some(e) = expanded.and_then(|c| self.model.get(c)) {
            if self.expanded.as_ref().is_none_or(|(n, _)| *n != e.name) {
                let lines = break_name(&e.name, room, EXPANDED_LINES, &mut |s| p.measure(s, font));
                self.expanded = Some((e.name.clone(), lines));
            }
        }
        p.push_clip(view);
        for i in items.filter(|&i| Some(i) != expanded) {
            self.paint_item(p, cx, i, off, NAME_LINES);
        }
        if let Some(i) = expanded {
            self.paint_item(p, cx, i, off, EXPANDED_LINES);
        }
        p.pop_clip();
    }

    /// The thumbnail of an entry if it has one ready; asks for it
    /// otherwise.
    fn thumbnail(&self, p: &Painter<'_>, e: &Entry, path: &Path) -> Option<Arc<tiny_skia::Pixmap>> {
        if self.icon_size < THUMB_MIN
            || e.dir_like
            || !thumbs::wanted(path, &e.mime, &self.deps.cache_root)
        {
            return None;
        }
        let px = (self.icon_size * p.scale()).round() as u32;
        let got = self.deps.thumbs.try_borrow_mut().ok()?.get(path, px);
        match got {
            Ok(img) => Some(img),
            Err(true) => {
                if let Some(t) = &self.deps.thumbnailer {
                    t.request(Request {
                        path: path.to_path_buf(),
                        mime: e.mime.to_string(),
                        px,
                    });
                }
                None
            }
            Err(false) => None,
        }
    }

    fn paint_item(&self, p: &mut Painter<'_>, cx: &PaintCx, i: usize, off: Point, lines: usize) {
        let Some(e) = self.model.get(i) else {
            return;
        };
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let font = theme.fonts.ui;
        let view = self.scroller.view();
        let cell = self.cell_rect(i).translate(view.x - off.x, view.y - off.y);
        let selected = self.model.is_selected(i);
        let look = theme.row_selection(cx.focused, cx.window_active);
        let icon = self.icon_rect(cell);
        let room = self.text_room();
        let names = match &self.expanded {
            Some((n, l)) if lines > NAME_LINES && *n == e.name => Some(l),
            _ => self.names.get(&e.name),
        };
        let shown = names.map_or(1, |n| n.shown(lines));
        let plate = self.plate_rect(cell, shown, names.map_or(room, |n| n.width(lines, room)));
        let radius = m.radius - 1.0;
        let hovered = self.hover == Some(i) && self.press.is_none() && self.band.is_none();
        if hovered && !selected {
            p.round_rect(cell.inflate(-2.0), m.radius, Fill::Solid(pal.hover));
        }
        if self.drop_target == Some(Some(i)) {
            p.drop_highlight(cell.inflate(-2.0), m.radius);
        }
        if selected {
            let backdrop = icon.inflate(2.0);
            p.round_rect(backdrop, radius, Fill::Solid(look.fill.with_alpha(170)));
            p.outline(backdrop, radius, look.rim.fade(0.5));
        }
        let faded = self.faded(e);
        let opacity = if faded { 0.5 } else { 1.0 };
        let thumb = self.path_of(e).and_then(|path| self.thumbnail(p, e, &path));
        match thumb {
            Some(img) => {
                let s = p.scale();
                let (w, h) = (img.width() as f32 / s, img.height() as f32 / s);
                // Placed on whole device pixels, so the image is not
                // filtered a second time.
                let x = ((icon.x + (icon.w - w) / 2.0) * s).round() / s;
                let y = ((icon.y + (icon.h - h) / 2.0) * s).round() / s;
                let r = Rect::new(x, y, w, h);
                p.image(r, &img, opacity);
                p.outline(r, 0.0, pal.ink.with_alpha(120));
            }
            None => {
                let name = self.icon_name(p, e);
                p.icon(icon, &name, opacity);
            }
        }
        if let Some(emblem) = icons::emblem(e) {
            let s = (self.icon_size / 2.0).round().max(16.0);
            let r = Rect::new(icon.right() - s + 2.0, icon.bottom() - s + 2.0, s, s);
            p.icon(r, emblem, opacity);
        }
        if self.rename.as_ref().is_some_and(|r| r.pos == i) {
            return;
        }
        if selected {
            if shown > NAME_LINES {
                p.shadow(plate, radius);
            }
            p.row_selection(plate, radius, &look, false, false);
        }
        let (color, shadow) = if selected {
            (look.text, look.text_shadow)
        } else if faded {
            (pal.text_dim, None)
        } else {
            (pal.text, None)
        };
        let line_rect = |k: usize| {
            Rect::new(
                plate.x + PLATE_PAD,
                plate.y + PLATE_PAD_Y + k as f32 * self.line_h,
                plate.w - 2.0 * PLATE_PAD,
                self.line_h,
            )
        };
        match names {
            Some(n) => {
                let cut = n.truncated(lines);
                for (k, span) in n.spans.iter().take(shown).enumerate() {
                    // The last line runs to the end of the name, so the
                    // ellipsis shows that more is hidden.
                    let part = if cut && k + 1 == shown {
                        &e.name[span.start..]
                    } else {
                        &e.name[span.clone()]
                    };
                    p.text_shadowed(line_rect(k), part, font, color, shadow, Align::Center);
                }
            }
            None => p.text_shadowed(line_rect(0), &e.name, font, color, shadow, Align::Center),
        }
        if cx.focused && cx.focus_visible && self.model.current() == Some(i) {
            let ring = if selected {
                pal.white.with_alpha(150)
            } else {
                pal.pink_light
            };
            p.outline(plate, radius, ring);
        }
    }
}
