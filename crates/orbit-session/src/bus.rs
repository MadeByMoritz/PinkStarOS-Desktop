// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The session bus: environment of the systemd user manager and of D-Bus
//! activation, through their official interfaces
//! (`org.freedesktop.systemd1.Manager.Environment`/`SetEnvironment`/
//! `UnsetEnvironment` and `org.freedesktop.DBus.UpdateActivationEnvironment`).
//! Without a session bus or a user manager the calls fail quietly with a
//! log line; the session works without them.

use std::collections::HashMap;

use tracing::{debug, info};
use zbus::{Connection, OwnedObjectPath};

const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";

async fn proxy<'a>(
    conn: &'a Connection,
    dest: &'static str,
    path: &'static str,
    iface: &'static str,
) -> zbus::Result<zbus::Proxy<'a>> {
    zbus::proxy::Builder::new(conn)
        .destination(dest)
        .path(path)
        .interface(iface)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
}

pub struct Bus {
    conn: Connection,
}

impl Bus {
    pub fn connect() -> Option<Self> {
        match zbus::block_on(Connection::session()) {
            Ok(conn) => Some(Self { conn }),
            Err(e) => {
                info!("no session bus, environment stays local: {e}");
                None
            }
        }
    }

    /// `KEY=VALUE` lines of the systemd user manager (includes environment.d).
    pub fn manager_environment(&self) -> Vec<String> {
        let result = zbus::block_on(async {
            let p = proxy(&self.conn, SYSTEMD, SYSTEMD_PATH, MANAGER).await?;
            p.get_property::<Vec<String>>("Environment").await
        });
        match result {
            Ok(lines) => lines,
            Err(e) => {
                info!("systemd user manager not reachable: {e}");
                Vec::new()
            }
        }
    }

    /// Hand variables to systemd --user and to D-Bus activated services.
    pub fn export(&self, vars: &[(String, String)]) {
        let lines: Vec<String> = vars.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let map: HashMap<&str, &str> = vars.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let result = zbus::block_on(async {
            let p = proxy(&self.conn, SYSTEMD, SYSTEMD_PATH, MANAGER).await?;
            let systemd: zbus::Result<()> = p.call("SetEnvironment", &(lines,)).await;
            let d = proxy(
                &self.conn,
                "org.freedesktop.DBus",
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
            )
            .await?;
            let dbus: zbus::Result<()> = d.call("UpdateActivationEnvironment", &(map,)).await;
            Ok::<_, zbus::Error>((systemd, dbus))
        });
        match result {
            Ok((systemd, dbus)) => {
                if let Err(e) = systemd {
                    info!("systemd user manager did not take the environment: {e}");
                }
                if let Err(e) = dbus {
                    info!("D-Bus activation environment not updated: {e}");
                }
                debug!(count = vars.len(), "environment exported");
            }
            Err(e) => info!("environment not exported: {e}"),
        }
    }

    /// Stop services that drew on the display that is gone, so the next
    /// session gets fresh ones.
    pub fn stop(&self, units: &[&str]) {
        zbus::block_on(async {
            for unit in units {
                let result = async {
                    let p = proxy(&self.conn, SYSTEMD, SYSTEMD_PATH, MANAGER).await?;
                    p.call::<_, _, OwnedObjectPath>("StopUnit", &(*unit, "replace"))
                        .await
                };
                if let Err(e) = result.await {
                    debug!("{unit} not stopped: {e}");
                }
            }
        });
    }

    /// Remove variables of this session from systemd --user at the end.
    pub fn unexport(&self, keys: &[&str]) {
        let keys: Vec<String> = keys.iter().map(|k| (*k).to_owned()).collect();
        let result = zbus::block_on(async {
            let p = proxy(&self.conn, SYSTEMD, SYSTEMD_PATH, MANAGER).await?;
            p.call::<_, _, ()>("UnsetEnvironment", &(keys,)).await
        });
        if let Err(e) = result {
            debug!("UnsetEnvironment: {e}");
        }
    }
}
