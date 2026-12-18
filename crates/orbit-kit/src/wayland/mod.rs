// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Wayland backend: windows, layer surfaces and lock screens for kit apps.
//!
//! [`run`] connects to the compositor and runs one event loop for all
//! windows of the process. Each window owns an [`App`]; the backend feeds
//! it input, renders it when something changed and the compositor wants a
//! frame, and shows its popups as popup surfaces. Between events the
//! process sleeps: there is no polling, only the deadlines the windows ask
//! for (tooltips, caret blinking, animations).
//!
//! Besides the windows, the loop serves file descriptors, timers, channels
//! and work handed to threads, so a whole shell client lives in one loop.

mod blink;
mod data;
mod handlers;
mod input;
mod popup;
mod surface;
mod text_input;
pub mod video;
mod voice;
mod window;

use orbit_i18n::tr;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::reexports::protocols::xdg::toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1;
use smithay_client_toolkit::reexports::protocols::xdg::foreign::zv2::client::zxdg_importer_v2::ZxdgImporterV2;
use std::collections::VecDeque;
use std::fmt;
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use smithay_client_toolkit::activation::ActivationState;
use smithay_client_toolkit::reexports::protocols::xdg::system_bell::v1::client::xdg_system_bell_v1::XdgSystemBellV1;
use smithay_client_toolkit::compositor::CompositorState;
use smithay_client_toolkit::data_device_manager::DataDeviceManagerState;
use smithay_client_toolkit::output::OutputState;
use smithay_client_toolkit::primary_selection::PrimarySelectionManagerState;
use smithay_client_toolkit::reexports::calloop::channel;
use smithay_client_toolkit::reexports::calloop::generic::Generic;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{
    EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction, RegistrationToken,
};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
    zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1 as ShortcutManager,
    zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1 as ShortcutGuard,
};
use smithay_client_toolkit::reexports::client::{Connection, QueueHandle};
use smithay_client_toolkit::reexports::protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use smithay_client_toolkit::reexports::protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::wp_viewporter::WpViewporter;
use smithay_client_toolkit::registry::RegistryState;
use smithay_client_toolkit::seat::SeatState;
use smithay_client_toolkit::session_lock::{SessionLock, SessionLockState};
use smithay_client_toolkit::shell::wlr_layer::LayerShell;
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::Shm;

use crate::event::Event;
use crate::geom::Size;
use crate::theme::Theme;
use crate::widget::Action;
use crate::App;

pub use popup::{Edges, Margins};

use data::DataState;
use handlers::{Ignore, SeatInput};
use surface::PixelFormat;
use window::WinSlot;

/// Room for a few window buffers; the pool grows when it needs more.
const INITIAL_POOL: usize = 4 * 1024 * 1024;
/// Animations that produced no damage are ticked again after this long.
const ANIMATION_FALLBACK: Duration = Duration::from_millis(16);

/// Handle of a window. Handles of closed windows stay invalid; every
/// method taking one ignores them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Window {
    index: u32,
    generation: u32,
}

/// Stacking layer of a layer surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Background,
    Bottom,
    Top,
    Overlay,
}

/// Keyboard focus of a layer surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardMode {
    /// Never takes the keyboard (bars without text fields).
    None,
    /// Takes the keyboard while it is shown (launchers).
    Exclusive,
    /// Takes the keyboard when clicked.
    OnDemand,
}

/// Placement of a layer surface on an output.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerDesc {
    pub layer: Layer,
    pub anchor: Edges,
    /// Space the compositor keeps free for the surface; -1 ignores other
    /// exclusive zones.
    pub exclusive_zone: i32,
    pub keyboard: KeyboardMode,
    pub margin: Margins,
    /// Output id as in [`OutputInfo::id`]; `None` lets the compositor pick.
    pub output: Option<u32>,
    pub namespace: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WindowKind {
    /// An ordinary application window.
    Toplevel,
    /// A panel, dock or background (wlr-layer-shell).
    Layer(LayerDesc),
    /// The lock screen of one output (ext-session-lock). Opening the first
    /// one locks the session; [`Runtime::unlock`] ends it.
    Lock { output: u32 },
}

/// What to open.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowDesc {
    pub title: String,
    pub app_id: String,
    /// Logical size before the compositor decides; for layer surfaces the
    /// size along the axes they do not stretch on.
    pub size: Size,
    pub min_size: Option<Size>,
    pub kind: WindowKind,
}

