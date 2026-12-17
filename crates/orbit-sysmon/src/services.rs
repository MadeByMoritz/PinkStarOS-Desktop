// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Services of the system and of the user, through systemd's D-Bus
//! interface. Changing one of the system asks for the password by polkit.

use std::collections::HashMap;

use zbus::proxy::{CacheProperties, MethodFlags};
use zbus::{Connection, OwnedObjectPath, Proxy};

const NAME: &str = "org.freedesktop.systemd1";
const PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";

/// What a service does right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ServiceState {
    Running,
    /// Ran once and counts as active.
    Done,
    Changing,
    Failed,
    Stopped,
}

/// One service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    /// Unit name with `.service`.
    pub name: String,
    pub description: String,
    /// Belongs to the user's manager.
    pub user: bool,
    pub state: ServiceState,
    /// Starts by itself; `None` if it cannot be switched.
    pub automatic: Option<bool>,
}

/// What can be done with a service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
    Enable,
    Disable,
}

/// The two service managers.
pub struct Services {
    system: Option<Connection>,
    user: Option<Connection>,
}

type Unit = (
    String,
    String,
    String,
    String,
    String,
    String,
    OwnedObjectPath,
    u32,
    String,
    OwnedObjectPath,
);

fn state(active: &str, sub: &str) -> ServiceState {
    match (active, sub) {
        ("active", "running") => ServiceState::Running,
        ("active", _) => ServiceState::Done,
        ("activating" | "deactivating" | "reloading", _) => ServiceState::Changing,
        ("failed", _) => ServiceState::Failed,
        _ => ServiceState::Stopped,
    }
}

fn automatic(file_state: &str) -> Option<bool> {
    match file_state {
        "enabled" | "enabled-runtime" => Some(true),
        "disabled" => Some(false),
        _ => None,
    }
}

async fn manager(conn: &Connection) -> zbus::Result<Proxy<'_>> {
    zbus::proxy::Builder::new(conn)
        .destination(NAME)
        .path(PATH)
        .interface(MANAGER)
        .cache_properties(CacheProperties::No)
        .build()
        .await
}

async fn read(conn: &Connection, user: bool) -> zbus::Result<Vec<Service>> {
    let m = manager(conn).await?;
    let files: Vec<(String, String)> = m
        .call(
            "ListUnitFilesByPatterns",
            &(Vec::<&str>::new(), vec!["*.service"]),
        )
        .await?;
    let files: HashMap<String, String> = files
        .into_iter()
        .filter_map(|(path, s)| Some((path.rsplit('/').next()?.to_owned(), s)))
        .collect();
    let units: Vec<Unit> = m
        .call(
            "ListUnitsByPatterns",
            &(Vec::<&str>::new(), vec!["*.service"]),
        )
        .await?;
    let mut out: HashMap<String, Service> = files
        .iter()
        // Templates (`name@.service`) are no services by themselves,
        // and aliases are other names of some that are listed.
        .filter(|(name, s)| !name.contains("@.") && *s != "alias")
        .map(|(name, s)| {
            let service = Service {
                name: name.clone(),
                description: String::new(),
                user,
                state: ServiceState::Stopped,
                automatic: automatic(s),
            };
            (name.clone(), service)
        })
        .collect();
    for (name, description, load, active, sub, ..) in units {
        if load != "loaded" {
            continue;
        }
        let service = Service {
            automatic: files.get(&name).and_then(|s| automatic(s)),
            description,
            user,
            state: state(&active, &sub),
            name: name.clone(),
        };
        out.insert(name, service);
    }
    Ok(out.into_values().collect())
}

impl Services {
    pub fn connect() -> Self {
        Self {
            system: zbus::block_on(Connection::system()).ok(),
            user: zbus::block_on(Connection::session()).ok(),
        }
    }

    /// All services, unsorted. A manager that does not answer has none.
    pub fn list(&self) -> Vec<Service> {
        zbus::block_on(async {
            let mut all = Vec::new();
            for (conn, user) in [(&self.system, false), (&self.user, true)] {
                if let Some(conn) = conn {
                    all.extend(read(conn, user).await.unwrap_or_default());
                }
            }
            all
        })
    }

    /// Carries out `action`; returns whether it was accepted. Waits for the
    /// password if one is needed.
    pub fn act(&self, name: &str, user: bool, action: ServiceAction) -> bool {
        let Some(conn) = (if user { &self.user } else { &self.system }) else {
            return false;
        };
        zbus::block_on(change(conn, name, action)).is_ok()
    }
}

async fn change(conn: &Connection, name: &str, action: ServiceAction) -> zbus::Result<()> {
    let m = manager(conn).await?;
    let ask = MethodFlags::ALLOW_INTERACTIVE_AUTH;
    let method = match action {
        ServiceAction::Start => "StartUnit",
        ServiceAction::Stop => "StopUnit",
        ServiceAction::Restart => "RestartUnit",
        ServiceAction::Enable | ServiceAction::Disable => {
            type Changes = Vec<(String, String, String)>;
            if action == ServiceAction::Enable {
                let _: Option<(bool, Changes)> = m
                    .call_with_flags("EnableUnitFiles", ask, &(vec![name], false, false))
                    .await?;
            } else {
                let _: Option<Changes> = m
                    .call_with_flags("DisableUnitFiles", ask, &(vec![name], false))
                    .await?;
            }
            let _: Option<()> = m.call_with_flags("Reload", ask, &()).await?;
            return Ok(());
        }
    };
    let _: Option<OwnedObjectPath> = m.call_with_flags(method, ask, &(name, "replace")).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_are_told_apart() {
        assert_eq!(state("active", "running"), ServiceState::Running);
        assert_eq!(state("active", "exited"), ServiceState::Done);
        assert_eq!(state("failed", "failed"), ServiceState::Failed);
        assert_eq!(state("inactive", "dead"), ServiceState::Stopped);
        assert_eq!(automatic("enabled"), Some(true));
        assert_eq!(automatic("static"), None);
    }
}
