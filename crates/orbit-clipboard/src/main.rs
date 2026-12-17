// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `orbit-clipboard`: part of the session. Keeps what was copied when its
//! program ends, and shows the last copies on Super+V.

mod board;
mod keeper;
mod store;

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use board::{rows, Board, Wish};
use keeper::{lock, Keeper};
use orbit_ipc::client::Client;
use orbit_ipc::{Event, Request};
use orbit_kit::geom::Size;
use orbit_kit::wayland::{
    self, Edges, KeyboardMode, Layer, Repeat, Runtime, Window, WindowDesc, WindowKind,
};
use orbit_kit::WidgetId;
use orbit_settings::{language, DesktopSettings, Store as Settings};
use orbit_shell::live::{self, IpcMessage};
use orbit_shell::ui::common::shine_through;

const CATALOG_EN: &str = include_str!("../i18n/en.toml");
/// What Super+V tells the programs of the shell.
const MENU: &str = "clipboard-menu";
/// The window under the list has the keyboard again by then.
const BACK: Duration = Duration::from_millis(120);

const CTRL: u32 = 29;
const SHIFT: u32 = 42;
const V: u32 = 47;

struct App {
    store: keeper::Shared,
    keeper: Keeper,
    open: Option<(Window, WidgetId)>,
}

type Shared = Rc<RefCell<App>>;

fn wants_history(settings: &Settings) -> bool {
    settings.load::<DesktopSettings>().value.clipboard.history
}

/// Programs in which Ctrl+V means something else.
fn is_terminal(app_id: &str) -> bool {
    const NAMES: [&str; 9] = [
        "komet",
        "term",
        "konsole",
        "kitty",
        "alacritty",
        "foot",
        "ptyxis",
        "ghostty",
        "console",
    ];
    let id = app_id.to_lowercase();
    NAMES.iter().any(|n| id.contains(n))
}

/// Types the shortcut for pasting into the window in front.
fn paste() -> Result<(), String> {
    let path = orbit_ipc::socket_path().ok_or("no compositor")?;
    let mut client = Client::connect(&path).map_err(|e| e.to_string())?;
    let mut ask = |r: &Request| client.request(r).map_err(|e| e.to_string());
    let state = ask(&Request::State)?.data.unwrap_or_default();
    let window = state
        .get("windows")
        .and_then(|w| w.as_array())
        .and_then(|list| list.iter().find(|w| w.get("id") == state.get("focused")))
        .and_then(|w| w.get("app_id")?.as_str())
        .unwrap_or_default();
    let keys: &[u32] = if is_terminal(window) {
        &[CTRL, SHIFT, V]
    } else {
        &[CTRL, V]
    };
    for code in keys {
        ask(&Request::Key {
            code: *code,
            pressed: true,
        })?;
    }
    for code in keys.iter().rev() {
        ask(&Request::Key {
            code: *code,
            pressed: false,
        })?;
    }
    Ok(())
}

fn close(rt: &mut Runtime, app: &Shared) {
    if let Some((window, _)) = app.borrow_mut().open.take() {
        rt.close_window(window);
    }
}

fn show(rt: &mut Runtime, app: &Shared) {
    if app.borrow().open.is_some() {
        close(rt, app);
        return;
    }
    let list = rows(lock(&app.borrow().store).entries());
    let all = Edges {
        top: true,
        bottom: true,
        left: true,
        right: true,
    };
    let mut desc = WindowDesc::layer("orbit-clipboard", Size::new(0.0, 0.0), Layer::Overlay, all);
    if let WindowKind::Layer(l) = &mut desc.kind {
        l.exclusive_zone = -1;
        l.keyboard = KeyboardMode::Exclusive;
    }
    let mut board = None;
    let opened = rt.open_window(desc, |ui| {
        let id = ui.add(Board::new(list));
        ui.set_root(id);
        ui.set_focus(Some(id));
        board = Some(id);
    });
    let (window, board) = match (opened, board) {
        (Ok(w), Some(b)) => (w, b),
        (Err(e), _) => {
            tracing::warn!("the list does not open: {e}");
            return;
        }
        _ => return,
    };
    app.borrow_mut().open = Some((window, board));
    let app = Rc::clone(app);
    rt.on_action(window, move |rt, action| {
        let Some(wish) = Wish::of(&action.kind) else {
            return;
        };
        let store = Arc::clone(&app.borrow().store);
        match wish {
            Wish::Leave => return close(rt, &app),
            Wish::Clear => lock(&store).clear(),
            Wish::Pin(id) => lock(&store).pin(id),
            Wish::Remove(id) => lock(&store).remove(id),
            Wish::Take(id) => {
                app.borrow().keeper.offer(id);
                close(rt, &app);
                let later = rt.add_timer(BACK, |_| {
                    if let Err(e) = paste() {
                        tracing::warn!("not pasted: {e}");
                    }
                    Repeat::Stop
                });
                if let Err(e) = later {
                    tracing::warn!("not pasted: {e}");
                }
                return;
            }
        }
        let list = rows(lock(&store).entries());
        if let Some(ui) = rt.ui(window) {
            ui.with_widget::<Board, _>(board, |b, cx| b.set_rows(cx, list));
        }
    });
}

fn setup(rt: &mut Runtime) -> Result<(), wayland::Error> {
    orbit_look::follow(rt, shine_through)?;
    rt.stay_without_windows();
    let settings = Settings::from_env();
    language::apply(&settings);
    let store = keeper::Shared::default();
    let history = Arc::new(AtomicBool::new(wants_history(&settings)));
    let asked = Arc::clone(&history);
    let keeper = Keeper::start(Arc::clone(&store), move || asked.load(Ordering::Relaxed))
        .map_err(wayland::Error::EventLoop)?;
    let app: Shared = Rc::new(RefCell::new(App {
        store: Arc::clone(&store),
        keeper,
        open: None,
    }));
    let events = rt.channel(move |rt, m: IpcMessage| match m {
        IpcMessage::Event(Event::Custom { name }) if name == MENU => show(rt, &app),
        IpcMessage::Event(Event::Locked) => close(rt, &app),
        _ => {}
    })?;
    live::follow_compositor(move |m| events.send(m));
    match settings.watch() {
        Ok(watcher) => {
            rt.add_fd(watcher, move |_, w| {
                if w.dispatch().is_empty() {
                    return;
                }
                language::apply(&settings);
                let wanted = wants_history(&settings);
                if history.swap(wanted, Ordering::Relaxed) && !wanted {
                    // Switched off means forgotten.
                    lock(&store).forget_history();
                }
            })?;
        }
        Err(e) => tracing::warn!("settings are not watched: {e}"),
    }
    Ok(())
}

fn main() -> ExitCode {
    orbit_cli::standard!();
    live::init_logging();
    orbit_i18n::add_catalog(CATALOG_EN);
    match wayland::run(setup) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("ended: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_is_translated() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        orbit_i18n::check::assert_complete(&src, CATALOG_EN);
    }

    #[test]
    fn terminals_are_known() {
        assert!(is_terminal("pinkstaros-komet") && is_terminal("org.gnome.Ptyxis"));
        assert!(!is_terminal("chromium") && !is_terminal(""));
    }
}
