// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What NetworkManager can do beyond connecting: hidden networks, an
//! access point of one's own, addresses by hand, VPN files. Passwords go
//! over D-Bus; the rest is left to `nmcli`, which every system with
//! NetworkManager has. Everything here blocks and runs on the worker.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::Path;
use std::process::{Command, Stdio};

use orbit_i18n::tr;
use zbus::proxy::MethodFlags;
use zbus::{OwnedObjectPath, Variant};

const NAME: &str = "org.freedesktop.NetworkManager";
const PATH: &str = "/org/freedesktop/NetworkManager";
/// The profile of the access point.
const HOTSPOT: &str = "PinkStarOS Hotspot";

/// The part of a saved connection that can be changed here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    pub uuid: String,
    /// Addresses come from the network; otherwise the fields below count.
    pub automatic: bool,
    /// `address/prefix`.
    pub address: String,
    pub gateway: String,
    /// Name servers, separated by spaces.
    pub dns: String,
    pub autoconnect: bool,
    pub metered: bool,
}

/// Something to do.
#[derive(Debug, Clone)]
pub enum Order {
    /// Read the connection with this UUID.
    Load(String),
    Store(Profile),
    Hidden {
        device: String,
        ssid: String,
        password: String,
    },
    Hotspot {
        device: String,
        ssid: String,
        password: String,
    },
    CloseHotspot,
    /// Let the user pick a file and add the VPN in it.
    ImportVpn,
    /// Name and password of the network with this UUID.
    Secret(String),
}

/// What came of it.
#[derive(Debug, Clone)]
pub enum Answer {
    Profile(Profile),
    Secret(String, String),
    /// Worth a note.
    Done(String),
    Nothing,
}

pub fn run(order: Order) -> Result<Answer, String> {
    let connecting = |ssid: &str| {
        Answer::Done(orbit_i18n::tr!(
            "Verbindung mit „{name}“ wird aufgebaut …",
            name = ssid
        ))
    };
    match order {
        Order::Load(uuid) => load(&uuid).map(Answer::Profile),
        Order::Store(p) => {
            store(&p).map(|()| Answer::Done(tr("Die Verbindung ist gespeichert.").to_owned()))
        }
        Order::Hidden {
            device,
            ssid,
            password,
        } => connect_hidden(&device, &ssid, &password).map(|()| connecting(&ssid)),
        Order::Hotspot {
            device,
            ssid,
            password,
        } => open_hotspot(&device, &ssid, &password)
            .map(|()| Answer::Done(tr("Der Hotspot ist an.").to_owned())),
        Order::CloseHotspot => {
            close_hotspot().map(|()| Answer::Done(tr("Der Hotspot ist aus.").to_owned()))
        }
        Order::ImportVpn => {
            let picked = super::pick::file(
                tr("VPN-Datei auswählen"),
                tr("VPN-Verbindungen"),
                &["*.conf", "*.ovpn"],
            )?;
            match picked {
                Some(file) => import_vpn(&file)
                    .map(|()| Answer::Done(tr("Die VPN-Verbindung ist eingerichtet.").to_owned())),
                None => Ok(Answer::Nothing),
            }
        }
        Order::Secret(uuid) => secret(&uuid).map(|(ssid, pw)| Answer::Secret(ssid, pw)),
    }
}

/// What is wrong with an address somebody typed.
pub fn problem(p: &Profile) -> Option<&'static str> {
    if p.automatic {
        return servers(&p.dns)
            .is_none()
            .then(|| tr("Die DNS-Server sind keine Adressen."));
    }
    let address = p.address.trim().split_once('/').and_then(|(a, n)| {
        let a: IpAddr = a.parse().ok()?;
        let n: u8 = n.parse().ok()?;
        (a.is_ipv4() && (1..=32).contains(&n)).then_some(a)
    });
    if address.is_none() {
        return Some(tr("Die Adresse braucht die Form 192.168.1.20/24."));
    }
    let gateway = p.gateway.trim();
    if !gateway.is_empty() && !gateway.parse::<IpAddr>().is_ok_and(|g| g.is_ipv4()) {
        return Some(tr("Das Gateway ist keine Adresse."));
    }
    servers(&p.dns)
        .is_none()
        .then(|| tr("Die DNS-Server sind keine Adressen."))
}

/// The name servers in `text`; `None` if one of them is no address.
fn servers(text: &str) -> Option<Vec<IpAddr>> {
    text.split([' ', ',', ';'])
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().ok())
        .collect()
}

fn nmcli(args: &[&str]) -> Result<String, String> {
    let out = Command::new("nmcli")
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .map_err(|_| tr("Dafür braucht es den NetworkManager.").to_owned())?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let error = String::from_utf8_lossy(&out.stderr);
    tracing::debug!("nmcli: {error}");
    Err(explain(&error))
}

fn explain(error: &str) -> String {
    if error.contains("not authorized") || error.contains("NotAuthorized") {
        tr("Die Berechtigung fehlt.").to_owned()
    } else {
        let line = error.lines().next().unwrap_or_default();
        let line = line.strip_prefix("Error: ").unwrap_or(line);
        orbit_i18n::tr!("NetworkManager: {fehler}", fehler = line)
    }
}

