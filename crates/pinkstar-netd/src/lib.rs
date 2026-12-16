// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Wi-Fi without NetworkManager.
//!
//! The Debian installer writes the Wi-Fi it used into
//! `/etc/network/interfaces`; ifupdown then runs a `wpa_supplicant` only
//! root may talk to. systemd-networkd and dhcpcd setups start one from a
//! configuration file. `pinkstar-netd` finds these supplicants, offers scan,
//! connect, disconnect and forget on the system bus (checked by polkit like
//! NetworkManager does) and writes a network that worked to the place it is
//! started from next time. Interfaces of NetworkManager, iwd and ConnMan are
//! left alone. It also sets the name servers, through systemd-resolved.

pub mod config;
pub mod ctrl;
pub mod dns;
pub mod enterprise;
pub mod link;
pub mod parse;
pub mod service;
pub mod state;

/// Directories the service works in; tests point them elsewhere.
#[derive(Clone, Debug)]
pub struct Paths {
    /// Control sockets of wpa_supplicant.
    pub ctrl: std::path::PathBuf,
    pub proc: std::path::PathBuf,
    /// `/etc`
    pub etc: std::path::PathBuf,
    /// `/var/lib`, where iwd and ConnMan keep their networks.
    pub lib: std::path::PathBuf,
}

impl Default for Paths {
    fn default() -> Self {
        Self {
            ctrl: "/run/wpa_supplicant".into(),
            proc: "/proc".into(),
            etc: "/etc".into(),
            lib: "/var/lib".into(),
        }
    }
}

/// Why an operation failed, in the words of the D-Bus errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The network refused the password.
    WrongPassword,
    /// The login server showed a certificate that does not fit.
    Certificate(String),
    /// Nothing answered in time.
    Timeout,
    /// The network is not in range.
    NotFound,
    Invalid(String),
    Failed(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WrongPassword => f.write_str("wrong password"),
            Self::Certificate(m) => write!(f, "certificate of the server refused: {m}"),
            Self::Timeout => f.write_str("no connection in time"),
            Self::NotFound => f.write_str("network not found"),
            Self::Invalid(m) | Self::Failed(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Failed(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;