impl WindowDesc {
    pub fn toplevel(title: &str, app_id: &str, size: Size) -> Self {
        Self {
            title: title.to_owned(),
            app_id: app_id.to_owned(),
            size,
            min_size: None,
            kind: WindowKind::Toplevel,
        }
    }

    pub fn layer(namespace: &str, size: Size, layer: Layer, anchor: Edges) -> Self {
        Self {
            title: namespace.to_owned(),
            app_id: namespace.to_owned(),
            size,
            min_size: None,
            kind: WindowKind::Layer(LayerDesc {
                layer,
                anchor,
                exclusive_zone: 0,
                keyboard: KeyboardMode::None,
                margin: Margins::default(),
                output: None,
                namespace: namespace.to_owned(),
            }),
        }
    }
}

/// An output as the compositor describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct OutputInfo {
    pub id: u32,
    pub name: Option<String>,
    pub description: Option<String>,
    /// Logical size in pixels of scale 1.
    pub size: Size,
    pub scale: i32,
}

/// Counters of one window, for measurements and tests.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WindowStats {
    /// Time from [`run`] to the first frame the compositor got.
    pub first_commit: Option<Duration>,
    /// Frames presented, popups included.
    pub frames: u64,
    /// Bytes copied into buffers over all frames.
    pub damage_bytes: u64,
    /// Bytes copied for the last frame.
    pub last_damage_bytes: u64,
}

/// State of a toplevel window as the compositor last configured it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WindowState {
    /// Logical size.
    pub size: Size,
    /// The window has the keyboard focus.
    pub active: bool,
    /// The compositor says the window cannot be seen (minimized, fully
    /// covered or on another desktop); work for its content can pause.
    /// Compositors without xdg-shell version 6 never set it.
    pub suspended: bool,
    pub fullscreen: bool,
    pub maximized: bool,
}

/// What a timer does after it fired.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    Stop,
    After(Duration),
}

/// Handle of an event source added to the loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceId(RegistrationToken);

/// Sends values from any thread into the loop.
pub struct Sender<T>(channel::Sender<T>);

impl<T> fmt::Debug for Sender<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Sender")
    }
}

impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Sender<T> {
    /// Returns false once the loop has ended.
    pub fn send(&self, value: T) -> bool {
        self.0.send(value).is_ok()
    }
}

type Job = Box<dyn FnOnce(&mut Runtime) + Send>;

/// Runs closures on the loop from any thread.
#[derive(Debug, Clone)]
pub struct Poster(Sender<Job>);

impl Poster {
    /// Returns false once the loop has ended.
    pub fn post(&self, job: impl FnOnce(&mut Runtime) + Send + 'static) -> bool {
        self.0.send(Box::new(job))
    }
}

#[derive(Debug)]
pub enum Error {
    Connect(String),
    /// A protocol every client needs is missing.
    Missing(&'static str),
    /// The window kind needs a protocol the compositor does not offer.
    Unsupported(&'static str),
    Disconnected(String),
    EventLoop(String),
    Buffer(String),
    /// The frame of a window could not be allocated.
    Frame,
    UnknownOutput(u32),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Connect(e) => f.write_str(&tr!("keine Verbindung zum Compositor: {e}", e = e)),
            Error::Missing(p) => f.write_str(&tr!("der Compositor bietet {p} nicht an", p = p)),
            Error::Unsupported(p) => {
                f.write_str(&tr!("der Compositor unterstützt {p} nicht", p = p))
            }
            Error::Disconnected(e) => {
                f.write_str(&tr!("Verbindung zum Compositor verloren: {e}", e = e))
            }
            Error::EventLoop(e) => f.write_str(&tr!("Ereignisschleife: {e}", e = e)),
            Error::Buffer(e) => f.write_str(&tr!("Bildpuffer: {e}", e = e)),
            Error::Frame => f.write_str(tr("kein Speicher für das Fensterbild")),
            Error::UnknownOutput(id) => f.write_str(&tr!("unbekannter Bildschirm {id}", id = id)),
        }
    }
}

impl std::error::Error for Error {}

/// Protocol objects bound once at start.
struct Globals {
    shortcuts: Option<ShortcutManager>,
    video: video::Protocols,
    registry: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    compositor: CompositorState,
    shm: Shm,
    xdg: XdgShell,
    layer_shell: Option<LayerShell>,
    data_manager: Option<DataDeviceManagerState>,
    primary_manager: Option<PrimarySelectionManagerState>,
    activation: Option<ActivationState>,
    bell: Option<XdgSystemBellV1>,
    session_lock: SessionLockState,
    viewporter: Option<WpViewporter>,
    fractional: Option<WpFractionalScaleManagerV1>,
    text_input: Option<ZwpTextInputManagerV3>,
    foreign: Option<ZxdgImporterV2>,
    tags: Option<XdgToplevelTagManagerV1>,
}

