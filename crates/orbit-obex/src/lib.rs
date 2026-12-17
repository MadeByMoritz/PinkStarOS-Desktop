// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Files over Bluetooth (Object Push), through the OBEX service of BlueZ.
//!
//! - [`devices`]: the paired devices that take files.
//! - [`send`]: hands files to one of them.
//! - [`receive`]: asks about every file somebody offers.
//! - [`names`]: where a received file goes.
//!
//! The OBEX service runs in the session and is started over D-Bus by the
//! first call. Nothing here calls it unless files are sent or the user
//! switched receiving on.

pub mod devices;
pub mod names;
pub mod receive;
pub mod send;

use std::collections::HashMap;

use zbus::{Connection, OwnedVariant, Variant};

pub const NAME: &str = "org.bluez.obex";
pub const PATH: &str = "/org/bluez/obex";
const TRANSFER: &str = "org.bluez.obex.Transfer1";

/// English texts; German is the source language.
pub const CATALOG_EN: &str = include_str!("../i18n/en.toml");

pub(crate) type Props = HashMap<String, OwnedVariant>;

pub(crate) fn text(props: &Props, key: &str) -> Option<String> {
    let mut value: &Variant<'_> = props.get(key)?;
    while let Variant::Variant(inner) = value {
        value = inner;
    }
    match value {
        Variant::Str(s) => Some(s.as_str().to_owned()),
        Variant::ObjectPath(p) => Some(p.as_str().to_owned()),
        _ => None,
    }
}

pub(crate) fn number(props: &Props, key: &str) -> Option<u64> {
    let value: &Variant<'_> = props.get(key)?;
    u64::try_from(value.try_clone().ok()?).ok()
}

/// How far a file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Waiting,
    /// Bytes that are through.
    Running(u64),
    Done,
    Failed,
    /// The service forgot about it: it has ended, one way or the other.
    Gone,
}

pub(crate) fn properties(conn: &Connection, path: &str, iface: &str) -> zbus::Result<Props> {
    zbus::block_on(async {
        let reply = conn
            .call_method(
                Some(NAME),
                path,
                Some("org.freedesktop.DBus.Properties"),
                "GetAll",
                &(iface,),
            )
            .await?;
        reply.body().deserialize()
    })
}

pub(crate) fn progress(conn: &Connection, transfer: &str) -> Progress {
    let Ok(props) = properties(conn, transfer, TRANSFER) else {
        return Progress::Gone;
    };
    match text(&props, "Status").as_deref() {
        Some("complete") => Progress::Done,
        Some("error") => Progress::Failed,
        Some("active" | "suspended") => {
            Progress::Running(number(&props, "Transferred").unwrap_or(0))
        }
        _ => Progress::Waiting,
    }
}

pub(crate) fn cancel(conn: &Connection, transfer: &str) {
    let call = conn.call_method(Some(NAME), transfer, Some(TRANSFER), "Cancel", &());
    if let Err(e) = zbus::block_on(call) {
        tracing::debug!(error = %e, "transfer not cancelled");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn english_catalog_is_complete() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        orbit_i18n::check::assert_complete(&src, super::CATALOG_EN);
    }
}
