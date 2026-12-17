// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! UI independent access to the system services of the PinkStarOS desktop.
//!
//! [`System::start`] spawns one background thread that runs every D-Bus
//! connection, socket and timer of this crate on a single-threaded async
//! runtime (the one zbus brings along). The client gets an [`EventReceiver`]:
//! a queue of [`Event`]s with a wakeup file descriptor, ready to be watched
//! by calloop or any other poll loop. Each module keeps a snapshot of its
//! state that can also be read synchronously at any time, and actions return
//! at once with an [`ActionId`] whose outcome arrives as
//! [`Event::ActionFinished`]. Nothing here polls: all updates are driven by
//! D-Bus signals, inotify, kernel uevents or the PulseAudio subscription, so
//! an idle desktop costs no CPU.

pub mod audio;
pub mod backlight;
pub mod bluetooth;
pub mod certificate;
mod dbus;
mod error;
mod event;
pub mod messages;
pub mod network;
pub mod notifications;
pub mod power;
mod runtime;
pub mod sensor;
pub mod time;
pub mod tone;
pub mod tray;

use std::{
    io,
    path::PathBuf,
    sync::{mpsc, Arc},
    thread,
};

pub use error::{Error, Result};
pub use event::EventReceiver;

use runtime::Ctx;

/// Whether the service behind a module can be used right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Availability {
    /// The service is missing, stopped, or the hardware is absent.
    #[default]
    Unavailable,
    /// The service answers; the snapshot reflects its state.
    Available,
}

impl Availability {
    /// True for [`Availability::Available`].
    pub fn is_available(self) -> bool {
        self == Self::Available
    }
}

/// Identifies an action started through one of the module handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ActionId(pub u64);

/// Everything the background thread reports to the client.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Battery, profiles, session and logind state.
    Power(power::PowerEvent),
    /// New snapshot of the display backlights.
    Backlight(backlight::BacklightState),
    /// State of the network or a secret request.
    Network(network::NetworkEvent),
    /// BlueZ state or a pairing request.
    Bluetooth(bluetooth::BluetoothEvent),
    /// New snapshot of the sound server.
    Audio(audio::AudioState),
    /// New snapshot of time and locale settings.
    Time(time::TimeState),
    /// Notification server model changes.
    Notifications(notifications::NotificationEvent),
    /// New snapshot of the system tray.
    Tray(tray::TrayState),
    /// An action finished.
    ActionFinished {
        /// The id returned when the action was started.
        id: ActionId,
        /// Its outcome.
        result: Result<()>,
    },
}

impl Event {
    /// Events with the same key replace each other while queued; only whole
    /// snapshots have one.
    fn coalesce_key(&self) -> Option<u8> {
        match self {
            Self::Power(power::PowerEvent::Changed(_)) => Some(1),
            Self::Backlight(_) => Some(2),
            Self::Network(network::NetworkEvent::Changed(_)) => Some(3),
            Self::Bluetooth(bluetooth::BluetoothEvent::Changed(_)) => Some(4),
            Self::Audio(_) => Some(5),
            Self::Time(_) => Some(6),
            Self::Notifications(notifications::NotificationEvent::Changed(_)) => Some(7),
            Self::Tray(_) => Some(8),
            _ => None,
        }
    }
}

/// Which message bus a connection goes to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bus {
    /// The system bus.
    System,
    /// The session bus of the user.
    Session,
    /// A bus at an explicit address, used for tests with a private bus.
    Address(String),
    /// No bus: every module on it reports `Unavailable`.
    None,
}

/// What [`System::start`] sets up.
#[derive(Clone, Debug)]
pub struct Config {
    /// Bus for UPower, logind, NetworkManager, BlueZ, timedated, localed.
    pub system_bus: Bus,
    /// Bus for notifications and the tray.
    pub session_bus: Bus,
    /// Watch UPower, power profiles and logind.
    pub power: bool,
    /// Watch the backlight devices.
    pub backlight: bool,
    /// Directory holding the backlight devices (`/sys/class/backlight`).
    pub backlight_dir: PathBuf,
    /// Watch the kernel uevent socket for backlight hotkey changes and
    /// hotplug. Off for tests that use a fake sysfs directory.
    pub backlight_uevents: bool,
    /// Watch NetworkManager and the other network services.
    pub network: bool,
    /// Where the kernel shows network devices (`/sys`).
    pub network_sysfs: PathBuf,
    /// Watch BlueZ.
    pub bluetooth: bool,
    /// Watch the sound server; `None` turns audio off.
    pub audio: Option<audio::AudioConfig>,
    /// Watch timedated and localed.
    pub time: bool,
    /// Run the notification server; `None` leaves the name to others.
    pub notifications: Option<notifications::ServerConfig>,
    /// System tray role; `None` turns the tray off.
    pub tray: Option<tray::TrayMode>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            system_bus: Bus::System,
            session_bus: Bus::Session,
            power: true,
            backlight: true,
            backlight_dir: PathBuf::from(backlight::SYSFS_DIR),
            backlight_uevents: true,
            network: true,
            network_sysfs: PathBuf::from("/sys"),
            bluetooth: true,
            audio: Some(audio::AudioConfig::from_env()),
            time: true,
            notifications: Some(notifications::ServerConfig::default()),
            tray: Some(tray::TrayMode::WatcherAndHost),
        }
    }
}

