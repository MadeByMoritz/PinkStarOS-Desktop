// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What logind does when the lid closes or the power button is pressed
//! (`org.freedesktop.login1.Manager`). Changing it takes an administrator,
//! see [`super::admin`]. Blocks on D-Bus; runs on the worker.

use orbit_i18n::tr;

const DEST: &str = "org.freedesktop.login1";
const PATH: &str = "/org/freedesktop/login1";
const IFACE: &str = "org.freedesktop.login1.Manager";

/// The actions logind reports, as it spells them (`suspend`, `ignore`, …).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Handling {
    pub lid: Option<String>,
    /// With the mains plugged in; empty if it is the same.
    pub lid_plugged_in: Option<String>,
    pub power_key: Option<String>,
}

pub fn load() -> Handling {
    let call = zbus::block_on(async {
        let conn = zbus::Connection::system().await?;
        let proxy = zbus::Proxy::new(&conn, DEST, PATH, IFACE).await?;
        let lid = proxy.get_property::<String>("HandleLidSwitch").await.ok();
        let power_key = proxy.get_property::<String>("HandlePowerKey").await.ok();
        let lid_plugged_in = proxy
            .get_property::<String>("HandleLidSwitchExternalPower")
            .await
            .ok()
            .filter(|v| !v.is_empty());
        Ok::<Handling, zbus::Error>(Handling {
            lid,
            lid_plugged_in,
            power_key,
        })
    });
    call.unwrap_or_else(|e| {
        tracing::debug!("logind unavailable: {e}");
        Handling::default()
    })
}

/// What the settings offer, as logind spells it.
pub const ACTIONS: [&str; 5] = ["ignore", "lock", "suspend", "hibernate", "poweroff"];

/// A logind action in the user's language; unknown ones as they are.
pub fn action_label(action: &str) -> String {
    match action {
        "ignore" => tr("Nichts").to_owned(),
        "poweroff" => tr("Ausschalten").to_owned(),
        "reboot" => tr("Neu starten").to_owned(),
        "halt" => tr("Anhalten").to_owned(),
        "suspend" => tr("Bereitschaft").to_owned(),
        "hibernate" => tr("Ruhezustand").to_owned(),
        "hybrid-sleep" | "suspend-then-hibernate" => {
            tr("Bereitschaft, später Ruhezustand").to_owned()
        }
        "lock" => tr("Bildschirm sperren").to_owned(),
        other => other.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_are_named() {
        assert_eq!(action_label("suspend"), "Bereitschaft");
        assert_eq!(action_label("ignore"), "Nichts");
        assert_eq!(action_label("kexec"), "kexec");
    }
}
