// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Printers and what waits to be printed. CUPS tells the state itself;
//! changes go through its helper `cups-pk-helper`, which asks for a
//! password by polkit. Everything here blocks and runs on the worker.

mod driver;
mod ipp;

use std::collections::HashMap;

use orbit_i18n::{mark, tr};

use ipp::{number, send, text, Request};

const GET_DEFAULT: u16 = 0x4001;
const GET_PRINTERS: u16 = 0x4002;
const GET_JOBS: u16 = 0x000A;
const PRINT_JOB: u16 = 0x0002;
const CANCEL_JOB: u16 = 0x0008;

const HELPER: &str = "org.opensuse.CupsPkHelper.Mechanism";

/// What a printer is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Idle,
    Printing,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Printer {
    /// Name of the queue.
    pub name: String,
    /// What people call it.
    pub title: String,
    pub location: String,
    pub model: String,
    pub state: State,
    /// What is wrong, in the words of the printer: `media-empty`.
    pub troubles: Vec<String>,
    pub default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintJob {
    pub id: i32,
    pub title: String,
    pub printer: String,
    pub user: String,
    pub printing: bool,
}

/// A printer that could be set up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Where it is; a bare name or address stands for a printer on the
    /// network that is still to be asked.
    pub uri: String,
    pub title: String,
    /// What it says about itself, if it does.
    pub model: String,
    pub id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Printing {
    /// The print service answers.
    pub available: bool,
    pub printers: Vec<Printer>,
    pub jobs: Vec<PrintJob>,
}

#[derive(Debug, Clone)]
pub enum Order {
    Load,
    /// Look for printers; takes a few seconds.
    Search,
    Add(Found),
    Remove(String),
    Default(String),
    Pause(String, bool),
    Test(String),
    Cancel(i32),
}

#[derive(Debug, Clone)]
pub enum Answer {
    State(Printing),
    Found(Vec<Found>),
    Note(String),
}

/// A trouble in the user's language; `None` for what is none.
pub fn trouble(reason: &str) -> Option<&str> {
    let reason = reason
        .trim_end_matches("-error")
        .trim_end_matches("-warning")
        .trim_end_matches("-report");
    Some(tr(match reason {
        "none" | "paused" | "cups-waiting-for-job-completed" => return None,
        "media-empty" | "media-needed" => mark("Kein Papier"),
        "media-low" => mark("Wenig Papier"),
        "media-jam" => mark("Papierstau"),
        "toner-empty" | "marker-supply-empty" => mark("Toner oder Tinte leer"),
        "toner-low" | "marker-supply-low" => mark("Toner oder Tinte fast leer"),
        "door-open" | "cover-open" => mark("Klappe offen"),
        "offline" | "connecting-to-device" | "timed-out" | "shutdown" => mark("Nicht erreichbar"),
        _ => return Some(reason),
    }))
}

fn state(n: Option<i32>) -> State {
    match n {
        Some(4) => State::Printing,
        Some(5) => State::Stopped,
        _ => State::Idle,
    }
}

fn load() -> Printing {
    let wanted = [
        "printer-name",
        "printer-info",
        "printer-location",
        "printer-make-and-model",
        "printer-state",
        "printer-state-reasons",
    ];
    let request = Request::new(GET_PRINTERS).keywords("requested-attributes", &wanted);
    let Ok(answer) = send("/", request, b"") else {
        return Printing::default();
    };
    let default = Request::new(GET_DEFAULT).keywords("requested-attributes", &["printer-name"]);
    let default = send("/", default, b"")
        .ok()
        .and_then(|a| a.groups.first().map(|g| text(g, "printer-name")))
        .unwrap_or_default();
    let printers = answer
        .groups
        .iter()
        .filter(|g| g.contains_key("printer-name"))
        .map(|g| {
            let name = text(g, "printer-name");
            let title = Some(text(g, "printer-info")).filter(|t| !t.is_empty());
            let reasons = g.get("printer-state-reasons");
            Printer {
                title: title.unwrap_or_else(|| name.clone()),
                location: text(g, "printer-location"),
                model: text(g, "printer-make-and-model"),
                state: state(number(g, "printer-state")),
                troubles: reasons
                    .into_iter()
                    .flatten()
                    .filter_map(|v| match v {
                        ipp::Value::Text(t) if trouble(t).is_some() => Some(t.clone()),
                        _ => None,
                    })
                    .collect(),
                default: name == default,
                name,
            }
        })
        .collect();
    Printing {
        available: true,
        printers,
        jobs: jobs(),
    }
}

fn jobs() -> Vec<PrintJob> {
    let wanted = [
        "job-id",
        "job-name",
        "job-printer-uri",
        "job-originating-user-name",
        "job-state",
    ];
    let request = Request::new(GET_JOBS)
        .uri("printer-uri", "ipp://localhost/")
        // Names of documents are told to their owner only.
        .name("requesting-user-name", &user())
        .keywords("which-jobs", &["not-completed"])
        .keywords("requested-attributes", &wanted);
    let answer = send("/", request, b"").unwrap_or_default();
    answer
        .groups
        .iter()
        .filter_map(|g| {
            let printer = text(g, "job-printer-uri");
            Some(PrintJob {
                id: number(g, "job-id")?,
                title: text(g, "job-name"),
                printer: printer.rsplit('/').next().unwrap_or_default().to_owned(),
                user: text(g, "job-originating-user-name"),
                printing: number(g, "job-state") == Some(5),
            })
        })
        .collect()
}

fn user() -> String {
    std::env::var("USER").unwrap_or_default()
}

fn no_permission() -> String {
    tr("Die Berechtigung fehlt.").to_owned()
}

fn failed() -> String {
    tr("Der Druckdienst hat das abgelehnt.").to_owned()
}

fn cancel(id: i32) -> Result<(), String> {
    let request = Request::new(CANCEL_JOB)
        .uri("job-uri", &format!("ipp://localhost/jobs/{id}"))
        .name("requesting-user-name", &user());
    match send("/jobs/", request, b"") {
        Ok(a) if a.ok() => Ok(()),
        // A job of somebody else.
        _ => helper("JobCancel", &(id,)),
    }
}

/// Calls the helper, whose methods answer with what went wrong.
fn helper<B>(method: &str, body: &B) -> Result<(), String>
where
    B: serde::Serialize + zbus::DynamicType,
{
    let call = zbus::block_on(async {
        let conn = zbus::Connection::system().await?;
        let proxy = zbus::Proxy::new(&conn, HELPER, "/", HELPER).await?;
        proxy.call::<_, _, String>(method, body).await
    });
    match call {
        Ok(error) if error.is_empty() => Ok(()),
        Ok(error) => {
            tracing::warn!("{method}: {error}");
            Err(failed())
        }
        Err(e) => {
            tracing::debug!("{method}: {e}");
            let text = e.to_string();
            Err(
                if text.contains("NotPrivileged") || text.contains("Denied") {
                    no_permission()
                } else {
                    failed()
                },
            )
        }
    }
}

/// Some printers answer the search with a name that only they know. Such an
/// address gets the name they use in the local network, or goes if the same
/// model was found in another way.
fn reachable(list: Vec<Found>, known: impl Fn(&str) -> bool) -> Vec<Found> {
    let (mut good, lost): (Vec<Found>, Vec<Found>) = list
        .into_iter()
        .partition(|f| driver::host(&f.uri).is_none_or(&known));
    for mut f in lost {
        if !f.model.is_empty() && good.iter().any(|g| g.model == f.model) {
            continue;
        }
        let name = driver::host(&f.uri).unwrap_or_default().to_owned();
        let local = format!("{}.local", name.replace('_', "-"));
        if known(&local) {
            f.uri = f.uri.replacen(&name, &local, 1);
        }
        good.push(f);
    }
    good.sort_by_key(|f| f.title.to_lowercase());
    good
}

fn resolves(name: &str) -> bool {
    use std::net::ToSocketAddrs;
    (name, 0)
        .to_socket_addrs()
        .is_ok_and(|mut a| a.next().is_some())
}

/// `device-uri:0`, `device-info:0` … as printers.
fn found(devices: &HashMap<String, String>) -> Vec<Found> {
    let mut out: Vec<Found> = devices
        .iter()
        .filter_map(|(key, uri)| {
            let n = key.strip_prefix("device-uri:")?;
            // Bare schemes say only what would be possible.
            if !uri.contains("://") {
                return None;
            }
            let about = |what: &str| {
                let value = devices.get(&format!("device-{what}:{n}"));
                value.cloned().unwrap_or_default()
            };
            Some(Found {
                title: Some(about("info"))
                    .filter(|i| !i.is_empty())
                    .unwrap_or_else(|| uri.clone()),
                uri: uri.clone(),
                model: about("make-and-model"),
                id: about("id"),
            })
        })
        .collect();
    out.sort_by_key(|f| f.title.to_lowercase());
    out.dedup_by(|a, b| a.uri == b.uri);
    out
}

fn search() -> Result<Vec<Found>, String> {
    let call = zbus::block_on(async {
        let conn = zbus::Connection::system().await?;
        let proxy = zbus::Proxy::new(&conn, HELPER, "/", HELPER).await?;
        let none: Vec<String> = Vec::new();
        proxy
            .call::<_, _, (String, HashMap<String, String>)>(
                "DevicesGet",
                &(8i32, 0i32, &none, &none),
            )
            .await
    });
    call.map(|(_, devices)| reachable(found(&devices), resolves))
        .map_err(|e| {
            tracing::debug!("DevicesGet: {e}");
            tr("Die Suche nach Druckern ging nicht. Läuft der Druckdienst?").to_owned()
        })
}

/// A queue name from a title: CUPS takes no blanks, `/` or `#`.
fn queue_name(title: &str, taken: &[Printer]) -> String {
    let mut base: String = title
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    base.truncate(60);
    let base = base.trim_matches('_');
    let base = if base.is_empty() { "Drucker" } else { base };
    let free = |n: &String| taken.iter().all(|p| p.name != *n);
    (1..)
        .map(|i| match i {
            1 => base.to_owned(),
            _ => format!("{base}_{i}"),
        })
        .find(free)
        .unwrap_or_else(|| base.to_owned())
}

/// Sets a printer up in the best way that works and tells its name.
fn add(new: &Found) -> Result<String, String> {
    let (ways, model) = driver::choose(new);
    // An address is no name for a printer when it has one.
    let bare = !new.uri.contains("://") && new.title == new.uri;
    let title = if bare && !model.is_empty() {
        model.as_str()
    } else {
        new.title.as_str()
    };
    let name = queue_name(title, &load().printers);
    let mut result = Err(tr("Für diesen Drucker gibt es hier keinen Treiber.").to_owned());
    for way in ways {
        tracing::info!(driver = %way.driver, "setting a printer up");
        result = helper(
            "PrinterAdd",
            &(
                name.as_str(),
                way.uri.as_str(),
                way.driver.as_str(),
                title,
                "",
            ),
        );
        // Without permission another driver changes nothing.
        if result.is_ok() || result == Err(no_permission()) {
            break;
        }
    }
    result?;
    helper("PrinterSetEnabled", &(name.as_str(), true))?;
    helper("PrinterSetAcceptJobs", &(name.as_str(), true, ""))?;
    Ok(title.to_owned())
}

/// A page with a frame, the name of the printer and a row of greys.
fn test_page(title: &str) -> Vec<u8> {
    let clean: String = title
        .chars()
        .filter(|c| c.is_ascii() && !matches!(c, '(' | ')' | '\\'))
        .collect();
    let mut draw = String::from("2 w 40 40 515 762 re S\n");
    for i in 0..11 {
        let grey = f64::from(i) / 10.0;
        draw.push_str(&format!("{grey:.1} g {} 520 40 60 re f\n", 78 + i * 40));
    }
    for (i, colour) in ["1 0.24 0.51", "0 1 1", "1 0 1", "1 1 0", "0 0 0"]
        .iter()
        .enumerate()
    {
        draw.push_str(&format!("{colour} rg {} 420 70 70 re f\n", 78 + i * 88));
    }
    draw.push_str(&format!(
        "0 g BT /F1 32 Tf 78 720 Td (PinkStarOS) Tj 0 -44 Td /F1 16 Tf ({clean}) Tj ET\n"
    ));
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_owned(),
        format!("<< /Length {} >>\nstream\n{draw}endstream", draw.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>".to_owned(),
    ];
    let mut pdf = String::from("%PDF-1.4\n");
    let mut places = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        places.push(pdf.len());
        pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", i + 1));
    }
    let table = pdf.len();
    pdf.push_str(&format!(
        "xref\n0 {}\n0000000000 65535 f \n",
        objects.len() + 1
    ));
    for place in places {
        pdf.push_str(&format!("{place:010} 00000 n \n"));
    }
    pdf.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n",
        objects.len() + 1
    ));
    pdf.into_bytes()
}

