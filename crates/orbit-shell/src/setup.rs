// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What the panel reads at start: programs, pins, settings and the user.

use orbit_settings::{language, DesktopSettings, InputSettings, PanelPosition, Store, WeekStart};
use orbit_xdg::{AppIndex, BaseDirs, DesktopEntry, Env, RecentApps};

use crate::backend::Backend;
use crate::model::start::{self, StartModel};
use crate::model::tasks::DESKTOPS;
use crate::panel::{Panel, PanelSettings, UserInfo};

/// Panel settings from `desktop.toml` and `input.toml`.
pub fn panel_settings(store: &Store) -> PanelSettings {
    let desktop: DesktopSettings = store.load().value;
    let input: InputSettings = store.load().value;
    PanelSettings {
        clock_24h: desktop.panel.clock_24h,
        clock_seconds: desktop.panel.clock_seconds,
        clock_date: desktop.panel.clock_date,
        show_search: desktop.panel.show_search,
        show_desktops: desktop.panel.show_desktops,
        desktops: u8::try_from(desktop.desktops.count).unwrap_or(DESKTOPS),
        task_titles: desktop.panel.task_titles,
        tray: desktop.panel.tray.clone(),
        height: desktop.panel.height,
        battery_percent: desktop.panel.battery_percent,
        saver_below: desktop.idle.saver_below,
        top: desktop.panel.position == PanelPosition::Top,
        auto_hide: desktop.panel.auto_hide,
        week_shift: match desktop.panel.week_starts {
            WeekStart::Monday => 0,
            WeekStart::Saturday => 5,
            WeekStart::Sunday => 6,
        },
        animations: desktop.appearance.animations,
        keyboard_layouts: input.keyboard.layouts.clone(),
        terminal: desktop.default_apps.terminal.clone(),
        file_manager: desktop.default_apps.file_manager.clone(),
        search: desktop.search.clone(),
    }
}

/// Everything the panel needs to start.
pub struct Startup {
    pub env: Env,
    pub base: BaseDirs,
    pub index: AppIndex,
    pub visible: Vec<DesktopEntry>,
    pub all: Vec<DesktopEntry>,
    pub pins: Vec<String>,
    pub settings: PanelSettings,
    pub user: UserInfo,
}

impl Startup {
    pub fn load() -> Startup {
        let base = BaseDirs::from_process();
        let store = Store::from_base(&base);
        language::apply(&store);
        let env = language::environment(&store);
        let index = AppIndex::load(&base, &env);
        let visible = StartModel::entries_of(&index);
        let all = index.all().to_vec();
        let pins = start::load_pins(&start::pins_path(&base.config_home))
            .unwrap_or_else(|| start::default_pins(&visible));
        let settings = panel_settings(&store);
        Startup {
            user: crate::user::current_user(),
            env,
            base,
            index,
            visible,
            all,
            pins,
            settings,
        }
    }

    /// The panel controller; `state` is where recent programs, pins and
    /// the run history are written (normally `base`).
    pub fn panel(&self, backend: Box<dyn Backend>, state: &BaseDirs) -> Panel {
        let recent = RecentApps::load(RecentApps::default_path(state));
        let places = Panel::places(&self.base, &self.all, &self.settings);
        let model = StartModel::new(self.visible.clone(), recent, self.pins.clone(), places);
        Panel::new(
            backend,
            state.clone(),
            self.settings.clone(),
            self.user.clone(),
            self.all.clone(),
            model,
            None,
        )
    }
}
