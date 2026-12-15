// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Temperatures and fans from `/sys/class/hwmon`, GPU load from the DRM
//! sysfs files that the kernel documents as stable ABI.
//!
//! Discovery walks the directories once and keeps the file paths; each
//! sample then reads only the value files. A file that vanishes (a USB
//! device unplugged) triggers a new discovery on the next sample.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    parse::{i64_of, trim, u64_of},
    read::read_path,
};

/// What a sensor measures.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SensorKind {
    /// Temperature in degrees Celsius.
    Temperature {
        /// Current value.
        celsius: f32,
        /// Upper warning threshold (`tempN_max`), if the driver has one.
        high: Option<f32>,
        /// Critical threshold (`tempN_crit`), if the driver has one.
        critical: Option<f32>,
    },
    /// Fan speed in revolutions per minute.
    Fan {
        /// Current speed.
        rpm: u32,
    },
}

/// One sensor reading.
#[derive(Clone, Debug, PartialEq)]
pub struct Sensor {
    /// Chip name from `hwmonN/name` (`coretemp`, `k10temp`, `nvme`, ...).
    pub chip: Arc<str>,
    /// Label from `tempN_label`/`fanN_label`, else `temp1`, `fan1`, ...
    pub label: Arc<str>,
    /// The reading.
    pub kind: SensorKind,
}

#[derive(Clone, Debug)]
struct SensorFiles {
    chip: Arc<str>,
    label: Arc<str>,
    input: PathBuf,
    fan: bool,
    high: Option<f32>,
    critical: Option<f32>,
}

/// GPU load of one DRM card.
#[derive(Clone, Debug, PartialEq)]
pub struct Gpu {
    /// Card name (`card0`).
    pub card: Arc<str>,
    /// Kernel driver (`amdgpu`), if known.
    pub driver: Option<Arc<str>>,
    /// Busy share, 0 to 100.
    pub busy_percent: u8,
    /// Video memory in use, in bytes, where the driver reports it.
    pub vram_used: Option<u64>,
    /// Video memory size, in bytes, where the driver reports it.
    pub vram_total: Option<u64>,
}

#[derive(Clone, Debug)]
struct GpuFiles {
    card: Arc<str>,
    driver: Option<Arc<str>>,
    busy: PathBuf,
    vram_used: Option<PathBuf>,
    vram_total: Option<u64>,
}

/// Discovered sensor and GPU files.
#[derive(Debug, Default)]
pub(crate) struct Devices {
    sensors: Vec<SensorFiles>,
    gpus: Vec<GpuFiles>,
    discovered: bool,
    stale: bool,
}

fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn read_milli(path: &Path) -> Option<f32> {
    let v = fs::read(path).ok()?;
    i64_of(&v).map(|v| v as f32 / 1000.0)
}

/// Sorted directory entries, so the order is stable between discoveries.
fn sorted_entries(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .collect();
    out.sort_by(|a, b| pinkstar_files::listing::natural_cmp(&a.0, &b.0));
    out
}

impl Devices {
    pub(crate) fn mark_stale(&mut self) {
        self.stale = true;
    }

    fn discover(&mut self, sys_root: &Path) {
        self.sensors.clear();
        self.gpus.clear();
        for (_, chip_dir) in sorted_entries(&sys_root.join("class/hwmon")) {
            let chip: Arc<str> = read_trimmed(&chip_dir.join("name"))
                .unwrap_or_else(|| "hwmon".into())
                .into();
            for (file, path) in sorted_entries(&chip_dir) {
                let (prefix, fan) = if file.starts_with("temp") {
                    ("temp", false)
                } else if file.starts_with("fan") {
                    ("fan", true)
                } else {
                    continue;
                };
                let Some(stem) = file.strip_suffix("_input") else {
                    continue;
                };
                if !stem[prefix.len()..].bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                let label: Arc<str> = read_trimmed(&chip_dir.join(format!("{stem}_label")))
                    .unwrap_or_else(|| stem.to_owned())
                    .into();
                let (high, critical) = if fan {
                    (None, None)
                } else {
                    (
                        read_milli(&chip_dir.join(format!("{stem}_max"))),
                        read_milli(&chip_dir.join(format!("{stem}_crit"))),
                    )
                };
                self.sensors.push(SensorFiles {
                    chip: chip.clone(),
                    label,
                    input: path,
                    fan,
                    high,
                    critical,
                });
            }
        }
        for (card, dir) in sorted_entries(&sys_root.join("class/drm")) {
            // Connector entries look like card1-DP-1; only cards count.
            if !card
                .strip_prefix("card")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            {
                continue;
            }
            let device = dir.join("device");
            // gpu_busy_percent is documented ABI of amdgpu; other drivers
            // have no stable equivalent, so their cards are left out.
            let busy = device.join("gpu_busy_percent");
            if !busy.exists() {
                continue;
            }
            let driver = fs::read_link(device.join("driver")).ok().and_then(|p| {
                p.file_name()
                    .map(|n| Arc::from(n.to_string_lossy().as_ref()))
            });
            let used = device.join("mem_info_vram_used");
            let total = fs::read(device.join("mem_info_vram_total"))
                .ok()
                .and_then(|v| u64_of(&v));
            self.gpus.push(GpuFiles {
                card: card.into(),
                driver,
                busy,
                vram_used: used.exists().then_some(used),
                vram_total: total,
            });
        }
        self.discovered = true;
        self.stale = false;
    }

