// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! When to warn about an empty battery or a full drive. Every warning comes
//! once when things get worse, not again and again.

use std::collections::HashMap;

use orbit_i18n::{language, tr, Language};
use orbit_system::messages::Message;
use orbit_system::power::{BatteryState, DeviceBattery, DeviceKind, PowerState, WarningLevel};

use super::status::{duration_text, percent};

const BATTERY: &str = "battery";
const GIB: u64 = 1 << 30;

/// What to do with the message called by the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Show(String, Message),
    Close(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    #[default]
    Fine,
    Low,
    Critical,
}

impl From<WarningLevel> for Level {
    fn from(w: WarningLevel) -> Self {
        match w {
            WarningLevel::Low => Level::Low,
            WarningLevel::Critical | WarningLevel::Action => Level::Critical,
            _ => Level::Fine,
        }
    }
}

/// Space on a drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Space {
    /// Where it is mounted.
    pub path: String,
    pub total: u64,
    pub free: u64,
}

impl Space {
    fn level(&self) -> Level {
        // A twentieth of a small stick is little, of a large drive a lot.
        if self.free < GIB.min(self.total / 100) {
            Level::Critical
        } else if self.free < (5 * GIB).min(self.total / 20) {
            Level::Low
        } else {
            Level::Fine
        }
    }
}

fn size_text(bytes: u64) -> String {
    if bytes < GIB {
        return format!("{} MiB", bytes >> 20);
    }
    let text = format!("{:.1} GiB", bytes as f64 / GIB as f64);
    match language() {
        Language::German => text.replace('.', ","),
        Language::English => text,
    }
}

/// Remembers what was told already.
#[derive(Debug, Default)]
pub struct Warner {
    told: HashMap<String, Level>,
}

/// What to call a device with a battery.
pub fn device_name(d: &DeviceBattery) -> &str {
    if !d.name.is_empty() {
        return &d.name;
    }
    match d.kind {
        DeviceKind::Mouse => tr("Maus"),
        DeviceKind::Keyboard => tr("Tastatur"),
        DeviceKind::Audio => tr("Kopfhörer"),
        DeviceKind::Phone => tr("Telefon"),
        _ => tr("Gerät"),
    }
}

impl Warner {
    /// Notes the level and says whether it got worse.
    fn worse(&mut self, key: &str, now: Level) -> bool {
        let old = self.told.get(key).copied().unwrap_or_default();
        self.told.insert(key.to_owned(), now);
        now > old
    }

    /// Takes a message back once its reason is gone.
    fn over(&mut self, key: &str, steps: &mut Vec<Step>) {
        if self.told.remove(key).is_some_and(|l| l > Level::Fine) {
            steps.push(Step::Close(key.to_owned()));
        }
    }

    pub fn power(&mut self, p: &PowerState) -> Vec<Step> {
        let mut steps = Vec::new();
        match p.battery.as_ref().filter(|_| p.on_battery) {
            Some(b) if Level::from(b.warning) > Level::Fine => {
                let level = Level::from(b.warning);
                if self.worse(BATTERY, level) {
                    let pct = percent(b.percentage / 100.0);
                    let left = match b.time_to_empty {
                        Some(d) => {
                            tr!(
                                "Noch {pct}, etwa {dauer}.",
                                pct = pct,
                                dauer = duration_text(d)
                            )
                        }
                        None => tr!("Noch {pct}.", pct = pct),
                    };
                    let critical = level == Level::Critical;
                    let (title, icon, hint) = if critical {
                        (
                            tr("Akku gleich leer"),
                            "battery-caution",
                            tr("Jetzt ans Netzteil, sonst schaltet sich das Gerät ab."),
                        )
                    } else {
                        (
                            tr("Akku fast leer"),
                            "battery-low",
                            tr("Bald ans Netzteil anschließen."),
                        )
                    };
                    let message = Message {
                        icon: icon.to_owned(),
                        title: title.to_owned(),
                        body: format!("{left} {hint}"),
                        critical,
                    };
                    steps.push(Step::Show(BATTERY.to_owned(), message));
                }
            }
            _ => self.over(BATTERY, &mut steps),
        }

        for d in &p.devices {
            let charging = matches!(d.state, BatteryState::Charging | BatteryState::Full);
            let level = if charging {
                Level::Fine
            } else {
                Level::from(d.warning)
            };
            if level == Level::Fine {
                self.over(&d.id, &mut steps);
            } else if self.worse(&d.id, level) {
                let message = Message {
                    icon: "battery-low".to_owned(),
                    title: tr!("{geraet}: Akku fast leer", geraet = device_name(d)),
                    body: tr!("Noch {pct}.", pct = percent(d.percentage / 100.0)),
                    critical: false,
                };
                steps.push(Step::Show(d.id.clone(), message));
            }
        }
        steps
    }