const FIELDS: &str =
    "ipv4.method,ipv4.addresses,ipv4.gateway,ipv4.dns,connection.autoconnect,connection.metered";

fn parse(uuid: &str, text: &str) -> Profile {
    let mut lines = text.lines().map(str::trim);
    let mut next = || lines.next().unwrap_or_default().to_owned();
    Profile {
        uuid: uuid.to_owned(),
        automatic: next() != "manual",
        address: next().split(',').next().unwrap_or_default().to_owned(),
        gateway: next(),
        dns: next().replace(',', " "),
        autoconnect: next() != "no",
        metered: next().starts_with("yes"),
    }
}

/// Reads a saved connection.
pub fn load(uuid: &str) -> Result<Profile, String> {
    let args = ["-e", "no", "-g", FIELDS, "connection", "show", "uuid", uuid];
    Ok(parse(uuid, &nmcli(&args)?))
}

/// Writes a saved connection; if it is in use it takes effect at once.
pub fn store(p: &Profile) -> Result<(), String> {
    let yes = |on: bool| if on { "yes" } else { "no" };
    let dns = servers(&p.dns).unwrap_or_default();
    let dns: Vec<String> = dns.iter().map(ToString::to_string).collect();
    let (v4, v6): (Vec<&String>, Vec<&String>) = dns.iter().partition(|s| !s.contains(':'));
    let join = |list: Vec<&String>| list.into_iter().cloned().collect::<Vec<_>>().join(",");
    let (v4, v6) = (join(v4), join(v6));
    let (method, address, gateway) = if p.automatic {
        ("auto", "", "")
    } else {
        ("manual", p.address.trim(), p.gateway.trim())
    };
    nmcli(&[
        "connection",
        "modify",
        "uuid",
        &p.uuid,
        "ipv4.method",
        method,
        "ipv4.addresses",
        address,
        "ipv4.gateway",
        gateway,
        "ipv4.dns",
        &v4,
        "ipv6.dns",
        &v6,
        // Own servers replace those of the network.
        "ipv4.ignore-auto-dns",
        yes(!v4.is_empty()),
        "ipv6.ignore-auto-dns",
        yes(!v6.is_empty()),
        "connection.autoconnect",
        yes(p.autoconnect),
        "connection.metered",
        if p.metered { "yes" } else { "unknown" },
    ])?;
    let active = nmcli(&["-g", "UUID", "connection", "show", "--active"])?;
    if active.lines().any(|l| l.trim() == p.uuid) {
        nmcli(&["connection", "up", "uuid", &p.uuid])?;
    }
    Ok(())
}

type Settings = HashMap<&'static str, HashMap<&'static str, Variant<'static>>>;

/// The profile of a network that does not tell its name.
fn hidden(ssid: &str, password: &str) -> Settings {
    let mut all: Settings = HashMap::new();
    all.insert(
        "connection",
        HashMap::from([
            ("id", Variant::from(ssid.to_owned())),
            ("type", Variant::from("802-11-wireless")),
        ]),
    );
    all.insert(
        "802-11-wireless",
        HashMap::from([
            ("ssid", Variant::from(ssid.as_bytes().to_vec())),
            ("hidden", Variant::from(true)),
        ]),
    );
    if !password.is_empty() {
        all.insert("802-11-wireless-security", security(password));
    }
    all
}

fn security(password: &str) -> HashMap<&'static str, Variant<'static>> {
    HashMap::from([
        ("key-mgmt", Variant::from("wpa-psk")),
        ("psk", Variant::from(password.to_owned())),
    ])
}

/// The profile of an access point that shares the internet connection.
fn access_point(ssid: &str, password: &str) -> Settings {
    let mut all = hidden(ssid, password);
    all.insert(
        "connection",
        HashMap::from([
            ("id", Variant::from(HOTSPOT)),
            ("type", Variant::from("802-11-wireless")),
            ("autoconnect", Variant::from(false)),
        ]),
    );
    all.insert(
        "802-11-wireless",
        HashMap::from([
            ("ssid", Variant::from(ssid.as_bytes().to_vec())),
            ("mode", Variant::from("ap")),
        ]),
    );
    for family in ["ipv4", "ipv6"] {
        let method = if family == "ipv4" { "shared" } else { "ignore" };
        all.insert(family, HashMap::from([("method", Variant::from(method))]));
    }
    all
}

fn activate(settings: Settings, device: &str) -> Result<(), String> {
    let call = zbus::block_on(async {
        let conn = zbus::Connection::system().await?;
        let proxy = zbus::Proxy::new(&conn, NAME, PATH, NAME).await?;
        let device = OwnedObjectPath::try_from(device.to_owned())?;
        let nothing = OwnedObjectPath::try_from("/".to_owned())?;
        let _: Option<(OwnedObjectPath, OwnedObjectPath)> = proxy
            .call_with_flags(
                "AddAndActivateConnection",
                MethodFlags::ALLOW_INTERACTIVE_AUTH,
                &(settings, device, nothing),
            )
            .await?;
        Ok::<(), zbus::Error>(())
    });
    call.map_err(|e| explain(&e.to_string()))
}

