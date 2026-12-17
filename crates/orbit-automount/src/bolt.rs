// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Thunderbolt and USB4 devices, which reach the memory of the machine and
//! therefore need a permission. The service `bolt` keeps it.

use std::collections::HashMap;
use std::path::Path;

use zbus::export::futures_core::Stream;
use zbus::proxy::MethodFlags;
use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath, OwnedVariant, Variant};

const NAME: &str = "org.freedesktop.bolt";
const PATH: &str = "/org/freedesktop/bolt";
const MANAGER: &str = "org.freedesktop.bolt1.Manager";
const DEVICE: &str = "org.freedesktop.bolt1.Device";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const CONTROLLERS: &str = "/sys/bus/thunderbolt/devices";

type Props = HashMap<String, OwnedVariant>;

/// What the firmware asks before a device gets through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Level {
    /// Nothing: whatever is plugged in is connected.
    Open,
    /// Somebody has to allow it.
    User,
    /// The same, and known devices prove themselves with a key.
    Secure,
    /// Screens only.
    DisplayOnly,
    /// Screens and USB, no PCI Express.
    UsbOnly,
    #[default]
    Unknown,
}

impl Level {
    fn read(word: &str) -> Self {
        match word {
            "none" => Level::Open,
            "user" => Level::User,
            "secure" => Level::Secure,
            "dponly" => Level::DisplayOnly,
            "usbonly" | "nopcie" => Level::UsbOnly,
            _ => Level::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Device {
    pub uid: String,
    pub name: String,
    pub vendor: String,
    pub connected: bool,
    /// Its data gets through right now.
    pub allowed: bool,
    /// Allowed again whenever it is plugged in.
    pub kept: bool,
    /// Plugged in, and nothing is under way with it.
    pub idle: bool,
}

impl Device {
    /// Plugged in and waiting for somebody to decide.
    pub fn waits(&self) -> bool {
        self.idle && !self.kept
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Thunderbolt {
    /// Something of it is in this machine. Some controllers only show up
    /// while a device is plugged in.
    pub present: bool,
    /// `bolt` answers.
    pub service: bool,
    pub level: Level,
    /// The machine keeps devices away from memory that is not theirs.
    pub guarded: bool,
    pub devices: Vec<Device>,
}

/// Whether every controller below `dir` is held back by the IOMMU, and
/// whether there is one.
fn controllers(dir: &Path) -> (bool, bool) {
    let mut domains = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("domain"))
        .peekable();
    let present = domains.peek().is_some();
    let guarded = domains.all(|d| {
        std::fs::read_to_string(d.path().join("iommu_dma_protection"))
            .is_ok_and(|text| text.trim() == "1")
    });
    (present, present && guarded)
}

fn word(props: &Props, key: &str) -> String {
    match props.get(key).map(|v| &**v) {
        Some(Variant::Str(s)) => s.to_string(),
        _ => String::new(),
    }
}

/// A device as the service describes it; `None` for the machine itself.
fn device(props: &Props) -> Option<Device> {
    if word(props, "Type") == "host" {
        return None;
    }
    let status = word(props, "Status");
    let label = word(props, "Label");
    let name = word(props, "Name");
    Some(Device {
        uid: word(props, "Uid"),
        name: if name.is_empty() { label } else { name },
        vendor: word(props, "Vendor"),
        connected: !matches!(status.as_str(), "" | "unknown" | "disconnected"),
        allowed: status == "authorized",
        idle: status == "connected",
        kept: matches!(props.get("Stored").map(|v| &**v), Some(Variant::Bool(true))),
    })
}

async fn call<B, R>(
    conn: &Connection,
    path: &str,
    interface: &str,
    method: &str,
    flags: MethodFlags,
    body: &B,
) -> zbus::Result<R>
where
    B: serde::Serialize + zbus::wire::DynamicType,
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    zbus::Proxy::new(conn, NAME, path, interface)
        .await?
        .call_with_flags(method, flags, body)
        .await?
        .ok_or(zbus::Error::InvalidReply)
}

/// What is there now. Does not start the service: the system does where
/// there is a controller.
pub fn load() -> Thunderbolt {
    let (present, guarded) = controllers(Path::new(CONTROLLERS));
    let mut out = Thunderbolt {
        present,
        guarded,
        ..Thunderbolt::default()
    };
    let asked: zbus::Result<()> = zbus::block_on(async {
        let conn = Connection::system().await?;
        let quiet = MethodFlags::NO_AUTO_START;
        let manager: Props = call(&conn, PATH, PROPERTIES, "GetAll", quiet, &(MANAGER,)).await?;
        out.service = true;
        out.level = Level::read(&word(&manager, "SecurityLevel"));
        let paths: Vec<OwnedObjectPath> =
            call(&conn, PATH, MANAGER, "ListDevices", quiet, &()).await?;
        for path in paths {
            // One that was just unplugged is gone by now.
            let props: zbus::Result<Props> = call(
                &conn,
                path.as_str(),
                PROPERTIES,
                "GetAll",
                quiet,
                &(DEVICE,),
            )
            .await;
            out.devices.extend(props.ok().as_ref().and_then(device));
        }
        Ok(())
    });
    if let Err(e) = asked {
        tracing::info!("bolt: {e}");
    }
    out.devices
        .sort_by_key(|d| (!d.connected, d.name.to_lowercase()));
    out
}

/// Lets a device through, with `keep` also whenever it comes back. Blocks
/// while the password is asked for.
pub fn allow(uid: &str, keep: bool) -> zbus::Result<()> {
    let ask = MethodFlags::ALLOW_INTERACTIVE_AUTH;
    zbus::block_on(async {
        let conn = Connection::system().await?;
        if keep {
            let body = (uid, "auto", "");
            let _: OwnedObjectPath = call(&conn, PATH, MANAGER, "EnrollDevice", ask, &body).await?;
            return Ok(());
        }
        let path: OwnedObjectPath = call(&conn, PATH, MANAGER, "DeviceByUid", ask, &(uid,)).await?;
        call(&conn, path.as_str(), DEVICE, "Authorize", ask, &("",)).await
    })
}

/// The next time it is plugged in it has to be allowed again.
pub fn forget(uid: &str) -> zbus::Result<()> {
    zbus::block_on(async {
        let conn = Connection::system().await?;
        let ask = MethodFlags::ALLOW_INTERACTIVE_AUTH;
        call(&conn, PATH, MANAGER, "ForgetDevice", ask, &(uid,)).await
    })
}

/// Whether the user closed the question for the password or has no right.
pub fn refused(e: &zbus::Error) -> bool {
    use zbus::fdo::Error as E;
    match e {
        zbus::Error::FDO(e) => matches!(
            **e,
            E::AccessDenied(_) | E::AuthFailed(_) | E::InteractiveAuthorizationRequired(_)
        ),
        zbus::Error::MethodError(name, _, _) => name.as_str().contains("NotAuthorized"),
        _ => false,
    }
}

/// Calls `changed` whenever a device comes, goes or is allowed, on a thread
/// of its own, until it returns false.
pub fn watch(changed: impl Fn() -> bool + Send + 'static) -> zbus::Result<()> {
    let mut stream = zbus::block_on(async {
        let conn = Connection::system().await?;
        let rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(NAME)
            .path_namespace(PATH)
            .build()?;
        MessageStream::for_match_rule(rule, &conn, None).await
    })?;
    std::thread::Builder::new()
        .name("thunderbolt".into())
        .spawn(move || loop {
            let next = zbus::block_on(std::future::poll_fn(|cx| {
                std::pin::Pin::new(&mut stream).poll_next(cx)
            }));
            if !matches!(next, Some(Ok(_))) || !changed() {
                return;
            }
        })
        .map(|_| ())
        .map_err(zbus::Error::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(list: &[(&str, &str)], stored: bool) -> Props {
        let mut out: Props = list
            .iter()
            .filter_map(|(k, v)| Some(((*k).to_owned(), Variant::from(*v).try_to_owned().ok()?)))
            .collect();
        out.insert("Stored".into(), OwnedVariant::from(stored));
        out
    }

    #[test]
    fn devices_are_read() {
        let host = props(&[("Type", "host"), ("Status", "authorized")], true);
        assert_eq!(device(&host), None);
        let mut dock = vec![
            ("Type", "peripheral"),
            ("Uid", "u1"),
            ("Name", "Dock"),
            ("Label", "Lenovo Dock"),
            ("Vendor", "Lenovo"),
            ("Status", "connected"),
        ];
        let new = device(&props(&dock, false)).unwrap_or_default();
        assert_eq!((new.name.as_str(), new.uid.as_str()), ("Dock", "u1"));
        assert!(new.waits());
        for (status, stored, connected, allowed) in [
            ("authorized", true, true, true),
            ("authorized", false, true, true),
            ("disconnected", true, false, false),
            ("auth-error", true, true, false),
        ] {
            dock[5].1 = status;
            let d = device(&props(&dock, stored)).unwrap_or_default();
            assert_eq!(
                (d.connected, d.allowed, d.waits()),
                (connected, allowed, false),
                "{status}"
            );
        }
        dock[2].1 = "";
        assert_eq!(
            device(&props(&dock, false)).unwrap_or_default().name,
            "Lenovo Dock"
        );
    }

    #[test]
    fn one_open_controller_leaves_the_machine_open() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let put = |name: &str, text: &str| {
            let dir = tmp.path().join(name);
            std::fs::create_dir_all(&dir).unwrap_or_default();
            std::fs::write(dir.join("iommu_dma_protection"), text).unwrap_or_default();
        };
        assert_eq!(controllers(tmp.path()), (false, false));
        assert_eq!(controllers(&tmp.path().join("missing")), (false, false));
        put("0-0", "0\n");
        put("domain0", "1\n");
        assert_eq!(controllers(tmp.path()), (true, true));
        put("domain1", "0\n");
        assert_eq!(controllers(tmp.path()), (true, false));
    }

    #[test]
    fn unknown_levels_promise_nothing() {
        assert_eq!(Level::read("user"), Level::User);
        assert_eq!(Level::read("none"), Level::Open);
        assert_eq!(Level::read("usbonly"), Level::UsbOnly);
        assert_eq!(Level::read(""), Level::Unknown);
        assert_eq!(Level::read("something new"), Level::Unknown);
    }
}
