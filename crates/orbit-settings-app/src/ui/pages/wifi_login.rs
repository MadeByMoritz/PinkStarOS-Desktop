// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The login for Wi-Fi of schools and companies (802.1X): method, name,
//! password and the certificate that proves the network is the real one.

use std::path::{Path, PathBuf};

use orbit_i18n::{mark, tr};
use orbit_kit::widgets::{Button, ButtonKind, ComboBox, Label, LabelStyle, TextField};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_system::certificate::{self, Certificate};
use orbit_system::network::{CaCertificate, Eap, Enterprise, InnerAuth, WifiNetwork};

use super::{min_width, set_hidden, set_text, Ctx};
use crate::backend::{Done, Job};
use crate::ui::form::Builder;

const METHODS: [(Eap, &str); 4] = [
    (Eap::Peap, "PEAP"),
    (Eap::Ttls, "TTLS"),
    (Eap::Pwd, "PWD"),
    (Eap::Tls, mark("TLS (eigenes Zertifikat)")),
];
const INNER: [(InnerAuth, &str); 4] = [
    (InnerAuth::MsChapV2, "MSCHAPv2"),
    (InnerAuth::Pap, "PAP"),
    (InnerAuth::Gtc, "GTC"),
    (InnerAuth::Md5, "MD5"),
];
/// The entries of the certificate box.
const CHECKS: [&str; 3] = [
    mark("Zertifikat aus Datei"),
    mark("Zertifikate des Systems"),
    mark("Nicht prüfen (unsicher)"),
];
const FROM_FILE: usize = 0;
const SYSTEM: usize = 1;
const UNCHECKED: usize = 2;

const FIELD: f32 = 320.0;
/// A field with a button beside it.
const FILE_FIELD: f32 = 224.0;
/// Larger files are neither certificates nor keys.
const FILE_MAX: u64 = 1024 * 1024;

/// Which file the dialog was opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Certificate,
    Key,
    /// A colour profile for a screen.
    Profile,
    /// A folder for the search of the start menu.
    SearchFolder,
}

#[derive(Debug, Clone, Copy)]
struct Ids {
    section: WidgetId,
    title: WidgetId,
    method: WidgetId,
    inner_row: WidgetId,
    inner: WidgetId,
    check_row: WidgetId,
    check: WidgetId,
    file_line: WidgetId,
    file: WidgetId,
    browse: WidgetId,
    file_note: WidgetId,
    domain_row: WidgetId,
    domain: WidgetId,
    identity: WidgetId,
    anonymous_row: WidgetId,
    anonymous: WidgetId,
    key_row: WidgetId,
    key: WidgetId,
    key_browse: WidgetId,
    password: WidgetId,
    problem: WidgetId,
    ok: WidgetId,
    cancel: WidgetId,
}

/// What the fields say.
#[derive(Debug, Clone, Default)]
struct Entries {
    method: Eap,
    inner: InnerAuth,
    check: usize,
    file: String,
    domain: String,
    identity: String,
    anonymous: String,
    key: String,
    password: String,
}

#[derive(Default)]
pub struct LoginForm {
    ids: Option<Ids>,
    /// The network waiting for its login.
    network: Option<WifiNetwork>,
}

fn field(app: &App, id: WidgetId) -> String {
    app.widget::<TextField>(id)
        .map(|f| f.text().trim().to_owned())
        .unwrap_or_default()
}

fn choice(app: &App, id: WidgetId) -> usize {
    app.widget::<ComboBox>(id)
        .and_then(ComboBox::selection)
        .unwrap_or(0)
}

/// A typed path; `~/` is the home directory.
fn path(input: &str, home: Option<&Path>) -> Option<PathBuf> {
    let input = input.trim();
    if let Some(p) = orbit_xdg::uri::uri_to_path(input) {
        return Some(p);
    }
    match (input.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => Some(home.join(rest)),
        _ => Some(PathBuf::from(input)).filter(|p| p.is_absolute()),
    }
}

fn read(input: &str) -> Result<Vec<u8>, String> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let Some(path) = path(input, home.as_deref()) else {
        return Err(tr("Der Pfad muss mit / oder ~/ beginnen.").into());
    };
    match std::fs::metadata(&path) {
        Ok(m) if m.is_file() && m.len() <= FILE_MAX => {}
        Ok(_) => return Err(tr("Diese Datei ist kein Zertifikat.").into()),
        Err(_) => return Err(tr("Diese Datei gibt es nicht.").into()),
    }
    std::fs::read(&path).map_err(|_| tr("Die Datei lässt sich nicht lesen.").into())
}

