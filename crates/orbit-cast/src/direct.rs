// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Miracast without a common network: Wi-Fi Direct. The display opens a
//! small network of its own with us (or we with it), and then connects like
//! any other, see [`crate::wfd`]. NetworkManager drives the radio and hands
//! out the addresses; without it there is no Wi-Fi Direct here.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use zbus::{Connection, ObjectPath, OwnedObjectPath, OwnedVariant, Proxy, Variant};

use crate::control::Error;

const SERVICE: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const RADIO: &str = "org.freedesktop.NetworkManager.Device.WifiP2P";
const PEER: &str = "org.freedesktop.NetworkManager.WifiP2PPeer";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const IP4: &str = "org.freedesktop.NetworkManager.IP4Config";

/// `NM_DEVICE_TYPE_WIFI_P2P`.
const DIRECT: u32 = 30;
/// `NM_ACTIVE_CONNECTION_STATE_…`
const ACTIVATED: u32 = 2;
const DEACTIVATED: u32 = 4;
/// "Push the button": the display asks whether it may.
const PUSH_BUTTON: u32 = 4;

/// A display may be far away in its own menus, and ask somebody first.
const CONNECT: Duration = Duration::from_secs(60);
const SEARCH: Duration = Duration::from_secs(25);
/// For the display to come to us once the network stands.
const KNOCK: Duration = Duration::from_secs(40);
const TICK: Duration = Duration::from_millis(100);
const PAUSE: Duration = Duration::from_millis(400);

/// A display that shows itself on the air.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Address of its radio, which names it.
    pub address: String,
    pub name: String,
    pub model: String,
}

/// What we say about ourselves: a source, free, talking on the usual port,
/// with up to 200 Mbit/s.
fn about_us() -> Vec<u8> {
    let port = crate::wfd::PORT.to_be_bytes();
    vec![0, 0, 6, 0, 0x90, port[0], port[1], 0, 200]
}

/// Whether the description a device sends along is that of a display that
/// is free. It comes as parts of kind, length and content.
fn shows_pictures(mut parts: &[u8]) -> bool {
    while let [kind, high, low, rest @ ..] = parts {
        let length = usize::from(u16::from_be_bytes([*high, *low]));
        let (Some(part), Some(next)) = (rest.get(..length), rest.get(length..)) else {
            return false;
        };
        if let (0, [a, b, ..]) = (*kind, part) {
            let bits = u16::from_be_bytes([*a, *b]);
            // 0 is a source, like we are.
            return bits & 0b11 != 0;
        }
        parts = next;
    }
    false
}

/// The way to NetworkManager.
pub struct Radio {
    bus: Connection,
    device: OwnedObjectPath,
}

fn failed(e: impl std::fmt::Display) -> Error {
    Error::Unreachable(e.to_string())
}

impl Radio {
    /// `None` where Wi-Fi Direct is not possible: no NetworkManager, no
    /// radio, or one that cannot.
    pub fn open() -> Option<Self> {
        let bus = zbus::block_on(Connection::system()).ok()?;
        Self::on(bus)
    }

    /// On the bus at `address`, for tests.
    pub fn open_at(address: &str) -> Option<Self> {
        let builder = zbus::connection::Builder::address(address);
        Self::on(zbus::block_on(builder.build()).ok()?)
    }

    fn on(bus: Connection) -> Option<Self> {
        let device = zbus::block_on(async {
            let manager = Proxy::new(&bus, SERVICE, ROOT, SERVICE).await.ok()?;
            let devices: Vec<OwnedObjectPath> = manager.call("GetAllDevices", &()).await.ok()?;
            for path in devices {
                let device = Proxy::new(&bus, SERVICE, &path, DEVICE).await.ok()?;
                if device.get_property::<u32>("DeviceType").await.ok() == Some(DIRECT) {
                    return Some(path);
                }
            }
            None
        })?;
        Some(Self { bus, device })
    }

