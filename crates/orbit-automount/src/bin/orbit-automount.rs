// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `orbit-automount`: a part of the session. Plugged in means usable:
//! drives are mounted at once, a notification opens or ejects them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use orbit_automount::bolt;
use orbit_automount::links::link_to;
use orbit_automount::phones::{self, PhoneEvent, Phones};
use orbit_automount::plug::{wish, Plugged};
use orbit_files::drives::{format_size, is_read_only, Drives, DrivesError, Medium, Volume};
use orbit_i18n::tr;
use orbit_notes::{Note, Notifier};
use orbit_settings::{language, DesktopSettings, PlugAction, Store};
use orbit_xdg::{launch_entry, AppIndex, BaseDirs, LaunchOptions, MimeApps, MimeDb};
use tracing_subscriber::EnvFilter;

/// One change brings several signals; look once they are through.
const SETTLE: Duration = Duration::from_millis(150);
/// The links in `/` are made by another program right after mounting.
const LINK_WAIT: Duration = Duration::from_millis(600);
/// The service may still let a Thunderbolt device through by itself.
const BOLT_WAIT: Duration = Duration::from_secs(1);
/// Ejecting that takes longer is still writing, and the user must know.
const EJECT_QUIET: Duration = Duration::from_millis(700);

enum Message {
    Drives,
    Action(u32, String),
    Phone(PhoneEvent),
    /// Something about Thunderbolt changed.
    Bolt,
    /// And it had time to settle.
    BoltSettled,
}

struct Automount {
    drives: Drives,
    /// `None` without a session bus; drives are mounted all the same.
    notifier: Option<Notifier>,
    store: Store,
    base: BaseDirs,
    plugged: Plugged,
    /// The drives of the login were looked at.
    looked: bool,
    /// What the notifications on screen are about.
    notes: HashMap<u32, (Volume, PathBuf)>,
    phones: Phones,
    /// Thunderbolt devices somebody was asked about, by notification.
    bolts: HashMap<u32, bolt::Device>,
    bolt_pending: bool,
    tell: Sender<Message>,
}

impl Automount {
    fn show(&self, note: &Note<'_>) -> u32 {
        self.notifier.as_ref().map_or(0, |n| n.show(note))
    }

    fn look(&mut self) -> Result<(), DrivesError> {
        let volumes = self.drives.volumes()?;
        // What is gone can neither be opened nor ejected.
        let notifier = self.notifier.as_ref();
        self.notes.retain(|id, (v, _)| {
            let there = volumes.iter().any(|n| n.object_path == v.object_path);
            if let (false, Some(n)) = (there, notifier) {
                n.close(*id);
            }
            there
        });
        let arrived: Vec<Volume> = self
            .plugged
            .arrived(&volumes)
            .into_iter()
            .cloned()
            .collect();
        let at_login = !std::mem::replace(&mut self.looked, true);
        let settings = self.store.load::<DesktopSettings>().value.drives;
        // A drive with several partitions opens one window, not many.
        let mut opened = HashSet::new();
        for v in arrived {
            let drive = v.drive.clone().unwrap_or_else(|| v.object_path.clone());
            match wish(&settings, v.medium, at_login) {
                PlugAction::Ignore => {}
                PlugAction::Ask => {
                    self.mount(v, false);
                }
                PlugAction::Open => {
                    let first = !opened.contains(&drive);
                    if self.mount(v, first) && first {
                        opened.insert(drive);
                    }
                }
            }
        }
        Ok(())
    }