/// The state of the loop, handed to every callback.
pub struct Runtime {
    conn: Connection,
    qh: QueueHandle<Runtime>,
    handle: LoopHandle<'static, Runtime>,
    signal: LoopSignal,
    g: Globals,
    pool: SlotPool,
    format: PixelFormat,
    theme: Theme,
    windows: Vec<WinSlot>,
    seat: Option<SeatInput>,
    data: DataState,
    lock: Option<SessionLock>,
    poster: Option<Poster>,
    /// Key events wait here while a paste is still being read.
    held: VecDeque<(Window, Event)>,
    quit: bool,
    /// Keep running without any window (background services).
    stay: bool,
    opened: bool,
    fatal: Option<Error>,
    started: Instant,
    /// Activation token the launcher passed; spent on the first window.
    token: Option<String>,
    /// Some window animates without damage and wants another tick.
    animation_tick: bool,
    /// Reads aloud; started with the first words.
    voice: Option<voice::Voice>,
}

/// Connect to the compositor, let `setup` open windows and add sources,
/// and run until the last window closed or [`Runtime::quit`].
pub fn run<F>(setup: F) -> Result<(), Error>
where
    F: FnOnce(&mut Runtime) -> Result<(), Error>,
{
    let started = Instant::now();
    orbit_i18n::add_catalog(crate::CATALOG_EN);
    let conn = Connection::connect_to_env().map_err(|e| Error::Connect(e.to_string()))?;
    let (globals, mut queue) =
        registry_queue_init::<Runtime>(&conn).map_err(|e| Error::Connect(e.to_string()))?;
    let qh = queue.handle();
    let mut event_loop: EventLoop<'static, Runtime> =
        EventLoop::try_new().map_err(|e| Error::EventLoop(e.to_string()))?;
    let compositor =
        CompositorState::bind(&globals, &qh).map_err(|_| Error::Missing("wl_compositor"))?;
    let shm = Shm::bind(&globals, &qh).map_err(|_| Error::Missing("wl_shm"))?;
    let xdg = XdgShell::bind(&globals, &qh).map_err(|_| Error::Missing("xdg_wm_base"))?;
    let pool = SlotPool::new(INITIAL_POOL, &shm).map_err(|e| Error::Buffer(e.to_string()))?;
    let g = Globals {
        video: video::Protocols::bind(&globals, &qh),
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
        seats: SeatState::new(&globals, &qh),
        compositor,
        shm,
        xdg,
        layer_shell: LayerShell::bind(&globals, &qh).ok(),
        data_manager: DataDeviceManagerState::bind(&globals, &qh).ok(),
        primary_manager: PrimarySelectionManagerState::bind(&globals, &qh).ok(),
        activation: ActivationState::bind(&globals, &qh).ok(),
        shortcuts: globals.bind(&qh, 1..=1, Ignore).ok(),
        bell: globals.bind(&qh, 1..=1, Ignore).ok(),
        session_lock: SessionLockState::new(&globals, &qh),
        viewporter: globals.bind(&qh, 1..=1, Ignore).ok(),
        fractional: globals.bind(&qh, 1..=1, Ignore).ok(),
        text_input: globals.bind(&qh, 1..=1, Ignore).ok(),
        foreign: globals.bind(&qh, 1..=1, Ignore).ok(),
        tags: globals.bind(&qh, 1..=1, Ignore).ok(),
    };
    let mut rt = Runtime {
        conn: conn.clone(),
        qh,
        handle: event_loop.handle(),
        signal: event_loop.get_signal(),
        g,
        pool,
        format: PixelFormat::Argb,
        theme: Theme::default(),
        windows: Vec::new(),
        seat: None,
        data: DataState::default(),
        lock: None,
        poster: None,
        held: VecDeque::new(),
        quit: false,
        stay: false,
        opened: false,
        fatal: None,
        started,
        token: std::env::var("XDG_ACTIVATION_TOKEN")
            .ok()
            .filter(|t| !t.is_empty()),
        animation_tick: false,
        voice: None,
    };
    // Seats, outputs and buffer formats arrive with the first round trips;
    // windows opened in `setup` need them.
    for _ in 0..2 {
        queue
            .roundtrip(&mut rt)
            .map_err(|e| Error::Connect(e.to_string()))?;
    }
    rt.format = PixelFormat::choose(rt.g.shm.formats());
    WaylandSource::new(conn, queue)
        .insert(rt.handle.clone())
        .map_err(|e| Error::EventLoop(e.error.to_string()))?;
    setup(&mut rt)?;
    loop {
        if let Some(e) = rt.fatal.take() {
            return Err(e);
        }
        rt.after_dispatch();
        if rt.quit || (!rt.stay && rt.opened && rt.windows.iter().all(|s| s.entry.is_none())) {
            break;
        }
        let timeout = rt.timeout(Instant::now());
        if let Err(e) = event_loop.dispatch(timeout, &mut rt) {
            let detail = rt
                .conn
                .protocol_error()
                .map_or_else(|| e.to_string(), |p| p.to_string());
            return Err(Error::Disconnected(detail));
        }
    }
    // Closing everything before the connection goes lets the compositor
    // unmap cleanly and gives selections back.
    rt.windows.clear();
    rt.conn.flush().ok();
    Ok(())
}

