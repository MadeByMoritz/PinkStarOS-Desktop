// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The name of the machine, through `org.freedesktop.hostname1`.

use orbit_i18n::tr;
use zbus::proxy::MethodFlags;

const NAME: &str = "org.freedesktop.hostname1";
const PATH: &str = "/org/freedesktop/hostname1";

/// The form of `name` the network can use: small letters, digits and
/// dashes.
pub fn network_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().to_lowercase().chars() {
        match c {
            'ä' => out.push_str("ae"),
            'ö' => out.push_str("oe"),
            'ü' => out.push_str("ue"),
            'ß' => out.push_str("ss"),
            c if c.is_ascii_alphanumeric() => out.push(c),
            '\'' | '’' => {}
            _ if !out.ends_with('-') => out.push('-'),
            _ => {}
        }
    }
    out.truncate(63);
    out.trim_matches('-').to_owned()
}

/// Gives the machine the name `name`; blocks while a password is asked for.
pub fn set(name: &str) -> Result<(), String> {
    let network = network_name(name);
    if network.is_empty() {
        return Err(
            tr("Der Name braucht mindestens einen Buchstaben oder eine Ziffer.").to_owned(),
        );
    }
    let call = zbus::block_on(async {
        let conn = zbus::Connection::system().await?;
        let proxy = zbus::Proxy::new(&conn, NAME, PATH, NAME).await?;
        let ask = MethodFlags::ALLOW_INTERACTIVE_AUTH;
        for (method, value) in [
            ("SetStaticHostname", network.as_str()),
            ("SetPrettyHostname", name.trim()),
        ] {
            let _: Option<()> = proxy.call_with_flags(method, ask, &(value, true)).await?;
        }
        Ok::<(), zbus::Error>(())
    });
    call.map_err(|e| {
        tracing::debug!("hostname: {e}");
        tr("Das System hat die Änderung abgelehnt.").to_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_made_fit_for_the_network() {
        assert_eq!(network_name("Moritz’ Gerät Nr. 2"), "moritz-geraet-nr-2");
        assert_eq!(network_name("  --Büro--  "), "buero");
        assert_eq!(network_name("日本"), "");
    }
}