    pub fn drives(&mut self, drives: &[Space]) -> Vec<Step> {
        let mut steps = Vec::new();
        for d in drives {
            let key = format!("drive:{}", d.path);
            let level = d.level();
            if level == Level::Fine {
                self.over(&key, &mut steps);
            } else if self.worse(&key, level) {
                let free = size_text(d.free);
                let title = if level == Level::Critical {
                    tr("Kein Platz mehr auf dem Laufwerk")
                } else {
                    tr("Wenig Platz auf dem Laufwerk")
                };
                let message = Message {
                    icon: "drive-harddisk".to_owned(),
                    title: title.to_owned(),
                    body: tr!(
                        "Auf {pfad} sind noch {frei} frei. Einstellungen, Speicher zeigt, was den Platz belegt.",
                        pfad = d.path,
                        frei = free
                    ),
                    critical: level == Level::Critical,
                };
                steps.push(Step::Show(key, message));
            }
        }
        steps
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_system::power::Battery;

    fn state(percentage: f64, warning: WarningLevel, on_battery: bool) -> PowerState {
        PowerState {
            battery: Some(Battery {
                percentage,
                warning,
                ..Battery::default()
            }),
            on_battery,
            ..PowerState::default()
        }
    }

    #[test]
    fn the_battery_warns_once_for_each_level() {
        let mut w = Warner::default();
        assert!(w.power(&state(40.0, WarningLevel::None, true)).is_empty());
        let low = w.power(&state(20.0, WarningLevel::Low, true));
        let [Step::Show(_, m)] = low.as_slice() else {
            panic!("{low:?}");
        };
        assert_eq!((m.title.as_str(), m.critical), ("Akku fast leer", false));
        assert!(m.body.starts_with("Noch 20 %"), "{}", m.body);
        assert!(w.power(&state(19.0, WarningLevel::Low, true)).is_empty());
        let last = w.power(&state(5.0, WarningLevel::Critical, true));
        assert!(matches!(last.as_slice(), [Step::Show(_, m)] if m.critical));
        // Plugged in: the message goes, and the next time warns again.
        let plugged = w.power(&state(5.0, WarningLevel::None, false));
        assert_eq!(plugged, [Step::Close(BATTERY.into())]);
        assert!(w.power(&state(6.0, WarningLevel::None, false)).is_empty());
        assert_eq!(w.power(&state(5.0, WarningLevel::Critical, true)).len(), 1);
    }

    #[test]
    fn devices_warn_by_name() {
        let mut w = Warner::default();
        let mouse = |warning, state| PowerState {
            devices: vec![DeviceBattery {
                id: "/m".into(),
                kind: DeviceKind::Mouse,
                percentage: 10.0,
                warning,
                state,
                ..DeviceBattery::default()
            }],
            ..PowerState::default()
        };
        let steps = w.power(&mouse(WarningLevel::Low, BatteryState::Discharging));
        assert!(
            matches!(steps.as_slice(), [Step::Show(_, m)] if m.title == "Maus: Akku fast leer")
        );
        let steps = w.power(&mouse(WarningLevel::Low, BatteryState::Charging));
        assert_eq!(steps, [Step::Close("/m".into())]);
    }

    #[test]
    fn drives_warn_when_they_run_full() {
        let mut w = Warner::default();
        let at = |free| {
            [Space {
                path: "/".into(),
                total: 110 * GIB,
                free,
            }]
        };
        assert!(w.drives(&at(6 * GIB)).is_empty());
        assert_eq!(w.drives(&at(4 * GIB)).len(), 1);
        assert!(w.drives(&at(3 * GIB)).is_empty());
        assert!(matches!(w.drives(&at(0)).as_slice(), [Step::Show(_, m)] if m.critical));
        assert!(matches!(
            w.drives(&at(50 * GIB)).as_slice(),
            [Step::Close(_)]
        ));
    }
}
