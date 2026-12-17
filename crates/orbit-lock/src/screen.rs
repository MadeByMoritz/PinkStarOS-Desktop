// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Builds the login view into a window and keeps it in step with the
//! [`Flow`]: the shared part of `orbit-greeter` and `orbit-lock`.
//!
//! The programs feed it the actions of the window and the replies of their
//! backend and carry out the [`Effect`]s it returns.

use orbit_auth::protocol::Reply;
use orbit_auth::Secret;
use orbit_i18n::{language, mark, set_language, tr, tr_text, Language};
use orbit_kit::event::{KeyEvent, Keysym, Modifiers};
use orbit_kit::layout::{CrossAlign, Flex, Spacer};
use orbit_kit::widgets::{
    Button, ButtonKind, ComboBox, Label, LabelStyle, Menu, MenuItem, MessageDialog, MessageKind,
};
use orbit_kit::{Action, ActionKind, App, Placement, WidgetId};
use orbit_osk::{register_icons as register_icons_of_keys, Keyboard, Legends, Stroke};
use orbit_system::network::NetworkState;

use crate::avatar::Picture;
use crate::clock::LocalTime;
use crate::finger::News;
use crate::flow::{Command, Flow, Mode, Notice, Stage, User};
use crate::messages;
use crate::password::PasswordField;
use crate::status;
use crate::view::{
    AvatarCache, Backdrop, Card, Hint, HintKind, Indicator, Strip, Tile, UserBadge, UserTiles,
};

/// What the login view shows besides the users.
#[derive(Debug, Clone, Default)]
pub struct Spec {
    /// `(id, name)` of the sessions; the chooser shows with more than one.
    pub sessions: Vec<(String, String)>,
    /// Index of the preselected session.
    pub default_session: Option<usize>,
    /// Offer power off and reboot (login screen only).
    pub power: bool,
    /// Configured keyboard layouts, the first one is active.
    pub layouts: Vec<String>,
    /// The keyboard on the screen shows at once.
    pub screen_keyboard: bool,
}

impl Spec {
    fn keyboard(&self) -> orbit_settings::Keyboard {
        let mut keyboard = orbit_settings::Keyboard::default();
        if !self.layouts.is_empty() {
            keyboard.layouts = self.layouts.clone();
        }
        keyboard
    }
}

/// What the program has to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    Auth(Command),
    PowerOff,
    Reboot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Power {
    Off,
    Reboot,
}

/// Widgets of the view.
#[derive(Debug, Clone, Copy)]
struct Ids {
    root: WidgetId,
    tiles: WidgetId,
    more: WidgetId,
    badge: WidgetId,
    label: WidgetId,
    field: WidgetId,
    caps: WidgetId,
    notice: WidgetId,
    finger: WidgetId,
    row: WidgetId,
    back: WidgetId,
    wait: WidgetId,
    submit: WidgetId,
    session: Option<WidgetId>,
    news: WidgetId,
    battery: WidgetId,
    network: WidgetId,
    power: Option<WidgetId>,
    language: WidgetId,
    keyboard: Option<WidgetId>,
    /// The keyboard on the screen and its button.
    osk: WidgetId,
    osk_button: WidgetId,
}

/// See the module documentation.
pub struct Screen {
    flow: Flow,
    ids: Ids,
    pictures: Vec<Option<Picture>>,
    sessions: Vec<Option<String>>,
    session: Option<usize>,
    confirm: Option<(WidgetId, Power)>,
    power_menu: Option<WidgetId>,
    layouts: Vec<String>,
    battery_tip: Option<String>,
    /// Kept to name it again in another language.
    network: NetworkState,
    news: (Vec<String>, usize),
    caps: bool,
    badge_user: Option<usize>,
    focused_stage: Option<Stage>,
    /// Layout of the keyboard on the screen.
    osk_layout: usize,
    typed: Vec<KeyEvent>,
    /// What the sensor for fingers said last.
    finger: Option<News>,
}

fn user_label(user: &User) -> &str {
    if user.name.is_empty() {
        tr("Anderes Konto")
    } else {
        &user.display_name
    }
}

fn tiles_for(users: &[User], pictures: &[Option<Picture>]) -> Vec<Tile> {
    users
        .iter()
        .enumerate()
        .map(|(i, u)| {
            let mut avatar = AvatarCache::new(&u.avatar);
            avatar.set_picture(pictures.get(i).cloned().flatten());
            Tile {
                label: user_label(u).to_owned(),
                avatar,
            }
        })
        .collect()
}