/// Connects to a network that does not tell its name.
pub fn connect_hidden(device: &str, ssid: &str, password: &str) -> Result<(), String> {
    activate(hidden(ssid, password), device)
}

/// Opens an access point, replacing the one of last time.
pub fn open_hotspot(device: &str, ssid: &str, password: &str) -> Result<(), String> {
    // There is none the first time.
    let _ = nmcli(&["connection", "delete", "id", HOTSPOT]);
    activate(access_point(ssid, password), device)
}

pub fn close_hotspot() -> Result<(), String> {
    nmcli(&["connection", "down", "id", HOTSPOT]).map(drop)
}

/// Whether `name` is the profile of the access point.
pub fn is_hotspot(name: &str) -> bool {
    name == HOTSPOT
}

/// Adds the VPN in `file`: WireGuard (`.conf`) or OpenVPN (`.ovpn`). It
/// stays off until somebody switches it on.
pub fn import_vpn(file: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
    let kind = if text.contains("[Interface]") {
        "wireguard"
    } else {
        "openvpn"
    };
    let path = file.to_string_lossy();
    let said = nmcli(&["connection", "import", "type", kind, "file", &path])?;
    // "Connection 'name' (uuid) successfully added."
    let uuid = said
        .rsplit_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(uuid, _)| uuid.to_owned());
    if let Some(uuid) = uuid {
        nmcli(&[
            "connection",
            "modify",
            "uuid",
            &uuid,
            "connection.autoconnect",
            "no",
        ])?;
        if kind == "wireguard" {
            // Importing brings it up at once.
            let _ = nmcli(&["connection", "down", "uuid", &uuid]);
        }
    }
    Ok(())
}

/// Name, password and kind of security of a saved Wi-Fi network.
pub fn secret(uuid: &str) -> Result<(String, String), String> {
    let fields = "802-11-wireless.ssid,802-11-wireless-security.psk";
    let args = [
        "-s",
        "-e",
        "no",
        "-g",
        fields,
        "connection",
        "show",
        "uuid",
        uuid,
    ];
    let text = nmcli(&args)?;
    let mut lines = text.lines();
    let mut next = || lines.next().unwrap_or_default().to_owned();
    Ok((next(), next()))
}

/// What a phone reads from the picture to join a network.
pub fn share_text(ssid: &str, password: &str) -> String {
    let escape = |s: &str| {
        s.chars()
            .flat_map(|c| {
                let special = matches!(c, '\\' | ';' | ',' | ':' | '"');
                special.then_some('\\').into_iter().chain(Some(c))
            })
            .collect::<String>()
    };
    if password.is_empty() {
        format!("WIFI:T:nopass;S:{};;", escape(ssid))
    } else {
        format!("WIFI:T:WPA;S:{};P:{};;", escape(ssid), escape(password))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_are_read() {
        let text = "manual\n192.168.1.20/24,10.0.0.1/8\n192.168.1.1\n9.9.9.9,1.1.1.1\nno\nyes\n";
        let p = parse("u", text);
        assert!(!p.automatic && !p.autoconnect && p.metered);
        assert_eq!(p.address, "192.168.1.20/24");
        assert_eq!(p.dns, "9.9.9.9 1.1.1.1");
        assert_eq!(problem(&p), None);
        let p = parse("u", "auto\n\n\n\nyes\nunknown\n");
        assert!(p.automatic && p.autoconnect && !p.metered);
    }

    #[test]
    fn addresses_are_checked() {
        let p = |address: &str, gateway: &str, dns: &str| Profile {
            address: address.into(),
            gateway: gateway.into(),
            dns: dns.into(),
            ..Profile::default()
        };
        assert_eq!(problem(&p("10.0.0.5/8", "", "1.1.1.1 2606:4700::1")), None);
        for bad in [
            p("10.0.0.5", "", ""),
            p("10.0.0.5/40", "", ""),
            p("10.0.0.5/8", "router", ""),
            p("10.0.0.5/8", "", "dns.example"),
        ] {
            assert!(problem(&bad).is_some(), "{bad:?}");
        }
    }

    #[test]
    fn an_open_network_has_no_password_setting() {
        assert!(!hidden("cafe", "").contains_key("802-11-wireless-security"));
        let ap = access_point("Laptop", "geheim123");
        assert!(ap.contains_key("802-11-wireless-security"));
        assert!(ap.contains_key("ipv4"));
    }

    #[test]
    fn the_shared_text_escapes_what_means_something() {
        assert_eq!(
            share_text("Heim;Netz", "a:b"),
            "WIFI:T:WPA;S:Heim\\;Netz;P:a\\:b;;"
        );
        assert_eq!(share_text("Cafe", ""), "WIFI:T:nopass;S:Cafe;;");
    }
}
