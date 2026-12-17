// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! How a printer is spoken to. New ones describe themselves (IPP
//! Everywhere, AirPrint); for older ones this asks the printer what it is
//! and what it understands, and picks the fitting driver among those CUPS
//! has: that of the model, otherwise one for PostScript or PCL, which
//! nearly every older printer for offices understands.

use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use super::ipp::{self, texts, Request};
use super::Found;

const GET_PRINTER: u16 = 0x000B;
const GET_DRIVERS: u16 = 0x400C;
const CONNECT: Duration = Duration::from_secs(3);
const IPP_PORT: u16 = 631;
/// Where printers take raw data.
const RAW_PORT: u16 = 9100;

/// The setting that needs no driver.
pub const DRIVERLESS: &str = "everywhere";
const POSTSCRIPT: &str = "drv:///sample.drv/generic.ppd";
const PCL: &str = "drv:///sample.drv/generpcl.ppd";

/// Formats a printer understands that need no driver.
const MODERN: [&str; 3] = ["image/urf", "image/pwg-raster", "application/pdf"];

/// A way to set a printer up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Way {
    pub uri: String,
    pub driver: String,
}

/// What a printer says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct About {
    pub model: String,
    pub formats: Vec<String>,
    /// Where it answered.
    pub uri: String,
}

impl About {
    fn modern(&self) -> bool {
        self.formats.iter().any(|f| MODERN.contains(&f.as_str()))
    }

    fn speaks(&self, what: &str) -> bool {
        self.formats.iter().any(|f| f.to_lowercase().contains(what))
    }
}

/// The host of an address like `192.168.1.50`, `drucker.local:631` or
/// `ipp://drucker/ipp`; `None` for printers that are not on the network.
pub fn host(address: &str) -> Option<&str> {
    let rest = match address.split_once("://") {
        Some(("ipp" | "ipps" | "socket" | "lpd" | "http" | "https", rest)) => rest,
        Some(_) => return None,
        None => address,
    };
    let host = rest.split(['/', '?']).next()?;
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let host = match host.strip_prefix('[') {
        Some(six) => six.split(']').next()?,
        None => host.split(':').next()?,
    };
    (!host.is_empty()).then_some(host)
}

fn connect(host: &str, port: u16) -> Option<TcpStream> {
    (host, port)
        .to_socket_addrs()
        .ok()?
        .find_map(|a| TcpStream::connect_timeout(&a, CONNECT).ok())
}

/// Asks the printer at `host`. Old ones refuse what is newer than they
/// are and answer at other places.
pub fn ask(host: &str) -> Option<About> {
    for path in ["/ipp/print", "/ipp", "/"] {
        for version in [[2, 0], [1, 1]] {
            let uri = format!("ipp://{host}{path}");
            let request = Request::version(GET_PRINTER, version).uri("printer-uri", &uri);
            let stream = connect(host, IPP_PORT)?;
            let Ok(answer) = ipp::send_over(stream, host, path, request) else {
                continue;
            };
            if let Some(g) = answer.groups.first().filter(|_| answer.ok()) {
                return Some(About {
                    model: ipp::text(g, "printer-make-and-model"),
                    formats: texts(g, "document-format-supported"),
                    uri,
                });
            }
        }
    }
    None
}

/// Words of a model name that say nothing about it.
const FILLERS: [&str; 5] = ["series", "printer", "the", "foomatic", "recommended"];

/// The letters and digits that tell models apart: `Brother HL-5270DN
/// series` and `BROTHER HL5270DN` are the same.
fn key(model: &str) -> String {
    model
        .to_lowercase()
        .split(|c: char| c.is_whitespace() || c == ',' || c == '[')
        .filter(|w| !FILLERS.contains(w))
        .flat_map(str::chars)
        .filter(char::is_ascii_alphanumeric)
        .collect()
}