// Login must remain usable before the system icon theme is installed.
fn register_icons(app: &mut App) {
    let icons = &mut app.resources().icons;
    macro_rules! fallback {
        ($name:literal, $path:literal) => {
            if !icons.contains($name) {
                icons.register(
                    $name,
                    include_str!(concat!("../../../assets/icons/src/", $path, ".svg")),
                );
            }
        };
    }
    fallback!("system-reboot", "actions/system-reboot");
    fallback!("system-shutdown", "actions/system-shutdown");
    fallback!("view-reveal", "actions/view-reveal");
    fallback!("view-conceal", "actions/view-reveal");
    fallback!("keyboard-layout", "devices/input-keyboard");
    fallback!("input-keyboard", "devices/input-keyboard");
    fallback!("network-wired", "devices/network-wired");
    fallback!("network-wireless", "devices/network-wireless");
    fallback!("login_offline", "status/badge-off.24");
    fallback!("login_battery", "status/battery-shell.24");
    fallback!("login_bolt", "parts/bolt.24");
    fallback!("login_sad", "battery/face-sad.24");
    fallback!("login_neutral", "battery/face-neutral.24");
    fallback!("login_smile", "battery/face-smile.24");
    fallback!("login_level_10", "battery/level-10.24");
    fallback!("login_level_20", "battery/level-20.24");
    fallback!("login_level_30", "battery/level-30.24");
    fallback!("login_level_40", "battery/level-40.24");
    fallback!("login_level_50", "battery/level-50.24");
    fallback!("login_level_60", "battery/level-60.24");
    fallback!("login_level_70", "battery/level-70.24");
    fallback!("login_level_80", "battery/level-80.24");
    fallback!("login_level_90", "battery/level-90.24");
    fallback!("login_level_100", "battery/level-100.24");

    fallback!("dialog-error", "status/error");
    fallback!("dialog-warning", "status/warning");
    fallback!("dialog-information", "status/info");
    fallback!("dialog-question", "status/question");
}

/// A view without card and bar, for the outputs that take no input.
pub fn build_plain(app: &mut App) -> WidgetId {
    let (time, date) = clock_texts();
    let root = app.add(Backdrop::new(time, date, true));
    app.set_root(root);
    app.set_focus(Some(root));
    root
}

fn clock_texts() -> (String, String) {
    LocalTime::now().map_or_else(
        || (String::new(), String::new()),
        |t| (t.time_text(), t.date_text()),
    )
}

/// Refresh the clock of a view built by [`Screen::build`] or
/// [`build_plain`].
pub fn update_clock(app: &mut App, root: WidgetId) {
    let (time, date) = clock_texts();
    app.with_widget::<Backdrop, _>(root, |b, cx| b.set_time(cx, time, date));
}

