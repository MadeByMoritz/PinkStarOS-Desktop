// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The snapshot sent over the bus as JSON.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub interfaces: Vec<Interface>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Interface {
    pub name: String,
    pub address: String,
    pub link: Link,
    /// BSSID in use.
    pub bssid: Option<String>,
    /// Networks chosen here are still known after a restart.
    pub saves: bool,
    pub saved: Vec<Saved>,
    pub access_points: Vec<AccessPoint>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Link {
    /// The radio is off.
    Off,
    #[default]
    Disconnected,
    Connecting,
    Connected,
}

/// A network wpa_supplicant knows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    pub ssid: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessPoint {
    pub bssid: String,
    pub ssid: Vec<u8>,
    pub frequency: u32,
    /// Percent.
    pub strength: u8,
    pub security: Security,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Security {
    #[default]
    Open,
    Owe,
    Wep,
    Wpa,
    /// WPA3, also when the access point offers WPA2 beside it.
    Sae,
    Enterprise,
}
