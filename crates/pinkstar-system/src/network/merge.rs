// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! One snapshot from everything that can run Wi-Fi.
//!
//! NetworkManager is the base when it runs. An interface it leaves alone is
//! described by the service that does take care of it. Without
//! NetworkManager the kernel tells which devices there are.

use std::{collections::HashSet, path::Path, sync::Arc};

use super::{
    kernel::{self, Radio},
    Device, DeviceKind, DeviceState, Manager, NetworkState, NmState, SavedConnection,
};
use crate::{event::lock, runtime::StateCell, Availability};

/// What a service other than NetworkManager reports.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Part {
    pub devices: Vec<Device>,
    pub saved: Vec<SavedConnection>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Service {
    Iwd,
    ConnMan,
    Netd,
}

#[derive(Default)]
struct Parts {
    nm: Option<NetworkState>,
    iwd: Option<Part>,
    connman: Option<Part>,
    netd: Option<Part>,
    devices: Vec<Device>,
    radio: Radio,
}

/// The parts and the snapshot made of them.
#[derive(Clone)]
pub(super) struct Merger {
    parts: Arc<std::sync::Mutex<Parts>>,
    state: Arc<StateCell<NetworkState>>,
    /// Wakes the task that starts `pinkstar-netd` when it is needed.
    pub changed: Arc<zruntime::Event>,
}

impl Merger {
    pub fn new(state: Arc<StateCell<NetworkState>>) -> Self {
        Self {
            parts: Arc::default(),
            state,
            changed: Arc::new(zruntime::Event::new()),
        }
    }

    fn update(&self, f: impl FnOnce(&mut Parts)) {
        {
            let mut parts = lock(&self.parts);
            f(&mut parts);
            let merged = merge(&parts);
            // Under the lock, so an older snapshot never comes last.
            self.state.update(|s| *s = merged);
        }
        self.changed.notify(usize::MAX);
    }

    pub fn network_manager(&self, state: Option<NetworkState>) {
        self.update(|p| p.nm = state);
    }

    pub fn service(&self, service: Service, part: Option<Part>) {
        self.update(|p| match service {
            Service::Iwd => p.iwd = part,
            Service::ConnMan => p.connman = part,
            Service::Netd => p.netd = part,
        });
    }

    pub fn kernel(&self, devices: Vec<Device>, radio: Radio) {
        self.update(|p| {
            p.devices = devices;
            p.radio = radio;
        });
    }

    /// Wi-Fi interfaces nothing takes care of, for which `pinkstar-netd`
    /// may know better. Empty while it runs.
    pub fn orphans(&self, sysfs: &Path) -> HashSet<String> {
        let parts = lock(&self.parts);
        if parts.netd.is_some() {
            return HashSet::new();
        }
        let state = merge(&parts);
        kernel::wifi_interfaces(sysfs)
            .into_iter()
            .filter(|name| {
                !state
                    .devices
                    .iter()
                    .any(|d| d.interface == *name && d.managed)
            })
            .collect()
    }
}