impl Runtime {
    /// Open a window; `build` fills its [`App`] with widgets and sets the
    /// root. The window shows once the compositor configured it.
    pub fn open_window(
        &mut self,
        desc: WindowDesc,
        build: impl FnOnce(&mut App),
    ) -> Result<Window, Error> {
        let w = self.create_window(desc, build)?;
        self.opened = true;
        Ok(w)
    }

    /// The widget tree of a window.
    pub fn ui(&mut self, w: Window) -> Option<&mut App> {
        self.entry_mut(w).map(|e| &mut e.app)
    }

    /// Call `f` for every action the widgets of `w` emit.
    pub fn on_action(&mut self, w: Window, f: impl FnMut(&mut Runtime, Action) + 'static) {
        if let Some(e) = self.entry_mut(w) {
            e.on_action = Some(Box::new(f));
        }
    }

    /// Call `f` when the user asks to close `w` instead of closing it.
    pub fn on_close(&mut self, w: Window, f: impl FnMut(&mut Runtime) + 'static) {
        if let Some(e) = self.entry_mut(w) {
            e.on_close = Some(Box::new(f));
        }
    }

    /// Call `f` when size, focus, fullscreen, maximized or suspended state
    /// of a window changed, and once after the first configure.
    pub fn on_state(&mut self, w: Window, f: impl FnMut(&mut Runtime, WindowState) + 'static) {
        if let Some(e) = self.entry_mut(w) {
            e.on_state = Some(Box::new(f));
            e.reported = None;
        }
    }

    /// The state of a window, once the compositor configured it.
    pub fn window_state(&self, w: Window) -> Option<WindowState> {
        self.entry(w).filter(|e| e.configured).map(|e| e.state())
    }

    /// Ask for fullscreen on the window's current output, or leave it.
    pub fn set_fullscreen(&mut self, w: Window, fullscreen: bool) {
        if let Some(e) = self.entry(w) {
            if let window::Role::Toplevel(t) = &e.role {
                if fullscreen {
                    t.set_fullscreen(None);
                } else {
                    t.unset_fullscreen();
                }
            }
        }
    }

    /// Ask the compositor to minimize the window.
    pub fn minimize(&mut self, w: Window) {
        if let Some(e) = self.entry(w) {
            if let window::Role::Toplevel(t) = &e.role {
                t.set_minimized();
            }
        }
    }

    /// Call `f` when `w` gains (`true`) or loses (`false`) the keyboard.
    /// Menus on layer-shell use the loss to close themselves.
    pub fn on_focus(&mut self, w: Window, f: impl FnMut(&mut Runtime, bool) + 'static) {
        if let Some(e) = self.entry_mut(w) {
            e.on_focus = Some(Box::new(f));
        }
    }

    /// Called when the pointer comes to `w` or one of its popups, and when
    /// it leaves them all.
    pub fn on_hover(&mut self, w: Window, f: impl FnMut(&mut Runtime, bool) + 'static) {
        if let Some(e) = self.entry_mut(w) {
            e.on_hover = Some(Box::new(f));
        }
    }

