// SPDX-License-Identifier: LicenseRef-MOL-1.0
mod model;
mod panel;

use model::{Action, Display, Model, State};
use panel::Panel;
use pinkstar_i18n::tr;
use pinkstar_kit::{
    geom::Size,
    wayland::{Error, Runtime, WindowDesc},
};
use pinkstar_settings::{language, Store};
use pinkstar_xdg::BaseDirs;
use std::{fs, sync::mpsc};

pub fn install(rt: &mut Runtime) -> Result<(), Error> {
    let base = BaseDirs::from_process();
    let store = Store::from_base(&base);
    language::apply(&store);
    let path = base.pinkstar_state_dir().join("calc.toml");
    let mut model = Model::default();
    let mut state: State = fs::read_to_string(&path)
        .ok()
        .and_then(|s| toml::from_str(&s).ok())
        .unwrap_or_default();
    state.angle %= 3;
    model.state = state;
    let size = Size::new(
        if state.width == 0 {
            480.
        } else {
            state.width.clamp(352, 4096) as f32
        },
        if state.height == 0 {
            560.
        } else {
            state.height.clamp(400, 4096) as f32
        },
    );
    let mut desc = WindowDesc::toplevel(tr("Rechner"), "pinkstaros-calc", size);
    desc.min_size = Some(Size::new(352., 400.));
    let (send, recv) = mpsc::channel();
    let win = rt.open_window(desc, |app| {
        let root = app.add(Panel::new(model.apply(Action::Refresh), send.clone()));
        app.set_root(root);
    })?;
    let output = rt.channel(move |rt, d: Display| {
        if let Some(app) = rt.ui(win) {
            let Some(root) = app.root() else { return };
            app.with_widget::<Panel, _>(root, |panel, cx| {
                if let Some(text) = d.copy.as_ref().filter(|s| !s.is_empty()) {
                    cx.set_clipboard(text.clone())
                }
                panel.display = d;
                cx.request_paint();
            });
        }
    })?;
    std::thread::Builder::new()
        .name("calculator".into())
        .spawn(move || {
            for a in recv {
                if !output.send(model.apply(a)) {
                    break;
                }
            }
        })
        .map_err(|e| Error::EventLoop(e.to_string()))?;
    if let Ok(watch) = store.watch() {
        rt.add_fd(watch, move |rt, w| {
            if !w.dispatch().is_empty() && language::apply(&store) {
                rt.set_title(win, tr("Rechner"));
                let _ = send.send(Action::Refresh);
            }
        })?;
    }
    rt.on_close(win, move |rt| {
        if let Some(saved) = rt
            .ui(win)
            .and_then(|app| app.with_widget::<Panel, _>(app.root()?, |p, _| p.display.state))
        {
            state = saved
        }
        if let Some(w) = rt
            .window_state(win)
            .filter(|w| !w.maximized && !w.fullscreen)
        {
            state.width = w.size.w as u32;
            state.height = w.size.h as u32;
        }
        if let (Some(_), Ok(data)) = (
            path.parent().filter(|d| fs::create_dir_all(d).is_ok()),
            toml::to_string(&state),
        ) {
            let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
            if fs::write(&tmp, data).is_ok() {
                let _ = fs::rename(tmp, &path);
            }
        }
        rt.quit();
    });
    Ok(())
}