fn read_certificate(input: &str) -> Result<Certificate, String> {
    certificate::read(&read(input)?).map_err(|_| tr("Diese Datei ist kein Zertifikat.").into())
}

/// The login from the entries, or what is missing.
fn login(e: &Entries) -> Result<Enterprise, String> {
    if e.identity.is_empty() {
        return Err(tr("Identität eingeben, oft die E-Mail-Adresse.").into());
    }
    if e.password.is_empty() && e.method != Eap::Tls {
        return Err(tr("Passwort eingeben.").into());
    }
    let ca = match e.check {
        _ if e.method == Eap::Pwd => CaCertificate::Unchecked,
        FROM_FILE if e.file.is_empty() => {
            return Err(tr("Zertifikat der Schule oder Firma auswählen.").into());
        }
        FROM_FILE => CaCertificate::Pem(read_certificate(&e.file)?.pem),
        SYSTEM if e.domain.is_empty() => {
            return Err(tr("Mit den Zertifikaten des Systems ist die Domain nötig.").into());
        }
        SYSTEM => CaCertificate::System,
        _ => CaCertificate::Unchecked,
    };
    let key = match e.method {
        Eap::Tls if e.key.is_empty() => {
            return Err(tr("Datei mit dem eigenen Zertifikat auswählen.").into());
        }
        Eap::Tls => Some(read(&e.key)?),
        _ => None,
    };
    Ok(Enterprise {
        eap: e.method,
        inner: e.inner,
        identity: e.identity.clone(),
        anonymous_identity: e.anonymous.clone(),
        password: e.password.clone(),
        ca,
        domain: e.domain.clone(),
        key,
    })
}

impl LoginForm {
    /// Builds the form; it stays hidden until a network asks for it.
    pub fn build(&mut self, b: &mut Builder<'_>, parent: WidgetId) {
        let section = b.add(
            parent,
            orbit_kit::layout::Flex::column()
                .spacing(crate::ui::form::ROW_SPACING)
                .cross(orbit_kit::layout::CrossAlign::Stretch),
        );
        let title = b.add(section, Label::new("").style(LabelStyle::Bold));
        let names = |list: &[&'static str]| -> Vec<String> {
            list.iter().map(|t| tr(t).to_owned()).collect()
        };

        let (_, c) = b.row_with(section, tr("Methode"));
        let method = b.add(c, ComboBox::new(&names(&METHODS.map(|m| m.1))).width(FIELD));
        let (inner_row, c) = b.row_with(section, tr("Innere Anmeldung"));
        let inner = b.add(c, ComboBox::new(&names(&INNER.map(|m| m.1))).width(FIELD));
        b.hint(c, tr("Heißt anderswo Phase 2."));

        let (check_row, c) = b.row_with(section, tr("CA-Zertifikat"));
        let check = b.add(c, ComboBox::new(&names(&CHECKS)).width(FIELD));
        let file_line = b.line(c);
        let file = b.add(
            file_line,
            TextField::new("")
                .placeholder("~/Downloads/wlan.cer")
                .width(FILE_FIELD),
        );
        let browse = b.add(file_line, Button::new(tr("Durchsuchen …")));
        let file_note = b.hint(c, "");

        let (domain_row, c) = b.row_with(section, tr("Domain"));
        let domain = b.add(
            c,
            TextField::new("")
                .placeholder("schule.pinkstaros.local")
                .width(FIELD),
        );
        b.hint(
            c,
            tr("Name des Anmeldeservers, wie ihn Schule oder Firma angibt."),
        );
        let (_, c) = b.row_with(section, tr("Identität"));
        let identity = b.add(
            c,
            TextField::new("")
                .placeholder("example.name@edu.pinkstaros.local")
                .width(FIELD),
        );
        let (anonymous_row, c) = b.row_with(section, tr("Anonyme Identität"));
        let anonymous = b.add(
            c,
            TextField::new("")
                .placeholder(tr("Leer lassen, wenn nicht verlangt"))
                .width(FIELD),
        );
        let (key_row, c) = b.row_with(section, tr("Eigenes Zertifikat"));
        let line = b.line(c);
        let key = b.add(
            line,
            TextField::new("")
                .placeholder("~/Downloads/name.p12")
                .width(FILE_FIELD),
        );
        let key_browse = b.add(line, Button::new(tr("Durchsuchen …")));
        let (_, c) = b.row_with(section, tr("Passwort"));
        let password = b.add(c, TextField::new("").password(true).width(FIELD));

        let problem = b.hint(section, "");
        let line = b.line(section);
        let ok = b.add(line, Button::new(tr("Verbinden")).kind(ButtonKind::Default));
        let cancel = b.add(line, Button::new(tr("Abbrechen")));
        min_width(b.app, ok, 96.0);
        set_hidden(b.app, section, true);
        self.ids = Some(Ids {
            section,
            title,
            method,
            inner_row,
            inner,
            check_row,
            check,
            file_line,
            file,
            browse,
            file_note,
            domain_row,
            domain,
            identity,
            anonymous_row,
            anonymous,
            key_row,
            key,
            key_browse,
            password,
            problem,
            ok,
            cancel,
        });
        self.arrange(b.app);
    }

