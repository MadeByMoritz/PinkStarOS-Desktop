// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `pinkstar-portal`: the portal backend of the desktop, started by D-Bus
//! when a program needs it. The service runs on threads of its own, the
//! dialogs on this one.

use std::process::ExitCode;
use std::sync::Arc;

use pinkstar_dialogs::chooser;
use pinkstar_kit::wayland;
use pinkstar_portal::{
    channel_frontend, Bus, CastInfo, CompositorScreenshot, DialogFrontend, RunningCast,
    ScreenCastSource, Service, ServiceConfig, ShareTarget,
};
use pinkstar_settings::{language, Store};
use pinkstar_xdg::BaseDirs;

fn init_logging() {
    use tracing_subscriber::{fmt, prelude::*, EnvFilter};
    let filter = EnvFilter::try_from_env("PINKSTAR_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let registry = tracing_subscriber::registry().with(filter);
    if std::env::var_os("JOURNAL_STREAM").is_some() {
        if let Ok(journald) = tracing_journald::layer() {
            registry.with(journald).init();
            return;
        }
    }
    registry
        .with(fmt::layer().with_writer(std::io::stderr))
        .init();
}

/// Shares screens and windows over PipeWire.
struct Screens;

struct Running(pinkstar_screencast::Cast);

impl RunningCast for Running {
    fn info(&self) -> CastInfo {
        CastInfo {
            node: self.0.info.node,
            width: self.0.info.width,
            height: self.0.info.height,
        }
    }
}

impl ScreenCastSource for Screens {
    fn start(
        &self,
        target: &ShareTarget,
        pointer: bool,
        ended: Box<dyn FnOnce() + Send>,
    ) -> Result<Box<dyn RunningCast>, String> {
        let source = match target {
            ShareTarget::Screen(name) => pinkstar_screencast::Source::Screen(name.clone()),
            ShareTarget::Window(id) => pinkstar_screencast::Source::Window(*id),
        };
        let cast = pinkstar_screencast::start(source, pointer, ended)?;
        tracing::info!(?target, node = cast.info.node, "screen sharing started");
        Ok(Box::new(Running(cast)))
    }
}

fn start(frontend: Option<Arc<dyn DialogFrontend>>) -> Result<Service, String> {
    let service = Service::start(ServiceConfig {
        bus: Bus::Session,
        request_name: true,
        frontend,
        settings_dir: None,
        screenshot: Arc::new(CompositorScreenshot::from_env()),
        screencast: Some(Arc::new(Screens)),
        accounts_bus: Some(Bus::System),
    })
    .map_err(|e| e.to_string())?;
    tracing::info!("portal backend ready");
    Ok(service)
}

fn main() -> ExitCode {
    init_logging();
    pinkstar_i18n::add_catalog(pinkstar_dialogs::CATALOG_EN);
    pinkstar_i18n::add_catalog(pinkstar_files_app::CATALOG_EN);
    let store = Store::from_base(&BaseDirs::from_process());
    language::apply(&store);
    let (frontend, events) = match channel_frontend() {
        Ok(c) => c,
        Err(e) => {
            tracing::error!("no event queue: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut service = None;
    let shown = wayland::run(|rt| {
        rt.stay_without_windows();
        chooser::install(rt)?;
        rt.add_fd(events, move |rt, events| {
            // The service outlives changes of the settings.
            language::apply(&store);
            for event in events.drain() {
                chooser::handle(rt, event);
            }
        })?;
        service = Some(start(Some(Arc::new(frontend))).map_err(wayland::Error::EventLoop)?);
        Ok(())
    });
    match (shown, service) {
        (Ok(()), _) => ExitCode::SUCCESS,
        // The session ended, or the service could not start at all.
        (Err(e), Some(_)) => {
            tracing::info!("dialogs ended: {e}");
            ExitCode::SUCCESS
        }
        (Err(e @ wayland::Error::EventLoop(_)), None) => {
            tracing::error!("cannot start the portal backend: {e}");
            ExitCode::FAILURE
        }
        // Settings and screenshots are of use without a window as well.
        (Err(e), None) => {
            tracing::warn!("no dialogs: {e}");
            match start(None) {
                Ok(service) => {
                    service.wait();
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    tracing::error!("cannot start the portal backend: {e}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}