/// The driver made for `model` among `(name, model)` of all drivers. With
/// several, one for PostScript goes first: it needs no conversion.
pub fn for_model(drivers: &[(String, String)], model: &str) -> Option<String> {
    let wanted = key(model);
    // "HL" alone would fit to everything.
    if wanted.len() < 6 || !wanted.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let mut fitting: Vec<_> = drivers
        .iter()
        .filter(|(_, m)| {
            let rest = key(m);
            let rest = rest.strip_prefix(wanted.as_str());
            // "LaserJet 4" is not "LaserJet 4100".
            rest.is_some_and(|r| !r.starts_with(|c: char| c.is_ascii_digit()))
        })
        .collect();
    fitting.sort_by_key(|(_, m)| {
        let m = m.to_lowercase();
        let postscript = m.contains("postscript") || m.contains(" ps");
        (!postscript, m.len(), m)
    });
    fitting.first().map(|(name, _)| name.clone())
}

fn drivers() -> Vec<(String, String)> {
    let request = Request::new(GET_DRIVERS)
        .keywords("requested-attributes", &["ppd-name", "ppd-make-and-model"]);
    let answer = ipp::send("/", request, b"").unwrap_or_default();
    answer
        .groups
        .iter()
        .map(|g| (ipp::text(g, "ppd-name"), ipp::text(g, "ppd-make-and-model")))
        .filter(|(name, _)| !name.is_empty() && name != DRIVERLESS)
        .collect()
}

/// The ways to try for a printer of which `about` is known, best first.
fn ways(uri: &str, about: &About, model_driver: Option<String>) -> Vec<Way> {
    let way = |driver: &str| Way {
        uri: uri.to_owned(),
        driver: driver.to_owned(),
    };
    let mut out = Vec::new();
    if about.modern() || about.formats.is_empty() {
        out.push(way(DRIVERLESS));
    }
    if let Some(driver) = model_driver {
        out.push(way(&driver));
    }
    if about.speaks("postscript") || about.speaks("brscript") {
        out.push(way(POSTSCRIPT));
    }
    if about.speaks("pcl") {
        out.push(way(PCL));
    }
    if !about.modern() && !about.formats.is_empty() {
        out.push(way(DRIVERLESS));
    }
    out
}

/// `KEY:value;` pairs of an IEEE 1284 device ID, by one of its names.
fn field<'a>(id: &'a str, names: &[&str]) -> Option<&'a str> {
    id.split(';')
        .filter_map(|part| part.split_once(':'))
        .find(|(k, _)| names.contains(&k.trim().to_uppercase().as_str()))
        .map(|(_, v)| v.trim())
}

/// What a printer that was found says in its device ID.
fn from_id(found: &Found) -> About {
    let id = &found.id;
    let maker = field(id, &["MFG", "MANUFACTURER"]).unwrap_or_default();
    let model = field(id, &["MDL", "MODEL"]).unwrap_or_default();
    let model = if found.model.is_empty() || found.model.eq_ignore_ascii_case("unknown") {
        format!("{maker} {model}").trim().to_owned()
    } else {
        found.model.clone()
    };
    About {
        model,
        formats: field(id, &["CMD", "COMMAND SET"])
            .map(|c| c.split(',').map(|f| f.trim().to_owned()).collect())
            .unwrap_or_default(),
        uri: found.uri.clone(),
    }
}