    /// Moves a layer surface: the space kept free for it and its margins.
    pub fn place_layer(&mut self, w: Window, exclusive_zone: i32, margin: Margins) {
        if let Some(window::Role::Layer(s)) = self.entry(w).map(|e| &e.role) {
            s.set_exclusive_zone(exclusive_zone);
            s.set_margin(margin.top, margin.right, margin.bottom, margin.left);
            s.wl_surface().commit();
        }
    }

    pub fn close_window(&mut self, w: Window) {
        self.remove_window(w);
    }

    /// Windows that are open, in the order they were opened.
    pub fn windows(&self) -> Vec<Window> {
        self.windows
            .iter()
            .enumerate()
            .filter(|(_, s)| s.entry.is_some())
            .map(|(i, s)| Window {
                index: i as u32,
                generation: s.generation,
            })
            .collect()
    }

    /// Ask for a new logical size. Layer surfaces get it from the
    /// compositor with the next configure.
    pub fn resize(&mut self, w: Window, size: Size) {
        let now = Instant::now();
        if let Some(e) = self.entry_mut(w) {
            e.request_size(size, now);
        }
    }

    pub fn set_title(&mut self, w: Window, title: &str) {
        if let Some(e) = self.entry_mut(w) {
            e.set_title(title);
        }
    }

    /// Makes `w` a dialog of a window of another process, named by the
    /// handle that process got from xdg-foreign. The compositor keeps the
    /// dialog above it. Without the protocol nothing happens.
    pub fn set_foreign_parent(&mut self, w: Window, handle: &str) {
        let Some(importer) = self.g.foreign.clone() else {
            return;
        };
        let qh = self.qh.clone();
        if let Some(e) = self.entry_mut(w) {
            let imported = importer.import_toplevel(handle.to_owned(), &qh, Ignore);
            e.set_foreign_parent(imported);
        }
    }

    /// Like [`Runtime::set_foreign_parent`] for a window of an X11 program.
    /// Wayland has no request for that; the compositor of the desktop
    /// understands the tag `x11-parent:<hex id>`.
    pub fn set_x11_parent(&mut self, w: Window, id: u32) {
        let Some(tags) = self.g.tags.clone() else {
            return;
        };
        if let Some(window::Role::Toplevel(t)) = self.entry_mut(w).map(|e| &e.role) {
            tags.set_toplevel_tag(t.xdg_toplevel(), format!("x11-parent:{id:x}"));
        }
    }

    /// Ask the compositor to draw attention to `w`; needs xdg-activation,
    /// otherwise nothing happens.
    pub fn request_attention(&mut self, w: Window) {
        self.request_activation(w);
    }

    /// Rings the bell of the desktop for `w`. How it sounds or shows is up
    /// to the settings.
    pub fn ring(&self, w: Window) {
        if let (Some(bell), Some(e)) = (&self.g.bell, self.entry(w)) {
            bell.ring(Some(e.surface()));
        }
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Changes the theme of all windows, open and to come. A window that
    /// lets the desktop shine through keeps doing so.
    pub fn set_theme(&mut self, theme: Theme) {
        for e in self.windows.iter_mut().filter_map(|s| s.entry.as_mut()) {
            let mut own = theme.clone();
            let alpha = e.app.theme().palette.window.a;
            own.palette.window = own.palette.window.with_alpha(alpha);
            e.app.set_theme(own);
        }
        self.theme = theme;
    }

    /// Reads `text` aloud if the user wants that.
    pub fn say(&mut self, text: String) {
        if !self.theme.speak || text.is_empty() {
            return;
        }
        if self.voice.is_none() {
            self.voice = voice::Voice::start().ok();
        }
        if let Some(voice) = &self.voice {
            voice.say(text);
        }
    }

    pub fn outputs(&self) -> Vec<OutputInfo> {
        self.g
            .outputs
            .outputs()
            .filter_map(|o| self.g.outputs.info(&o))
            .map(|i| OutputInfo {
                id: i.id,
                name: i.name.clone(),
                description: i.description.clone(),
                size: window::logical_size(&i),
                scale: i.scale_factor,
            })
            .collect()
    }

    /// Call `f` whenever `source` is readable.
    pub fn add_fd<S: AsFd + 'static>(
        &mut self,
        source: S,
        mut f: impl FnMut(&mut Runtime, &mut S) + 'static,
    ) -> Result<SourceId, Error> {
        let fd = source
            .as_fd()
            .try_clone_to_owned()
            .map_err(|e| Error::EventLoop(e.to_string()))?;
        let mut source = source;
        self.handle
            .insert_source(
                Generic::new(fd, Interest::READ, Mode::Level),
                move |_, _, rt| {
                    f(rt, &mut source);
                    Ok(PostAction::Continue)
                },
            )
            .map(SourceId)
            .map_err(|e| Error::EventLoop(e.error.to_string()))
    }