    /// Sends out the question who is there. Stays on for as long as it
    /// is asked now and then.
    pub fn look(&self) -> Result<(), Error> {
        zbus::block_on(async {
            let radio = Proxy::new(&self.bus, SERVICE, &self.device, RADIO).await?;
            let options: HashMap<&str, Variant<'_>> =
                HashMap::from([("timeout", Variant::from(30i32))]);
            radio.call::<_, _, ()>("StartFind", &(options,)).await
        })
        .map_err(failed)
    }

    pub fn rest(&self) {
        let ended = zbus::block_on(async {
            let radio = Proxy::new(&self.bus, SERVICE, &self.device, RADIO).await?;
            radio.call::<_, _, ()>("StopFind", &()).await
        });
        if let Err(e) = ended {
            tracing::debug!("the search ends by itself: {e}");
        }
    }

    /// The displays heard of so far, with the place NetworkManager keeps
    /// them at.
    pub fn displays(&self) -> Result<Vec<(OwnedObjectPath, Found)>, Error> {
        zbus::block_on(async {
            let radio = Proxy::new(&self.bus, SERVICE, &self.device, RADIO).await?;
            let peers: Vec<OwnedObjectPath> = radio.get_property("Peers").await?;
            let mut out = Vec::new();
            for path in peers {
                let peer = Proxy::new(&self.bus, SERVICE, &path, PEER).await?;
                let parts: Vec<u8> = peer.get_property("WfdIEs").await.unwrap_or_default();
                if !shows_pictures(&parts) {
                    continue;
                }
                let text = async |name: &str| {
                    let value: Result<String, _> = peer.get_property(name).await;
                    value.unwrap_or_default()
                };
                let address = text("HwAddress").await;
                let name = text("Name").await;
                let found = Found {
                    name: if name.is_empty() {
                        address.clone()
                    } else {
                        name
                    },
                    model: text("Model").await,
                    address,
                };
                out.push((path.clone(), found));
            }
            Ok(out)
        })
        .map_err(|e: zbus::Error| failed(e))
    }

    /// Joins the display with the radio `address` and waits until it has
    /// connected to us.
    pub fn connect(
        self,
        address: &str,
        stop: impl Fn() -> bool,
    ) -> Result<(Link, TcpStream), Error> {
        let peer = self.find(address, &stop)?;
        let active = self.join(&peer, address)?;
        let link = Link {
            radio: self,
            active,
        };
        // From here on dropping the link leaves the network again.
        let here = link.wait(&stop)?;
        let display = accept(here, &stop)?;
        Ok((link, display))
    }

    fn find(&self, address: &str, stop: impl Fn() -> bool) -> Result<OwnedObjectPath, Error> {
        let end = Instant::now() + SEARCH;
        self.look()?;
        while Instant::now() < end && !stop() {
            let heard = self.displays()?;
            let wanted = heard
                .into_iter()
                .find(|(_, d)| d.address.eq_ignore_ascii_case(address));
            if let Some((path, _)) = wanted {
                return Ok(path);
            }
            std::thread::sleep(PAUSE);
        }
        Err(Error::Timeout)
    }

    fn join(&self, peer: &OwnedObjectPath, address: &str) -> Result<OwnedObjectPath, Error> {
        type Group<'a> = HashMap<&'a str, Variant<'a>>;
        let profile: HashMap<&str, Group<'_>> = HashMap::from([
            (
                "connection",
                HashMap::from([
                    ("id", Variant::from("Orbit Miracast")),
                    ("type", Variant::from("wifi-p2p")),
                    ("autoconnect", Variant::from(false)),
                ]),
            ),
            (
                "wifi-p2p",
                HashMap::from([
                    ("peer", Variant::from(address)),
                    ("wps-method", Variant::from(PUSH_BUTTON)),
                    ("wfd-ies", Variant::from(about_us())),
                ]),
            ),
            (
                "ipv4",
                HashMap::from([
                    ("method", Variant::from("auto")),
                    // The way to the internet stays what it was.
                    ("never-default", Variant::from(true)),
                ]),
            ),
            ("ipv6", HashMap::from([("method", Variant::from("ignore"))])),
        ]);
        // Nothing of it is kept, and it ends with this program.
        let options: Group<'_> = HashMap::from([
            ("persist", Variant::from("volatile")),
            ("bind-activation", Variant::from("dbus-client")),
        ]);
        type Answer = (
            OwnedObjectPath,
            OwnedObjectPath,
            HashMap<String, OwnedVariant>,
        );
        let device = ObjectPath::from(self.device.clone());
        let peer = ObjectPath::from(peer.clone());
        zbus::block_on(async {
            let manager = Proxy::new(&self.bus, SERVICE, ROOT, SERVICE).await?;
            let answer: Answer = manager
                .call(
                    "AddAndActivateConnection2",
                    &(profile, device, peer, options),
                )
                .await?;
            Ok(answer.1)
        })
        .map_err(|e: zbus::Error| failed(e))
    }
}