    /// Asks for the login of `network`.
    pub fn open(&mut self, app: &mut App, network: WifiNetwork) {
        let Some(ids) = self.ids else {
            return;
        };
        let name = tr!("Anmeldung für „{name}“", name = network.access_point.ssid);
        set_text(app, ids.title, &name);
        self.say(app, "");
        self.arrange(app);
        set_hidden(app, ids.section, false);
        app.set_focus(Some(ids.identity));
        self.network = Some(network);
    }

    pub fn close(&mut self, app: &mut App) {
        self.network = None;
        if let Some(ids) = self.ids {
            app.with_widget::<TextField, _>(ids.password, |f, cx| f.set_text(cx, ""));
            set_hidden(app, ids.section, true);
        }
    }

    /// The form is open; the page must not be built again now.
    pub fn is_open(&self) -> bool {
        self.network.is_some()
    }

    fn say(&self, app: &mut App, text: &str) {
        if let Some(ids) = self.ids {
            set_text(app, ids.problem, text);
            set_hidden(app, ids.problem, text.is_empty());
        }
    }

    fn entries(&self, app: &App) -> Entries {
        let Some(ids) = self.ids else {
            return Entries::default();
        };
        Entries {
            method: METHODS[choice(app, ids.method).min(METHODS.len() - 1)].0,
            inner: INNER[choice(app, ids.inner).min(INNER.len() - 1)].0,
            check: choice(app, ids.check),
            file: field(app, ids.file),
            domain: field(app, ids.domain),
            identity: field(app, ids.identity),
            anonymous: field(app, ids.anonymous),
            key: field(app, ids.key),
            // Blanks may belong to a password.
            password: app
                .widget::<TextField>(ids.password)
                .map(|f| f.text().to_owned())
                .unwrap_or_default(),
        }
    }

    /// Shows the fields the method needs and what the certificate is.
    fn arrange(&self, app: &mut App) {
        let Some(ids) = self.ids else {
            return;
        };
        let e = self.entries(app);
        let tunnel = matches!(e.method, Eap::Peap | Eap::Ttls);
        let server = e.method != Eap::Pwd;
        for (id, shown) in [
            (ids.inner_row, tunnel),
            (ids.check_row, server),
            (ids.file_line, e.check == FROM_FILE),
            (ids.domain_row, server && e.check != UNCHECKED),
            (ids.anonymous_row, tunnel),
            (ids.key_row, e.method == Eap::Tls),
        ] {
            set_hidden(app, id, !shown);
        }
        let note = match e.check {
            FROM_FILE if e.file.is_empty() => {
                tr("Die Datei gibt es bei Schule oder Firma, im DER- oder PEM-Format.").to_owned()
            }
            FROM_FILE => match read_certificate(&e.file) {
                Ok(c) => tr!(
                    "{name}, gültig bis {datum}",
                    name = c.name,
                    datum = c.expires
                ),
                Err(problem) => problem,
            },
            UNCHECKED => {
                tr("Jeder kann ein Netz mit diesem Namen aufstellen und so das Passwort mitlesen.")
                    .to_owned()
            }
            _ => String::new(),
        };
        set_text(app, ids.file_note, &note);
        set_hidden(app, ids.file_note, note.is_empty());
    }

