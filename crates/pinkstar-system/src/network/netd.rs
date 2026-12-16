// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `pinkstar-netd`: Wi-Fi run by a wpa_supplicant that only root may talk
//! to, such as the one ifupdown starts after a Debian installation.

use std::collections::HashMap;

use futures_util::StreamExt;
use pinkstar_netd::state::{Interface, Link, Security as NetdSecurity, State};
use zbus::Connection;

use super::{
    merge::{saved_wifi, wifi_device, Merger, Part, Service},
    AccessPoint, DeviceState, Enterprise, Manager, Security,
};
use crate::{dbus, Error, Result};

pub(super) const NAME: &str = "org.pinkstaros.Net";
const PATH: &str = "/org/pinkstaros/Net";
const IFACE: &str = "org.pinkstaros.Net1";
/// In front of the interface name in device paths.
const PREFIX: &str = "netd:";

fn part(state: State) -> Part {
    let mut out = Part::default();
    for i in state.interfaces {
        let path = format!("{PREFIX}{}", i.name);
        for s in &i.saved {
            out.saved
                .push(saved_wifi(network_path(&path, &s.ssid), &s.ssid, true));
        }
        out.devices.push(device(path, i));
    }
    out
}

fn network_path(device: &str, ssid: &[u8]) -> String {
    format!("{device}/{}", pinkstar_netd::parse::hex(ssid))
}

fn device(path: String, i: Interface) -> super::Device {
    let connected = i.link == Link::Connected;
    let mut out = wifi_device(path, i.name, Manager::Supplicant { saves: i.saves });
    out.state = match i.link {
        Link::Off => DeviceState::Unavailable,
        Link::Disconnected => DeviceState::Disconnected,
        Link::Connecting => DeviceState::Connecting,
        Link::Connected => DeviceState::Activated,
    };
    out.hw_address = i.address.to_uppercase();
    out.access_points = i
        .access_points
        .into_iter()
        .map(|ap| AccessPoint {
            path: network_path(&out.path, &ap.ssid),
            ssid: String::from_utf8_lossy(&ap.ssid).into_owned(),
            strength: ap.strength,
            security: match ap.security {
                NetdSecurity::Open => Security::Open,
                NetdSecurity::Owe => Security::Owe,
                NetdSecurity::Wep => Security::Wep,
                NetdSecurity::Wpa => Security::WpaPersonal,
                NetdSecurity::Sae => Security::Wpa3Personal,
                NetdSecurity::Enterprise => Security::Enterprise,
            },
            frequency: ap.frequency,
            connected: connected && i.bssid.as_deref() == Some(ap.bssid.as_str()),
            known: i.saved.iter().any(|s| s.ssid == ap.ssid),
            bssid: ap.bssid,
            ssid_bytes: ap.ssid,
        })
        .collect();
    out.access_points.sort_by(|a, b| {
        b.strength
            .cmp(&a.strength)
            .then_with(|| a.ssid.cmp(&b.ssid))
    });
    out
}

pub(super) async fn watch(conn: Connection, owner: String, merger: Merger) -> zbus::Result<()> {
    let mut signals = dbus::signals_from(&conn, &owner).await?;
    let take = |text: &str| match serde_json::from_str::<State>(text) {
        Ok(s) => merger.service(Service::Netd, Some(part(s))),
        Err(e) => tracing::warn!(error = %e, "state of pinkstar-netd not understood"),
    };
    take(&dbus::call::<_, String>(&conn, NAME, PATH, IFACE, "GetState", &()).await?);
    while let Some(msg) = signals.next().await {
        if let Ok(text) = msg?.body().deserialize::<String>() {
            take(&text);
        }
    }
    Ok(())
}

/// Interface of a device path.
fn interface(path: &str) -> Result<&str> {
    path.strip_prefix(PREFIX)
        .ok_or_else(|| Error::InvalidArgument(path.to_owned()))
}

/// Interface and SSID of a network path.
fn network(path: &str) -> Result<(&str, Vec<u8>)> {
    let bad = || Error::InvalidArgument(path.to_owned());
    let (device, ssid) = path.rsplit_once('/').ok_or_else(bad)?;
    let ssid = pinkstar_netd::parse::unhex(ssid).ok_or_else(bad)?;
    Ok((interface(device)?, ssid))
}

async fn call<B>(conn: &Connection, method: &str, body: &B) -> Result<()>
where
    B: serde::Serialize + zbus::DynamicType,
{
    // Connecting takes up to 25 seconds, longer than a usual call may.
    dbus::call_interactive::<_, ()>(conn, NAME, PATH, IFACE, method, body).await?;
    Ok(())
}

pub(super) async fn scan(conn: &Connection, device: &str) -> Result<()> {
    call(conn, "Scan", &interface(device)?).await
}

pub(super) async fn disconnect(conn: &Connection, device: &str) -> Result<()> {
    call(conn, "Disconnect", &interface(device)?).await
}

pub(super) async fn forget(conn: &Connection, saved: &str) -> Result<()> {
    call(conn, "Forget", &network(saved)?).await
}

pub(super) async fn connect(
    conn: &Connection,
    ap: &AccessPoint,
    password: Option<&str>,
    login: Option<&Enterprise>,
) -> Result<()> {
    let (interface, ssid) = network(&ap.path)?;
    let security = match ap.security {
        Security::Open => "open",
        Security::Owe => "owe",
        Security::Wep => "wep",
        Security::WpaPersonal => "wpa",
        Security::Wpa3Personal => "sae",
        Security::Enterprise => "enterprise",
    };
    let options = match (login, password) {
        (Some(login), _) => login.options(),
        (None, Some(p)) => HashMap::from([("password".to_owned(), p.to_owned())]),
        (None, None) => HashMap::new(),
    };
    call(conn, "Connect", &(interface, ssid, security, options)).await
}

/// Let `pinkstar-netd` write the login for iwd or ConnMan.
pub(super) async fn provision(
    conn: &Connection,
    manager: &str,
    ssid: &[u8],
    login: &Enterprise,
) -> Result<()> {
    call(conn, "Provision", &(manager, ssid, login.options())).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinkstar_netd::state;

    #[test]
    fn paths_lead_back_to_the_network() -> Result<()> {
        let p = part(State {
            interfaces: vec![Interface {
                name: "wlan0".into(),
                link: Link::Connected,
                bssid: Some("02:01".into()),
                saves: true,
                saved: vec![state::Saved {
                    ssid: b"Caf\xc3\xa9".to_vec(),
                }],
                access_points: vec![state::AccessPoint {
                    bssid: "02:01".into(),
                    ssid: b"Caf\xc3\xa9".to_vec(),
                    frequency: 2412,
                    strength: 70,
                    security: NetdSecurity::Sae,
                }],
                ..Interface::default()
            }],
        });
        let d = &p.devices[0];
        assert_eq!(interface(&d.path)?, "wlan0");
        let ap = &d.access_points[0];
        assert!(ap.connected && ap.known);
        assert_eq!(network(&ap.path)?, ("wlan0", ap.ssid_bytes.clone()));
        assert_eq!(network(&p.saved[0].path)?, network(&ap.path)?);
        assert!(network("/org/x/1").is_err() && interface("wlan0").is_err());
        Ok(())
    }
}
