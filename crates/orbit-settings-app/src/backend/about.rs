// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! System facts for the info page, read from `/etc/os-release`, `/proc`
//! and `statvfs`.

/// What the info page shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct About {
    /// Name and version of the distribution.
    pub system: String,
    /// Version of this desktop.
    pub desktop: String,
    pub kernel: String,
    pub device: String,
    pub cpu: String,
    pub cores: usize,
    /// Maker and kernel driver of the graphics card; empty when unknown.
    pub graphics: String,
    /// Bytes of RAM.
    pub memory: u64,
    /// Size and free space of the root file system in bytes.
    pub disk_total: u64,
    pub disk_free: u64,
}

/// `PRETTY_NAME` of an os-release file, else `NAME VERSION`.
pub fn os_name(text: &str) -> Option<String> {
    let value = |key: &str| {
        text.lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == key).then(|| v.trim().trim_matches('"').trim_matches('\'').to_owned())
        })
    };
    if let Some(p) = value("PRETTY_NAME").filter(|p| !p.is_empty()) {
        return Some(p);
    }
    let name = value("NAME")?;
    Some(match value("VERSION") {
        Some(v) if !v.is_empty() => format!("{name} {v}"),
        _ => name,
    })
}

/// Model name and number of logical processors of `/proc/cpuinfo`.
pub fn cpu(text: &str) -> (String, usize) {
    let mut model = String::new();
    let mut count = 0;
    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        match k.trim() {
            "processor" => count += 1,
            // ARM boards name the chip in "Hardware" or "Model" instead.
            "model name" | "Hardware" | "Model" if model.is_empty() => {
                model = v.split_whitespace().collect::<Vec<_>>().join(" ");
            }
            _ => {}
        }
    }
    (model, count)
}

/// `MemTotal` of `/proc/meminfo` in bytes.
pub fn mem_total(text: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib * 1024)
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// The maker behind a PCI vendor ID as sysfs prints it (`0x8086`).
pub fn gpu_vendor(id: &str) -> Option<&'static str> {
    Some(match id.trim().to_ascii_lowercase().as_str() {
        "0x8086" => "Intel",
        "0x1002" | "0x1022" => "AMD",
        "0x10de" => "NVIDIA",
        "0x1af4" => "Virtio",
        "0x15ad" => "VMware",
        "0x1234" => "QEMU",
        _ => return None,
    })
}

/// "Intel (i915)" from the vendor ID and the driver name of a card.
pub fn gpu_label(vendor: Option<&str>, driver: Option<&str>) -> String {
    match (
        vendor.and_then(gpu_vendor),
        driver.filter(|d| !d.is_empty()),
    ) {
        (Some(v), Some(d)) => format!("{v} ({d})"),
        (Some(v), None) => v.to_owned(),
        (None, Some(d)) => d.to_owned(),
        (None, None) => String::new(),
    }
}

/// The first graphics card the kernel lists.
fn graphics() -> String {
    let Ok(dir) = std::fs::read_dir("/sys/class/drm") else {
        return String::new();
    };
    let mut cards: Vec<std::path::PathBuf> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("card") && !n.contains('-'))
        })
        .collect();
    cards.sort();
    cards
        .iter()
        .map(|card| {
            let device = card.join("device");
            let vendor = std::fs::read_to_string(device.join("vendor")).ok();
            let driver = std::fs::read_link(device.join("driver"))
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
            gpu_label(vendor.as_deref(), driver.as_deref())
        })
        .find(|label| !label.is_empty())
        .unwrap_or_default()
}

/// The facts of this machine.
pub fn load() -> About {
    let (cpu, cores) = cpu(&read("/proc/cpuinfo"));
    let (disk_total, disk_free) = rustix::fs::statvfs("/")
        .map(|s| {
            (
                s.f_blocks.saturating_mul(s.f_frsize),
                s.f_bavail.saturating_mul(s.f_frsize),
            )
        })
        .unwrap_or((0, 0));
    About {
        system: os_name(&read("/etc/os-release")).unwrap_or_else(|| "Linux".to_owned()),
        desktop: env!("CARGO_PKG_VERSION").to_owned(),
        kernel: read("/proc/sys/kernel/osrelease").trim().to_owned(),
        device: read("/proc/sys/kernel/hostname").trim().to_owned(),
        cpu,
        cores: cores.max(1),
        graphics: graphics(),
        memory: mem_total(&read("/proc/meminfo")).unwrap_or(0),
        disk_total,
        disk_free,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_release_prefers_the_pretty_name() {
        let text =
            "NAME=\"PinkStarOS\"\nVERSION=\"1.0\"\nPRETTY_NAME=\"PinkStarOS 1.0 (Debian 13)\"\n";
        assert_eq!(os_name(text).as_deref(), Some("PinkStarOS 1.0 (Debian 13)"));
        assert_eq!(
            os_name("NAME=Debian\nVERSION='13 (trixie)'\n").as_deref(),
            Some("Debian 13 (trixie)")
        );
        assert_eq!(os_name("ID=x\n"), None);
    }

    #[test]
    fn cpuinfo_gives_model_and_count() {
        let text = "processor\t: 0\nmodel name\t: AMD Ryzen 7  5800U\nprocessor\t: 1\nmodel name\t: AMD Ryzen 7  5800U\n";
        assert_eq!(cpu(text), ("AMD Ryzen 7 5800U".to_owned(), 2));
        assert_eq!(
            cpu("processor : 0\nModel : Raspberry Pi 5\n").0,
            "Raspberry Pi 5"
        );
    }

    #[test]
    fn graphics_cards_are_named_by_maker_and_driver() {
        assert_eq!(gpu_label(Some("0x8086\n"), Some("i915")), "Intel (i915)");
        assert_eq!(gpu_label(Some("0x1002"), None), "AMD");
        assert_eq!(gpu_label(Some("0xbeef"), Some("simpledrm")), "simpledrm");
        assert_eq!(gpu_label(None, None), "");
    }

    #[test]
    fn meminfo_total_in_bytes() {
        assert_eq!(
            mem_total("MemTotal:       16314560 kB\nMemFree: 1 kB\n"),
            Some(16_314_560 * 1024)
        );
        assert_eq!(mem_total("MemFree: 1 kB\n"), None);
    }
}
