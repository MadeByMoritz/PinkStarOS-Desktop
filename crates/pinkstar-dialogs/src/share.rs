// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Choosing the screen or window a program gets to see.

use std::cell::RefCell;

use pinkstar_i18n::tr;
use pinkstar_ipc::client::Client;
use pinkstar_ipc::{Request, StateData};
use pinkstar_kit::geom::Size;
use pinkstar_kit::layout::Flex;
use pinkstar_kit::wayland::{Runtime, Window, WindowDesc};
use pinkstar_kit::widgets::{
    Button, ButtonKind, Column, Dialog, Label, LabelStyle, ListView, VecModel, VecRow,
};
use pinkstar_kit::{Action, ActionKind, App, WidgetId};
use pinkstar_portal::{DialogResponse, ParentWindow, Reply, RequestId, RequestInfo, ShareTarget};
use pinkstar_settings::{language, Store};
use pinkstar_xdg::{AppIndex, BaseDirs};

use crate::model::line;

const APP_ID: &str = "pinkstaros-share";
const SIZE: Size = Size::new(480.0, 400.0);
const MIN_SIZE: Size = Size::new(360.0, 280.0);

/// Something to choose.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub target: ShareTarget,
    pub label: String,
    pub icon: String,
}

struct Open {
    win: Window,
    request: RequestId,
    reply: Option<Reply<DialogResponse>>,
    items: Vec<Item>,
    list: WidgetId,
    share: WidgetId,
    cancel: WidgetId,
}

thread_local! {
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
}

/// The screens and windows of the desktop; `icon` finds the icon of a
/// program by its app id.
pub fn items(
    state: &StateData,
    screens: bool,
    windows: bool,
    icon: impl Fn(&str) -> Option<String>,
) -> Vec<Item> {
    let mut items = Vec::new();
    if screens {
        items.extend(state.outputs.iter().map(|o| Item {
            target: ShareTarget::Screen(o.name.clone()),
            label: tr!("Ganzer Bildschirm {name}", name = line(&o.name, 40)),
            icon: "video-display".into(),
        }));
    }
    if windows {
        items.extend(
            state
                .windows
                .iter()
                .filter(|w| !w.minimized && !w.app_id.starts_with(APP_ID))
                .map(|w| {
                    let title = line(&w.title, 120);
                    Item {
                        target: ShareTarget::Window(w.id),
                        label: if title.is_empty() {
                            line(&w.app_id, 120)
                        } else {
                            title
                        },
                        icon: icon(&w.app_id).unwrap_or_else(|| "application-x-executable".into()),
                    }
                }),
        );
    }
    items
}

/// Names the program that asks, as far as the portal knows it.
fn question(app: Option<&str>) -> String {
    match app {
        Some(app) => tr!(
            "„{programm}“ möchte sehen, was auf dem Bildschirm ist.",
            programm = line(app, 60)
        ),
        None => tr("Ein Programm möchte sehen, was auf dem Bildschirm ist.").to_owned(),
    }
}

fn state() -> Option<StateData> {
    let path = pinkstar_ipc::socket_path()?;
    let reply = Client::connect(&path)
        .and_then(|mut c| c.request(&Request::State))
        .map_err(|e| tracing::warn!("no list of windows: {e}"))
        .ok()?;
    serde_json::from_value(reply.data?).ok()
}

fn entry<'a>(apps: &'a AppIndex, id: &str) -> Option<&'a pinkstar_xdg::DesktopEntry> {
    let exact = format!("{id}.desktop");
    apps.get(&exact).or_else(|| apps.get(&exact.to_lowercase()))
}

fn build(app: &mut App, question: &str, items: &[Item]) -> (WidgetId, WidgetId, WidgetId) {
    let root = app.add(Dialog::new().default_button(1).cancel_button(0));
    let body = app.add_child(root, Flex::column().spacing(8.0));
    app.add_child(body, Label::paragraph(question).style(LabelStyle::Bold));
    app.add_child(
        body,
        Label::paragraph(tr(
            "Das Programm sieht das Bild, bis die Freigabe endet. Beenden geht jederzeit in der Leiste.",
        ))
        .style(LabelStyle::Dim),
    );
    let rows = items
        .iter()
        .map(|i| VecRow::new(&[i.label.as_str()]).icon(&i.icon))
        .collect();
    let list = app.add_child(
        body,
        ListView::new(VecModel::new(rows))
            .columns(vec![Column::new(tr("Was geteilt wird"), 400.0)]),
    );
    app.update_props(list, |p| p.flex = 1.0);
    let cancel = app.add_child(root, Button::new(tr("Abbrechen")));
    let share = app.add_child(root, Button::new(tr("&Teilen")).kind(ButtonKind::Default));
    // Nothing is chosen for the user: what is shared is their decision.
    app.update_props(share, |p| p.disabled = true);
    app.set_root(root);
    app.set_focus(Some(list));
    (list, share, cancel)
}

