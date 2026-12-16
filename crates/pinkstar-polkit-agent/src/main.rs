// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `pinkstar-polkit-agent`: a part of the session that asks for the
//! password when a program needs administrator rights.

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;

use pinkstar_i18n::Language;
use pinkstar_kit::wayland::{
    self, Edges, KeyboardMode, Layer, Runtime, Window, WindowDesc, WindowKind,
};
use pinkstar_polkit::{channel_frontend, Agent, AgentConfig, AuthId, Bus};
use pinkstar_polkit_agent::dialog::{AuthDialog, Input, SIZE};
use pinkstar_polkit_agent::model::{Model, View};
use pinkstar_settings::{language, Store};
use pinkstar_shell::ui::common::shell_theme;
use pinkstar_xdg::BaseDirs;
use tracing_subscriber::EnvFilter;

#[derive(Default)]
struct State {
    model: Model,
    shown: Option<(Window, AuthId, AuthDialog)>,
}

type Shared = Rc<RefCell<State>>;

fn open(rt: &mut Runtime, st: &Shared, v: &View) -> Option<(Window, AuthId, AuthDialog)> {
    let mut desc = WindowDesc::layer("pinkstar-dialog", SIZE, Layer::Overlay, Edges::default());
    if let WindowKind::Layer(l) = &mut desc.kind {
        l.keyboard = KeyboardMode::Exclusive;
    }
    let mut dialog = None;
    let window = match rt.open_window(desc, |app| dialog = Some(AuthDialog::build(app, v))) {
        Ok(w) => w,
        Err(e) => {
            tracing::error!(error = %e, "password dialog not opened");
            return None;
        }
    };
    let s = Rc::clone(st);
    rt.on_action(window, move |rt, a| {
        {
            let state = &mut *s.borrow_mut();
            let Some((w, _, dialog)) = &state.shown else {
                return;
            };
            let Some(input) = rt.ui(*w).and_then(|app| dialog.action(app, &a)) else {
                return;
            };
            match input {
                Input::Answer(secret) => state.model.answer(secret),
                Input::User(i) => state.model.switch(i),
                Input::Cancel => {
                    state.model.cancel();
                }
            }
        }
        sync(rt, &s);
    });
    let s = Rc::clone(st);
    rt.on_close(window, move |rt| {
        {
            let mut state = s.borrow_mut();
            if state.shown.as_ref().is_none_or(|(w, _, _)| *w != window) {
                return;
            }
            state.shown = None;
            state.model.cancel();
        }
        sync(rt, &s);
    });
    Some((window, v.id, dialog?))
}

/// Show what the model says: nothing, the same dialog or another one.
fn sync(rt: &mut Runtime, st: &Shared) {
    loop {
        let view = st.borrow().model.view();
        let shown = st.borrow_mut().shown.take();
        match (view, shown) {
            (None, None) => return,
            (None, Some((w, _, _))) => {
                rt.close_window(w);
                return;
            }
            (Some(v), Some((w, id, dialog))) if id == v.id => {
                if let Some(app) = rt.ui(w) {
                    dialog.update(app, &v);
                }
                st.borrow_mut().shown = Some((w, id, dialog));
                return;
            }
            (Some(_), Some((w, _, _))) => rt.close_window(w),
            (Some(v), None) => {
                let opened = open(rt, st, &v);
                if opened.is_some() {
                    st.borrow_mut().shown = opened;
                    return;
                }
                // Nowhere to ask: say no instead of leaving polkit waiting.
                if !st.borrow_mut().model.cancel() {
                    return;
                }
            }
        }
    }
}

/// The locale for polkit's messages; they come translated from it.
fn locale() -> Option<String> {
    let wanted = pinkstar_i18n::language();
    let name = match wanted {
        Language::German => "de_DE.UTF-8",
        Language::English => "en_US.UTF-8",
    };
    Some(name.to_owned())
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("PINKSTAR_LOG").unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();
    let (frontend, events) = match channel_frontend() {
        Ok(c) => c,
        Err(e) => {
            tracing::error!(error = %e, "no event queue");
            return ExitCode::FAILURE;
        }
    };
    pinkstar_i18n::add_catalog(pinkstar_polkit_agent::CATALOG_EN);
    pinkstar_i18n::add_catalog(pinkstar_shell::CATALOG_EN);
    let store = Store::from_base(&BaseDirs::from_process());
    language::apply(&store);
    // Another bus only for tests with a stand-in for polkit.
    let bus = std::env::var("PINKSTAR_POLKIT_BUS").map_or(Bus::System, Bus::Address);
    let result = wayland::run(|rt| {
        rt.stay_without_windows();
        rt.set_theme(shell_theme(true));
        let st = Shared::default();
        rt.add_fd(events, move |rt, events| {
            for e in events.drain() {
                st.borrow_mut().model.event(e);
            }
            sync(rt, &st);
        })?;
        let frontend = Arc::new(frontend);
        let start = move || {
            Agent::start(AgentConfig {
                bus: bus.clone(),
                subject: None,
                locale: locale(),
                frontend: Some(frontend.clone()),
                helper: None,
                identities: None,
            })
        };
        let mut agent = Some(start().map_err(|e| wayland::Error::EventLoop(e.to_string()))?);
        tracing::info!("asking for passwords");
        let watcher = match store.watch() {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!(error = %e, "the language is not followed live");
                // Lives as long as the loop.
                std::mem::forget(agent);
                return Ok(());
            }
        };
        rt.add_fd(watcher, move |_, w| {
            if w.dispatch().is_empty() || !language::apply(&store) {
                return;
            }
            // polkit keeps the language an agent registered with. The old
            // one has to be gone first: there is one per session.
            drop(agent.take());
            match start() {
                Ok(new) => agent = Some(new),
                Err(e) => tracing::error!(error = %e, "no password dialog any more"),
            }
        })?;
        Ok(())
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = %e, "ended");
            ExitCode::FAILURE
        }
    }
}
