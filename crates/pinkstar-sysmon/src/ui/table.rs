// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The pages and the rows of their tables.

use pinkstar_i18n::{language, mark, tr, Language};
use pinkstar_kit::widgets::{Column, ListModel};
use std::borrow::Cow;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Processes,
    Performance,
    Users,
    Details,
    Services,
}

impl Page {
    pub const ALL: [Self; 5] = [
        Self::Processes,
        Self::Performance,
        Self::Users,
        Self::Details,
        Self::Services,
    ];

    pub fn title(self) -> &'static str {
        tr(match self {
            Self::Processes => mark("Prozesse"),
            Self::Performance => mark("Leistung"),
            Self::Users => mark("Benutzer"),
            Self::Details => mark("Details"),
            Self::Services => mark("Dienste"),
        })
    }
}

/// Identifies a row over refreshes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Section(u8),
    Group(String),
    User(u32),
    /// Process ID and start time.
    Process(u32, u64),
    /// Unit name and whether it belongs to the user.
    Service(String, bool),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: Key,
    pub cells: Vec<String>,
    /// How much a cell stands out, from zero to one.
    pub heat: Vec<f32>,
    pub icon: Option<String>,
    pub depth: usize,
    /// Whether the rows below it show; `None` without such rows.
    pub open: Option<bool>,
    pub dimmed: bool,
    /// What copying the command line gives.
    pub command: String,
    /// How many processes it sums up.
    pub count: usize,
    /// The processes the row stands for.
    pub members: Vec<(u32, u64)>,
    /// Whether the service starts by itself.
    pub automatic: Option<bool>,
}

impl Row {
    pub fn new(id: Key, cells: Vec<String>) -> Self {
        Self {
            id,
            cells,
            heat: Vec::new(),
            icon: None,
            depth: 0,
            open: None,
            dimmed: false,
            command: String::new(),
            count: 0,
            members: Vec::new(),
            automatic: None,
        }
    }
}

#[derive(Default)]
pub struct Rows(pub Vec<Row>);

impl ListModel for Rows {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn text(&self, i: usize, c: usize) -> Cow<'_, str> {
        Cow::Borrowed(
            self.0
                .get(i)
                .and_then(|r| r.cells.get(c))
                .map_or("", String::as_str),
        )
    }
    fn icon(&self, i: usize) -> Option<&str> {
        self.0.get(i)?.icon.as_deref()
    }
    fn dimmed(&self, i: usize) -> bool {
        self.0.get(i).is_some_and(|r| r.dimmed)
    }
    fn depth(&self, i: usize) -> usize {
        self.0.get(i).map_or(0, |r| r.depth)
    }
    fn expander(&self, i: usize) -> Option<bool> {
        self.0.get(i)?.open
    }
    fn emphasis(&self, i: usize, c: usize) -> f32 {
        let heat = self.0.get(i).and_then(|r| r.heat.get(c));
        heat.copied().unwrap_or_default()
    }
}

/// What the visible page asks for.
#[derive(Clone, Debug)]
pub struct Query {
    pub page: Page,
    pub text: String,
    /// Column and whether ascending, per page.
    pub sort: [(usize, bool); 5],
    /// Rows folded or unfolded against their default.
    pub toggled: HashSet<Key>,
    /// Details as a tree.
    pub tree: bool,
    /// Details with the threads of the kernel.
    pub kernel: bool,
    pub revision: u64,
}

impl Default for Query {
    fn default() -> Self {
        Self {
            page: Page::Processes,
            text: String::new(),
            sort: [(2, false), (0, true), (1, false), (4, false), (0, true)],
            toggled: HashSet::new(),
            tree: false,
            kernel: false,
            revision: 0,
        }
    }
}

impl Query {
    pub fn sorting(&self) -> (usize, bool) {
        self.sort[self.page as usize]
    }
}

/// Titles of the columns of `page`.
pub fn titles(page: Page) -> Vec<&'static str> {
    match page {
        Page::Processes => vec![
            tr("Name"),
            tr("Status"),
            "CPU",
            tr("Arbeitsspeicher"),
            tr("Datenträger"),
        ],
        Page::Performance => vec![],
        Page::Users => vec![
            tr("Benutzer"),
            "CPU",
            tr("Arbeitsspeicher"),
            tr("Datenträger"),
        ],
        Page::Details => vec![
            tr("Name"),
            "PID",
            tr("Status"),
            tr("Benutzer"),
            "CPU",
            tr("CPU-Zeit"),
            tr("Arbeitsspeicher"),
            tr("Threads"),
            tr("Priorität"),
            tr("Befehlszeile"),
        ],
        Page::Services => vec![
            tr("Name"),
            tr("Status"),
            tr("Starttyp"),
            tr("Gehört zu"),
            tr("Beschreibung"),
        ],
    }
}

pub fn columns(page: Page) -> Vec<Column> {
    use pinkstar_kit::painter::Align::{End, Start};
    let shape: &[_] = match page {
        Page::Processes => &[
            (300., Start),
            (110., Start),
            (100., End),
            (136., End),
            (116., End),
        ],
        Page::Performance => &[],
        Page::Users => &[(300., Start), (100., End), (136., End), (116., End)],
        Page::Details => &[
            (210., Start),
            (92., End),
            (120., Start),
            (110., Start),
            (76., End),
            (90., End),
            (124., End),
            (76., End),
            (80., End),
            (420., Start),
        ],
        Page::Services => &[
            (270., Start),
            (120., Start),
            (110., Start),
            (100., Start),
            (360., Start),
        ],
    };
    titles(page)
        .into_iter()
        .zip(shape)
        .map(|(title, (width, align))| Column::new(title, *width).align(*align))
        .collect()
}

pub fn decimal(n: f64) -> String {
    let s = format!("{n:.1}");
    if language() == Language::German {
        s.replace('.', ",")
    } else {
        s
    }
}

pub fn percent(n: f64) -> String {
    format!("{} %", decimal(n))
}

pub fn bytes(n: f64) -> String {
    let mut value = n;
    let mut unit = "B";
    for u in ["kB", "MB", "GB", "TB"] {
        if value < 1000. {
            break;
        }
        value /= 1000.;
        unit = u;
    }
    if unit == "B" {
        return format!("{value:.0} B");
    }
    format!("{} {unit}", decimal(value))
}

/// Days only where there are any: `1:02:03:04`, `2:03:04`.
pub fn clock(seconds: u64) -> String {
    let (d, h, m, s) = (
        seconds / 86400,
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60,
    );
    if d > 0 {
        format!("{d}:{h:02}:{m:02}:{s:02}")
    } else {
        format!("{h}:{m:02}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_column_has_a_title_and_a_width() {
        for page in Page::ALL {
            assert_eq!(titles(page).len(), columns(page).len());
            let query = Query {
                page,
                ..Query::default()
            };
            assert!(query.sorting().0 <= titles(page).len());
        }
    }

    #[test]
    fn times_and_sizes_read_well() {
        assert_eq!(clock(59), "0:00:59");
        assert_eq!(clock(90_061), "1:01:01:01");
        assert_eq!(bytes(0.), "0 B");
        assert!(bytes(1_500_000.).ends_with("5 MB"));
    }
}
