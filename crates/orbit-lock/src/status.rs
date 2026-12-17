// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Battery and network symbols for the bar, from the snapshots of
//! `orbit-system`. Machines without battery or NetworkManager show
//! nothing.

use orbit_shell::bridge::Summary;
use orbit_shell::model::status as panel;
use orbit_system::network::NetworkState;
use orbit_system::power::{BatteryState, PowerState};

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
        orbit_i18n::mark("Akku vollständig geladen")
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

/// The programs that have news, without what the news are; `None` while
/// there are none.
pub fn news(programs: &[String], count: usize) -> Option<(String, String, String)> {
    const NAMED: usize = 3;
    if count == 0 {
        return None;
    }
    let mut names = programs
        .iter()
        .take(NAMED)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    if programs.len() > NAMED {
        names.push_str(" …");
    }
    let tip = match count {
        1 => orbit_i18n::tr("Eine neue Meldung").to_owned(),
        n => orbit_i18n::tr!("{n} neue Meldungen", n = n),
    };
    Some(("notification-new".to_owned(), names, tip))
}

/// The programs in `summary` with news since `since` (Unix time), newest
/// first and each once, and how many news there are.
pub fn news_since(summary: &Summary, since: i64) -> (Vec<String>, usize) {
    let mut names: Vec<String> = Vec::new();
    let mut count = 0;
    for item in summary.history.iter().filter(|i| i.received >= since) {
        count += 1;
        if !item.app.is_empty() && !names.contains(&item.app) {
            names.push(item.app.clone());
        }
    }
    (names, count)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use orbit_system::power::Battery;

    #[test]
    fn news_name_programs_once_and_nothing_old() {
        let item = |app: &str, received| orbit_shell::bridge::HistoryItem {
            id: 1,
            app: app.into(),
            icon: String::new(),
            summary: "geheim".into(),
            body: String::new(),
            received,
            critical: false,
        };
        let summary = Summary {
            history: vec![
                item("Post", 30),
                item("Chat", 20),
                item("Post", 20),
                item("Alt", 5),
            ],
            ..Summary::default()
        };
        let (names, count) = news_since(&summary, 20);
        assert_eq!((names.len(), count), (2, 3));
        let (_, text, _) = news(&names, count).unwrap();
        assert_eq!(text, "Post, Chat");
        assert_eq!(news(&[], 0), None);
    }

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
            available: orbit_system::Availability::Available,
            wireless_enabled: true,
            ..NetworkState::default()
        };
        let (icon, name, tip) = network(&state).unwrap();
        assert_eq!((icon.as_str(), name.as_str()), ("network-offline", ""));
        assert_eq!(tip, "Nicht verbunden");
    }
}