/// A network with a display; leaving it is dropping it.
pub struct Link {
    radio: Radio,
    active: OwnedObjectPath,
}

impl Link {
    /// Waits for the network to stand; returns our address in it.
    fn wait(&self, stop: impl Fn() -> bool) -> Result<Ipv4Addr, Error> {
        let end = Instant::now() + CONNECT;
        while Instant::now() < end && !stop() {
            let state = zbus::block_on(async {
                let active = Proxy::new(&self.radio.bus, SERVICE, &self.active, ACTIVE).await?;
                let state: u32 = active.get_property("State").await?;
                if state != ACTIVATED {
                    return Ok((state, None));
                }
                let config: OwnedObjectPath = active.get_property("Ip4Config").await?;
                let config = Proxy::new(&self.radio.bus, SERVICE, &config, IP4).await?;
                let list: Vec<HashMap<String, OwnedVariant>> =
                    config.get_property("AddressData").await?;
                let address = list
                    .iter()
                    .filter_map(|a| a.get("address"))
                    .find_map(|a| a.downcast_ref::<&str>().ok()?.parse().ok());
                Ok((state, address))
            });
            match state.map_err(|e: zbus::Error| e.to_string()) {
                Ok((ACTIVATED, Some(address))) => return Ok(address),
                Ok((DEACTIVATED, _)) => {
                    return Err(Error::Refused("the display did not join".into()))
                }
                Ok(_) => {}
                // NetworkManager drops what failed.
                Err(e) => return Err(Error::Refused(e)),
            }
            std::thread::sleep(PAUSE);
        }
        Err(Error::Timeout)
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let left = zbus::block_on(async {
            let manager = Proxy::new(&self.radio.bus, SERVICE, ROOT, SERVICE).await?;
            let active = ObjectPath::from(self.active.clone());
            manager
                .call::<_, _, ()>("DeactivateConnection", &(active,))
                .await
        });
        if let Err(e) = left {
            tracing::debug!("the network with the display is gone already: {e}");
        }
    }
}

/// Waits for the display to connect to us. Only it is in this network.
fn accept(here: Ipv4Addr, stop: impl Fn() -> bool) -> Result<TcpStream, Error> {
    let listener = TcpListener::bind((IpAddr::V4(here), crate::wfd::PORT)).map_err(failed)?;
    listener.set_nonblocking(true).map_err(failed)?;
    let end = Instant::now() + KNOCK;
    while Instant::now() < end && !stop() {
        match listener.accept() {
            Ok((display, _)) => {
                display.set_nonblocking(false).map_err(failed)?;
                display.set_read_timeout(Some(TICK)).map_err(failed)?;
                let _ = display.set_nodelay(true);
                return Ok(display);
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(TICK),
            Err(e) => return Err(failed(e)),
        }
    }
    Err(Error::Timeout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displays_are_told_from_phones() {
        // A primary sink that is free, on port 7236.
        assert!(shows_pictures(&[0, 0, 6, 0, 0x11, 0x1C, 0x44, 0, 50]));
        // Another part comes first.
        assert!(shows_pictures(&[
            1, 0, 1, 9, 0, 0, 6, 0, 0x13, 0x1C, 0x44, 0, 50
        ]));
        assert!(!shows_pictures(&about_us()));
        for broken in [&[][..], &[0, 0, 6, 0], &[0, 255, 255]] {
            assert!(!shows_pictures(broken));
        }
    }
}
