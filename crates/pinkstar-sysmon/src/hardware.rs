// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What the machine is made of: facts that hardly change while it runs.
//! Read from `/proc/cpuinfo` and `/sys`.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CStr;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;

/// The processor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Processor {
    pub model: String,
    pub sockets: usize,
    pub cores: usize,
    pub threads: usize,
    /// Clock the processor is sold with, in MHz.
    pub base_mhz: Option<u32>,
    /// Highest clock, in MHz.
    pub top_mhz: Option<u32>,
    /// `VT-x` or `AMD-V` if virtual machines can run at full speed.
    pub virtualization: Option<&'static str>,
    /// Size of all caches per level, in bytes.
    pub caches: BTreeMap<u8, u64>,
}

/// A block device.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DriveInfo {
    pub model: Option<String>,
    /// Has spinning disks.
    pub rotational: bool,
    pub removable: bool,
    pub size: u64,
}

/// A network interface.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkInfo {
    pub wireless: bool,
    pub connected: bool,
    /// Speed of the link in Mbit/s, where the driver tells.
    pub speed: Option<u32>,
    pub addresses: Vec<IpAddr>,
}

fn text(path: impl AsRef<Path>) -> Option<String> {
    let s = std::fs::read_to_string(path).ok()?;
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

fn number<T: std::str::FromStr>(path: impl AsRef<Path>) -> Option<T> {
    text(path)?.parse().ok()
}

/// Parses `/proc/cpuinfo`.
fn parse_cpuinfo(source: &str) -> Processor {
    let mut cpu = Processor::default();
    let (mut sockets, mut cores) = (BTreeSet::new(), BTreeSet::new());
    for block in source.split("\n\n") {
        let field = |key: &str| {
            block
                .lines()
                .filter_map(|l| l.split_once(':'))
                .find(|(k, _)| k.trim() == key)
                .map(|(_, v)| v.trim())
        };
        if field("processor").is_none() {
            continue;
        }
        cpu.threads += 1;
        if cpu.model.is_empty() {
            let name = field("model name").or_else(|| field("Model"));
            cpu.model = name
                .unwrap_or_default()
                .replace("(R)", "")
                .replace("(TM)", "");
        }
        let socket = field("physical id").unwrap_or("0").to_owned();
        let core = field("core id").or_else(|| field("processor"));
        cores.insert((socket.clone(), core.unwrap_or_default().to_owned()));
        sockets.insert(socket);
        if let Some(flags) = field("flags") {
            let has = |flag| flags.split_whitespace().any(|f| f == flag);
            if has("vmx") {
                cpu.virtualization = Some("VT-x");
            } else if has("svm") {
                cpu.virtualization = Some("AMD-V");
            }
        }
    }
    cpu.sockets = sockets.len();
    cpu.cores = cores.len();
    cpu
}

/// The clock some makers put into the name: `… CPU @ 1.70GHz`.
fn clock_in_name(model: &str) -> Option<u32> {
    let ghz = model.rsplit_once('@')?.1.trim().strip_suffix("GHz")?;
    Some((ghz.trim().parse::<f32>().ok()? * 1000.0).round() as u32)
}

/// `32K`, `6144K`, `1M` as bytes.
fn cache_size(s: &str) -> Option<u64> {
    let digits = s.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let n: u64 = digits.parse().ok()?;
    Some(match s.as_bytes().last()? {
        b'K' => n * 1024,
        b'M' => n * 1024 * 1024,
        b'G' => n * 1024 * 1024 * 1024,
        _ => n,
    })
}

impl Processor {
    /// Reads the processor of the running system.
    pub fn read() -> Self {
        Self::read_from(Path::new("/proc/cpuinfo"), Path::new("/sys"))
    }

    fn read_from(cpuinfo: &Path, sys: &Path) -> Self {
        let mut cpu = parse_cpuinfo(&std::fs::read_to_string(cpuinfo).unwrap_or_default());
        let root = sys.join("devices/system/cpu");
        let mhz = |name: &str| {
            number::<u32>(root.join("cpu0/cpufreq").join(name))
                .map(|khz| khz / 1000)
                .filter(|n| *n > 0)
        };
        // Firmware may announce less than the clock in the name.
        cpu.base_mhz = clock_in_name(&cpu.model).or_else(|| mhz("base_frequency"));
        cpu.top_mhz = mhz("cpuinfo_max_freq");
        // Cores share caches: the same one shows up at each of them.
        let mut seen = BTreeSet::new();
        for n in 0..cpu.threads {
            let Ok(dirs) = std::fs::read_dir(root.join(format!("cpu{n}/cache"))) else {
                continue;
            };
            for dir in dirs.filter_map(Result::ok).map(|e| e.path()) {
                let Some(level) = number::<u8>(dir.join("level")) else {
                    continue;
                };
                let kind = text(dir.join("type"));
                let shared = text(dir.join("shared_cpu_list")).unwrap_or_else(|| n.to_string());
                if seen.insert((level, kind, shared)) {
                    let size = text(dir.join("size")).and_then(|s| cache_size(&s));
                    *cpu.caches.entry(level).or_default() += size.unwrap_or_default();
                }
            }
        }
        cpu
    }
}

impl DriveInfo {
    /// Reads the block device `name` (`sda`, `nvme0n1`).
    pub fn read(name: &str) -> Self {
        Self::read_from(&Path::new("/sys/block").join(name))
    }

    fn read_from(dir: &Path) -> Self {
        let flag = |p: &str| text(dir.join(p)).as_deref() == Some("1");
        Self {
            model: text(dir.join("device/model")),
            rotational: flag("queue/rotational"),
            removable: flag("removable"),
            size: number::<u64>(dir.join("size")).unwrap_or_default() * 512,
        }
    }
}

impl LinkInfo {
    /// Reads the interface `name`.
    pub fn read(name: &str) -> Self {
        let dir = Path::new("/sys/class/net").join(name);
        Self {
            wireless: dir.join("wireless").exists() || dir.join("phy80211").exists(),
            connected: text(dir.join("operstate")).as_deref() == Some("up"),
            speed: number::<i64>(dir.join("speed"))
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0),
            addresses: addresses(name),
        }
    }
}

