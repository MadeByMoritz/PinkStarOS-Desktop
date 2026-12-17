// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! How far the machine is protected: what the firmware checks when it
//! starts, and which Thunderbolt devices may connect. Only says what could
//! be read. Blocks; runs on the worker.

use std::path::Path;
use std::sync::Once;

use orbit_automount::bolt::{self, Thunderbolt};
use orbit_i18n::tr;

const FIRMWARE: &str = "/sys/firmware/efi";
const GLOBAL: &str = "8be4df61-93ca-11d2-aa0d-00e098032b8c";
const SHIM: &str = "605dab50-e046-4300-abb6-3dd810dd8b23";

/// What the firmware checks before it starts a system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SecureBoot {
    /// Started the old way, without UEFI.
    NoUefi,
    /// There is UEFI, but it does not say.
    #[default]
    Unknown,
    Off,
    /// Off, and without keys it could not check anything either.
    Setup,
    On,
    /// The firmware checks, but shim was told to let everything through.
    Bypassed,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Security {
    pub secure_boot: SecureBoot,
    pub thunderbolt: Thunderbolt,
}

#[derive(Debug, Clone)]
pub enum Order {
    Load,
    /// Let a Thunderbolt device through, and whether for good.
    Allow(String, bool),
    Forget(String),
}

/// A variable of the firmware that holds one byte, after four of flags.
fn flag(dir: &Path, name: &str, vendor: &str) -> Option<bool> {
    let data = std::fs::read(dir.join(format!("efivars/{name}-{vendor}"))).ok()?;
    match data.as_slice() {
        [_, _, _, _, value] => Some(*value == 1),
        _ => None,
    }
}

fn secure_boot(dir: &Path) -> SecureBoot {
    if !dir.is_dir() {
        return SecureBoot::NoUefi;
    }
    let setup = flag(dir, "SetupMode", GLOBAL) == Some(true);
    match flag(dir, "SecureBoot", GLOBAL) {
        None => SecureBoot::Unknown,
        Some(false) if setup => SecureBoot::Setup,
        Some(false) => SecureBoot::Off,
        Some(true) if flag(dir, "MokSBStateRT", SHIM) == Some(true) => SecureBoot::Bypassed,
        Some(true) => SecureBoot::On,
    }
}

fn load() -> Security {
    Security {
        secure_boot: secure_boot(Path::new(FIRMWARE)),
        thunderbolt: bolt::load(),
    }
}

/// Carries out an order; the state afterwards comes with it. `later` takes
/// what changes after that.
pub fn run(
    order: Order,
    later: Option<impl Fn(Security) + Send + 'static>,
) -> (Result<(), String>, Security) {
    static WATCHED: Once = Once::new();
    if let Some(later) = later {
        WATCHED.call_once(|| {
            let changed = move || {
                later(load());
                true
            };
            if let Err(e) = bolt::watch(changed) {
                tracing::info!("bolt is not watched: {e}");
            }
        });
    }
    let result = match order {
        Order::Load => Ok(()),
        Order::Allow(uid, keep) => bolt::allow(&uid, keep),
        Order::Forget(uid) => bolt::forget(&uid),
    };
    let result = result.map_err(|e| {
        tracing::warn!("bolt: {e}");
        if bolt::refused(&e) {
            tr("Die Berechtigung fehlt.").to_owned()
        } else {
            tr("Das Gerät ließ sich nicht umstellen.").to_owned()
        }
    });
    (result, load())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secure_boot_is_only_on_when_it_checks() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let dir = tmp.path();
        assert_eq!(secure_boot(&dir.join("efi")), SecureBoot::NoUefi);
        assert_eq!(secure_boot(dir), SecureBoot::Unknown);
        std::fs::create_dir(dir.join("efivars")).unwrap_or_default();
        let put = |name: &str, vendor: &str, data: &[u8]| {
            std::fs::write(dir.join(format!("efivars/{name}-{vendor}")), data).unwrap_or_default();
        };
        put("SecureBoot", GLOBAL, &[6, 0, 0, 0]);
        assert_eq!(secure_boot(dir), SecureBoot::Unknown);
        put("SecureBoot", GLOBAL, &[6, 0, 0, 0, 0]);
        assert_eq!(secure_boot(dir), SecureBoot::Off);
        put("SetupMode", GLOBAL, &[6, 0, 0, 0, 1]);
        assert_eq!(secure_boot(dir), SecureBoot::Setup);
        put("SetupMode", GLOBAL, &[6, 0, 0, 0, 0]);
        put("SecureBoot", GLOBAL, &[6, 0, 0, 0, 1]);
        assert_eq!(secure_boot(dir), SecureBoot::On);
        put("MokSBStateRT", SHIM, &[6, 0, 0, 0, 1]);
        assert_eq!(secure_boot(dir), SecureBoot::Bypassed);
    }
}
