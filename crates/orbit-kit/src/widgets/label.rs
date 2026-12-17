// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Static text: single lines that sit level with controls, and wrapped
//! paragraphs.

use crate::app::Cx;
use crate::geom::{Rect, Size};
use crate::painter::{Align, Painter};
use crate::text::{FontSpec, Mnemonic, TextRenderer};
use crate::theme::Theme;
use crate::widget::{FocusReason, PaintCx, Response, Widget, WidgetEvent, WidgetId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LabelStyle {
    #[default]
    Normal,
    Bold,
    /// Secondary information.
    Dim,
    Small,
    Heading,
}

impl LabelStyle {
    fn font(self, theme: &Theme) -> FontSpec {
        let f = &theme.fonts;
        match self {
            LabelStyle::Normal | LabelStyle::Dim => f.ui,
            LabelStyle::Bold => f.ui_bold,
            LabelStyle::Small => f.small,
            LabelStyle::Heading => f.heading,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Label {
    text: Mnemonic,
    style: LabelStyle,
    align: Align,
    wrap: bool,
    buddy: Option<WidgetId>,
    /// Wrapped lines for the width they were made for.
    lines: Option<(f32, Vec<String>)>,
}

impl Label {
    /// One line, as high as a control so it lines up with fields in forms.
    /// `&` marks the mnemonic.
    pub fn new(text: &str) -> Self {
        Self {
            text: Mnemonic::parse(text),
            style: LabelStyle::Normal,
            align: Align::Start,
            wrap: false,
            buddy: None,
            lines: None,
        }
    }

    /// Text that wraps at word boundaries.
    pub fn paragraph(text: &str) -> Self {
        Self {
            wrap: true,
            ..Self::new(text)
        }
    }

    pub fn style(mut self, style: LabelStyle) -> Self {
        self.style = style;
        self
    }

    pub fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    /// The widget that gets the focus when the mnemonic is typed.
    pub fn buddy(mut self, buddy: WidgetId) -> Self {
        self.buddy = Some(buddy);
        self
    }

    pub fn text(&self) -> &str {
        &self.text.text
    }

    pub fn set_text(&mut self, cx: &mut Cx<'_>, text: &str) {
        let parsed = Mnemonic::parse(text);
        if parsed != self.text {
            self.text = parsed;
            self.lines = None;
            cx.request_layout();
        }
    }

    fn wrapped(&mut self, text: &mut TextRenderer, font: FontSpec, width: f32) -> &[String] {
        let stale = self.lines.as_ref().is_none_or(|(w, _)| *w != width);
        if stale {
            let lines = wrap(text, &self.text.text, font, width);
            self.lines = Some((width, lines));
        }
        self.lines.as_ref().map_or(&[], |(_, l)| l.as_slice())
    }
}

/// Break `text` into lines no wider than `width`; words longer than a line
/// stay whole and are cut with an ellipsis when painted. Explicit line
/// breaks are kept.
pub fn wrap(text: &mut TextRenderer, source: &str, font: FontSpec, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for para in source.split('\n') {
        let mut line = String::new();
        for word in para.split_whitespace() {
            if line.is_empty() {
                line.push_str(word);
                continue;
            }
            let candidate = format!("{line} {word}");
            if text.measure(&candidate, font) <= width {
                line = candidate;
            } else {
                lines.push(std::mem::take(&mut line));
                line.push_str(word);
            }
        }
        lines.push(line);
    }
    lines
}

impl Widget for Label {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let theme = cx.theme().clone();
        let font = self.style.font(&theme);
        if self.wrap {
            let natural = cx.text_width(&self.text.text, font).ceil();
            let width = if avail.w.is_finite() {
                avail.w.min(natural)
            } else {
                natural
            };
            let n = self.wrapped(&mut cx.resources().text, font, width).len();
            return Size::new(width, font.line_height() * n.max(1) as f32);
        }
        let w = cx.text_width(&self.text.text, font).ceil();
        Size::new(w, theme.metrics.control_height.max(font.line_height()))
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let font = self.style.font(theme);
        let pal = &theme.palette;
        let color = if cx.disabled {
            pal.text_disabled
        } else if self.style == LabelStyle::Dim {
            pal.text_dim
        } else {
            pal.text
        };
        let r = cx.rect;
        if self.wrap {
            let lh = font.line_height();
            let lines = self.wrapped(&mut p.resources().text, font, r.w).to_vec();
            for (i, line) in lines.iter().enumerate() {
                let lr = Rect::new(r.x, r.y + lh * i as f32, r.w, lh);
                if p.visible(lr) {
                    p.text(lr, line, font, color, self.align);
                }
            }
            return;
        }
        p.text(r, &self.text.text, font, color, self.align);
        if let (true, Some((_, a, b)), Align::Start) = (cx.mnemonics, self.text.key, self.align) {
            p.underline(r, &self.text.text, (a, b), font, color);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        if let (WidgetEvent::Mnemonic(_), Some(buddy)) = (event, self.buddy) {
            cx.focus(buddy, FocusReason::Keyboard);
            return Response::Handled;
        }
        Response::Ignored
    }

    fn has_mnemonic(&self, c: char) -> bool {
        self.buddy.is_some() && self.text.char() == Some(c)
    }

    fn shows_mnemonics(&self) -> bool {
        self.text.key.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_at_word_boundaries() {
        let mut text = TextRenderer::new();
        let font = FontSpec::ui(13.0);
        let one = text.measure("Ein kurzer", font);
        let lines = wrap(&mut text, "Ein kurzer Satz zum Umbrechen", font, one + 1.0);
        assert!(lines.len() >= 2, "{lines:?}");
        assert_eq!(lines.first().map(String::as_str), Some("Ein kurzer"));
        assert_eq!(lines.join(" "), "Ein kurzer Satz zum Umbrechen");
    }

    #[test]
    fn keeps_explicit_breaks_and_long_words() {
        let mut text = TextRenderer::new();
        let font = FontSpec::ui(13.0);
        let lines = wrap(&mut text, "a\nUnzerbrechlichkeit", font, 5.0);
        assert_eq!(lines, ["a", "Unzerbrechlichkeit"]);
    }
}