    /// Mounts a volume and shows its files, or a notification that offers
    /// to. Returns whether it is mounted.
    fn mount(&mut self, v: Volume, open: bool) -> bool {
        language::apply(&self.store);
        let at = match self.drives.mount(&v) {
            Ok(at) => at,
            Err(e) => {
                tracing::warn!(error = %e, device = %v.device.display(), "not mounted");
                self.show(&Note {
                    icon: "dialog-warning",
                    title: &tr!("„{name}“ lässt sich nicht öffnen", name = v.name),
                    body: &reason(&v, &e),
                    actions: &[],
                });
                return false;
            }
        };
        if open {
            self.open(&at);
            return true;
        }
        let deadline = std::time::Instant::now() + LINK_WAIT;
        let mut link = link_to(Path::new("/"), &at);
        while link.is_none() && v.usb && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            link = link_to(Path::new("/"), &at);
        }
        let shown = link.unwrap_or_else(|| at.clone());
        let size = format_size(v.size);
        let body = if is_read_only(&at) {
            tr!(
                "{größe}, nur lesbar, liegt unter {pfad}",
                größe = size,
                pfad = shown.display()
            )
        } else {
            tr!(
                "{größe}, liegt unter {pfad}",
                größe = size,
                pfad = shown.display()
            )
        };
        let id = self.show(&Note {
            icon: &v.icon_name,
            title: &tr!("„{name}“ ist bereit", name = v.name),
            body: &body,
            actions: &[
                ("default", tr("Öffnen")),
                ("open", tr("Öffnen")),
                ("eject", tr("Auswerfen")),
            ],
        });
        self.notes.insert(id, (v, at));
        true
    }

    fn phone(&mut self, event: PhoneEvent) {
        match event {
            PhoneEvent::Look => {
                let settings = self.store.load::<DesktopSettings>().value.drives;
                if wish(&settings, Medium::Phone, false) != PlugAction::Ignore {
                    let tell = self.tell.clone();
                    self.phones.look(move |e| {
                        let _ = tell.send(Message::Phone(e));
                    });
                }
            }
            PhoneEvent::Ready { folder, at_login } => {
                let settings = self.store.load::<DesktopSettings>().value.drives;
                if wish(&settings, Medium::Phone, at_login) == PlugAction::Open {
                    self.open(&folder);
                    return;
                }
                language::apply(&self.store);
                let Some(v) = orbit_files::phones::list()
                    .into_iter()
                    .find(|v| v.mount_points.contains(&folder))
                else {
                    return;
                };
                let id = self.show(&Note {
                    icon: "phone",
                    title: &tr!("„{name}“ ist verbunden", name = v.name),
                    body: tr("Sind keine Dateien zu sehen: das Handy entsperren und dort bei USB „Dateien übertragen“ wählen."),
                    actions: &[
                        ("default", tr("Öffnen")),
                        ("open", tr("Öffnen")),
                        ("eject", tr("Auswerfen")),
                    ],
                });
                self.notes.insert(id, (v, folder));
            }
        }
    }

    fn bolt_changed(&mut self) {
        if std::mem::replace(&mut self.bolt_pending, true) {
            return;
        }
        let tell = self.tell.clone();
        let spawned = std::thread::Builder::new()
            .name("automount-bolt".into())
            .spawn(move || {
                std::thread::sleep(BOLT_WAIT);
                let _ = tell.send(Message::BoltSettled);
            });
        if let Err(e) = spawned {
            self.bolt_pending = false;
            tracing::warn!("Thunderbolt is not followed: {e}");
        }
    }

    /// Asks about devices that wait for a permission. Without one a dock
    /// just stays dead, and nobody knows why.
    fn look_at_bolt(&mut self) {
        self.bolt_pending = false;
        let Some(notifier) = &self.notifier else {
            return;
        };
        let now = bolt::load();
        self.bolts.retain(|id, d| {
            let there = now.devices.iter().any(|n| n.uid == d.uid && n.waits());
            if !there {
                notifier.close(*id);
            }
            there
        });
        for d in now.devices.iter().filter(|d| d.waits()) {
            if self.bolts.values().any(|known| known.uid == d.uid) {
                continue;
            }
            language::apply(&self.store);
            let body = if now.guarded {
                tr("Das Gerät ist an Thunderbolt angesteckt und noch nicht verbunden.")
            } else {
                tr("Ein Gerät an Thunderbolt kann den ganzen Arbeitsspeicher lesen. Nur erlauben, wenn es deines ist.")
            };
            let id = notifier.ask(&Note {
                icon: "security-medium",
                title: &tr!("„{name}“ verbinden?", name = d.name),
                body,
                actions: &[
                    ("always", tr("Immer erlauben")),
                    ("once", tr("Nur dieses Mal")),
                ],
            });
            self.bolts.insert(id, d.clone());
        }
    }

    /// Allows a device. The question for the password takes as long as it
    /// takes, so on a thread of its own.
    fn allow_bolt(&self, d: bolt::Device, keep: bool) {
        let Some(notifier) = self.notifier.clone() else {
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("automount-allow".into())
            .spawn(move || {
                let Err(e) = bolt::allow(&d.uid, keep) else {
                    return;
                };
                tracing::warn!("bolt: {e}");
                notifier.show(&Note {
                    icon: "dialog-warning",
                    title: &tr!("„{name}“ ist nicht verbunden", name = d.name),
                    body: tr(
                        "Erlauben lässt es sich auch in den Einstellungen unter Gerätesicherheit.",
                    ),
                    actions: &[],
                });
            });
        if let Err(e) = spawned {
            tracing::warn!("the device is not allowed: {e}");
        }
    }

    fn action(&mut self, id: u32, key: &str) {
        if let Some(d) = self.bolts.get(&id).cloned() {
            match key {
                "always" => self.allow_bolt(d, true),
                "once" => self.allow_bolt(d, false),
                _ => {}
            }
            return;
        }
        let Some((v, at)) = self.notes.get(&id).cloned() else {
            return;
        };
        language::apply(&self.store);
        if key != "eject" {
            self.open(&at);
            return;
        }
        self.notes.remove(&id);
        let (icon, title, body) = match self.eject(&v) {
            Ok(()) => (
                "media-eject",
                tr!("„{name}“ kann abgezogen werden", name = v.name),
                String::new(),
            ),
            Err(DrivesError::Busy(_)) => (
                "dialog-warning",
                tr!("„{name}“ wird noch benutzt", name = v.name),
                tr("Erst die Programme schließen, die darauf zugreifen.").to_owned(),
            ),
            Err(e) => (
                "dialog-warning",
                tr!("„{name}“ lässt sich nicht auswerfen", name = v.name),
                e.to_string(),
            ),
        };
        self.show(&Note {
            icon,
            title: &title,
            body: &body,
            actions: &[],
        });
    }

    /// Ejects and says so while data is still being written.
    fn eject(&self, v: &Volume) -> Result<(), DrivesError> {
        let (tx, rx) = mpsc::channel();
        let (drives, volume) = (self.drives.clone(), v.clone());
        std::thread::Builder::new()
            .name("automount-eject".into())
            .spawn(move || {
                let _ = tx.send(drives.eject(&volume));
            })
            .map_err(|e| DrivesError::Failed(e.to_string()))?;
        let ended = |_| DrivesError::Failed("ejecting ended without a result".into());
        match rx.recv_timeout(EJECT_QUIET) {
            Err(RecvTimeoutError::Timeout) => {}
            done => return done.map_err(|_| ended(mpsc::RecvError))?,
        }
        let id = self.show(&Note {
            icon: "dialog-warning",
            title: &tr!("„{name}“ noch nicht abziehen", name = v.name),
            body: tr("Es werden noch Daten geschrieben."),
            actions: &[],
        });
        let done = rx.recv().map_err(ended)?;
        if let Some(n) = &self.notifier {
            n.close(id);
        }
        done
    }

    /// In the file manager the user chose.
    fn open(&self, folder: &Path) {
        let env = language::environment(&self.store);
        let apps = AppIndex::load(&self.base, &env);
        let choice = self
            .store
            .load::<DesktopSettings>()
            .value
            .default_apps
            .file_manager;
        let entry = apps.get(&choice).or_else(|| {
            MimeApps::load(&self.base, &env).default_app(
                "inode/directory",
                &MimeDb::load(&self.base),
                &apps,
            )
        });
        let Some(entry) = entry else {
            tracing::warn!("no file manager");
            return;
        };
        let Some(target) = orbit_xdg::uri::path_to_uri(folder) else {
            return;
        };
        if let Err(e) = launch_entry(entry, None, &[target], &LaunchOptions::default(), &env) {
            tracing::warn!(error = %e, "file manager not started");
        }
    }
}

