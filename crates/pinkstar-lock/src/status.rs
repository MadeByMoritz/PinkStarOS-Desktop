// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Battery and network symbols for the bar, from the snapshots of
//! `pinkstar-system`. Machines without battery or NetworkManager show
//! nothing.

use pinkstar_system::network::{NetworkState, NmState};
use pinkstar_system::power::{BatteryState, PowerState};
use pinkstar_system::Availability;

use crate::messages;

/// Icon, text and tooltip of the battery, `None` without one.
pub fn battery(state: &PowerState) -> Option<(String, String, String)> {
    let b = state.battery.as_ref()?;
    let charging = matches!(
        b.state,
        BatteryState::Charging | BatteryState::PendingCharge
    );
    // Use the same ten-percent steps and names as the desktop panel.
    let level = ((b.percentage / 10.0).round() * 10.0).clamp(0.0, 100.0) as u32;
    let suffix = if charging { "-charging" } else { "" };
    let icon = format!("battery-level-{level}{suffix}");
    let tip = if charging {
        messages::CHARGING
    } else if b.state == BatteryState::Full {
        "Akku vollständig geladen"
    } else {
        messages::ON_BATTERY
    };
    Some((icon, messages::percent(b.percentage), tip.to_owned()))
}

/// Icon and tooltip of the network, `None` without NetworkManager.
pub fn network(state: &NetworkState) -> Option<(String, String)> {
    if state.available != Availability::Available {
        return None;
    }
    let connected = matches!(
        state.state,
        NmState::ConnectedGlobal | NmState::ConnectedSite | NmState::ConnectedLocal
    );
    // When another service owns all interfaces, NetworkManager cannot
    // distinguish an active connection from an offline machine.
    if !connected && !state.devices.iter().any(|d| d.managed) {
        return None;
    }
    if !connected {
        return Some(("network-offline".into(), messages::OFFLINE.into()));
    }
    let wireless = state.primary().is_some_and(|c| c.kind == "802-11-wireless");
    Some(if wireless {
        ("network-wireless".into(), messages::WIRELESS.into())
    } else {
        ("network-wired".into(), messages::WIRED.into())
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use pinkstar_system::network::ActiveConnection;
    use pinkstar_system::power::Battery;

    #[test]
    fn no_battery_no_symbol() {
        assert_eq!(battery(&PowerState::default()), None);
    }

    #[test]
    fn battery_level_and_text() {
        let state = PowerState {
            battery: Some(Battery {
                percentage: 76.4,
                icon_name: "battery-good-symbolic".into(),
                state: BatteryState::Discharging,
                ..Battery::default()
            }),
            ..PowerState::default()
        };
        let (icon, text, tip) = battery(&state).unwrap();
        assert_eq!(icon, "battery-level-80");
        assert_eq!(text, "76 %");
        assert_eq!(tip, messages::ON_BATTERY);
    }

    #[test]
    fn network_kinds() {
        assert_eq!(network(&NetworkState::default()), None);
        let mut s = NetworkState {
            available: Availability::Available,
            ..NetworkState::default()
        };
        assert_eq!(network(&s), None, "no managed interfaces");
        s.state = NmState::ConnectedGlobal;
        s.primary_connection = Some("/c/1".into());
        s.active_connections = vec![ActiveConnection {
            path: "/c/1".into(),
            kind: "802-11-wireless".into(),
            ..ActiveConnection::default()
        }];
        assert_eq!(network(&s).unwrap().0, "network-wireless");
    }
}
