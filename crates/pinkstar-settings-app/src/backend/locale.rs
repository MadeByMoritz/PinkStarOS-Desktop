// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The system locale through `org.freedesktop.locale1` (systemd-localed).
//! Reading needs no rights; `SetLocale` asks polkit. Everything here
//! blocks on D-Bus and runs on the worker.

use std::ffi::CString;

use pinkstar_i18n::tr;

const DEST: &str = "org.freedesktop.locale1";
const PATH: &str = "/org/freedesktop/locale1";
const IFACE: &str = "org.freedesktop.locale1";

/// What the system says about its locale.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocaleState {
    /// The service answered.
    pub available: bool,
    /// `NAME=value` assignments, as the service lists them.
    pub entries: Vec<String>,
}

pub fn load() -> LocaleState {
    let call = zbus::block_on(async {
        let conn = zbus::Connection::system().await?;
        let proxy = zbus::Proxy::new(&conn, DEST, PATH, IFACE).await?;
        proxy.get_property::<Vec<String>>("Locale").await
    });
    match call {
        Ok(entries) => LocaleState {
            available: true,
            entries,
        },
        Err(e) => {
            tracing::debug!("locale1 unavailable: {e}");
            LocaleState::default()
        }
    }
}

/// Whether the C library can load `locale`, that is, whether it has been
/// generated on this system. Setting a locale that is missing would drop
/// every foreign program back to English.
pub fn generated(locale: &str) -> bool {
    let Ok(name) = CString::new(locale) else {
        return false;
    };
    // SAFETY: `name` is a valid C string for the call; a null base asks
    // for a fresh locale object, which is freed right below.
    let handle = unsafe { libc::newlocale(libc::LC_ALL_MASK, name.as_ptr(), std::ptr::null_mut()) };
    if handle.is_null() {
        return false;
    }
    // SAFETY: `handle` came from newlocale above and is not used again.
    unsafe { libc::freelocale(handle) };
    true
}

/// `SetLocale` with interactive authorization; returns what is set now.
pub fn set(entries: Vec<String>) -> Result<Vec<String>, String> {
    let call = zbus::block_on(async {
        let conn = zbus::Connection::system().await?;
        let proxy = zbus::Proxy::new(&conn, DEST, PATH, IFACE).await?;
        let () = proxy.call("SetLocale", &(&entries, true)).await?;
        Ok::<(), zbus::Error>(())
    });
    match call {
        Ok(()) => Ok(entries),
        Err(e) => {
            let text = e.to_string();
            Err(
                if text.contains("AccessDenied") || text.contains("NotAuthorized") {
                    tr("Die Änderung wurde nicht bestätigt.").to_owned()
                } else {
                    pinkstar_i18n::tr!("Sprachdienst des Systems: {fehler}", fehler = text)
                },
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_c_locale_always_exists() {
        assert!(generated("C"));
        assert!(generated("POSIX"));
        assert!(!generated("xx_XX.UTF-8"));
        assert!(!generated("mit\0null"));
    }
}