fn merge(parts: &Parts) -> NetworkState {
    let standalone = parts.nm.is_none();
    let mut out = parts.nm.clone().unwrap_or_else(|| NetworkState {
        networking_enabled: true,
        wireless_enabled: parts.radio.wifi,
        wireless_hardware_enabled: parts.radio.hardware,
        wwan_enabled: parts.radio.wwan,
        devices: parts.devices.clone(),
        ..NetworkState::default()
    });
    for part in [&parts.iwd, &parts.connman, &parts.netd]
        .into_iter()
        .flatten()
    {
        let mut used = false;
        for new in &part.devices {
            let mut new = new.clone();
            match out
                .devices
                .iter_mut()
                .find(|d| d.interface == new.interface)
            {
                Some(d) if d.managed => continue,
                Some(d) => {
                    new.ip4 = new.ip4.or_else(|| d.ip4.take());
                    new.ip6 = new.ip6.or_else(|| d.ip6.take());
                    new.speed = new.speed.max(d.speed);
                    if new.hw_address.is_empty() {
                        new.hw_address = std::mem::take(&mut d.hw_address);
                    }
                    *d = new;
                }
                None => out.devices.push(new),
            }
            used = true;
        }
        if used {
            out.saved_connections.extend(part.saved.iter().cloned());
        }
    }
    if standalone && !out.devices.is_empty() {
        out.available = Availability::Available;
        out.devices.sort_by(|a, b| a.interface.cmp(&b.interface));
        let any = |s: DeviceState| out.devices.iter().any(|d| d.state == s);
        out.state = if any(DeviceState::Activated) {
            NmState::ConnectedGlobal
        } else if any(DeviceState::Connecting) {
            NmState::Connecting
        } else {
            NmState::Disconnected
        };
    }
    out
}

/// A Wi-Fi device of a service.
pub(super) fn wifi_device(path: String, interface: String, manager: Manager) -> Device {
    Device {
        path,
        interface,
        kind: DeviceKind::Wifi,
        state: DeviceState::Disconnected,
        managed: true,
        manager,
        hw_address: String::new(),
        speed: 0,
        active_connection: None,
        ip4: None,
        ip6: None,
        access_points: Vec::new(),
        last_scan: -1,
    }
}

/// A saved Wi-Fi network of a service.
pub(super) fn saved_wifi(path: String, ssid: &[u8], autoconnect: bool) -> SavedConnection {
    SavedConnection {
        path,
        id: String::from_utf8_lossy(ssid).into_owned(),
        kind: "802-11-wireless".into(),
        ssid: Some(ssid.to_vec()),
        autoconnect,
        ..SavedConnection::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wifi(name: &str, managed: bool, manager: Manager) -> Device {
        Device {
            managed,
            ..wifi_device(format!("/{manager:?}/{name}"), name.into(), manager)
        }
    }

    #[test]
    fn a_service_describes_only_what_networkmanager_leaves_alone() {
        let mut lazy = wifi("wlan0", false, Manager::None);
        lazy.ip4 = Some(super::super::IpConfig::default());
        lazy.hw_address = "AA".into();
        let mut parts = Parts {
            nm: Some(NetworkState {
                available: Availability::Available,
                devices: vec![lazy, wifi("wlan1", true, Manager::NetworkManager)],
                ..NetworkState::default()
            }),
            ..Parts::default()
        };
        let netd = Manager::Supplicant { saves: true };
        parts.netd = Some(Part {
            devices: vec![wifi("wlan0", true, netd), wifi("wlan1", true, netd)],
            saved: vec![saved_wifi("x".into(), b"Home", true)],
        });
        let s = merge(&parts);
        assert_eq!(s.devices.len(), 2);
        assert_eq!(s.devices[0].manager, netd);
        assert!(s.devices[0].ip4.is_some() && s.devices[0].hw_address == "AA");
        assert_eq!(s.devices[1].manager, Manager::NetworkManager);
        assert_eq!(s.saved_connections.len(), 1);
    }

    #[test]
    fn works_without_networkmanager() {
        let mut parts = Parts::default();
        assert!(!merge(&parts).available.is_available());
        let mut wired = wifi("eth0", false, Manager::None);
        wired.kind = DeviceKind::Ethernet;
        parts.devices = vec![wired];
        parts.radio.wifi = true;
        let mut up = wifi("wlan0", true, Manager::Iwd);
        up.state = DeviceState::Activated;
        parts.iwd = Some(Part {
            devices: vec![up],
            saved: Vec::new(),
        });
        let s = merge(&parts);
        assert!(s.available.is_available() && s.wireless_enabled);
        assert_eq!(s.state, NmState::ConnectedGlobal);
        assert_eq!(s.devices.len(), 2);
    }
}
