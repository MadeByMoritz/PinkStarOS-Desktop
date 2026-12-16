// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Battery and network symbols for the bar, from the snapshots of
//! `pinkstar-system`. Machines without battery or NetworkManager show
//! nothing.

use pinkstar_shell::model::status as panel;
use pinkstar_system::network::NetworkState;
use pinkstar_system::power::{BatteryState, PowerState};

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
        pinkstar_i18n::mark("Akku vollständig geladen")
    } else {
        messages::ON_BATTERY
    };
    Some((icon, messages::percent(b.percentage), tip.to_owned()))
}

/// Symbol, name and tooltip of the network: the same symbol as in the
/// panel, with the name of the Wi-Fi beside it, so it explains itself.
/// `None` when no network service answers.
pub fn network(state: &NetworkState) -> Option<(String, String, String)> {
    let shown = panel::network(state)?;
    let name = state
        .wifi_networks()
        .into_iter()
        .find(|n| n.access_point.connected)
        .map(|n| n.access_point.ssid.clone())
        .filter(|_| shown.icon.starts_with("network-wireless"))
        .unwrap_or_default();
    Some((shown.icon, name, shown.tooltip))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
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
    fn the_network_shows_its_name() {
        assert_eq!(network(&NetworkState::default()), None);
        let state = NetworkState {
            available: pinkstar_system::Availability::Available,
            wireless_enabled: true,
            ..NetworkState::default()
        };
        let (icon, name, tip) = network(&state).unwrap();
        assert_eq!((icon.as_str(), name.as_str()), ("network-offline", ""));
        assert_eq!(tip, "Nicht verbunden");
    }
}
