// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Building a main window: menu bar, tool bar with breadcrumbs, search
//! bar, sidebar, tabs, folder view and status bar.

use crate::text;
use std::ffi::OsString;

use pinkstar_kit::geom::{Insets, Size};
use pinkstar_kit::layout::{CrossAlign, Flex, Surface};
use pinkstar_kit::wayland::{Runtime, WindowDesc};
use pinkstar_kit::widgets::{
    Button, ButtonKind, Image, Label, LabelStyle, Separator, Spinner, Splitter, TextField,
};
use pinkstar_kit::{App, WidgetId};

use super::{with, Files, Ids, MainWin, Tab};
use crate::history::History;
use crate::location::Location;
use crate::model::DirModel;
use crate::state::ViewMode;
use crate::tabs::TabList;
use crate::ui::address::AddressField;
use crate::ui::chrome::{DynMenuBar, Root};
use crate::ui::crumbs::Crumbs;
use crate::ui::menus::{menu_bar, MenuState};
use crate::ui::sidebar::Sidebar;
use crate::ui::tabstrip::TabStrip;
use crate::ui::view::FileView;
use pinkstar_files::CancelToken;

fn tool(app: &mut App, parent: WidgetId, icon: &str, tip: &str) -> WidgetId {
    let b = app.add_child(parent, Button::tool(icon));
    app.update_props(b, |p| p.tooltip = Some(tip.to_owned()));
    b
}

fn toggle(app: &mut App, parent: WidgetId, icon: &str, tip: &str, on: bool) -> WidgetId {
    let b = app.add_child(
        parent,
        Button::tool(icon).kind(ButtonKind::ToolToggle).checked(on),
    );
    app.update_props(b, |p| p.tooltip = Some(tip.to_owned()));
    b
}

impl Files {
    pub(crate) fn new_tab(&mut self, location: Location) -> Tab {
        Tab {
            id: self.next_id(),
            location,
            history: History::default(),
            stash: None,
            stash_scroll: 0.0,
            generation: 0,
            cancel: CancelToken::new(),
            loading: false,
            error: None,
            select: Vec::new(),
            scroll_to: None,
            search: None,
            free: None,
        }
    }

    fn build_main(&self, app: &mut App, mode: ViewMode) -> Ids {
        let state = &self.state;
        let shell = app.add(Root);
        let root = app.add_child(shell, Flex::column().surface(Surface::Window));
        let menubar = app.add_child(root, DynMenuBar::new(menu_bar(&MenuState::default())));
        let bar = app.add_child(
            root,
            Flex::row()
                .spacing(4.0)
                .padding(Insets::xy(4.0, 4.0))
                .cross(CrossAlign::Center)
                .surface(Surface::Chrome),
        );
        let back = tool(app, bar, "go-previous", text::tip_back());
        let forward = tool(app, bar, "go-next", text::tip_forward());
        let up = tool(app, bar, "go-up", text::tip_up());
        app.add_child(bar, Separator::vertical());
        let reload = tool(app, bar, "view-refresh", text::tip_reload());
        app.add_child(bar, Separator::vertical());
        let details = toggle(
            app,
            bar,
            "view-list",
            text::tip_details(),
            mode == ViewMode::Details,
        );
        let icons = toggle(
            app,
            bar,
            "view-grid",
            text::tip_icons(),
            mode == ViewMode::Icons,
        );
        app.add_child(bar, Separator::vertical());
        let new_folder = tool(app, bar, "folder-new", text::tip_new_folder());
        let search_toggle = toggle(app, bar, "edit-find", text::tip_search(), false);
        app.add_child(bar, Separator::vertical());
        let crumbs = app.add_child(bar, Crumbs::new(&self.home));
        app.update_props(crumbs, |p| p.flex = 1.0);
        let address = app.add_child(bar, AddressField::new(self.home.clone()));
        app.update_props(address, |p| {
            p.flex = 1.0;
            p.hidden = true;
        });

        let search_bar = app.add_child(
            root,
            Flex::row()
                .spacing(8.0)
                .padding(Insets::xy(8.0, 4.0))
                .cross(CrossAlign::Center)
                .surface(Surface::Chrome),
        );
        app.update_props(search_bar, |p| p.hidden = true);
        app.add_child(search_bar, Image::icon("edit-find", 16.0));
        app.add_child(
            search_bar,
            Label::new(text::search_label()).style(LabelStyle::Dim),
        );
        let search_field = app.add_child(
            search_bar,
            TextField::new("").placeholder(text::search_hint()),
        );
        app.update_props(search_field, |p| p.flex = 1.0);
        let search_spinner = app.add_child(search_bar, Spinner::new());
        app.update_props(search_spinner, |p| p.hidden = true);
        let search_info = app.add_child(search_bar, Label::new("").style(LabelStyle::Dim));
        let search_close = tool(app, search_bar, "window-close", text::tip_close_search());

        let body = app.add_child(root, Flex::row().padding(Insets::all(8.0)));
        app.update_props(body, |p| p.flex = 1.0);
        let split = app.add_child(
            body,
            Splitter::horizontal()
                .position(state.window.sidebar)
                .min_sizes(120.0, 240.0)
                .single_below(440.0),
        );
        app.update_props(split, |p| p.flex = 1.0);
        let sidebar = app.add_child(split, Sidebar::new());
        let right = app.add_child(split, Flex::column());
        let tabstrip = app.add_child(right, TabStrip::new());
        app.update_props(tabstrip, |p| p.hidden = true);
        let model = DirModel::new(state.sort(), state.view.show_hidden);
        let view_id = app.add_child(right, FileView::new(model, self.deps.clone()));
        // Settings go through the widget so it lays out anew.
        app.with_widget::<FileView, _>(view_id, |v, cx| {
            v.set_mode(cx, mode);
            v.set_icon_size(cx, state.view.icon_size);
            v.set_columns(cx, &state.view.columns);
        });
        app.update_props(view_id, |p| p.flex = 1.0);

        let status_bar = app.add_child(
            root,
            Flex::row()
                .spacing(12.0)
                .padding(Insets::xy(8.0, 4.0))
                .cross(CrossAlign::Center)
                .surface(Surface::Chrome),
        );
        let status = app.add_child(status_bar, Label::new(" ").style(LabelStyle::Dim));
        app.update_props(status, |p| p.flex = 1.0);
        let free = app.add_child(status_bar, Label::new("").style(LabelStyle::Dim));
        app.set_root(shell);
        app.set_focus(Some(view_id));
        Ids {
            root,
            menubar,
            back,
            forward,
            up,
            reload,
            details,
            icons,
            new_folder,
            search_toggle,
            crumbs,
            address,
            search_bar,
            search_field,
            search_spinner,
            search_info,
            search_close,
            split,
            sidebar,
            tabstrip,
            view: view_id,
            status,
            free,
        }
    }

