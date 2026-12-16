// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What the performance page shows of each device.

use pinkstar_i18n::tr;
use pinkstar_sysmon::{DriveInfo, LinkInfo, Processor, SensorKind, Snapshot};
use std::collections::HashMap;

use super::table::{bytes, clock, decimal, percent};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Percent,
    Speed,
    Temperature,
}

impl Unit {
    pub fn label(self, n: f32) -> String {
        match self {
            Self::Percent => format!("{n:.0} %"),
            Self::Speed => format!("{}/s", bytes(n.into())),
            Self::Temperature => format!("{} °C", decimal(n.into())),
        }
    }
}

/// One curve over the last minute, or two in one picture.
#[derive(Clone, Debug)]
pub struct Plot {
    pub label: String,
    pub unit: Unit,
    pub values: [f32; 2],
}

type Pair = (String, String);

#[derive(Clone, Debug)]
pub struct Reading {
    pub id: String,
    pub title: String,
    /// The current value, for the card.
    pub now: String,
    pub model: String,
    pub plots: Vec<Plot>,
    /// Numbers that move.
    pub numbers: Vec<Pair>,
    /// What stays as it is.
    pub facts: Vec<Pair>,
    /// Share and name of the parts of a whole.
    pub parts: Vec<(f32, &'static str)>,
}

/// Facts about the hardware, read once where they do not change.
#[derive(Default)]
pub struct Hardware {
    cpu: Option<Processor>,
    drives: HashMap<String, DriveInfo>,
}

fn pair(label: &str, value: impl Into<String>) -> Pair {
    (label.to_owned(), value.into())
}

fn gigahertz(mhz: u64) -> String {
    let s = format!("{:.2} GHz", mhz as f64 / 1000.);
    if decimal(0.5).contains(',') {
        s.replace('.', ",")
    } else {
        s
    }
}

fn cpu(s: &Snapshot, cpu: &Processor) -> Reading {
    let clocks: Vec<u64> = s.core_mhz.iter().flatten().map(|n| u64::from(*n)).collect();
    let mut now = percent(s.cpu.total.into());
    let mut numbers = vec![pair(tr("Auslastung"), now.clone())];
    if !clocks.is_empty() {
        let speed = gigahertz(clocks.iter().sum::<u64>() / clocks.len() as u64);
        now += &format!("  {speed}");
        numbers.push(pair(tr("Geschwindigkeit"), speed));
    }
    numbers.push(pair(tr("Prozesse"), s.processes.len().to_string()));
    numbers.push(pair(tr("Threads"), s.load.tasks.to_string()));
    numbers.push(pair(tr("Laufzeit"), clock(s.uptime.as_secs())));
    numbers.push(pair(
        tr("Last (1, 5, 15 min)"),
        [s.load.one, s.load.five, s.load.fifteen]
            .map(|n| decimal(n.into()))
            .join("  "),
    ));
    let mut facts = Vec::new();
    if let Some(mhz) = cpu.base_mhz {
        facts.push(pair(tr("Basistakt"), gigahertz(mhz.into())));
    }
    if let Some(mhz) = cpu.top_mhz {
        facts.push(pair(tr("Höchsttakt"), gigahertz(mhz.into())));
    }
    facts.push(pair(tr("Sockel"), cpu.sockets.to_string()));
    facts.push(pair(tr("Kerne"), cpu.cores.to_string()));
    facts.push(pair(tr("Logische Prozessoren"), cpu.threads.to_string()));
    facts.push(pair(
        tr("Virtualisierung"),
        cpu.virtualization.unwrap_or(tr("Nicht verfügbar")),
    ));
    for (level, size) in &cpu.caches {
        facts.push(pair(
            &format!("{} L{level}", tr("Cache")),
            bytes(*size as f64),
        ));
    }
    Reading {
        id: "cpu".into(),
        title: "CPU".into(),
        now,
        model: cpu.model.clone(),
        plots: vec![Plot {
            label: tr("Auslastung").into(),
            unit: Unit::Percent,
            values: [s.cpu.total, 0.],
        }],
        numbers,
        facts,
        parts: vec![],
    }
}

fn memory(s: &Snapshot) -> Option<Reading> {
    let m = &s.memory;
    if m.total == 0 {
        return None;
    }
    let total = m.total as f32;
    let used = 100. * m.used as f32 / total;
    let free = m.free as f32 / total;
    let cache = (m.cached as f32 / total).min(1. - free);
    let mut plots = vec![Plot {
        label: tr("Belegung").into(),
        unit: Unit::Percent,
        values: [used, 0.],
    }];
    let mut numbers = vec![
        pair(tr("In Verwendung"), bytes(m.used as f64)),
        pair(tr("Verfügbar"), bytes(m.available as f64)),
        pair(tr("Im Cache"), bytes(m.cached as f64)),
        pair(tr("Frei"), bytes(m.free as f64)),
        pair(tr("Gemeinsam genutzt"), bytes(m.shared as f64)),
    ];
    if m.swap_total > 0 {
        numbers.push(pair(
            tr("Ausgelagert"),
            format!(
                "{} / {}",
                bytes(m.swap_used as f64),
                bytes(m.swap_total as f64)
            ),
        ));
        plots.push(Plot {
            label: tr("Auslagerung").into(),
            unit: Unit::Percent,
            values: [100. * m.swap_used as f32 / m.swap_total as f32, 0.],
        });
    }
    Some(Reading {
        id: "mem".into(),
        title: tr("Arbeitsspeicher").into(),
        now: format!(
            "{} / {} ({used:.0} %)",
            bytes(m.used as f64),
            bytes(m.total as f64)
        ),
        model: bytes(m.total as f64),
        plots,
        numbers,
        facts: vec![],
        parts: vec![
            ((1. - free - cache).max(0.), tr("In Verwendung")),
            (cache, tr("Im Cache")),
            (free, tr("Frei")),
        ],
    })
}

/// Whether `device` is the disk `name` or a partition of it.
fn lies_on(device: &str, name: &str) -> bool {
    let device = device.strip_prefix("/dev/").unwrap_or(device);
    device.strip_prefix(name).is_some_and(|rest| {
        rest.trim_start_matches('p')
            .chars()
            .all(|c| c.is_ascii_digit())
    })
}

fn disks(s: &Snapshot, known: &mut HashMap<String, DriveInfo>) -> Vec<Reading> {
    known.retain(|name, _| s.disk_io.iter().any(|d| d.name == *name));
    let mut out = Vec::new();
    for (i, io) in s.disk_io.iter().enumerate() {
        let info = known
            .entry(io.name.clone())
            .or_insert_with(|| DriveInfo::read(&io.name));
        let kind = if info.removable {
            tr("Wechseldatenträger")
        } else if info.rotational {
            tr("Festplatte")
        } else {
            "SSD"
        };
        let mut facts = vec![
            pair(tr("Gerät"), io.name.clone()),
            pair(tr("Typ"), kind),
            pair(tr("Größe"), bytes(info.size as f64)),
        ];
        for d in s.disks.iter().filter(|d| lies_on(&d.device, &io.name)) {
            facts.push(pair(
                &d.mount_point.to_string_lossy(),
                format!("{} / {}", bytes(d.used as f64), bytes(d.total as f64)),
            ));
        }
        out.push(Reading {
            id: format!("disk:{}", io.name),
            title: format!("{} {i}", tr("Datenträger")),
            now: format!("{kind}  {:.0} %", io.busy_percent),
            model: info.model.clone().unwrap_or_else(|| io.name.clone()),
            plots: vec![
                Plot {
                    label: tr("Aktive Zeit").into(),
                    unit: Unit::Percent,
                    values: [io.busy_percent.min(100.), 0.],
                },
                Plot {
                    label: format!("{} / {}", tr("Lesen"), tr("Schreiben")),
                    unit: Unit::Speed,
                    values: [io.read_per_sec as f32, io.write_per_sec as f32],
                },
            ],
            numbers: vec![
                pair(tr("Aktive Zeit"), percent(io.busy_percent.into())),
                pair(tr("Lesen"), format!("{}/s", bytes(io.read_per_sec))),
                pair(tr("Schreiben"), format!("{}/s", bytes(io.write_per_sec))),
                pair(tr("Gelesen"), bytes(io.read_total as f64)),
                pair(tr("Geschrieben"), bytes(io.written_total as f64)),
            ],
            facts,
            parts: vec![],
        });
    }
    out
}

fn links(s: &Snapshot) -> Vec<Reading> {
    let mut out = Vec::new();
    for n in s.network.iter().filter(|n| !n.loopback) {
        let info = LinkInfo::read(&n.name);
        let mut facts = vec![
            pair(tr("Anschluss"), n.name.clone()),
            pair(
                tr("Verbindung"),
                if info.connected {
                    tr("Verbunden")
                } else {
                    tr("Getrennt")
                },
            ),
        ];
        if let Some(speed) = info.speed {
            facts.push(pair(tr("Tempo der Verbindung"), format!("{speed} Mbit/s")));
        }
        for a in &info.addresses {
            let label = if a.is_ipv4() { "IPv4" } else { "IPv6" };
            facts.push(pair(label, a.to_string()));
        }
        let now = if info.connected {
            format!("↓ {}/s  ↑ {}/s", bytes(n.rx_per_sec), bytes(n.tx_per_sec))
        } else {
            tr("Getrennt").to_owned()
        };
        out.push((
            !info.connected,
            Reading {
                id: format!("net:{}", n.name),
                title: if info.wireless {
                    tr("WLAN").to_owned()
                } else {
                    "Ethernet".to_owned()
                },
                now,
                model: n.name.clone(),
                plots: vec![Plot {
                    label: format!("{} / {}", tr("Empfangen"), tr("Senden")),
                    unit: Unit::Speed,
                    values: [n.rx_per_sec as f32, n.tx_per_sec as f32],
                }],
                numbers: vec![
                    pair(tr("Empfangen"), format!("{}/s", bytes(n.rx_per_sec))),
                    pair(tr("Senden"), format!("{}/s", bytes(n.tx_per_sec))),
                    pair(tr("Insgesamt empfangen"), bytes(n.rx_total as f64)),
                    pair(tr("Insgesamt gesendet"), bytes(n.tx_total as f64)),
                ],
                facts,
                parts: vec![],
            },
        ));
    }
    // What carries data comes before sockets without a cable.
    out.sort_by_key(|(off, _)| *off);
    out.into_iter().map(|(_, r)| r).collect()
}

fn graphics(s: &Snapshot) -> Vec<Reading> {
    s.gpus
        .iter()
        .enumerate()
        .map(|(i, g)| {
            let busy = f32::from(g.busy_percent);
            let mut numbers = vec![pair(tr("Auslastung"), percent(busy.into()))];
            if let (Some(used), Some(total)) = (g.vram_used, g.vram_total) {
                numbers.push(pair(
                    tr("Grafikspeicher"),
                    format!("{} / {}", bytes(used as f64), bytes(total as f64)),
                ));
            }
            Reading {
                id: format!("gpu:{}", g.card),
                title: format!("{} {i}", tr("Grafik")),
                now: Unit::Percent.label(busy),
                model: g.driver.as_deref().unwrap_or(&g.card).to_owned(),
                plots: vec![Plot {
                    label: tr("Auslastung").into(),
                    unit: Unit::Percent,
                    values: [busy, 0.],
                }],
                numbers,
                facts: vec![],
                parts: vec![],
            }
        })
        .collect()
}

/// Everything warm or turning in one card, led by the warmest.
fn heat(s: &Snapshot) -> Option<Reading> {
    let mut numbers = Vec::new();
    let mut top = f32::MIN;
    for sensor in &s.sensors {
        let value = match sensor.kind {
            SensorKind::Temperature { celsius, .. } => {
                top = top.max(celsius);
                Unit::Temperature.label(celsius)
            }
            SensorKind::Fan { rpm } => format!("{rpm} {}", tr("U/min")),
        };
        numbers.push(pair(&sensor.label, value));
    }
    (top > f32::MIN).then(|| Reading {
        id: "heat".into(),
        title: tr("Temperatur").into(),
        now: Unit::Temperature.label(top),
        model: String::new(),
        plots: vec![Plot {
            label: tr("Wärmste Stelle").into(),
            unit: Unit::Temperature,
            values: [top, 0.],
        }],
        numbers,
        facts: vec![],
        parts: vec![],
    })
}

/// All devices in the order of the cards.
pub fn readings(s: &Snapshot, hardware: &mut Hardware) -> Vec<Reading> {
    let processor = hardware.cpu.get_or_insert_with(Processor::read);
    let mut out = vec![cpu(s, processor)];
    out.extend(memory(s));
    out.extend(disks(s, &mut hardware.drives));
    out.extend(links(s));
    out.extend(graphics(s));
    out.extend(heat(s));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_devices_leave_no_card() {
        let mut snapshot = Snapshot::default();
        let mut hardware = Hardware::default();
        let rows = readings(&snapshot, &mut hardware);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "cpu");
        snapshot.memory.total = 100;
        snapshot.memory.free = 25;
        snapshot.memory.cached = 25;
        snapshot.memory.used = 60;
        let rows = readings(&snapshot, &mut hardware);
        assert_eq!(rows[1].plots[0].values, [60., 0.]);
        let shares: Vec<f32> = rows[1].parts.iter().map(|p| p.0).collect();
        assert_eq!(shares, [0.5, 0.25, 0.25]);
    }

    #[test]
    fn partitions_belong_to_their_disk() {
        assert!(lies_on("/dev/sda1", "sda"));
        assert!(lies_on("/dev/nvme0n1p2", "nvme0n1"));
        assert!(!lies_on("/dev/sdab1", "sda"));
    }
}