impl Screen {
    /// Build the view as the root of `app`.
    pub fn build(app: &mut App, flow: Flow, spec: &Spec) -> Self {
        register_icons(app);
        let (time, date) = clock_texts();
        let root = app.add(Backdrop::new(time, date, false));
        let card = app.add_child(root, Card);
        let content = app.add_child(card, Flex::column().spacing(12.0));
        let pictures = vec![None; flow.users().len()];
        let tiles = app.add_child(content, UserTiles::new(tiles_for(flow.users(), &pictures)));
        let more = app.add_child(content, Button::new(tr("Weitere Konten")));
        let badge = app.add_child(
            content,
            UserBadge {
                label: String::new(),
                avatar: AvatarCache::new("star"),
            },
        );
        let label = app.add_child(
            content,
            Label::new(tr(messages::PASSWORD)).style(LabelStyle::Dim),
        );
        let field = app.add_child(
            content,
            PasswordField::new().placeholder(tr(messages::PASSWORD)),
        );
        let caps = app.add_child(
            content,
            Hint::new(HintKind::Warning, tr(messages::CAPS_LOCK)),
        );
        let notice = app.add_child(content, Hint::new(HintKind::Info, ""));
        let finger = app.add_child(content, Hint::new(HintKind::Info, ""));
        let row = app.add_child(content, Flex::row().spacing(8.0).cross(CrossAlign::Center));
        let back = app.add_child(row, Button::new(tr(messages::BACK)));
        let wait = app.add_child(
            row,
            Label::new(tr(messages::WAITING)).style(LabelStyle::Dim),
        );
        let gap = app.add_child(row, Spacer::flexible());
        app.update_props(gap, |p| p.flex = 1.0);
        let submit_label = match flow.mode() {
            Mode::Greeter => tr(messages::LOG_IN),
            Mode::Lock => tr(messages::UNLOCK),
        };
        let submit = app.add_child(row, Button::new(submit_label).kind(ButtonKind::Default));

        let strip = app.add_child(root, Strip);
        let bar = app.add_child(strip, Flex::row().spacing(6.0).cross(CrossAlign::Center));
        let language = app.add_child(
            bar,
            ComboBox::new(&["Deutsch", "English"])
                .selected(usize::from(language() == Language::English))
                .width(116.0),
        );
        let mut sessions: Vec<_> = spec
            .sessions
            .iter()
            .map(|(id, _)| Some(id.clone()))
            .collect();
        let mut names: Vec<_> = spec.sessions.iter().map(|(_, n)| n.as_str()).collect();
        // An unlisted default command must not be replaced by the first
        // alphabetically sorted .desktop entry.
        if spec.default_session.is_none() {
            names.insert(0, tr("Standard"));
            sessions.insert(0, None);
        }
        let session = (sessions.len() > 1).then(|| {
            let combo = ComboBox::new(&names)
                .selected(spec.default_session.unwrap_or(0))
                .width(200.0);
            app.add_child(bar, combo)
        });
        let keyboard = spec.layouts.first().map(|first| {
            app.add_child(
                bar,
                Indicator::new("keyboard-layout", &first.to_uppercase()),
            )
        });
        let osk_button = app.add_child(bar, Button::tool("input-keyboard"));
        let gap = app.add_child(bar, Spacer::flexible());
        app.update_props(gap, |p| p.flex = 1.0);
        let news = app.add_child(bar, Indicator::new("notification-new", ""));
        let network = app.add_child(bar, Indicator::new("network-offline", ""));
        let battery = app.add_child(bar, Indicator::new("battery-good", ""));
        for id in [news, network, battery] {
            app.update_props(id, |p| p.hidden = true);
        }
        let power = spec
            .power
            .then(|| app.add_child(bar, Button::tool("system-shutdown")));
        register_icons_of_keys(app);
        let osk = app.add_child(root, Keyboard::new(Legends::new(&spec.keyboard())));
        app.update_props(osk, |p| p.hidden = !spec.screen_keyboard);
        app.set_root(root);
        let ids = Ids {
            root,
            tiles,
            more,
            badge,
            label,
            field,
            caps,
            notice,
            finger,
            row,
            back,
            wait,
            submit,
            session,
            news,
            battery,
            network,
            power,
            language,
            keyboard,
            osk,
            osk_button,
        };
        let mut screen = Self {
            flow,
            ids,
            pictures,
            sessions,
            session: Some(spec.default_session.unwrap_or(0)),
            confirm: None,
            power_menu: None,
            layouts: spec.layouts.clone(),
            network: NetworkState::default(),
            news: (Vec::new(), 0),
            battery_tip: None,
            caps: false,
            badge_user: None,
            focused_stage: None,
            osk_layout: 0,
            typed: Vec::new(),
            finger: None,
        };
        screen.translate_bar(app);
        screen.sync(app);
        screen
    }

    pub fn root(&self) -> WidgetId {
        self.ids.root
    }

    pub fn flow(&self) -> &Flow {
        &self.flow
    }

    /// The first effects (start authenticating a single user).
    pub fn start(&mut self, app: &mut App) -> Vec<Effect> {
        let cmds = self.flow.start();
        self.after(app, cmds)
    }

    /// The session the user picked, by id.
    pub fn session(&self) -> Option<String> {
        self.session
            .and_then(|i| self.sessions.get(i))
            .cloned()
            .flatten()
    }

    /// New user list (from the greeter daemon).
    pub fn set_users(&mut self, app: &mut App, users: Vec<User>) -> Vec<Effect> {
        self.pictures = vec![None; users.len()];
        let tiles = tiles_for(&users, &self.pictures);
        app.with_widget::<UserTiles, _>(self.ids.tiles, |t, cx| t.set_tiles(cx, tiles));
        self.badge_user = None;
        let cmds = self.flow.set_users(users);
        self.after(app, cmds)
    }

    /// The decoded profile picture of a user.
    pub fn set_picture(&mut self, app: &mut App, index: usize, picture: Picture) {
        if let Some(slot) = self.pictures.get_mut(index) {
            *slot = Some(picture.clone());
        }
        app.with_widget::<UserTiles, _>(self.ids.tiles, |t, cx| {
            t.set_picture(cx, index, Some(picture));
        });
        self.badge_user = None;
        self.sync(app);
    }

    /// Battery: icon name and text, `None` without a battery.
    pub fn set_battery(&mut self, app: &mut App, battery: Option<(String, String, String)>) {
        self.battery_tip = battery.as_ref().map(|(_, _, tip)| tip.clone());
        set_indicator(app, self.ids.battery, battery);
    }

    /// Programs that sent notifications since the session was locked, with
    /// how many there are.
    pub fn set_news(&mut self, app: &mut App, programs: &[String], count: usize) {
        self.news = (programs.to_vec(), count);
        set_indicator(app, self.ids.news, status::news(programs, count));
    }