/// Handle to the running background thread and all module handles.
///
/// Dropping it stops every task and joins the thread.
pub struct System {
    ctx: Ctx,
    power: power::Power,
    backlight: backlight::Backlight,
    network: network::Network,
    bluetooth: bluetooth::Bluetooth,
    audio: audio::Audio,
    time: time::Time,
    notifications: notifications::Notifications,
    tray: tray::Tray,
    messages: messages::Messages,
    stop: Arc<zruntime::Event>,
    thread: Option<thread::JoinHandle<()>>,
}

impl System {
    /// Starts the background thread and all modules enabled in `config`.
    ///
    /// Missing services are not an error: their modules start out
    /// `Unavailable` and come alive when the service appears.
    pub fn start(config: Config) -> io::Result<(Self, EventReceiver)> {
        let (sender, receiver) = event::channel()?;
        let stop = Arc::new(zruntime::Event::new());
        let (tx, rx) = mpsc::channel();
        let thread_stop = stop.clone();
        let buses = (config.system_bus.clone(), config.session_bus.clone());
        let thread = thread::Builder::new()
            .name("orbit-system".into())
            .spawn(move || {
                zruntime::block_on(async move {
                    let listener = thread_stop.listen();
                    let rt = match zruntime::SharedRuntime::current() {
                        Ok(rt) => rt,
                        Err(e) => {
                            let _ = tx.send(Err(e));
                            return;
                        }
                    };
                    let system = dbus::connect(&buses.0).await;
                    let session = dbus::connect(&buses.1).await;
                    if tx.send(Ok((rt, system, session))).is_err() {
                        return;
                    }
                    listener.await;
                });
            })?;
        let (rt, system, session) = rx
            .recv()
            .map_err(|_| io::Error::other("background thread ended early"))??;
        let ctx = Ctx::new(rt, sender, system, session);

        let power = power::Power::start(&ctx, config.power);
        let backlight = backlight::Backlight::start(
            &ctx,
            config.backlight.then_some(backlight::Setup {
                dir: config.backlight_dir.clone(),
                uevents: config.backlight_uevents,
            }),
        );
        let network = network::Network::start(&ctx, config.network, &config.network_sysfs);
        let bluetooth = bluetooth::Bluetooth::start(&ctx, config.bluetooth);
        let audio = audio::Audio::start(&ctx, config.audio.clone());
        let time = time::Time::start(&ctx, config.time);
        let notifications = notifications::Notifications::start(&ctx, config.notifications.clone());
        let tray = tray::Tray::start(&ctx, config.tray);
        let messages = messages::Messages::new(&ctx);

        Ok((
            Self {
                ctx,
                power,
                backlight,
                network,
                bluetooth,
                audio,
                time,
                notifications,
                tray,
                messages,
                stop,
                thread: Some(thread),
            },
            receiver,
        ))
    }

    /// Battery, power profiles, logind.
    pub fn power(&self) -> &power::Power {
        &self.power
    }

    /// Display brightness.
    pub fn backlight(&self) -> &backlight::Backlight {
        &self.backlight
    }

    /// NetworkManager.
    pub fn network(&self) -> &network::Network {
        &self.network
    }

    /// BlueZ.
    pub fn bluetooth(&self) -> &bluetooth::Bluetooth {
        &self.bluetooth
    }

    /// Sound server.
    pub fn audio(&self) -> &audio::Audio {
        &self.audio
    }

    /// Time zone, clock, locale and keyboard.
    pub fn time(&self) -> &time::Time {
        &self.time
    }

    /// Notification server model.
    pub fn notifications(&self) -> &notifications::Notifications {
        &self.notifications
    }

    /// Messages the desktop itself sends.
    pub fn messages(&self) -> &messages::Messages {
        &self.messages
    }

    /// System tray.
    pub fn tray(&self) -> &tray::Tray {
        &self.tray
    }
}

impl Drop for System {
    fn drop(&mut self) {
        self.ctx.shutdown();
        self.stop.notify(usize::MAX);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