    fn submit(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let Some(network) = self.network.clone() else {
            return;
        };
        match login(&self.entries(app)) {
            Ok(login) => {
                let ap = &network.access_point;
                let now = cx
                    .backend
                    .connect_enterprise(&network.device, &ap.path, login);
                cx.changed(now);
                cx.note(tr!(
                    "Verbindung mit „{name}“ wird aufgebaut …",
                    name = ap.ssid
                ));
                self.close(app);
            }
            Err(problem) => self.say(app, &problem),
        }
    }

    pub fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let Some(ids) = self.ids else {
            return false;
        };
        let src = a.source;
        match &a.kind {
            ActionKind::Selected(_) if [ids.method, ids.inner, ids.check].contains(&src) => {
                self.say(app, "");
                self.arrange(app);
            }
            ActionKind::TextChanged(_) if src == ids.file => self.arrange(app),
            ActionKind::TextChanged(_)
                if [
                    ids.domain,
                    ids.identity,
                    ids.anonymous,
                    ids.key,
                    ids.password,
                ]
                .contains(&src) =>
            {
                self.say(app, "");
            }
            ActionKind::Submitted(_)
                if [
                    ids.file,
                    ids.domain,
                    ids.identity,
                    ids.anonymous,
                    ids.key,
                    ids.password,
                ]
                .contains(&src) =>
            {
                self.submit(app, cx);
            }
            ActionKind::Clicked if src == ids.ok => self.submit(app, cx),
            ActionKind::Clicked if src == ids.cancel => self.close(app),
            ActionKind::Clicked if src == ids.browse => {
                cx.out.jobs.push(Job::PickFile(Pick::Certificate));
            }
            ActionKind::Clicked if src == ids.key_browse => {
                cx.out.jobs.push(Job::PickFile(Pick::Key));
            }
            _ => return false,
        }
        true
    }

    pub fn done(&mut self, app: &mut App, done: &Done) {
        let (Some(ids), Done::Picked(pick, result)) = (self.ids, done) else {
            return;
        };
        match result {
            Ok(Some(path)) => {
                let target = match pick {
                    Pick::Certificate => ids.file,
                    Pick::Key => ids.key,
                    Pick::Profile | Pick::SearchFolder => return,
                };
                let text = path.display().to_string();
                app.with_widget::<TextField, _>(target, |f, cx| f.set_text(cx, &text));
                self.say(app, "");
                self.arrange(app);
            }
            Ok(None) => {}
            Err(problem) => self.say(app, problem),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn school() -> Entries {
        Entries {
            check: UNCHECKED,
            domain: "musterschule.schule.paedml".into(),
            identity: "example.name@edu.pinkstaros.local".into(),
            password: " geheim ".into(),
            ..Entries::default()
        }
    }

    #[test]
    fn a_complete_login_is_taken_as_typed() {
        let l = login(&school()).unwrap_or_default();
        assert_eq!(l.eap, Eap::Peap);
        assert_eq!(l.inner, InnerAuth::MsChapV2);
        assert_eq!(l.password, " geheim ");
        assert_eq!(l.domain, "musterschule.schule.paedml");
    }

    #[test]
    fn missing_entries_are_named() {
        let bad = |change: fn(&mut Entries)| {
            let mut e = school();
            change(&mut e);
            login(&e).err().unwrap_or_default()
        };
        assert!(bad(|e| e.identity.clear()).contains("Identität"));
        assert!(bad(|e| e.password.clear()).contains("Passwort"));
        assert!(bad(|e| e.check = FROM_FILE).contains("Zertifikat"));
        assert!(bad(|e| {
            e.check = FROM_FILE;
            e.file = "/gibt/es/nicht.cer".into();
        })
        .contains("gibt es nicht"));
        assert!(bad(|e| {
            e.check = SYSTEM;
            e.domain.clear();
        })
        .contains("Domain"));
        assert!(bad(|e| e.method = Eap::Tls).contains("eigenen Zertifikat"));
    }

    #[test]
    fn paths_may_be_typed_or_dropped() {
        let home = Path::new("/home/x");
        assert_eq!(
            path("~/a.cer", Some(home)),
            Some(PathBuf::from("/home/x/a.cer"))
        );
        assert_eq!(
            path("file:///a/b%20c.der", None),
            Some(PathBuf::from("/a/b c.der"))
        );
        assert_eq!(path("a.cer", Some(home)), None);
    }
}