fn print_test(name: &str) -> Result<(), String> {
    let title = load()
        .printers
        .into_iter()
        .find(|p| p.name == name)
        .map_or_else(|| name.to_owned(), |p| p.title);
    let request = Request::new(PRINT_JOB)
        .uri("printer-uri", &format!("ipp://localhost/printers/{name}"))
        .name("requesting-user-name", &user())
        .name("job-name", tr("Testseite"))
        .mime("document-format", "application/pdf");
    match send(&format!("/printers/{name}"), request, &test_page(&title)) {
        Ok(a) if a.ok() => Ok(()),
        _ => Err(failed()),
    }
}

/// Carries out `order`; changes end with the new state.
pub fn run(order: Order, emit: &mut dyn FnMut(Result<Answer, String>)) {
    let result = match order {
        Order::Load => Ok(None),
        Order::Search => {
            emit(search().map(Answer::Found));
            return;
        }
        Order::Add(new) => {
            add(&new).map(|title| Some(tr!("„{name}“ ist eingerichtet.", name = title)))
        }
        Order::Remove(name) => helper("PrinterDelete", &(name.as_str(),)).map(|()| None),
        Order::Default(name) => helper("PrinterSetDefault", &(name.as_str(),)).map(|()| None),
        Order::Pause(name, pause) => {
            helper("PrinterSetEnabled", &(name.as_str(), !pause)).map(|()| None)
        }
        Order::Test(name) => {
            print_test(&name).map(|()| Some(tr("Die Testseite ist unterwegs.").to_owned()))
        }
        Order::Cancel(id) => cancel(id).map(|()| None),
    };
    match result {
        Ok(Some(note)) => emit(Ok(Answer::Note(note))),
        Ok(None) => {}
        Err(e) => emit(Err(e)),
    }
    emit(Ok(Answer::State(load())));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_devices_are_found() {
        let devices = HashMap::from([
            ("device-uri:0".to_owned(), "socket".to_owned()),
            (
                "device-uri:1".to_owned(),
                "ipp://drucker.local/ipp/print".to_owned(),
            ),
            ("device-info:1".to_owned(), "Laser im Flur".to_owned()),
            (
                "device-uri:2".to_owned(),
                "usb://Hersteller/Modell".to_owned(),
            ),
        ]);
        let list = found(&devices);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].title, "Laser im Flur");
        assert_eq!(list[1].title, "usb://Hersteller/Modell");
    }

    #[test]
    fn names_nobody_knows_are_replaced() {
        let printer = |uri: &str, model: &str| Found {
            uri: uri.into(),
            title: model.into(),
            model: model.into(),
            id: String::new(),
        };
        let known = |name: &str| matches!(name, "BRN-1.local" | "10.0.0.7");
        let broken = printer("lpd://BRN_1/BINARY_P1", "Laser");
        let bonjour = printer("dnssd://Laser._pdl-datastream._tcp.local/", "Laser");
        let fine = printer("socket://10.0.0.7:9100", "Tinte");
        let list = reachable(vec![broken.clone(), bonjour.clone(), fine.clone()], known);
        assert_eq!(list, [bonjour, fine]);
        let list = reachable(vec![broken], known);
        assert_eq!(list[0].uri, "lpd://BRN-1.local/BINARY_P1");
    }

    #[test]
    fn queue_names_are_plain_and_free() {
        let mut taken = Vec::new();
        assert_eq!(
            queue_name("Laser im Flur (2. OG)", &taken),
            "Laser_im_Flur__2__OG"
        );
        taken.push(Printer {
            name: "Laser".into(),
            title: String::new(),
            location: String::new(),
            model: String::new(),
            state: State::Idle,
            troubles: Vec::new(),
            default: false,
        });
        assert_eq!(queue_name("Laser", &taken), "Laser_2");
        assert_eq!(queue_name("日本", &taken), "Drucker");
    }

    #[test]
    fn troubles_are_told_in_words() {
        assert_eq!(trouble("none"), None);
        assert_eq!(trouble("media-jam-error"), Some("Papierstau"));
        assert_eq!(trouble("spoke-too-fast"), Some("spoke-too-fast"));
    }

    #[test]
    fn the_test_page_points_at_its_parts() {
        let pdf = String::from_utf8(test_page("Laser (Flur)")).unwrap_or_default();
        assert!(pdf.contains("(Laser Flur) Tj"));
        let table: usize = pdf
            .rsplit("startxref\n")
            .next()
            .and_then(|t| t.lines().next()?.parse().ok())
            .unwrap_or(0);
        assert!(pdf[table..].starts_with("xref"));
    }
}
