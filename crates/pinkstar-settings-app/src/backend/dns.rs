// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The name servers of the system, through `pinkstar-netd`. Blocks on
//! D-Bus; runs on the worker.

use std::net::IpAddr;

use pinkstar_i18n::tr;
use pinkstar_netd::dns::Dns;
use zbus::OwnedVariant;

const DEST: &str = "org.pinkstaros.Net";
const PATH: &str = "/org/pinkstaros/Net";
const IFACE: &str = "org.pinkstaros.Net1";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DnsState {
    pub dns: Dns,
    /// The service that asks the servers runs.
    pub available: bool,
    /// The server asked last.
    pub current: Option<String>,
}

async fn current(conn: &zbus::Connection) -> Option<String> {
    let resolved = zbus::Proxy::new(
        conn,
        "org.freedesktop.resolve1",
        "/org/freedesktop/resolve1",
        "org.freedesktop.resolve1.Manager",
    )
    .await
    .ok()?;
    let value: OwnedVariant = resolved.get_property("CurrentDNSServer").await.ok()?;
    let (_, _, address) = <(i32, i32, Vec<u8>)>::try_from(value).ok()?;
    let ip: IpAddr = match address.len() {
        4 => <[u8; 4]>::try_from(address).ok()?.into(),
        16 => <[u8; 16]>::try_from(address).ok()?.into(),
        _ => return None,
    };
    Some(ip.to_string())
}

pub fn load() -> DnsState {
    let call = zbus::block_on(async {
        let conn = zbus::Connection::system().await?;
        let net = zbus::Proxy::new(&conn, DEST, PATH, IFACE).await?;
        let (text, available): (String, bool) = net.call("GetDns", &()).await?;
        Ok::<_, zbus::Error>(DnsState {
            dns: serde_json::from_str(&text).unwrap_or_default(),
            available,
            current: current(&conn).await,
        })
    });
    call.unwrap_or_else(|e| {
        tracing::debug!("name servers not read: {e}");
        DnsState::default()
    })
}

/// Takes some seconds: the service tries whether names still resolve.
pub fn set(dns: &Dns) -> Result<(), String> {
    let text = serde_json::to_string(dns).map_err(|e| e.to_string())?;
    let call = zbus::block_on(async {
        let conn = zbus::Connection::system().await?;
        let net = zbus::Proxy::new(&conn, DEST, PATH, IFACE).await?;
        net.call::<_, _, ()>("SetDns", &(text,)).await
    });
    match call {
        Ok(()) => Ok(()),
        Err(zbus::Error::MethodError(name, message, _)) => Err(match name.as_str() {
            "org.pinkstaros.Net.Error.Timeout" => {
                tr("Die Server antworten nicht. Die alte Einstellung gilt weiter.").into()
            }
            "org.pinkstaros.Net.Error.NotAuthorized" => tr("Dafür fehlt die Berechtigung.").into(),
            _ => message.unwrap_or_else(|| name.to_string()),
        }),
        Err(e) => {
            tracing::info!("name servers not set: {e}");
            Err(tr("Der zuständige Dienst läuft nicht.").into())
        }
    }
}
