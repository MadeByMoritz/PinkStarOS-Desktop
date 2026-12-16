// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Building blocks of the pages: sections with a title, rows with a label
//! column, button lines and hints. Rows of searchable settings take their
//! label from the catalog and are remembered for the search.

use pinkstar_kit::geom::Insets;
use pinkstar_kit::layout::{CrossAlign, Flex, Wrap};
use pinkstar_kit::widgets::{GroupBox, Label, LabelStyle};
use pinkstar_kit::{App, Widget, WidgetId};

use crate::catalog;
use crate::ui::widgets::row::FormRow;

/// Width of the label column.
pub const LABEL_WIDTH: f32 = 176.0;
/// Gap between labels and controls.
pub const GAP: f32 = 12.0;
/// Space between sections and around the page.
pub const PAGE_SPACING: f32 = 16.0;
/// Space between rows of a section.
pub const ROW_SPACING: f32 = 12.0;

pub struct Builder<'a> {
    pub app: &'a mut App,
    /// Rows of searchable settings by catalog key.
    pub marks: Vec<(&'static str, WidgetId)>,
}

impl<'a> Builder<'a> {
    pub fn new(app: &'a mut App) -> Self {
        Self {
            app,
            marks: Vec::new(),
        }
    }

    pub fn add(&mut self, parent: WidgetId, widget: impl Widget) -> WidgetId {
        self.app.add_child(parent, widget)
    }

    /// The page itself: sections from top to bottom.
    pub fn page(&mut self, parent: WidgetId) -> WidgetId {
        self.add(
            parent,
            Flex::column()
                .spacing(PAGE_SPACING)
                .padding(Insets::all(PAGE_SPACING))
                .cross(CrossAlign::Stretch),
        )
    }

    /// A framed section; returns the column its rows go into.
    pub fn section(&mut self, page: WidgetId, title: &str) -> WidgetId {
        let group = self.add(page, GroupBox::new(title));
        self.add(
            group,
            Flex::column()
                .spacing(ROW_SPACING)
                .cross(CrossAlign::Stretch),
        )
    }

    /// A row with a label; returns the column its controls go into.
    pub fn row_with(&mut self, section: WidgetId, label: &str) -> (WidgetId, WidgetId) {
        let row = self.add(section, FormRow::new(LABEL_WIDTH, GAP));
        self.add(row, Label::new(label));
        let content = self.add(row, Flex::column().spacing(4.0).cross(CrossAlign::Start));
        (row, content)
    }

    /// The row of the searchable setting `key`.
    pub fn row(&mut self, section: WidgetId, key: &'static str) -> WidgetId {
        let label = catalog::setting(key).map_or(key, |s| pinkstar_i18n::tr(s.label));
        let (row, content) = self.row_with(section, label);
        self.marks.push((key, row));
        content
    }

    /// Controls side by side, in further lines where they do not fit.
    pub fn line(&mut self, parent: WidgetId) -> WidgetId {
        self.add(parent, Wrap::new().spacing(8.0))
    }

    /// A dim note that wraps to the width it gets.
    pub fn hint(&mut self, parent: WidgetId, text: &str) -> WidgetId {
        self.add(parent, Label::paragraph(text).style(LabelStyle::Dim))
    }

    /// Text that wraps, in the normal colour.
    pub fn text(&mut self, parent: WidgetId, text: &str) -> WidgetId {
        self.add(parent, Label::paragraph(text))
    }

    /// Marks a widget other than a row for the search.
    pub fn mark(&mut self, key: &'static str, id: WidgetId) {
        self.marks.push((key, id));
    }
}
