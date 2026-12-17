// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The proxy on the network page.

use orbit_i18n::{mark, tr};
use orbit_kit::widgets::{Button, ComboBox, TextField};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_settings::proxy::address;
use orbit_settings::{DesktopSettings, Proxy, ProxyMode};

use super::{set_hidden, set_text, Ctx};
use crate::ui::form::Builder;

const MODES: [(ProxyMode, &str); 3] = [
    (ProxyMode::Off, mark("Ohne Proxy")),
    (ProxyMode::Manual, mark("Eigener Server")),
    (ProxyMode::Script, mark("Skript des Netzwerks (PAC)")),
];
const FIELD: f32 = 320.0;

#[derive(Debug, Clone, Copy)]
struct Ids {
    mode: WidgetId,
    server_row: WidgetId,
    server: WidgetId,
    socks_row: WidgetId,
    socks: WidgetId,
    except_row: WidgetId,
    except: WidgetId,
    script_row: WidgetId,
    script: WidgetId,
    apply_row: WidgetId,
    apply: WidgetId,
    note: WidgetId,
}

#[derive(Default)]
pub struct ProxyForm {
    ids: Option<Ids>,
}

fn field(app: &App, id: WidgetId) -> String {
    app.widget::<TextField>(id)
        .map(|f| f.text().trim().to_owned())
        .unwrap_or_default()
}

/// The typed proxy, or what is wrong with it.
fn check(mut proxy: Proxy, except: &str) -> Result<Proxy, String> {
    // Pasted addresses often bring their scheme and a slash along.
    for server in [&mut proxy.server, &mut proxy.socks] {
        let bare = server.split_once("://").map_or(server.as_str(), |s| s.1);
        *server = bare.trim_end_matches('/').to_owned();
        if !server.is_empty() && address(server).is_none() {
            return Err(tr!(
                "„{text}“ ist keine Adresse wie proxy.schule.de:3128.",
                text = server
            ));
        }
    }
    if proxy.mode == ProxyMode::Manual && proxy.server.is_empty() && proxy.socks.is_empty() {
        return Err(tr("Mindestens einen Server eingeben.").to_owned());
    }
    proxy.except = except
        .split([',', ';', ' '])
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    Ok(proxy)
}

impl ProxyForm {
    pub fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let p = cx.load::<DesktopSettings>().proxy;
        let s = b.section(page, tr("Proxy"));
        let row = b.row(s, "net.proxy");
        let names: Vec<&str> = MODES.iter().map(|m| tr(m.1)).collect();
        let at = MODES.iter().position(|m| m.0 == p.mode).unwrap_or(0);
        let mode = b.add(row, ComboBox::new(&names).selected(at).width(FIELD));
        let mut text = |label: &str, value: &str, example: &str| {
            let (row, content) = b.row_with(s, label);
            let field = TextField::new(value).placeholder(example).width(FIELD);
            (row, b.add(content, field))
        };
        let (server_row, server) = text(tr("HTTP und HTTPS"), &p.server, "proxy.schule.de:3128");
        let (socks_row, socks) = text(tr("SOCKS"), &p.socks, "proxy.schule.de:1080");
        let (except_row, except) = text(tr("Ohne Proxy für"), &p.except.join(", "), "localhost");
        let (script_row, script) = text(
            tr("Adresse des Skripts"),
            &p.script,
            "http://proxy.schule.de/proxy.pac",
        );
        let (apply_row, content) = b.row_with(s, "");
        let line = b.line(content);
        let apply = b.add(line, Button::new(tr("Übernehmen")));
        let note = b.hint(
            content,
            tr("Gilt für Programme, die danach starten. Skripte verstehen nur Browser und GNOME-Programme."),
        );
        self.ids = Some(Ids {
            mode,
            server_row,
            server,
            socks_row,
            socks,
            except_row,
            except,
            script_row,
            script,
            apply_row,
            apply,
            note,
        });
        self.arrange(b.app);
    }

    fn mode(&self, app: &App) -> ProxyMode {
        self.ids
            .and_then(|ids| app.widget::<ComboBox>(ids.mode)?.selection())
            .and_then(|i| MODES.get(i))
            .map(|m| m.0)
            .unwrap_or_default()
    }

    fn arrange(&self, app: &mut App) {
        let Some(ids) = self.ids else {
            return;
        };
        let mode = self.mode(app);
        for (row, wanted) in [
            (ids.server_row, mode == ProxyMode::Manual),
            (ids.socks_row, mode == ProxyMode::Manual),
            (ids.except_row, mode == ProxyMode::Manual),
            (ids.script_row, mode == ProxyMode::Script),
            (ids.apply_row, mode != ProxyMode::Off),
        ] {
            set_hidden(app, row, !wanted);
        }
    }

    fn submit(&self, app: &mut App, cx: &mut Ctx<'_>) {
        let Some(ids) = self.ids else {
            return;
        };
        let typed = Proxy {
            mode: self.mode(app),
            server: field(app, ids.server),
            socks: field(app, ids.socks),
            script: field(app, ids.script),
            except: Vec::new(),
        };
        match check(typed, &field(app, ids.except)) {
            Ok(proxy) => {
                if cx.save::<DesktopSettings>(|d| d.proxy = proxy).is_some() {
                    cx.note(tr("Proxy übernommen."));
                }
            }
            Err(problem) => set_text(app, ids.note, &problem),
        }
    }

    pub fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let Some(ids) = self.ids else {
            return false;
        };
        let fields = [ids.server, ids.socks, ids.except, ids.script];
        match a.kind {
            ActionKind::Selected(_) if a.source == ids.mode => {
                self.arrange(app);
                // Nothing is left to fill in; the servers stay for later.
                if self.mode(app) == ProxyMode::Off {
                    cx.save::<DesktopSettings>(|d| d.proxy.mode = ProxyMode::Off);
                }
            }
            ActionKind::Submitted(_) if fields.contains(&a.source) => self.submit(app, cx),
            ActionKind::TextChanged(_) if fields.contains(&a.source) => {}
            ActionKind::Clicked if a.source == ids.apply => self.submit(app, cx),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_servers_are_checked() {
        let typed = |server: &str| Proxy {
            mode: ProxyMode::Manual,
            server: server.into(),
            ..Proxy::default()
        };
        let ok = check(typed("http://proxy:3128/"), "localhost, .schule.de").unwrap_or_default();
        assert_eq!(ok.server, "proxy:3128");
        assert_eq!(ok.except, ["localhost", ".schule.de"]);
        assert!(check(typed("proxy"), "").is_err_and(|e| e.contains("proxy")));
        assert!(check(typed(""), "").is_err());
    }
}