/// Why a drive does not open, in words that help.
fn reason(v: &Volume, e: &DrivesError) -> String {
    match e {
        DrivesError::NotAuthorized(_) => tr("Dafür fehlt die Berechtigung.").to_owned(),
        _ if !v.fs_type.is_empty() => tr!(
            "Das Dateisystem {typ} wird nicht unterstützt oder ist beschädigt.",
            typ = v.fs_type
        ),
        e => e.to_string(),
    }
}

fn run() -> Result<(), String> {
    let base = BaseDirs::from_process();
    let store = Store::from_base(&base);
    language::apply(&store);
    let drives = Drives::connect().map_err(|e| e.to_string())?;
    let (tx, rx) = mpsc::channel();
    let actions = tx.clone();
    let notifier = Notifier::connect()
        .and_then(|n| {
            n.on_action(move |id, key| actions.send(Message::Action(id, key)).is_ok())?;
            Ok(n)
        })
        .inspect_err(|e| tracing::warn!(error = %e, "no notifications"))
        .ok();
    let usb = tx.clone();
    let look = move || usb.send(Message::Phone(PhoneEvent::Look)).is_ok();
    // Phones that are there already.
    look();
    if let Err(e) = phones::watch(look) {
        tracing::warn!("phones are found at login only: {e}");
    }
    let bolts = tx.clone();
    if let Err(e) = bolt::watch(move || bolts.send(Message::Bolt).is_ok()) {
        tracing::info!("Thunderbolt is not watched: {e}");
    }
    let tell = tx.clone();
    let events = drives.watch().map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("automount-drives".into())
        .spawn(
            move || {
                while events.recv().is_ok() && tx.send(Message::Drives).is_ok() {}
            },
        )
        .map_err(|e| e.to_string())?;
    let mut me = Automount {
        drives,
        notifier,
        store,
        base,
        plugged: Plugged::default(),
        looked: false,
        notes: HashMap::new(),
        phones: Phones::default(),
        bolts: HashMap::new(),
        bolt_pending: false,
        tell,
    };
    // One that was there before the session.
    me.bolt_changed();
    me.look().map_err(|e| e.to_string())?;
    follow(&mut me, &rx)
}

fn follow(me: &mut Automount, rx: &Receiver<Message>) -> Result<(), String> {
    let mut changed = false;
    loop {
        let message = if changed {
            rx.recv_timeout(SETTLE)
        } else {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match message {
            Ok(Message::Drives) => changed = true,
            Ok(Message::Action(id, key)) => me.action(id, &key),
            Ok(Message::Phone(event)) => me.phone(event),
            Ok(Message::Bolt) => me.bolt_changed(),
            Ok(Message::BoltSettled) => me.look_at_bolt(),
            Err(RecvTimeoutError::Timeout) => {
                changed = false;
                me.look().map_err(|e| e.to_string())?;
            }
            Err(RecvTimeoutError::Disconnected) => return Err("no more events".into()),
        }
    }
}

fn main() -> ExitCode {
    orbit_cli::standard!();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("ORBIT_LOG").unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();
    orbit_i18n::add_catalog(orbit_automount::CATALOG_EN);
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = %e, "ended");
            ExitCode::FAILURE
        }
    }
}