    pub fn set_network(&mut self, app: &mut App, network: NetworkState) {
        self.network = network;
        set_indicator(app, self.ids.network, status::network(&self.network));
    }

    /// A message from the authentication backend.
    pub fn reply(&mut self, app: &mut App, reply: Reply) -> Vec<Effect> {
        let cmds = self.flow.on_reply(reply);
        self.after(app, cmds)
    }

    /// Something about the sensor for fingers.
    pub fn finger(&mut self, app: &mut App, news: News) -> Vec<Effect> {
        self.finger = Some(news);
        let cmds = match news {
            News::Matched => self.flow.finger_matched(),
            _ => Vec::new(),
        };
        self.after(app, cmds)
    }

    /// A power request failed.
    pub fn power_failed(&mut self, app: &mut App) {
        app.with_widget::<Hint, _>(self.ids.notice, |h, cx| {
            h.set(cx, HintKind::Error, tr(messages::POWER_FAILED));
        });
        app.update_props(self.ids.notice, |p| p.hidden = false);
    }

    /// An action of the window.
    pub fn action(&mut self, app: &mut App, a: &Action) -> Vec<Effect> {
        let ids = self.ids;
        let mut effects = Vec::new();
        let mut cmds = Vec::new();
        if a.source == ids.osk {
            if let Some(stroke) = Stroke::of(&a.kind) {
                self.stroke(app, &stroke);
            }
            return effects;
        }
        match &a.kind {
            ActionKind::Clicked if a.source == ids.osk_button => {
                let hidden = app.props(ids.osk).is_some_and(|p| p.hidden);
                app.update_props(ids.osk, |p| p.hidden = !hidden);
                app.repaint_all();
                self.focused_stage = None;
            }
            ActionKind::Clicked if a.source == ids.more => {
                app.with_widget::<UserTiles, _>(ids.tiles, |t, cx| t.next_page(cx));
                app.set_focus(Some(ids.tiles));
            }
            ActionKind::Selected(Some(i)) if a.source == ids.tiles => {
                cmds = self.flow.select(*i);
            }
            ActionKind::Selected(i) if Some(a.source) == ids.session => self.session = *i,
            ActionKind::Clicked if a.source == ids.field || a.source == ids.submit => {
                let secret = if matches!(self.flow.stage(), Stage::Prompt { .. }) {
                    app.with_widget::<PasswordField, _>(ids.field, |f, cx| f.take(cx))
                        .unwrap_or_default()
                } else {
                    Secret::new()
                };
                cmds = self.flow.submit(secret);
            }
            ActionKind::Clicked if a.source == ids.back => cmds = self.flow.back(),
            ActionKind::Cancelled if a.source == ids.root => {
                if self.confirm.is_none() {
                    cmds = self.flow.back();
                }
            }
            ActionKind::Toggled(on) if a.source == ids.field => self.caps = *on,
            ActionKind::Selected(Some(index)) if a.source == ids.language => {
                match index {
                    0 => set_language(Language::German),
                    1 => set_language(Language::English),
                    _ => return effects,
                }
                self.translate(app);
            }
            ActionKind::Clicked if Some(a.source) == ids.power => {
                if let Some(anchor) = app.rect(a.source) {
                    let menu = Menu::new(vec![
                        MenuItem::action(tr(messages::POWER_OFF), "off").icon("system-shutdown"),
                        MenuItem::action(tr(messages::REBOOT), "reboot").icon("system-reboot"),
                    ])
                    .keyboard(true);
                    self.power_menu = Some(app.open_popup(menu, Placement::Below(anchor)));
                }
            }
            ActionKind::Menu(command) if Some(a.source) == self.power_menu => {
                self.power_menu = None;
                match command.as_str() {
                    "off" => self.ask(app, Power::Off),
                    "reboot" => self.ask(app, Power::Reboot),
                    _ => {}
                }
            }
            ActionKind::Activated(button) => {
                if let Some((popup, what)) = self.confirm {
                    if popup == a.source {
                        self.confirm = None;
                        if *button == 0 {
                            effects.push(match what {
                                Power::Off => Effect::PowerOff,
                                Power::Reboot => Effect::Reboot,
                            });
                        }
                    }
                }
            }
            ActionKind::Cancelled if self.confirm.is_some_and(|(p, _)| p == a.source) => {
                self.confirm = None;
            }
            _ => {}
        }
        effects.extend(self.after(app, cmds));
        effects
    }

