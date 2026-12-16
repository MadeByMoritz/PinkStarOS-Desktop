// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Network devices as the kernel shows them, for systems without
//! NetworkManager, and the radio switches of `/dev/rfkill`.

use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    os::fd::OwnedFd,
    path::{Path, PathBuf},
};

use rustix::net::{netlink, AddressFamily, RecvFlags, SendFlags, SocketFlags, SocketType};

use super::{merge::Merger, Device, DeviceKind, DeviceState, IpConfig, Manager};

/// Links, IPv4 and IPv6 addresses, IPv4 routes.
const GROUPS: u32 = 0x1 | 0x10 | 0x100 | 0x40;
const RTM_NEWADDR: u16 = 20;
const RTM_GETADDR: u16 = 22;
const NLMSG_DONE: u16 = 3;
const IFA_ADDRESS: u16 = 1;
const IFA_LOCAL: u16 = 2;

/// Which radios are on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Radio {
    pub wifi: bool,
    pub wwan: bool,
    /// The switch at the machine lets Wi-Fi run.
    pub hardware: bool,
}

impl Default for Radio {
    fn default() -> Self {
        Self {
            wifi: true,
            wwan: true,
            hardware: true,
        }
    }
}

fn text(path: PathBuf) -> String {
    std::fs::read_to_string(path)
        .map(|t| t.trim().to_owned())
        .unwrap_or_default()
}

fn names(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    out.sort();
    out
}

/// Names of the Wi-Fi interfaces; `sysfs` is `/sys`.
pub(super) fn wifi_interfaces(sysfs: &Path) -> Vec<String> {
    let net = sysfs.join("class/net");
    names(&net)
        .into_iter()
        .filter(|n| net.join(n).join("phy80211").exists())
        .collect()
}

pub(super) fn radio(sysfs: &Path) -> Radio {
    let dir = sysfs.join("class/rfkill");
    let mut out = Radio::default();
    for d in names(&dir).into_iter().map(|n| dir.join(n)) {
        let blocked = |kind: &str| text(d.join(kind)) == "1";
        match text(d.join("type")).as_str() {
            "wlan" => {
                out.wifi &= !blocked("soft") && !blocked("hard");
                out.hardware &= !blocked("hard");
            }
            "wwan" => out.wwan &= !blocked("soft"),
            _ => {}
        }
    }
    out
}

/// Switches all radios of a kind. The user at the machine may do that.
pub(super) fn set_radio(wifi: bool, wwan: bool, on: bool) -> io::Result<()> {
    const CHANGE_ALL: u8 = 3;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/rfkill")?;
    for (kind, wanted) in [(1u8, wifi), (5u8, wwan)] {
        if wanted {
            // struct rfkill_event: idx, type, op, soft, hard
            f.write_all(&[0, 0, 0, 0, kind, CHANGE_ALL, u8::from(!on), 0])?;
        }
    }
    Ok(())
}

type Addresses = HashMap<u32, Vec<(IpAddr, u32)>>;

/// Physical devices with their addresses.
fn devices(sysfs: &Path, addresses: &Addresses, gateways: &HashMap<String, String>) -> Vec<Device> {
    let net = sysfs.join("class/net");
    let dns = dns();
    names(&net)
        .into_iter()
        .filter(|n| net.join(n).join("device").exists())
        .map(|name| {
            let dir = net.join(&name);
            let wifi = dir.join("phy80211").exists();
            let up = text(dir.join("operstate")) == "up";
            let index = text(dir.join("ifindex")).parse().unwrap_or(0);
            let of = |v6: bool| {
                let list: Vec<(String, u32)> = addresses
                    .get(&index)
                    .into_iter()
                    .flatten()
                    .filter(|(a, _)| a.is_ipv6() == v6)
                    .map(|(a, prefix)| (a.to_string(), *prefix))
                    .collect();
                let gateway = gateways.get(&name).filter(|_| !v6).cloned();
                (!list.is_empty()).then(|| IpConfig {
                    addresses: list,
                    dns: if gateway.is_some() {
                        dns.clone()
                    } else {
                        Vec::new()
                    },
                    gateway,
                })
            };
            Device {
                path: format!("kernel:{name}"),
                kind: if wifi {
                    DeviceKind::Wifi
                } else {
                    DeviceKind::Ethernet
                },
                state: if up {
                    DeviceState::Activated
                } else if text(dir.join("carrier")) == "1" {
                    DeviceState::Disconnected
                } else {
                    DeviceState::Unavailable
                },
                managed: false,
                manager: Manager::None,
                hw_address: text(dir.join("address")).to_uppercase(),
                speed: text(dir.join("speed")).parse().unwrap_or(0),
                active_connection: None,
                ip4: of(false),
                ip6: of(true),
                access_points: Vec::new(),
                last_scan: -1,
                interface: name,
            }
        })
        .collect()
}

