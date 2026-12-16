// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The name servers on the network page.

use std::net::IpAddr;

use pinkstar_i18n::{mark, tr};
use pinkstar_kit::widgets::{Button, ComboBox, Switch, TextField};
use pinkstar_kit::{Action, ActionKind, App, WidgetId};
use pinkstar_netd::dns::{Dns, Mode};

use super::{set_choice, set_disabled, set_hidden, set_on, set_text, Ctx};
use crate::backend::dns::DnsState;
use crate::backend::{Done, Job};
use crate::ui::form::Builder;

const MODES: [(Mode, &str); 3] = [
    (Mode::Default, "PinkStarOS (dns.moritzlabs.de)"),
    (Mode::Network, mark("Vom Netzwerk vorgegeben")),
    (Mode::Own, mark("Eigene Server")),
];
const FIELD: f32 = 320.0;

#[derive(Debug, Clone, Copy)]
struct Ids {
    mode: WidgetId,
    own_row: WidgetId,
    own: WidgetId,
    encrypted: WidgetId,
    fallback: WidgetId,
    apply: WidgetId,
    note: WidgetId,
}

#[derive(Default)]
pub struct DnsForm {
    ids: Option<Ids>,
    state: Option<DnsState>,
    /// A change is on its way.
    busy: bool,
}

/// Servers separated by commas or blanks.
fn servers(text: &str) -> Result<Vec<String>, String> {
    text.split([',', ';', ' '])
        .filter(|s| !s.is_empty())
        .map(|s| {
            let address = s.split('#').next().unwrap_or_default();
            match address.parse::<IpAddr>() {
                Ok(_) => Ok(s.to_owned()),
                Err(_) => Err(tr!("„{text}“ ist keine IP-Adresse.", text = s)),
            }
        })
        .collect()
}

fn field(app: &App, id: WidgetId) -> String {
    app.widget::<TextField>(id)
        .map(|f| f.text().to_owned())
        .unwrap_or_default()
}

impl DnsForm {
    pub fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let s = b.section(page, tr("DNS"));
        let row = b.row(s, "net.dns");
        let names: Vec<&str> = MODES.iter().map(|m| tr(m.1)).collect();
        let mode = b.add(row, ComboBox::new(&names).width(FIELD));
        let (own_row, c) = b.row_with(s, tr("Server"));
        let own = b.add(
            c,
            TextField::new("")
                .placeholder("9.9.9.9#dns.quad9.net")
                .width(FIELD),
        );
        let encrypted = b.add(c, Switch::new(tr("Verschlüsselt (DNS over TLS)")));
        let (_, c) = b.row_with(s, tr("Ausweich-Server"));
        let fallback = b.add(c, TextField::new("").placeholder("1.1.1.1").width(FIELD));
        let line = b.line(c);
        let apply = b.add(line, Button::new(tr("Übernehmen")));
        let note = b.hint(c, "");
        self.ids = Some(Ids {
            mode,
            own_row,
            own,
            encrypted,
            fallback,
            apply,
            note,
        });
        match self.state.clone() {
            Some(state) => self.show(b.app, &state),
            None => {
                set_disabled(b.app, apply, true);
                cx.out.jobs.push(Job::LoadDns);
            }
        }
        self.arrange(b.app);
    }

    /// Puts the settings of the system into the fields.
    fn show(&self, app: &mut App, state: &DnsState) {
        let Some(ids) = self.ids else {
            return;
        };
        let d = &state.dns;
        set_choice(app, ids.mode, MODES.iter().position(|m| m.0 == d.mode));
        for (id, list) in [(ids.own, &d.servers), (ids.fallback, &d.fallback)] {
            app.with_widget::<TextField, _>(id, |f, cx| f.set_text(cx, &list.join(", ")));
        }
        set_on(app, ids.encrypted, d.encrypted);
        let note = match &state.current {
            _ if !state.available => {
                tr("Dafür muss das Paket systemd-resolved installiert sein.").to_owned()
            }
            Some(server) => tr!("Zuletzt gefragt: {server}", server = server),
            None => String::new(),
        };
        self.say(app, &note);
        set_disabled(app, ids.apply, !state.available || self.busy);
    }

    fn say(&self, app: &mut App, text: &str) {
        if let Some(ids) = self.ids {
            set_text(app, ids.note, text);
            set_hidden(app, ids.note, text.is_empty());
        }
    }

    fn mode(&self, app: &App) -> Mode {
        self.ids
            .and_then(|ids| app.widget::<ComboBox>(ids.mode)?.selection())
            .and_then(|i| MODES.get(i))
            .map(|m| m.0)
            .unwrap_or_default()
    }

    fn arrange(&self, app: &mut App) {
        if let Some(ids) = self.ids {
            let own = self.mode(app) == Mode::Own;
            set_hidden(app, ids.own_row, !own);
        }
    }

    fn submit(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let Some(ids) = self.ids else {
            return;
        };
        if self.busy || !self.state.as_ref().is_some_and(|s| s.available) {
            return;
        }
        let mode = self.mode(app);
        let lists = servers(&field(app, ids.own))
            .and_then(|own| Ok((own, servers(&field(app, ids.fallback))?)));
        let (own, fallback) = match lists {
            Ok((own, _)) if mode == Mode::Own && own.is_empty() => {
                return self.say(app, tr("Mindestens einen Server eingeben."));
            }
            Ok(l) => l,
            Err(problem) => return self.say(app, &problem),
        };
        let dns = Dns {
            mode,
            servers: own,
            fallback,
            encrypted: app
                .widget::<Switch>(ids.encrypted)
                .is_some_and(Switch::is_on),
        };
        self.busy = true;
        set_disabled(app, ids.apply, true);
        self.say(app, tr("Die Server werden geprüft …"));
        cx.out.jobs.push(Job::SetDns(dns));
    }

    pub fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let Some(ids) = self.ids else {
            return false;
        };
        match a.kind {
            ActionKind::Selected(_) if a.source == ids.mode => self.arrange(app),
            ActionKind::Submitted(_) if [ids.own, ids.fallback].contains(&a.source) => {
                self.submit(app, cx);
            }
            ActionKind::Clicked if a.source == ids.apply => self.submit(app, cx),
            ActionKind::TextChanged(_) if [ids.own, ids.fallback].contains(&a.source) => {}
            ActionKind::Toggled(_) if a.source == ids.encrypted => {}
            _ => return false,
        }
        true
    }

    pub fn done(&mut self, app: &mut App, cx: &mut Ctx<'_>, done: &Done) {
        match done {
            Done::Dns(state) => {
                self.show(app, state);
                self.state = Some(state.clone());
                self.arrange(app);
            }
            Done::DnsSet(Ok(())) => {
                self.busy = false;
                cx.note(tr("DNS-Server übernommen."));
                cx.out.jobs.push(Job::LoadDns);
            }
            Done::DnsSet(Err(problem)) => {
                self.busy = false;
                self.say(app, problem);
                if let Some(ids) = self.ids {
                    set_disabled(app, ids.apply, false);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_take_commas_and_blanks() {
        assert_eq!(
            servers("9.9.9.9#dns.quad9.net, 1.1.1.1  2a06::1"),
            Ok(vec![
                "9.9.9.9#dns.quad9.net".into(),
                "1.1.1.1".into(),
                "2a06::1".into()
            ])
        );
        assert_eq!(servers(" "), Ok(Vec::new()));
        assert!(servers("dns.moritzlabs.de").is_err_and(|e| e.contains("IP-Adresse")));
    }
}
