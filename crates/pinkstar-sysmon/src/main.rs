// SPDX-License-Identifier: LicenseRef-MOL-1.0
mod ui;

use pinkstar_i18n::tr;
use pinkstar_settings::{language, Store};
use pinkstar_xdg::BaseDirs;
use std::{
    io,
    os::{
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixDatagram},
    },
    process::ExitCode,
};

fn instance() -> io::Result<Option<UnixDatagram>> {
    let name = format!(
        "pinkstar-sysmon-{}-{}",
        std::env::var("XDG_RUNTIME_DIR").unwrap_or_default(),
        std::env::var("WAYLAND_DISPLAY").unwrap_or_default()
    );
    let addr = SocketAddr::from_abstract_name(name.as_bytes())?;
    match UnixDatagram::bind_addr(&addr) {
        Ok(s) => {
            s.set_nonblocking(true)?;
            Ok(Some(s))
        }
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
            UnixDatagram::unbound()?.send_to_addr(b"raise", &addr)?;
            Ok(None)
        }
        Err(e) => Err(e),
    }
}
fn main() -> ExitCode {
    pinkstar_i18n::add_catalog(pinkstar_sysmon::CATALOG_EN);
    let store = Store::from_base(&BaseDirs::from_process());
    language::apply(&store);
    let socket = match instance() {
        Ok(None) => return ExitCode::SUCCESS,
        Ok(s) => s,
        Err(_) => None,
    };
    if pinkstar_kit::wayland::run(move |rt| ui::install(rt, store, socket)).is_err() {
        eprintln!("{}", tr("Taskmanager konnte nicht gestartet werden"));
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