/// Addresses of the interface `name`, IPv4 first.
fn addresses(name: &str) -> Vec<IpAddr> {
    let mut out = Vec::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills `list` on success; it is freed below.
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return out;
    }
    let mut at = list;
    while !at.is_null() {
        // SAFETY: `at` is an element of the list getifaddrs returned, which
        // stays valid until freeifaddrs.
        let item = unsafe { &*at };
        at = item.ifa_next;
        if item.ifa_addr.is_null() || item.ifa_name.is_null() {
            continue;
        }
        // SAFETY: the name is a string that lives as long as the list.
        if unsafe { CStr::from_ptr(item.ifa_name) }.to_bytes() != name.as_bytes() {
            continue;
        }
        // SAFETY: every address starts with its family.
        let family = i32::from(unsafe { (*item.ifa_addr).sa_family });
        if family == libc::AF_INET {
            // SAFETY: AF_INET addresses are `sockaddr_in`.
            let a = unsafe { std::ptr::read_unaligned(item.ifa_addr.cast::<libc::sockaddr_in>()) };
            out.push(IpAddr::V4(Ipv4Addr::from(u32::from_be(a.sin_addr.s_addr))));
        } else if family == libc::AF_INET6 {
            // SAFETY: AF_INET6 addresses are `sockaddr_in6`.
            let a = unsafe { std::ptr::read_unaligned(item.ifa_addr.cast::<libc::sockaddr_in6>()) };
            out.push(IpAddr::V6(Ipv6Addr::from(a.sin6_addr.s6_addr)));
        }
    }
    // SAFETY: `list` came from getifaddrs and is not used any more.
    unsafe { libc::freeifaddrs(list) };
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpuinfo_tells_cores_from_threads() {
        let one = |n: usize, core: usize| {
            format!("processor\t: {n}\nmodel name\t: Intel(R) Core(TM) i5 CPU\nphysical id\t: 0\ncore id\t\t: {core}\nflags\t\t: fpu vmx sse\n\n")
        };
        let cpu = parse_cpuinfo(&[one(0, 0), one(1, 1), one(2, 0), one(3, 1)].concat());
        assert_eq!((cpu.sockets, cpu.cores, cpu.threads), (1, 2, 4));
        assert_eq!(cpu.model, "Intel Core i5 CPU");
        assert_eq!(cpu.virtualization, Some("VT-x"));
        assert_eq!(parse_cpuinfo("").threads, 0);
    }

    #[test]
    fn names_tell_the_clock() {
        assert_eq!(clock_in_name("Intel Core i5 CPU @ 1.70GHz"), Some(1700));
        assert_eq!(clock_in_name("AMD Ryzen 7"), None);
    }

    #[test]
    fn cache_sizes_have_units() {
        assert_eq!(cache_size("32K"), Some(32 * 1024));
        assert_eq!(cache_size("6M"), Some(6 * 1024 * 1024));
        assert_eq!(cache_size("x"), None);
    }

    #[test]
    fn loopback_has_its_address() {
        let lo = addresses("lo");
        assert!(lo.is_empty() || lo.iter().any(IpAddr::is_loopback));
        assert!(addresses("gibt-es-nicht").is_empty());
    }
}