/// Finds out how to set `found` up. Also tells the model, if it is known.
pub fn choose(found: &Found) -> (Vec<Way>, String) {
    let mut about = from_id(found);
    let mut uri = found.uri.clone();
    if let Some(host) = host(&found.uri) {
        if let Some(told) = ask(host) {
            // An old printer gets its data raw; what it makes of a job by
            // IPP is often not much.
            let raw = !told.modern() && connect(host, RAW_PORT).is_some();
            uri = if raw {
                format!("socket://{host}:{RAW_PORT}")
            } else if found.uri.contains("://") && !found.model.is_empty() {
                found.uri.clone()
            } else {
                told.uri.clone()
            };
            about = told;
        } else if !uri.contains("://") {
            uri = if connect(host, RAW_PORT).is_some() {
                // It says nothing about itself; PCL is the likeliest.
                about.formats = vec!["PCL".into()];
                format!("socket://{host}:{RAW_PORT}")
            } else {
                format!("ipp://{host}/ipp/print")
            };
        }
    }
    let driver = if about.modern() {
        None
    } else {
        for_model(&drivers(), &about.model)
    };
    (ways(&uri, &about, driver), about.model)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn about(formats: &[&str]) -> About {
        About {
            formats: formats.iter().map(|f| (*f).to_owned()).collect(),
            ..About::default()
        }
    }

    fn drivers_of(ways: &[Way]) -> Vec<&str> {
        ways.iter().map(|w| w.driver.as_str()).collect()
    }

    #[test]
    fn hosts_of_addresses() {
        assert_eq!(host("192.168.1.50"), Some("192.168.1.50"));
        assert_eq!(host("ipp://drucker.local:631/ipp"), Some("drucker.local"));
        assert_eq!(host("socket://[fe80::1]:9100"), Some("fe80::1"));
        assert_eq!(host("usb://Hersteller/Modell"), None);
        assert_eq!(host("dnssd://Laser._ipp._tcp.local/"), None);
    }

    #[test]
    fn new_printers_need_no_driver() {
        let w = ways("ipp://a/ipp/print", &about(&["image/urf"]), None);
        assert_eq!(drivers_of(&w), [DRIVERLESS]);
    }

    #[test]
    fn old_printers_get_the_driver_of_their_model_first() {
        let old = about(&["application/vnd.hp-PCL", "application/postscript"]);
        let w = ways("socket://a:9100", &old, Some("modell.ppd".into()));
        assert_eq!(drivers_of(&w), ["modell.ppd", POSTSCRIPT, PCL, DRIVERLESS]);
        let w = ways("usb://a", &about(&[]), None);
        assert_eq!(drivers_of(&w), [DRIVERLESS]);
    }

    #[test]
    fn models_are_told_apart() {
        let list: Vec<(String, String)> = [
            ("a", "Firma LaserJet 4100 Foomatic/Postscript (recommended)"),
            ("b", "Firma LaserJet 4 Foomatic/ljet4"),
            ("c", "Firma LaserJet 4 Foomatic/Postscript"),
            ("d", "Firma HL-5270DN BR-Script3"),
        ]
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
        .to_vec();
        assert_eq!(for_model(&list, "Firma LaserJet 4").as_deref(), Some("c"));
        assert_eq!(
            for_model(&list, "Firma HL-5270DN series").as_deref(),
            Some("d")
        );
        assert_eq!(for_model(&list, "Firma LaserJet 5"), None);
        assert_eq!(for_model(&list, "Firma"), None);
    }

    #[test]
    fn device_ids_tell_model_and_languages() {
        let found = Found {
            uri: "usb://Firma/HL".into(),
            title: String::new(),
            model: String::new(),
            id: "MFG:Firma;CMD:PJL,PCL,POSTSCRIPT;MDL:HL-5270DN series;CLS:PRINTER;".into(),
        };
        let about = from_id(&found);
        assert_eq!(about.model, "Firma HL-5270DN series");
        assert!(about.speaks("pcl") && about.speaks("postscript") && !about.modern());
    }

    /// `ORBIT_TEST_PRINTER=<address> cargo test -- --ignored real_printer`
    /// asks a real printer; nothing is printed or set up.
    #[test]
    #[ignore = "needs a printer on the network"]
    fn real_printer() {
        let address = std::env::var("ORBIT_TEST_PRINTER").unwrap_or_default();
        let (ways, model) = choose(&Found {
            uri: address.clone(),
            title: address,
            model: String::new(),
            id: String::new(),
        });
        println!("{model}: {ways:#?}");
        assert!(!ways.is_empty());
    }
}