    /// A sender whose values arrive in `f` on the loop.
    pub fn channel<T: Send + 'static>(
        &mut self,
        mut f: impl FnMut(&mut Runtime, T) + 'static,
    ) -> Result<Sender<T>, Error> {
        let (tx, rx) = channel::channel();
        self.handle
            .insert_source(rx, move |event, _, rt| {
                if let channel::Event::Msg(value) = event {
                    f(rt, value);
                }
            })
            .map_err(|e| Error::EventLoop(e.error.to_string()))?;
        Ok(Sender(tx))
    }

    /// Call `f` after `after`, and again as long as it asks for it.
    pub fn add_timer(
        &mut self,
        after: Duration,
        mut f: impl FnMut(&mut Runtime) -> Repeat + 'static,
    ) -> Result<SourceId, Error> {
        self.handle
            .insert_source(Timer::from_duration(after), move |_, _, rt| match f(rt) {
                Repeat::Stop => TimeoutAction::Drop,
                Repeat::After(d) => TimeoutAction::ToDuration(d),
            })
            .map(SourceId)
            .map_err(|e| Error::EventLoop(e.error.to_string()))
    }

    pub fn remove_source(&mut self, id: SourceId) {
        self.handle.remove(id.0);
    }

    /// A handle to run closures on the loop from other threads.
    pub fn poster(&mut self) -> Result<Poster, Error> {
        if let Some(p) = &self.poster {
            return Ok(p.clone());
        }
        let p = Poster(self.channel(|rt, job: Job| job(rt))?);
        self.poster = Some(p.clone());
        Ok(p)
    }

    /// Run `work` on a thread of its own and hand its result to `done` on
    /// the loop.
    pub fn spawn<R: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> R + Send + 'static,
        done: impl FnOnce(&mut Runtime, R) + Send + 'static,
    ) -> Result<(), Error> {
        let poster = self.poster()?;
        std::thread::Builder::new()
            .name("orbit-kit-work".into())
            .spawn(move || {
                let result = work();
                poster.post(move |rt| done(rt, result));
            })
            .map(|_| ())
            .map_err(|e| Error::EventLoop(e.to_string()))
    }

    /// Keep the program running when its last window closes. Services that
    /// only show something now and then (notifications, on-screen display)
    /// need this; they end with [`Runtime::quit`] or with the compositor.
    pub fn stay_without_windows(&mut self) {
        self.stay = true;
    }

    /// End the loop after the current iteration.
    pub fn quit(&mut self) {
        self.quit = true;
        self.signal.wakeup();
    }

    /// End the session lock and close the lock screens.
    pub fn unlock(&mut self) {
        if let Some(lock) = self.lock.take() {
            lock.unlock();
        }
        for w in self.windows() {
            if self.entry(w).is_some_and(|e| e.is_lock()) {
                self.remove_window(w);
            }
        }
    }

    /// Feed an event to a window as if it came from the seat; for tests
    /// and demos on compositors without input injection.
    pub fn inject(&mut self, w: Window, event: Event) {
        let now = Instant::now();
        if let Some(e) = self.entry_mut(w) {
            e.app.handle(event, now);
        }
    }

    pub fn stats(&self, w: Window) -> Option<WindowStats> {
        self.entry(w).map(|e| e.stats)
    }

    /// When [`run`] started, for start-up measurements.
    pub fn started(&self) -> Instant {
        self.started
    }

    /// How long the loop may sleep: until the earliest deadline of a
    /// window, or forever.
    fn timeout(&self, now: Instant) -> Option<Duration> {
        let mut next: Option<Instant> = None;
        let mut earliest = |t: Option<Instant>| {
            if let Some(t) = t {
                next = Some(next.map_or(t, |n| n.min(t)));
            }
        };
        for e in self.windows.iter().filter_map(|s| s.entry.as_ref()) {
            earliest(e.app.next_deadline());
            earliest(e.blink_deadline);
        }
        // Held keys wait for a paste; once its read takes too long they
        // go out anyway, so the loop has to wake up for that.
        if !self.held.is_empty() {
            earliest(self.data.hold_deadline());
        }
        if self.animation_tick {
            earliest(Some(now + ANIMATION_FALLBACK));
        }
        next.map(|t| t.saturating_duration_since(now))
    }
}