/// Default gateways by interface from `/proc/net/route`.
fn gateways(table: &str) -> HashMap<String, String> {
    table
        .lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let (name, target, gateway) = (*f.first()?, *f.get(1)?, *f.get(2)?);
            let gateway = u32::from_str_radix(gateway, 16).ok()?;
            (target == "00000000" && gateway != 0).then(|| {
                let a = Ipv4Addr::from(gateway.to_ne_bytes());
                (name.to_owned(), a.to_string())
            })
        })
        .collect()
}

fn dns() -> Vec<String> {
    std::fs::read_to_string("/etc/resolv.conf")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("nameserver"))
        .map(|l| l.trim().to_owned())
        .collect()
}

// --- addresses ------------------------------------------------------------

fn route_socket(flags: SocketFlags, groups: u32) -> io::Result<OwnedFd> {
    let fd = rustix::net::socket_with(
        AddressFamily::NETLINK,
        SocketType::RAW,
        SocketFlags::CLOEXEC | flags,
        // Protocol 0 is NETLINK_ROUTE.
        None,
    )?;
    rustix::net::bind(&fd, &netlink::SocketAddrNetlink::new(0, groups))?;
    Ok(fd)
}

fn read_addresses() -> io::Result<Addresses> {
    let fd = route_socket(SocketFlags::empty(), 0)?;
    // nlmsghdr with NLM_F_REQUEST | NLM_F_DUMP, then an empty ifaddrmsg.
    let mut ask = Vec::with_capacity(24);
    ask.extend(24u32.to_ne_bytes());
    ask.extend(RTM_GETADDR.to_ne_bytes());
    ask.extend(0x301u16.to_ne_bytes());
    ask.resize(24, 0);
    rustix::net::send(&fd, &ask, SendFlags::empty())?;
    let mut out = Addresses::new();
    let mut buf = vec![0u8; 32 * 1024];
    loop {
        let (n, _) = rustix::net::recv(&fd, &mut buf[..], RecvFlags::empty())?;
        if n == 0 || parse_addresses(&buf[..n], &mut out) {
            return Ok(out);
        }
    }
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_ne_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_ne_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// Length-prefixed records aligned to four bytes.
fn aligned(n: usize) -> usize {
    (n + 3) & !3
}

/// Adds the addresses of a dump; true at its end.
fn parse_addresses(mut data: &[u8], out: &mut Addresses) -> bool {
    while let (Some(len), Some(kind)) = (u32_at(data, 0), u16_at(data, 4)) {
        let len = len as usize;
        if len < 16 || len > data.len() || kind == NLMSG_DONE {
            return true;
        }
        if kind == RTM_NEWADDR {
            if let Some((index, address)) = parse_address(&data[16..len]) {
                out.entry(index).or_default().push(address);
            }
        }
        data = &data[aligned(len).min(data.len())..];
    }
    false
}

/// `ifaddrmsg` (family, prefix, flags, scope, index) and its attributes.
fn parse_address(msg: &[u8]) -> Option<(u32, (IpAddr, u32))> {
    let prefix = u32::from(*msg.get(1)?);
    let index = u32_at(msg, 4)?;
    let mut found = None;
    let mut rest = msg.get(8..)?;
    while let (Some(len), Some(kind)) = (u16_at(rest, 0), u16_at(rest, 2)) {
        let len = usize::from(len);
        if len < 4 || len > rest.len() {
            break;
        }
        let address = match &rest[4..len] {
            b if b.len() == 4 => <[u8; 4]>::try_from(b)
                .ok()
                .map(|b| Ipv4Addr::from(b).into()),
            b if b.len() == 16 => <[u8; 16]>::try_from(b)
                .ok()
                .map(|b| Ipv6Addr::from(b).into()),
            _ => None,
        };
        // The local address is the one of this machine; on most links the
        // other attribute says the same.
        if kind == IFA_LOCAL || (kind == IFA_ADDRESS && found.is_none()) {
            found = address.or(found);
        }
        rest = &rest[aligned(len).min(rest.len())..];
    }
    found.map(|a| (index, (a, prefix)))
}

fn read(merger: &Merger, sysfs: &Path) {
    let addresses = read_addresses().unwrap_or_default();
    let mut table = String::new();
    if let Ok(mut f) = std::fs::File::open("/proc/net/route") {
        let _ = f.read_to_string(&mut table);
    }
    merger.kernel(devices(sysfs, &addresses, &gateways(&table)), radio(sysfs));
}

/// Follow links and addresses.
pub(super) async fn watch(
    merger: Merger,
    sysfs: PathBuf,
    rt: zruntime::SharedRuntime,
) -> io::Result<()> {
    let events = zruntime::AsyncIo::new(&rt, route_socket(SocketFlags::NONBLOCK, GROUPS)?)?;
    let switches = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags_nonblocking()
        .open("/dev/rfkill")
        .ok()
        .and_then(|f| zruntime::AsyncIo::new(&rt, OwnedFd::from(f)).ok());
    loop {
        // Changes come in bursts; what arrives meanwhile is in the sysfs
        // files read afterwards.
        rt.sleep(std::time::Duration::from_millis(50)).await;
        drain(&events);
        if let Some(s) = &switches {
            drain(s);
        }
        read(&merger, &sysfs);
        let link = wait(Some(&events));
        let switch = wait(switches.as_ref());
        futures_util::pin_mut!(link, switch);
        futures_util::future::select(link, switch).await;
    }
}

fn drain(fd: &zruntime::AsyncIo<OwnedFd, zruntime::Shared>) {
    let mut buf = [0u8; 8192];
    while rustix::io::read(fd.get_ref(), &mut buf[..]).is_ok_and(|n| n > 0) {}
}

async fn wait(fd: Option<&zruntime::AsyncIo<OwnedFd, zruntime::Shared>>) {
    match fd {
        Some(fd) => {
            let _ = fd.readable().await;
        }
        None => std::future::pending().await,
    }
}

trait Nonblocking {
    fn custom_flags_nonblocking(&mut self) -> &mut Self;
}

impl Nonblocking for std::fs::OpenOptions {
    fn custom_flags_nonblocking(&mut self) -> &mut Self {
        use std::os::unix::fs::OpenOptionsExt;
        let flags = rustix::fs::OFlags::NONBLOCK.bits();
        self.custom_flags(i32::try_from(flags).unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_gateway_of_the_route_table() {
        let table = "Iface\tDestination\tGateway\tFlags\nwlan0\t00000000\t0100A8C0\t0003\nwlan0\t0000A8C0\t00000000\t0001\n";
        let g = gateways(table);
        if cfg!(target_endian = "little") {
            assert_eq!(g.get("wlan0").map(String::as_str), Some("192.168.0.1"));
        }
        assert_eq!(g.len(), 1);
    }

    #[test]
    fn addresses_of_a_dump() {
        let mut msg = Vec::new();
        msg.extend(32u32.to_ne_bytes());
        msg.extend(RTM_NEWADDR.to_ne_bytes());
        msg.extend([0; 10]);
        msg.extend([2, 24, 0, 0]);
        msg.extend(3u32.to_ne_bytes());
        msg.extend(8u16.to_ne_bytes());
        msg.extend(IFA_LOCAL.to_ne_bytes());
        msg.extend([10, 1, 0, 33]);
        msg.extend(16u32.to_ne_bytes());
        msg.extend(NLMSG_DONE.to_ne_bytes());
        msg.extend([0; 10]);
        let mut out = Addresses::new();
        assert!(parse_addresses(&msg, &mut out));
        assert_eq!(out[&3], [(IpAddr::from([10, 1, 0, 33]), 24)]);
        // Cut off anywhere, nothing breaks.
        for n in 0..msg.len() {
            parse_addresses(&msg[..n], &mut Addresses::new());
        }
        assert!(read_addresses().is_ok_and(|a| !a.is_empty()));
    }

    #[test]
    fn radios_follow_their_switches() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        assert_eq!(radio(dir.path()), Radio::default());
        let d = dir.path().join("class/rfkill/rfkill0");
        std::fs::create_dir_all(&d)?;
        for (f, v) in [("type", "wlan\n"), ("soft", "1\n"), ("hard", "0\n")] {
            std::fs::write(d.join(f), v)?;
        }
        let r = radio(dir.path());
        assert!(!r.wifi && r.hardware && r.wwan);
        Ok(())
    }
}
