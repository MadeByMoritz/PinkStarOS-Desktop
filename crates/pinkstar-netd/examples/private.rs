// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The service on a bus of its own, for tests with virtual radios: there is
//! no polkit to ask. `private BUS_ADDRESS`

use pinkstar_netd::{service, Paths};

fn main() -> zbus::Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    let address = std::env::args().nth(1).unwrap_or_default();
    let conn =
        zbus::block_on(async { zbus::conn::Builder::address(address.as_str()).build().await })?;
    service::run(conn, Paths::default(), false)
}