    /// Build the content of every main window anew, after the language
    /// changed. Tabs, sizes and columns stay; the folders are read again.
    pub(crate) fn rebuild_windows(&mut self, rt: &mut Runtime) {
        self.save_state(rt);
        for wi in 0..self.wins.len() {
            let (win, location) = {
                let w = &self.wins[wi];
                (w.win, w.tabs.current().location.clone())
            };
            let mode = self.state.mode_for(&self.kind_of(&location));
            let Some(app) = rt.ui(win) else {
                continue;
            };
            if let Some(old) = app.root() {
                app.remove(old);
            }
            let ids = self.build_main(app, mode);
            let w = &mut self.wins[wi];
            w.ids = ids;
            w.ctx = None;
            w.menus = None;
            w.editing_address = false;
            w.search_open = false;
            for ti in 0..w.tabs.len() {
                self.load_tab(rt, wi, ti);
            }
            self.refresh_sidebar(rt, wi);
            self.update_chrome(rt, wi);
        }
    }

    /// Open a main window with a tab for each location.
    pub(crate) fn open_main(&mut self, rt: &mut Runtime, tabs: Vec<(Location, Vec<OsString>)>) {
        let Some(first) = tabs.first().map(|t| t.0.clone()) else {
            return;
        };
        let size = Size::new(self.state.window.width, self.state.window.height);
        let mut desc = WindowDesc::toplevel(&first.title(&self.home), super::APP_ID, size);
        desc.min_size = Some(Size::new(300.0, 220.0));
        let mode = self.state.mode_for(&self.kind_of(&first));
        let mut ids = None;
        let opened = rt.open_window(desc, |app| ids = Some(self.build_main(app, mode)));
        let (win, Some(ids)) = (
            match opened {
                Ok(w) => w,
                Err(e) => {
                    tracing::error!("window not opened: {e}");
                    if self.wins.is_empty() {
                        rt.quit();
                    }
                    return;
                }
            },
            ids,
        ) else {
            return;
        };
        let weak = self.weak();
        rt.on_action(win, move |rt, action| {
            with(&weak, |f| f.main_action(rt, win, action));
        });
        let weak = self.weak();
        rt.on_close(win, move |rt| {
            with(&weak, |f| {
                if let Some(wi) = f.win_index(win) {
                    f.close_main(rt, wi);
                }
            });
        });
        let mut list: Option<TabList<Tab>> = None;
        for (loc, _) in &tabs {
            let tab = self.new_tab(loc.clone());
            match &mut list {
                None => list = Some(TabList::new(tab)),
                Some(l) => {
                    l.push(tab);
                }
            }
        }
        let Some(list) = list else {
            return;
        };
        self.wins.push(MainWin {
            win,
            ids,
            tabs: list,
            side: Vec::new(),
            ctx: None,
            menus: None,
            editing_address: false,
            search_open: false,
        });
        let wi = self.wins.len() - 1;
        for (ti, (loc, select)) in tabs.into_iter().enumerate() {
            if let Some(t) = self.wins[wi].tabs.get_mut(ti) {
                t.select = select;
                if ti != 0 {
                    t.stash = Some(DirModel::new(
                        self.state.sort(),
                        self.state.view.show_hidden,
                    ));
                }
            }
            self.watch_location(&loc);
            self.load_tab(rt, wi, ti);
        }
        self.refresh_sidebar(rt, wi);
        self.update_chrome(rt, wi);
    }
}