    /// Reads all sensors and GPUs into the output vectors.
    pub(crate) fn sample(
        &mut self,
        sys_root: &Path,
        buf: &mut Vec<u8>,
        sensors: &mut Vec<Sensor>,
        gpus: &mut Vec<Gpu>,
    ) {
        if !self.discovered || self.stale {
            self.discover(sys_root);
        }
        sensors.clear();
        gpus.clear();
        for s in &self.sensors {
            if read_path(&s.input, buf).is_err() {
                // A sensor that cannot be read right now (some drivers
                // return EIO while the device sleeps) is skipped; a vanished
                // one makes the next sample rediscover.
                if !s.input.exists() {
                    self.stale = true;
                }
                continue;
            }
            let kind = if s.fan {
                let Some(rpm) = u64_of(trim(buf)) else {
                    continue;
                };
                SensorKind::Fan {
                    rpm: u32::try_from(rpm).unwrap_or(u32::MAX),
                }
            } else {
                let Some(milli) = i64_of(trim(buf)) else {
                    continue;
                };
                SensorKind::Temperature {
                    celsius: milli as f32 / 1000.0,
                    high: s.high,
                    critical: s.critical,
                }
            };
            sensors.push(Sensor {
                chip: s.chip.clone(),
                label: s.label.clone(),
                kind,
            });
        }
        for g in &self.gpus {
            if read_path(&g.busy, buf).is_err() {
                self.stale = true;
                continue;
            }
            let Some(busy) = u64_of(trim(buf)) else {
                continue;
            };
            let vram_used = g.vram_used.as_ref().and_then(|p| {
                read_path(p, buf).ok()?;
                u64_of(trim(buf))
            });
            gpus.push(Gpu {
                card: g.card.clone(),
                driver: g.driver.clone(),
                busy_percent: u8::try_from(busy.min(100)).unwrap_or(100),
                vram_used,
                vram_total: g.vram_total,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, content: &str) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, content)
    }

    #[test]
    fn reads_hwmon_and_gpu() -> std::io::Result<()> {
        let root = tempfile::tempdir()?;
        let sys = root.path();
        write(&sys.join("class/hwmon/hwmon0/name"), "coretemp\n")?;
        write(&sys.join("class/hwmon/hwmon0/temp1_input"), "45000\n")?;
        write(
            &sys.join("class/hwmon/hwmon0/temp1_label"),
            "Package id 0\n",
        )?;
        write(&sys.join("class/hwmon/hwmon0/temp1_crit"), "100000\n")?;
        write(&sys.join("class/hwmon/hwmon0/temp2_input"), "-5000\n")?;
        write(&sys.join("class/hwmon/hwmon0/temp2_max"), "80000\n")?;
        write(&sys.join("class/hwmon/hwmon1/name"), "thinkpad\n")?;
        write(&sys.join("class/hwmon/hwmon1/fan1_input"), "2400\n")?;
        write(&sys.join("class/hwmon/hwmon1/pwm1"), "128\n")?;
        write(&sys.join("class/drm/card0/device/gpu_busy_percent"), "37\n")?;
        write(
            &sys.join("class/drm/card0/device/mem_info_vram_used"),
            "1048576\n",
        )?;
        write(
            &sys.join("class/drm/card0/device/mem_info_vram_total"),
            "4194304\n",
        )?;
        write(
            &sys.join("class/drm/card0-DP-1/device/gpu_busy_percent"),
            "99\n",
        )?;
        write(&sys.join("class/drm/card1/device/vendor"), "0x8086\n")?;

        let mut d = Devices::default();
        let (mut buf, mut sensors, mut gpus) = (Vec::new(), Vec::new(), Vec::new());
        d.sample(sys, &mut buf, &mut sensors, &mut gpus);
        assert_eq!(sensors.len(), 3);
        assert_eq!(&*sensors[0].label, "Package id 0");
        assert_eq!(
            sensors[0].kind,
            SensorKind::Temperature {
                celsius: 45.0,
                high: None,
                critical: Some(100.0)
            }
        );
        assert_eq!(&*sensors[1].label, "temp2");
        assert_eq!(
            sensors[1].kind,
            SensorKind::Temperature {
                celsius: -5.0,
                high: Some(80.0),
                critical: None
            }
        );
        assert_eq!(sensors[2].kind, SensorKind::Fan { rpm: 2400 });
        assert_eq!(gpus.len(), 1);
        assert_eq!(gpus[0].busy_percent, 37);
        assert_eq!(gpus[0].vram_used, Some(1_048_576));
        assert_eq!(gpus[0].vram_total, Some(4_194_304));

        fs::remove_dir_all(sys.join("class/hwmon/hwmon1"))?;
        d.sample(sys, &mut buf, &mut sensors, &mut gpus);
        assert_eq!(sensors.len(), 2);
        d.sample(sys, &mut buf, &mut sensors, &mut gpus);
        assert_eq!(sensors.len(), 2);
        Ok(())
    }

    #[test]
    fn missing_sysfs_is_empty() {
        let mut d = Devices::default();
        let (mut buf, mut sensors, mut gpus) = (Vec::new(), Vec::new(), Vec::new());
        d.sample(
            Path::new("/nonexistent-sysmon-root"),
            &mut buf,
            &mut sensors,
            &mut gpus,
        );
        assert!(sensors.is_empty() && gpus.is_empty());
    }
}