pub fn present(
    rt: &mut Runtime,
    info: &RequestInfo,
    screens: bool,
    windows: bool,
    reply: Reply<DialogResponse>,
) {
    let Some(state) = state() else {
        return;
    };
    let base = BaseDirs::from_process();
    let apps = AppIndex::load(&base, &language::environment(&Store::from_base(&base)));
    let items = items(&state, screens, windows, |id| {
        entry(&apps, id).and_then(|e| e.icon.clone())
    });
    let name = entry(&apps, &info.app_id).map(|e| e.name.clone());
    let asked = name.or_else(|| (!info.app_id.is_empty()).then(|| info.app_id.clone()));
    let question = question(asked.as_deref());
    let mut desc = WindowDesc::toplevel(tr("Bildschirm teilen"), APP_ID, SIZE);
    desc.min_size = Some(MIN_SIZE);
    let mut ids = None;
    let win = match rt.open_window(desc, |app| ids = Some(build(app, &question, &items))) {
        Ok(w) => w,
        Err(e) => {
            tracing::error!("question about screen sharing not opened: {e}");
            return;
        }
    };
    let Some((list, share, cancel)) = ids else {
        return;
    };
    match &info.parent_window {
        ParentWindow::Wayland(handle) => rt.set_foreign_parent(win, handle),
        ParentWindow::X11(id) => rt.set_x11_parent(win, *id),
        ParentWindow::None | ParentWindow::Other(_) => {}
    }
    rt.on_action(win, move |rt, a| action(rt, win, &a));
    rt.on_close(win, move |rt| {
        finish(rt, win, Some(DialogResponse::Cancelled))
    });
    OPEN.with(|o| {
        o.borrow_mut().push(Open {
            win,
            request: info.id,
            reply: Some(reply),
            items,
            list,
            share,
            cancel,
        });
    });
}

/// The program gave up. Returns whether the request was one of these.
pub fn close(rt: &mut Runtime, id: RequestId) -> bool {
    let win = OPEN.with(|o| o.borrow().iter().find(|d| d.request == id).map(|d| d.win));
    if let Some(win) = win {
        finish(rt, win, None);
    }
    win.is_some()
}

fn finish(rt: &mut Runtime, win: Window, answer: Option<DialogResponse>) {
    let open = OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let i = o.iter().position(|d| d.win == win)?;
        Some(o.remove(i))
    });
    let Some(mut open) = open else {
        return;
    };
    if let (Some(reply), Some(answer)) = (open.reply.take(), answer) {
        // Too late if the program has given up in the meantime.
        let _ = reply.send(answer);
    }
    rt.close_window(win);
}

fn action(rt: &mut Runtime, win: Window, a: &Action) {
    let ids = OPEN.with(|o| {
        o.borrow()
            .iter()
            .find(|d| d.win == win)
            .map(|d| (d.list, d.share, d.cancel))
    });
    let Some((list, share, cancel)) = ids else {
        return;
    };
    let chosen = |rt: &mut Runtime| {
        let row = rt
            .ui(win)
            .and_then(|app| app.widget::<ListView>(list))
            .and_then(|l| l.selected_rows().first().copied())?;
        OPEN.with(|o| {
            let o = o.borrow();
            let d = o.iter().find(|d| d.win == win)?;
            d.items.get(row).map(|i| i.target.clone())
        })
    };
    match a.kind {
        ActionKind::Selected(_) if a.source == list => {
            let some = chosen(rt).is_some();
            if let Some(app) = rt.ui(win) {
                app.update_props(share, |p| p.disabled = !some);
            }
        }
        ActionKind::Activated(_) if a.source == list => {
            if let Some(t) = chosen(rt) {
                finish(rt, win, Some(DialogResponse::Share(t)));
            }
        }
        ActionKind::Clicked if a.source == share => {
            if let Some(t) = chosen(rt) {
                finish(rt, win, Some(DialogResponse::Share(t)));
            }
        }
        ActionKind::Clicked if a.source == cancel => {
            finish(rt, win, Some(DialogResponse::Cancelled));
        }
        ActionKind::Cancelled => finish(rt, win, Some(DialogResponse::Cancelled)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> StateData {
        let window = |id: u64, app: &str, title: &str, minimized: bool| {
            serde_json::json!({
                "id": id, "title": title, "app_id": app, "output": "eDP-1",
                "desktop": 1, "x": 0, "y": 0, "width": 10, "height": 10,
                "floating": true, "fullscreen": false, "maximized": false,
                "minimized": minimized, "focused": false, "keep_above": false,
                "opacity": 1.0, "urgent": false, "server_decorations": true,
                "xwayland": false
            })
        };
        let mut state: StateData = serde_json::from_value(serde_json::json!({
            "outputs": [], "windows": [], "focused": null
        }))
        .unwrap_or_else(|e| panic!("{e}"));
        state.windows = [
            window(3, "komet", "bash\n\u{202e}x", false),
            window(4, "weg", "minimiert", true),
            window(5, APP_ID, "Bildschirm teilen", false),
            window(6, "leer", "", false),
        ]
        .into_iter()
        .map(|w| serde_json::from_value(w).unwrap_or_else(|e| panic!("{e}")))
        .collect();
        state
    }

    #[test]
    fn only_what_can_be_seen_is_offered() {
        let got = items(&state(), true, true, |id| {
            (id == "komet").then(|| "terminal".to_owned())
        });
        let labels: Vec<(&str, &str)> = got
            .iter()
            .map(|i| (i.label.as_str(), i.icon.as_str()))
            .collect();
        assert_eq!(
            labels,
            [("bashx", "terminal"), ("leer", "application-x-executable")]
        );
        assert!(items(&state(), true, false, |_| None).is_empty());
    }

    #[test]
    fn the_program_is_named_if_known() {
        assert!(question(Some("OBS")).contains("OBS"));
        assert!(question(None).starts_with("Ein Programm"));
    }
}