    /// A key of the keyboard on the screen. What it writes goes the way of
    /// the keys of a real keyboard.
    fn stroke(&mut self, app: &mut App, stroke: &Stroke) {
        let osk = self.ids.osk;
        match stroke {
            Stroke::Key {
                code,
                pressed: true,
            } => {
                let keysym = match code {
                    14 => Keysym::BACKSPACE,
                    28 => Keysym::RETURN,
                    1 => Keysym::ESCAPE,
                    15 => Keysym::TAB,
                    103 => Keysym::UP,
                    105 => Keysym::LEFT,
                    106 => Keysym::RIGHT,
                    108 => Keysym::DOWN,
                    111 => Keysym::DELETE,
                    _ => {
                        let text = app.with_widget::<Keyboard, _>(osk, |k, _| k.text(*code));
                        let typed = text.unwrap_or_default();
                        self.typed.extend(typed.chars().map(KeyEvent::typed));
                        return;
                    }
                };
                self.typed.push(KeyEvent::press(keysym, Modifiers::NONE));
            }
            Stroke::Key { .. } => {}
            Stroke::Layout => {
                self.osk_layout = (self.osk_layout + 1) % self.layouts.len().max(1);
                let layout = self.osk_layout;
                app.with_widget::<Keyboard, _>(osk, |k, cx| k.set_layout(cx, layout));
            }
            Stroke::Hide => {
                app.update_props(osk, |p| p.hidden = true);
                app.repaint_all();
            }
        }
    }

    /// What the keyboard on the screen typed since the last call.
    pub fn take_typed(&mut self) -> Vec<KeyEvent> {
        std::mem::take(&mut self.typed)
    }

    fn translate_bar(&self, app: &mut App) {
        let ids = self.ids;
        let mut tip =
            |id, text: &str| app.update_props(id, |p| p.tooltip = Some(tr_text(text).into()));
        tip(ids.language, mark("Sprache"));
        tip(ids.osk_button, mark("Bildschirmtastatur"));
        if let Some(id) = ids.power {
            tip(id, mark("Ein/Aus"));
        }
        if let Some(id) = ids.session {
            tip(id, messages::SESSION);
        }
        if let Some(id) = ids.keyboard {
            if self.layouts.len() > 1 {
                tip(
                    id,
                    &format!(
                        "{}: {}",
                        tr(messages::KEYBOARD_SEVERAL),
                        self.layouts.join(", ").to_uppercase()
                    ),
                );
            } else {
                tip(id, messages::KEYBOARD);
            }
        }
        if let Some(text) = &self.battery_tip {
            tip(ids.battery, text);
        }
        set_indicator(app, ids.network, status::network(&self.network));
        set_indicator(app, ids.news, status::news(&self.news.0, self.news.1));
    }

    // Only change presentation. Rebuilding the view would lose input and
    // restart the active PAM conversation.
    fn translate(&mut self, app: &mut App) {
        let ids = self.ids;
        update_clock(app, ids.root);
        self.translate_bar(app);
        if let Some(id) = ids.session.filter(|_| self.sessions.first() == Some(&None)) {
            app.with_widget::<ComboBox, _>(id, |c, cx| {
                let mut names = c.items().to_vec();
                if let Some(first) = names.first_mut() {
                    *first = tr("Standard").into();
                    c.set_items(cx, &names, self.session);
                }
            });
        }
        if let Some(i) = self.flow.users().iter().position(|u| u.name.is_empty()) {
            app.with_widget::<UserTiles, _>(ids.tiles, |t, cx| {
                t.set_label(cx, i, tr("Anderes Konto"))
            });
            self.badge_user = None;
        }
        app.with_widget::<Button, _>(ids.back, |b, cx| b.set_label(cx, tr(messages::BACK)));
        app.with_widget::<Hint, _>(ids.caps, |h, cx| {
            h.set(cx, HintKind::Warning, tr(messages::CAPS_LOCK))
        });
        app.with_widget::<Label, _>(ids.wait, |l, cx| l.set_text(cx, tr(messages::WAITING)));
        self.focused_stage = None;
    }

    fn ask(&mut self, app: &mut App, what: Power) {
        let (title, text, button) = match what {
            Power::Off => (
                tr(messages::POWER_OFF),
                tr(messages::POWER_OFF_QUESTION),
                tr(messages::POWER_OFF),
            ),
            Power::Reboot => (
                tr(messages::REBOOT),
                tr(messages::REBOOT_QUESTION),
                tr(messages::REBOOT),
            ),
        };
        let dialog = MessageDialog::new(MessageKind::Question, title, text)
            .buttons(&[button, tr(messages::CANCEL)])
            .default_button(1)
            .cancel_button(1);
        let id = app.open_popup(dialog, Placement::Center);
        self.confirm = Some((id, what));
    }

