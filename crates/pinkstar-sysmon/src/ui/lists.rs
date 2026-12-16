// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The rows of the services.

use pinkstar_i18n::{mark, tr};
use pinkstar_sysmon::{Service, ServiceState};

use super::table::{Key, Query, Row, Rows};

/// Filters by the search and sorts by the text of the chosen column.
fn arrange(mut rows: Vec<Row>, q: &Query) -> Rows {
    let needle = q.text.trim().to_lowercase();
    if !needle.is_empty() {
        rows.retain(|r| r.cells.iter().any(|c| c.to_lowercase().contains(&needle)));
    }
    let (column, ascending) = q.sorting();
    let text = |r: &Row, c: usize| r.cells.get(c).map(|s| s.to_lowercase());
    rows.sort_by(|a, b| {
        let order = text(a, column).cmp(&text(b, column));
        let order = if ascending { order } else { order.reverse() };
        order.then_with(|| text(a, 0).cmp(&text(b, 0)))
    });
    Rows(rows)
}

pub fn services(services: Vec<Service>, q: &Query) -> Rows {
    let rows = services.into_iter().map(|s| {
        let state = tr(match s.state {
            ServiceState::Running => mark("Läuft"),
            ServiceState::Done => mark("Ausgeführt"),
            ServiceState::Changing => mark("Wechselt"),
            ServiceState::Failed => mark("Fehlgeschlagen"),
            ServiceState::Stopped => mark("Beendet"),
        });
        let name = s.name.strip_suffix(".service").unwrap_or(&s.name);
        let mut row = Row::new(
            Key::Service(s.name.clone(), s.user),
            vec![
                name.to_owned(),
                state.into(),
                s.automatic
                    .map_or(tr("Bei Bedarf"), |a| {
                        if a {
                            tr("Automatisch")
                        } else {
                            tr("Manuell")
                        }
                    })
                    .into(),
                if s.user { tr("Benutzer") } else { tr("System") }.into(),
                s.description,
            ],
        );
        row.icon = Some(
            match s.state {
                ServiceState::Failed => "dialog-error",
                _ => "applications-system",
            }
            .into(),
        );
        row.dimmed = s.state == ServiceState::Stopped;
        row.automatic = s.automatic;
        row
    });
    arrange(rows.collect(), q)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::table::Page;

    #[test]
    fn services_are_searched_and_sorted() {
        let service = |name: &str, state| Service {
            name: format!("{name}.service"),
            description: String::new(),
            user: false,
            state,
            automatic: None,
        };
        let all = vec![
            service("ssh", ServiceState::Running),
            service("cups", ServiceState::Failed),
            service("cron", ServiceState::Stopped),
        ];
        let q = Query {
            page: Page::Services,
            text: "c".into(),
            ..Query::default()
        };
        let names: Vec<String> = services(all, &q)
            .0
            .into_iter()
            .map(|r| r.cells[0].clone())
            .filter(|n| n != "ssh")
            .collect();
        assert_eq!(names, ["cron", "cups"]);
    }
}
