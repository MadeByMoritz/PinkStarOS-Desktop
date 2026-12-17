// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Scanning and changing networks on one interface.

use std::{
    process::Command,
    time::{Duration, Instant},
};

use crate::{
    config::{self, Network, Source},
    ctrl::Ctrl,
    enterprise::Files,
    parse,
    state::{Interface, Saved, Security},
    Error, Paths, Result,
};

/// Until a network has to be up: scan, association, handshake.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(25);

/// The interfaces this service is in charge of.
pub fn interfaces(paths: &Paths) -> Vec<(String, Source)> {
    let mut names: Vec<String> = std::fs::read_dir(&paths.ctrl)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with("p2p-dev-"))
        .collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|n| config::source(paths, &n).map(|s| (n, s)))
        .collect()
}

/// What an interface sees and knows.
pub fn snapshot(paths: &Paths, name: &str, source: &Source) -> Result<Interface> {
    let ctrl = Ctrl::open(&paths.ctrl, name)?;
    let status = ctrl.request("STATUS")?;
    let status = parse::pairs(&status);
    let text = |k: &str| status.get(k).map(|v| (*v).to_owned());
    let mut saved: Vec<Saved> = Vec::new();
    for n in ctrl.networks()? {
        if !n.ssid.is_empty() && !saved.iter().any(|s| s.ssid == n.ssid) {
            saved.push(Saved { ssid: n.ssid });
        }
    }
    Ok(Interface {
        name: name.to_owned(),
        address: text("address").unwrap_or_default(),
        link: parse::link(status.get("wpa_state").unwrap_or(&"")),
        bssid: text("bssid"),
        saves: *source != Source::Volatile,
        saved,
        access_points: ctrl.access_points()?,
    })
}

pub fn scan(paths: &Paths, name: &str) -> Result<()> {
    let ctrl = Ctrl::open(&paths.ctrl, name)?;
    match ctrl.request("SCAN")?.trim() {
        // A scan already runs; its results serve as well.
        "OK" | "FAIL-BUSY" => Ok(()),
        _ => Err(Error::Failed("wpa_supplicant cannot scan".into())),
    }
}

pub fn disconnect(paths: &Paths, name: &str) -> Result<()> {
    Ctrl::open(&paths.ctrl, name)?.order("disconnect", "DISCONNECT")
}

pub fn forget(paths: &Paths, name: &str, source: &Source, ssid: &[u8]) -> Result<()> {
    let ctrl = Ctrl::open(&paths.ctrl, name)?;
    for n in ctrl.networks()?.iter().filter(|n| n.ssid == ssid) {
        ctrl.order("remove network", &format!("REMOVE_NETWORK {}", n.id))?;
    }
    config::forget(paths, name, source, ssid)
}

/// Connect to a network, known or with its password. If that fails, the
/// interface goes back to the network it was on and nothing is saved.
pub fn connect(paths: &Paths, name: &str, source: &Source, network: &Network) -> Result<()> {
    network.check()?;
    let ctrl = Ctrl::open(&paths.ctrl, name)?;
    let before = ctrl.networks()?;
    let files = Files::new(paths, &network.ssid);
    let stored = files.load();
    let known = before.iter().find(|n| n.ssid == network.ssid);
    let added = match known {
        Some(_) if network.password.is_none() && network.enterprise.is_none() => None,
        None if network.password.is_none()
            && network.enterprise.is_none()
            && !matches!(network.security, Security::Open | Security::Owe) =>
        {
            return Err(Error::Invalid("the network needs a password".into()));
        }
        _ => Some(add(paths, &ctrl, network)?),
    };
    let Some(id) = added.or(known.map(|n| n.id)) else {
        return Err(Error::NotFound);
    };

    let events = Ctrl::open(&paths.ctrl, name)?;
    let result = events.attach().and_then(|()| {
        ctrl.order("select network", &format!("SELECT_NETWORK {id}"))?;
        wait(&ctrl, &events, id, network)
    });
    if let Err(e) = result {
        if let Some(id) = added {
            let _ = ctrl.order("remove network", &format!("REMOVE_NETWORK {id}"));
        }
        if let Some(old) = before.iter().find(|n| n.current) {
            let _ = ctrl.order("select network", &format!("SELECT_NETWORK {}", old.id));
        }
        enable_others(&ctrl, &before);
        Files::restore(stored)?;
        return Err(e);
    }

    // Selecting one network switched the others off.
    enable_others(&ctrl, &before);
    if added.is_some() {
        for old in before.iter().filter(|n| n.ssid == network.ssid) {
            ctrl.order("remove network", &format!("REMOVE_NETWORK {}", old.id))?;
        }
        config::save(paths, name, source, network)?;
    } else {
        config::prefer(paths, name, source, &network.ssid)?;
    }
    renew_address(paths, name);
    Ok(())
}