    fn after(&mut self, app: &mut App, cmds: Vec<Command>) -> Vec<Effect> {
        if cmds
            .iter()
            .any(|c| matches!(c, Command::Begin(_) | Command::Cancel))
        {
            app.with_widget::<PasswordField, _>(self.ids.field, |f, cx| f.clear(cx));
        }
        self.sync(app);
        cmds.into_iter().map(Effect::Auth).collect()
    }

    /// Bring the widgets in line with the flow.
    fn sync(&mut self, app: &mut App) {
        let ids = self.ids;
        let stage = self.flow.stage().clone();
        let choosing = stage == Stage::ChooseUser;
        let prompt = matches!(stage, Stage::Prompt { .. });
        let field_shown = matches!(stage, Stage::Waiting | Stage::Prompt { .. });
        let hide = |app: &mut App, id: WidgetId, hidden: bool| {
            if app.props(id).is_some_and(|p| p.hidden != hidden) {
                app.update_props(id, |p| p.hidden = hidden);
            }
        };
        hide(app, ids.tiles, !choosing);
        hide(
            app,
            ids.more,
            !choosing || !UserTiles::multiple_pages(self.flow.users().len()),
        );
        hide(app, ids.badge, choosing);
        hide(app, ids.field, !field_shown);
        hide(app, ids.row, choosing || stage == Stage::Done);
        hide(app, ids.back, !self.flow.can_go_back());
        hide(app, ids.wait, stage != Stage::Waiting);
        hide(app, ids.caps, !(prompt && self.caps));
        let (label, echo) = match &stage {
            Stage::Prompt { label, echo } => (tr_text(label).to_owned(), *echo),
            _ => (tr(messages::PASSWORD).to_owned(), false),
        };
        hide(app, ids.label, !prompt || label == tr(messages::PASSWORD));
        app.with_widget::<Label, _>(ids.label, |l, cx| l.set_text(cx, &label));
        app.with_widget::<PasswordField, _>(ids.field, |f, cx| {
            f.set_placeholder(cx, &label);
            f.set_echo(cx, echo);
        });
        app.update_props(ids.field, |p| p.disabled = !prompt);
        let submit = match (&stage, self.flow.mode()) {
            (Stage::Retry, _) => tr(messages::RETRY),
            _ if self.flow.expired() => tr(messages::NEXT),
            (_, Mode::Greeter) => tr(messages::LOG_IN),
            (_, Mode::Lock) => tr(messages::UNLOCK),
        };
        app.with_widget::<Button, _>(ids.submit, |b, cx| b.set_label(cx, submit));
        app.update_props(ids.submit, |p| {
            p.disabled = !(prompt || stage == Stage::Retry);
        });
        match self.flow.notice() {
            Some(n) => {
                let (kind, text) = match n {
                    Notice::Info(t) => (HintKind::Info, t.clone()),
                    Notice::Error(t) => (HintKind::Error, t.clone()),
                };
                app.with_widget::<Hint, _>(ids.notice, |h, cx| h.set(cx, kind, tr_text(&text)));
                hide(app, ids.notice, false);
            }
            None => hide(app, ids.notice, true),
        }
        let finger = match self.finger {
            Some(News::Ready) => Some((HintKind::Info, messages::FINGER)),
            Some(News::Missed) => Some((HintKind::Warning, messages::FINGER_MISSED)),
            Some(News::Refused) => Some((HintKind::Error, messages::FINGER_REFUSED)),
            Some(News::Gone | News::Matched) | None => None,
        };
        hide(app, ids.finger, finger.is_none() || stage == Stage::Done);
        if let Some((kind, text)) = finger {
            app.with_widget::<Hint, _>(ids.finger, |h, cx| h.set(cx, kind, tr(text)));
        }
        if self.badge_user != self.flow.selected() {
            self.badge_user = self.flow.selected();
            if let Some(u) = self.flow.selected_user().cloned() {
                let picture = self
                    .flow
                    .selected()
                    .and_then(|i| self.pictures.get(i).cloned().flatten());
                app.with_widget::<UserBadge, _>(ids.badge, |b, cx| {
                    b.label = user_label(&u).to_owned();
                    b.avatar = AvatarCache::new(&u.avatar);
                    b.avatar.set_picture(picture);
                    cx.request_paint();
                });
            }
        }
        if self.flow.take_shake() {
            app.with_widget::<Backdrop, _>(ids.root, |b, cx| b.shake(cx));
        }
        // Move the keyboard focus only when the stage changes, so a click
        // elsewhere is not undone by every message.
        if self.focused_stage.as_ref() != Some(&stage) {
            // The card shadow extends beyond the layout bounds. Clear its
            // old footprint when switching between tiles and the narrow form.
            if choosing || self.focused_stage == Some(Stage::ChooseUser) {
                app.repaint_all();
            }
            self.focused_stage = Some(stage.clone());
            let target = match stage {
                Stage::ChooseUser => {
                    if let Some(i) = self.flow.selected() {
                        app.with_widget::<UserTiles, _>(ids.tiles, |t, cx| {
                            t.set_focus_index(cx, i)
                        });
                    }
                    Some(ids.tiles)
                }
                Stage::Prompt { .. } => Some(ids.field),
                Stage::Retry => Some(ids.submit),
                Stage::Waiting | Stage::Done => None,
            };
            if target.is_some() {
                app.set_focus(target);
            }
        }
        if choosing && UserTiles::multiple_pages(self.flow.users().len()) {
            if let Some((page, total)) =
                app.with_widget::<UserTiles, _>(ids.tiles, |t, _| t.page_number())
            {
                let text = format!("{}  ({page}/{total})", tr("Weitere Konten"));
                app.with_widget::<Button, _>(ids.more, |b, cx| {
                    if b.label() != text {
                        b.set_label(cx, &text);
                    }
                });
            }
        }
    }
}

