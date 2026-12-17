// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What programs were allowed to do (the permission store of
//! xdg-desktop-portal) and the list of files used last. Blocks on D-Bus and
//! GSettings; runs on the worker.

use std::collections::HashMap;
use std::process::{Command, Stdio};

use orbit_xdg::BaseDirs;
use zbus::{OwnedVariant, Variant};

const STORE: &str = "org.freedesktop.impl.portal.PermissionStore";
const STORE_PATH: &str = "/org/freedesktop/impl/portal/PermissionStore";
const SCHEMA: &str = "org.gnome.desktop.privacy";
const REMEMBER: &str = "remember-recent-files";

/// What a program can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Camera,
    Microphone,
    Speakers,
    Location,
    Screenshot,
    Background,
    Notifications,
    Wallpaper,
}

impl Access {
    const ALL: [Access; 8] = [
        Access::Camera,
        Access::Microphone,
        Access::Speakers,
        Access::Location,
        Access::Screenshot,
        Access::Background,
        Access::Notifications,
        Access::Wallpaper,
    ];

    /// Table and entry in the store.
    fn place(self) -> (&'static str, &'static str) {
        match self {
            Access::Camera => ("devices", "camera"),
            Access::Microphone => ("devices", "microphone"),
            Access::Speakers => ("devices", "speakers"),
            Access::Location => ("location", "location"),
            Access::Screenshot => ("screenshot", "screenshot"),
            Access::Background => ("background", "background"),
            Access::Notifications => ("notifications", "notification"),
            Access::Wallpaper => ("wallpaper", "wallpaper"),
        }
    }
}

/// An answer the user gave to a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Permission {
    /// Application ID; empty for programs that did not tell theirs.
    pub app: String,
    pub access: Access,
    pub allowed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Privacy {
    pub permissions: Vec<Permission>,
    /// Programs note which files were opened; `None` if nobody asks.
    pub remember: Option<bool>,
}

#[derive(Debug, Clone)]
pub enum Order {
    Load,
    Allow(Permission, bool),
    /// The program asks again next time.
    Forget(Permission),
    Remember(bool),
    ClearRecent,
}

/// Whether the values of an entry mean yes.
fn allows(values: &[String]) -> bool {
    !matches!(
        values.first().map(String::as_str),
        None | Some("no" | "NONE" | "0")
    )
}

async fn store(conn: &zbus::Connection) -> zbus::Result<zbus::Proxy<'static>> {
    zbus::Proxy::new(conn, STORE, STORE_PATH, STORE).await
}

fn permissions() -> zbus::Result<Vec<Permission>> {
    type Entry = (HashMap<String, Vec<String>>, OwnedVariant);
    zbus::block_on(async {
        let conn = zbus::Connection::session().await?;
        let proxy = store(&conn).await?;
        let mut list = Vec::new();
        for access in Access::ALL {
            // An entry nobody asked for does not exist.
            let Ok((apps, _)) = proxy.call::<_, _, Entry>("Lookup", &access.place()).await else {
                continue;
            };
            list.extend(apps.into_iter().map(|(app, values)| Permission {
                app,
                access,
                allowed: allows(&values),
            }));
        }
        Ok(list)
    })
}

fn allow(p: &Permission, on: bool) -> zbus::Result<()> {
    let (table, id) = p.access.place();
    let values: &[&str] = if on { &["yes"] } else { &["no"] };
    zbus::block_on(async {
        let conn = zbus::Connection::session().await?;
        let args = (table, false, id, p.app.as_str(), values);
        store(&conn).await?.call("SetPermission", &args).await
    })
}

fn forget(p: &Permission) -> zbus::Result<()> {
    let (table, id) = p.access.place();
    zbus::block_on(async {
        let conn = zbus::Connection::session().await?;
        let proxy = store(&conn).await?;
        let args = (table, id, p.app.as_str());
        match proxy.call("DeletePermission", &args).await {
            Ok(()) => Ok(()),
            // Old versions only know how to write the whole entry anew.
            Err(_) => {
                type Entry = (HashMap<String, Vec<String>>, OwnedVariant);
                let (mut apps, _): Entry = proxy.call("Lookup", &(table, id)).await?;
                apps.remove(&p.app);
                let args = (table, true, id, apps, Variant::from(0u8));
                proxy.call("Set", &args).await
            }
        }
    })
}

fn gsettings(args: &[&str]) -> Option<String> {
    let out = Command::new("gsettings")
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Removes the list GTK programs keep and the one of KDE programs.
fn clear_recent(base: &BaseDirs) -> std::io::Result<()> {
    let gone = |r: std::io::Result<()>| match r {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    gone(std::fs::remove_file(
        base.data_home.join("recently-used.xbel"),
    ))?;
    gone(std::fs::remove_dir_all(
        base.data_home.join("RecentDocuments"),
    ))
}

pub fn load() -> Privacy {
    let permissions = permissions().unwrap_or_else(|e| {
        tracing::debug!("no permission store: {e}");
        Vec::new()
    });
    Privacy {
        permissions,
        remember: gsettings(&["get", SCHEMA, REMEMBER]).map(|v| v == "true"),
    }
}

/// Carries out an order and tells how things are now.
pub fn run(order: Order) -> Result<Privacy, String> {
    match order {
        Order::Load => {}
        Order::Allow(p, on) => allow(&p, on).map_err(|e| e.to_string())?,
        Order::Forget(p) => forget(&p).map_err(|e| e.to_string())?,
        Order::Remember(on) => {
            let value = if on { "true" } else { "false" };
            gsettings(&["set", SCHEMA, REMEMBER, value]).ok_or_else(|| "gsettings".to_owned())?;
            if !on {
                clear_recent(&BaseDirs::from_process()).map_err(|e| e.to_string())?;
            }
        }
        Order::ClearRecent => {
            clear_recent(&BaseDirs::from_process()).map_err(|e| e.to_string())?;
        }
    }
    Ok(load())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read() {
        let v = |s: &[&str]| s.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
        assert!(allows(&v(&["yes"])));
        assert!(allows(&v(&["EXACT", "1700000000"])));
        assert!(!allows(&v(&["no"])));
        assert!(!allows(&v(&["NONE", "0"])));
        assert!(!allows(&[]));
    }

    #[test]
    fn both_lists_are_cleared() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let env = orbit_xdg::Env::from_pairs([("HOME", dir.path())]);
        let base = BaseDirs::from_env(&env);
        let old = base.data_home.join("RecentDocuments");
        std::fs::create_dir_all(&old).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(old.join("a.desktop"), "x").unwrap_or_else(|e| panic!("{e}"));
        let list = base.data_home.join("recently-used.xbel");
        std::fs::write(&list, "<xbel/>").unwrap_or_else(|e| panic!("{e}"));
        assert!(clear_recent(&base).is_ok());
        assert!(!list.exists() && !old.exists());
        assert!(clear_recent(&base).is_ok());
    }
}