fn add(paths: &Paths, ctrl: &Ctrl, network: &Network) -> Result<u32> {
    let settings = network.settings(paths)?;
    let id = ctrl
        .request("ADD_NETWORK")?
        .trim()
        .parse()
        .map_err(|_| Error::Failed("wpa_supplicant refused: add network".into()))?;
    for (key, value) in settings {
        if let Err(e) = ctrl.order(key, &format!("SET_NETWORK {id} {key} {value}")) {
            let _ = ctrl.order("remove network", &format!("REMOVE_NETWORK {id}"));
            return Err(e);
        }
    }
    Ok(id)
}

fn enable_others(ctrl: &Ctrl, before: &[parse::Network]) {
    for n in before.iter().filter(|n| !n.disabled) {
        let _ = ctrl.order("enable network", &format!("ENABLE_NETWORK {}", n.id));
    }
}

/// Wait until network `id` is up or has clearly failed.
fn wait(ctrl: &Ctrl, events: &Ctrl, id: u32, network: &Network) -> Result<()> {
    let of_this = format!("id={id} ");
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let mut seen = false;
    let mut login_failed = false;
    loop {
        let status = ctrl.request("STATUS")?;
        let s = parse::pairs(&status);
        if s.get("wpa_state") == Some(&"COMPLETED") && s.get("id") == Some(&id.to_string().as_str())
        {
            return Ok(());
        }
        let Some(event) = events.event(deadline)? else {
            return Err(match (login_failed, seen) {
                (true, _) => Error::WrongPassword,
                (false, true) => Error::Timeout,
                (false, false) => Error::NotFound,
            });
        };
        if let Some(error) = event.strip_prefix("CTRL-EVENT-EAP-TLS-CERT-ERROR") {
            let reason = error.split_once("err='").map_or(error, |(_, e)| e);
            return Err(Error::Certificate(reason.trim_end_matches('\'').into()));
        }
        // The tunnel stood, the login in it was refused.
        login_failed |= event.starts_with("CTRL-EVENT-EAP-FAILURE");
        // WPA3 proves the password while authenticating: type 3, second step.
        if event.starts_with("CTRL-EVENT-AUTH-REJECT")
            && event.contains("auth_type=3 auth_transaction=2")
            && network.password.is_some()
        {
            return Err(Error::WrongPassword);
        }
        if event.starts_with("CTRL-EVENT-SSID-TEMP-DISABLED") && event.contains(&of_this) {
            if event.contains("WRONG_KEY") || login_failed {
                return Err(Error::WrongPassword);
            }
            return Err(Error::Failed("the access point refused".into()));
        }
        if event.starts_with("CTRL-EVENT-SCAN-RESULTS") && !seen {
            seen = ctrl
                .access_points()?
                .iter()
                .any(|ap| ap.ssid == network.ssid);
        }
        seen |= event.starts_with("SME: Trying") || event.starts_with("Trying to associate");
    }
}

/// dhcpcd and systemd-networkd notice the new network themselves; dhclient
/// keeps the old address until it is asked again.
fn renew_address(paths: &Paths, name: &str) {
    let dhclient = std::fs::read_dir(&paths.proc)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read(e.path().join("cmdline")).ok())
        .find_map(|raw| {
            let args: Vec<String> = raw
                .split(|b| *b == 0)
                .filter(|a| !a.is_empty())
                .map(|a| String::from_utf8_lossy(a).into_owned())
                .collect();
            let program = args.first()?.rsplit('/').next()? == "dhclient";
            (program && args.last().map(String::as_str) == Some(name)).then_some(args)
        });
    let Some(args) = dhclient else {
        return;
    };
    // First give the address back, which ends the running one, then the same
    // command line again.
    let give_back: Vec<&str> = std::iter::once("-r")
        .chain(args[1..].iter().map(String::as_str))
        .collect();
    let again: Vec<&str> = args[1..].iter().map(String::as_str).collect();
    for arguments in [give_back, again] {
        match Command::new(&args[0]).args(arguments).status() {
            Ok(s) if s.success() => {}
            Ok(s) => tracing::warn!(interface = name, status = %s, "dhclient"),
            Err(e) => tracing::warn!(interface = name, error = %e, "dhclient"),
        }
    }
}

/// Whether an event changes the snapshot.
pub fn relevant(event: &str) -> bool {
    [
        "CTRL-EVENT-SCAN-RESULTS",
        "CTRL-EVENT-CONNECTED",
        "CTRL-EVENT-DISCONNECTED",
        "CTRL-EVENT-STATE-CHANGE",
        "CTRL-EVENT-NETWORK-ADDED",
        "CTRL-EVENT-NETWORK-REMOVED",
        "Trying to",
        "SME: Trying",
        "Associated with",
    ]
    .iter()
    .any(|e| event.starts_with(e))
}