fn set_indicator(app: &mut App, id: WidgetId, value: Option<(String, String, String)>) {
    match value {
        Some((icon, text, tip)) => {
            app.with_widget::<Indicator, _>(id, |w, cx| w.set(cx, &icon, &text));
            app.update_props(id, |p| {
                p.hidden = false;
                p.tooltip = Some(tr_text(&tip).to_owned());
            });
        }
        None => app.update_props(id, |p| p.hidden = true),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use orbit_auth::FailureReason;
    use orbit_kit::event::{Event, KeyEvent, Keysym, Modifiers};
    use orbit_kit::geom::Size;
    use orbit_kit::theme::Theme;
    use std::time::Instant;

    fn user(name: &str) -> User {
        User {
            name: name.into(),
            display_name: name.into(),
            icon: None,
            avatar: "cat".into(),
        }
    }

    fn setup(users: Vec<User>, mode: Mode) -> (App, Screen) {
        let mut app = App::new(Theme::default(), Size::new(1024.0, 700.0), 1.0).unwrap();
        let spec = Spec {
            screen_keyboard: false,
            sessions: vec![("a".into(), "A".into()), ("b".into(), "B".into())],
            default_session: Some(1),
            power: true,
            layouts: vec!["de".into(), "us".into()],
        };
        let screen = Screen::build(&mut app, Flow::new(mode, users), &spec);
        app.render();
        (app, screen)
    }

    fn keys(app: &mut App, s: &str) {
        for c in s.chars() {
            app.handle(Event::Key(KeyEvent::typed(c)), Instant::now());
        }
    }

    fn press(app: &mut App, k: Keysym) {
        app.handle(
            Event::Key(KeyEvent::press(k, Modifiers::NONE)),
            Instant::now(),
        );
    }

    fn run(app: &mut App, screen: &mut Screen) -> Vec<Effect> {
        let mut out = Vec::new();
        for a in app.take_actions() {
            out.extend(screen.action(app, &a));
        }
        app.render();
        out
    }

    #[test]
    fn ten_pictures_and_manual_login_keep_their_indices_across_pages() {
        let users = (0..10)
            .map(|i| user(&format!("u{i}")))
            .chain([user("")])
            .collect();
        let (mut app, mut screen) = setup(users, Mode::Greeter);
        screen.start(&mut app);
        for i in (0..10).rev() {
            let pic = image::RgbaImage::from_pixel(100, 100, image::Rgba([i as u8, 0, 0, 255]));
            screen.set_picture(&mut app, i, Picture::from_image(pic));
        }
        for page in [2, 3, 1] {
            let more = screen.ids.more;
            assert!(screen
                .action(
                    &mut app,
                    &Action {
                        source: more,
                        kind: ActionKind::Clicked
                    }
                )
                .is_empty());
            app.render();
            assert!(app
                .with_widget::<Button, _>(more, |b, _| b.label().ends_with(&format!("({page}/3)")))
                .unwrap());
        }
        for i in 0..10 {
            press(&mut app, Keysym::RETURN);
            assert_eq!(
                run(&mut app, &mut screen),
                [Effect::Auth(Command::Begin(format!("u{i}")))]
            );
            let pixel = app.with_widget::<UserBadge, _>(screen.ids.badge, |b, _| {
                b.avatar.picture.as_ref().unwrap().square(1).unwrap().data()[0]
            });
            assert_eq!(pixel, Some(i));
            press(&mut app, Keysym::ESCAPE);
            assert_eq!(run(&mut app, &mut screen), [Effect::Auth(Command::Cancel)]);
            press(&mut app, Keysym::RIGHT);
            assert!(run(&mut app, &mut screen).is_empty());
        }
        press(&mut app, Keysym::RETURN);
        assert_eq!(
            run(&mut app, &mut screen),
            [Effect::Auth(Command::Begin(String::new()))]
        );
    }

    #[test]
    fn unlisted_default_keeps_the_configured_command() {
        let mut app = App::new(Theme::default(), Size::new(800.0, 600.0), 1.0).unwrap();
        let spec = Spec {
            screen_keyboard: false,
            sessions: vec![("other".into(), "Other".into())],
            default_session: None,
            power: false,
            layouts: Vec::new(),
        };
        let screen = Screen::build(&mut app, Flow::new(Mode::Greeter, Vec::new()), &spec);
        assert_eq!(screen.session(), None);
        assert!(screen.ids.session.is_some());
    }

    #[test]
    fn choose_type_and_log_in() {
        let (mut app, mut s) = setup(vec![user("alice"), user("bob")], Mode::Greeter);
        assert!(s.start(&mut app).is_empty());
        press(&mut app, Keysym::RIGHT);
        press(&mut app, Keysym::RETURN);
        let fx = run(&mut app, &mut s);
        assert_eq!(fx, vec![Effect::Auth(Command::Begin("bob".into()))]);
        s.reply(
            &mut app,
            Reply::Prompt {
                echo: false,
                text: "Password: ".into(),
            },
        );
        app.render();
        keys(&mut app, "falsch");
        press(&mut app, Keysym::RETURN);
        let fx = run(&mut app, &mut s);
        match fx.as_slice() {
            [Effect::Auth(Command::Answer(secret))] => {
                assert_eq!(secret.expose_str(), Some("falsch"));
            }
            other => panic!("{other:?}"),
        }
        let fx = s.reply(
            &mut app,
            Reply::AuthFailed {
                reason: FailureReason::BadCredentials,
                message: String::new(),
            },
        );
        assert_eq!(fx, vec![Effect::Auth(Command::Begin("bob".into()))]);
        assert!(!app.props(s.ids.notice).unwrap().hidden);
        assert!(
            app.props(s.ids.field).unwrap().disabled,
            "locked during the delay"
        );
        app.render();
        assert_eq!(s.session().as_deref(), Some("b"));
    }

    #[test]
    fn escape_goes_back() {
        let (mut app, mut s) = setup(vec![user("alice"), user("bob")], Mode::Greeter);
        let fx = s.action(
            &mut app,
            &Action {
                source: s.ids.tiles,
                kind: ActionKind::Selected(Some(0)),
            },
        );
        assert_eq!(fx.len(), 1);
        app.render();
        press(&mut app, Keysym::ESCAPE);
        let fx = run(&mut app, &mut s);
        assert_eq!(fx, vec![Effect::Auth(Command::Cancel)]);
        assert!(!app.props(s.ids.tiles).unwrap().hidden);
    }

    #[test]
    fn power_needs_confirmation() {
        let (mut app, mut s) = setup(vec![user("alice")], Mode::Greeter);
        let source = s.ids.power.unwrap();
        for (what, cancel) in [
            (Power::Off, true),
            (Power::Reboot, false),
            (Power::Off, false),
        ] {
            assert!(s
                .action(
                    &mut app,
                    &Action {
                        source,
                        kind: ActionKind::Clicked
                    }
                )
                .is_empty());
            assert!(s.confirm.is_none());
            app.render();
            if what == Power::Reboot {
                press(&mut app, Keysym::DOWN);
            }
            press(&mut app, Keysym::RETURN);
            assert!(run(&mut app, &mut s).is_empty());
            assert_eq!(s.confirm.unwrap().1, what);
            if !cancel {
                press(&mut app, Keysym::LEFT);
            }
            press(&mut app, Keysym::RETURN);
            let fx = run(&mut app, &mut s);
            if cancel {
                assert!(fx.is_empty(), "default is cancel");
            } else if what == Power::Reboot {
                assert_eq!(fx, [Effect::Reboot]);
            } else {
                assert_eq!(fx, [Effect::PowerOff]);
            }
        }
    }

    #[test]
    fn the_lock_screen_starts_at_once_and_unlocks() {
        let (mut app, mut s) = setup(vec![user("alice")], Mode::Lock);
        assert_eq!(
            s.start(&mut app),
            vec![Effect::Auth(Command::Begin("alice".into()))]
        );
        s.reply(
            &mut app,
            Reply::Prompt {
                echo: false,
                text: "Password: ".into(),
            },
        );
        assert_eq!(app.focus(), Some(s.ids.field));
        let fx = s.reply(
            &mut app,
            Reply::AuthSucceeded {
                user: "alice".into(),
            },
        );
        assert_eq!(fx, vec![Effect::Auth(Command::Unlock)]);
        app.render();
    }
}
