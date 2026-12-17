// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The paired devices, from BlueZ on the system bus.

use zbus::fdo::ManagedObjects;
use zbus::{Connection, Variant};

use crate::{text, Props};

/// Object Push, the service that takes files.
const OBJECT_PUSH: &str = "00001105-0000-1000-8000-00805f9b34fb";

/// A device that takes files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub address: String,
    pub name: String,
    pub icon: Option<String>,
}

fn objects() -> zbus::Result<ManagedObjects> {
    zbus::block_on(async {
        let conn = Connection::system().await?;
        let iface = "org.freedesktop.DBus.ObjectManager";
        let bluez = zbus::Proxy::new(&conn, "org.bluez", "/", iface).await?;
        // Somebody who switched Bluetooth off does not want it started.
        let flags = zbus::proxy::MethodFlags::NO_AUTO_START;
        bluez
            .call_with_flags("GetManagedObjects", flags, &())
            .await?
            .ok_or(zbus::Error::InvalidReply)
    })
}

fn takes_files(props: &Props) -> bool {
    let paired = matches!(props.get("Paired").map(|v| &**v), Some(Variant::Bool(true)));
    let services = props
        .get("UUIDs")
        .and_then(|v| Vec::<String>::try_from(v.clone()).ok())
        .unwrap_or_default();
    paired && services.iter().any(|u| u.eq_ignore_ascii_case(OBJECT_PUSH))
}

fn devices(objects: &ManagedObjects, keep: impl Fn(&Props) -> bool) -> Vec<Device> {
    let mut out: Vec<Device> = objects
        .values()
        .flat_map(|ifaces| ifaces.iter())
        .filter(|(name, props)| name.as_str() == "org.bluez.Device1" && keep(props))
        .filter_map(|(_, props)| {
            let address = text(props, "Address")?;
            Some(Device {
                name: text(props, "Alias").unwrap_or_else(|| address.clone()),
                icon: text(props, "Icon"),
                address,
            })
        })
        .collect();
    out.sort_by_key(|d| (d.name.to_lowercase(), d.address.clone()));
    out
}

/// Paired devices that take files. Empty without Bluetooth.
pub fn receivers() -> Vec<Device> {
    match objects() {
        Ok(all) => devices(&all, takes_files),
        Err(e) => {
            tracing::debug!(error = %e, "no Bluetooth");
            Vec::new()
        }
    }
}

/// The name of a device, or its address.
pub fn name_of(address: &str) -> String {
    let same = |p: &Props| text(p, "Address").is_some_and(|a| a.eq_ignore_ascii_case(address));
    objects()
        .ok()
        .and_then(|all| devices(&all, same).into_iter().next())
        .map_or_else(|| address.to_owned(), |d| d.name)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use zbus::names::OwnedInterfaceName;
    use zbus::{OwnedObjectPath, OwnedVariant};

    #[test]
    fn only_paired_devices_with_the_service_are_offered() {
        let mut all: ManagedObjects = HashMap::new();
        let mut add = |n: u8, name: &str, paired: bool, uuid: &str| {
            let v = |v: Variant<'static>| OwnedVariant::try_from(v).unwrap();
            let props: Props = HashMap::from([
                (
                    "Address".into(),
                    v(Variant::from(format!("00:00:00:00:00:0{n}"))),
                ),
                ("Alias".into(), v(Variant::from(name.to_owned()))),
                ("Paired".into(), v(Variant::from(paired))),
                ("UUIDs".into(), v(Variant::from(vec![uuid.to_owned()]))),
            ]);
            let iface = OwnedInterfaceName::try_from("org.bluez.Device1").unwrap();
            let path = OwnedObjectPath::try_from(format!("/org/bluez/d{n}")).unwrap();
            all.insert(path, HashMap::from([(iface, props)]));
        };
        add(1, "Telefon", true, "00001105-0000-1000-8000-00805F9B34FB");
        add(2, "Kopfhörer", true, "0000110b-0000-1000-8000-00805f9b34fb");
        add(3, "Fremd", false, OBJECT_PUSH);
        let found = devices(&all, takes_files);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Telefon");
        assert_eq!(found[0].address, "00:00:00:00:00:01");
    }
}
