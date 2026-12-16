// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Error type shared by all modules.

use std::fmt;

/// Why an action or query failed.
///
/// The type is `Clone` and comparable so it can travel inside events and be
/// checked in tests without keeping the original error objects alive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The service behind the module is not running or not installed.
    Unavailable,
    /// The service refused the request, usually by polkit.
    Denied(String),
    /// An argument did not name an existing object or was out of range.
    InvalidArgument(String),
    /// A network or service refused the password.
    WrongPassword,
    /// A login server showed a certificate that does not fit.
    Certificate(String),
    /// An enterprise login failed, and the service does not say whether for
    /// the password or the certificate.
    LoginRefused,
    /// The user or the service cancelled the request.
    Cancelled,
    /// Anything else the service reported.
    Failed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => f.write_str("service not available"),
            Self::Denied(m) => write!(f, "not authorized: {m}"),
            Self::InvalidArgument(m) => write!(f, "invalid argument: {m}"),
            Self::WrongPassword => f.write_str("wrong password"),
            Self::Certificate(m) => write!(f, "certificate refused: {m}"),
            Self::LoginRefused => f.write_str("login or certificate refused"),
            Self::Cancelled => f.write_str("cancelled"),
            Self::Failed(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

/// Maps a D-Bus error name to the coarse categories above. Kept separate from
/// the `From` impl so the mapping is unit-testable without building errors.
pub(crate) fn classify(name: &str, message: String) -> Error {
    match name {
        "org.freedesktop.DBus.Error.ServiceUnknown"
        | "org.freedesktop.DBus.Error.NameHasNoOwner"
        | "org.freedesktop.DBus.Error.Disconnected"
        | "org.freedesktop.DBus.Error.NoServer" => Error::Unavailable,
        "org.freedesktop.DBus.Error.AccessDenied"
        | "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired"
        | "org.freedesktop.PolicyKit1.Error.NotAuthorized"
        | "org.freedesktop.NetworkManager.PermissionDenied"
        | "org.pinkstaros.Net.Error.NotAuthorized"
        | "org.bluez.Error.NotAuthorized" => Error::Denied(message),
        "org.pinkstaros.Net.Error.WrongPassword" | "net.connman.Error.InvalidKey" => {
            Error::WrongPassword
        }
        "org.pinkstaros.Net.Error.Certificate" => Error::Certificate(message),
        "org.freedesktop.DBus.Error.InvalidArgs"
        | "org.freedesktop.DBus.Error.UnknownObject"
        | "org.freedesktop.DBus.Error.UnknownMethod"
        | "org.freedesktop.DBus.Error.UnknownProperty"
        | "org.bluez.Error.InvalidArguments"
        | "org.bluez.Error.DoesNotExist" => Error::InvalidArgument(message),
        "org.freedesktop.PolicyKit1.Error.Cancelled"
        | "org.bluez.Error.Canceled"
        | "org.bluez.Error.AuthenticationCanceled"
        | "org.freedesktop.NetworkManager.SecretAgent.UserCanceled" => Error::Cancelled,
        _ if message.is_empty() => Error::Failed(name.to_owned()),
        _ => Error::Failed(format!("{name}: {message}")),
    }
}

impl From<zbus::Error> for Error {
    fn from(e: zbus::Error) -> Self {
        match &e {
            zbus::Error::MethodError(name, message, _) => {
                classify(name.as_str(), message.clone().unwrap_or_default())
            }
            zbus::Error::FDO(fdo) => {
                use zbus::DBusError;
                classify(
                    fdo.name().as_str(),
                    fdo.description().unwrap_or_default().to_owned(),
                )
            }
            zbus::Error::DBus(err) => classify(
                err.name().as_str(),
                err.description().unwrap_or_default().to_owned(),
            ),
            zbus::Error::Connection(..) => Error::Unavailable,
            zbus::Error::InputOutput(_) => Error::Unavailable,
            _ => Error::Failed(e.to_string()),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        match e.kind() {
            std::io::ErrorKind::PermissionDenied => Error::Denied(e.to_string()),
            std::io::ErrorKind::NotFound => Error::InvalidArgument(e.to_string()),
            _ => Error::Failed(e.to_string()),
        }
    }
}

/// Result alias for this crate.
pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_common_bus_errors() {
        assert_eq!(
            classify("org.freedesktop.DBus.Error.ServiceUnknown", "x".into()),
            Error::Unavailable
        );
        assert_eq!(
            classify("org.freedesktop.DBus.Error.AccessDenied", "nope".into()),
            Error::Denied("nope".into())
        );
        assert_eq!(
            classify("org.bluez.Error.Canceled", String::new()),
            Error::Cancelled
        );
        assert_eq!(
            classify("org.example.Weird", String::new()),
            Error::Failed("org.example.Weird".into())
        );
        assert_eq!(
            classify("org.example.Weird", "why".into()),
            Error::Failed("org.example.Weird: why".into())
        );
    }
}
