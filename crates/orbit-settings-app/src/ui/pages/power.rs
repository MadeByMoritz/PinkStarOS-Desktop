// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Battery, power profile and the idle times for locking and the screen.

use orbit_i18n::tr;
use orbit_kit::layout::Axis;
use orbit_kit::widgets::{Button, ComboBox, Image, Label, ProgressBar, Radio, RadioGroup};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_settings::DesktopSettings;
use orbit_system::power::{
    Battery, BatteryState, ChargeHistory, DeviceBattery, DeviceKind, PowerProfile, PowerState,
};

use super::{min_width, set_choice, set_disabled, set_hidden, set_text, Ctx, Page};
use crate::backend::{logind, Done, Job};
use crate::model::format;
use crate::ui::form::Builder;

/// Keys of logind for the lid on battery, on mains, and the power button.
const LID: &str = "HandleLidSwitch";
const LID_MAINS: &str = "HandleLidSwitchExternalPower";
const POWER_KEY: &str = "HandlePowerKey";

const THRESHOLDS: [u32; 8] = [0, 5, 10, 15, 20, 25, 30, 50];
const POINTS: usize = 5;

struct History {
    choice: WidgetId,
    notice: WidgetId,
    refresh: WidgetId,
    rows: [(WidgetId, WidgetId, WidgetId, WidgetId); POINTS],
    data: Vec<ChargeHistory>,
}

impl History {
    fn build(b: &mut Builder<'_>, section: WidgetId) -> Self {
        let row = b.row(section, "power.history");
        let choice = b.add(row, ComboBox::new::<&str>(&[]));
        set_hidden(b.app, choice, true);
        let notice = b.hint(row, tr("Ladestand der letzten 24 Stunden wird geladen …"));
        let rows = std::array::from_fn(|_| {
            let line = b.line(row);
            let time = b.add(line, Label::new(""));
            min_width(b.app, time, 90.0);
            let bar = b.add(line, ProgressBar::new(Some(0.0)));
            min_width(b.app, bar, 140.0);
            let value = b.add(line, Label::new(""));
            set_hidden(b.app, line, true);
            (line, time, bar, value)
        });
        let refresh = b.add(row, Button::new(tr("Verlauf aktualisieren")));
        set_disabled(b.app, refresh, true);
        Self {
            choice,
            notice,
            refresh,
            rows,
            data: Vec::new(),
        }
    }

    fn show(&self, app: &mut App, index: usize, h24: bool) {
        let samples = self
            .data
            .get(index)
            .map_or(&[][..], |v| v.samples.as_slice());
        set_text(
            app,
            self.notice,
            if samples.is_empty() {
                tr("UPower liefert für die letzten 24 Stunden keine Messwerte.")
            } else {
                tr("Messwerte der letzten 24 Stunden")
            },
        );
        // Use actual readings, including both ends, without interpolating gaps.
        let count = samples.len().min(POINTS);
        for (i, &(line, time, bar, value)) in self.rows.iter().enumerate() {
            set_hidden(app, line, i >= count);
            if i >= count {
                continue;
            }
            let (stamp, level) = samples[i * (samples.len() - 1) / count.saturating_sub(1).max(1)];
            let utc = i64::from(stamp);
            let local = utc + i64::from(crate::backend::clock::utc_offset(utc).unwrap_or(0));
            let (hour, minute, second) = format::time_of_day(local);
            set_text(app, time, &format::clock(hour, minute, second, h24, false));
            set_text(app, value, &format::percent(level / 100.0));
            app.with_widget::<ProgressBar, _>(bar, |w, c| w.set_value(c, Some(level / 100.0)));
        }
    }
}

/// Idle times offered, in minutes; 0 is never.
const MINUTES: [u32; 8] = [0, 1, 2, 5, 10, 15, 30, 60];

pub fn battery_text(b: &Battery) -> String {
    let pct = format!("{:.0} %", b.percentage.clamp(0.0, 100.0));
    let left = |d: Option<std::time::Duration>| d.map(|d| format::duration(d.as_secs()));
    match b.state {
        BatteryState::Charging => match left(b.time_to_full) {
            Some(t) => tr!(
                "{stand}, wird geladen, voll in {dauer}",
                stand = pct,
                dauer = t
            ),
            None => tr!("{stand}, wird geladen", stand = pct),
        },
        BatteryState::Discharging => match left(b.time_to_empty) {
            Some(t) => tr!("{stand}, reicht noch {dauer}", stand = pct, dauer = t),
            None => pct,
        },
        BatteryState::Full => tr!("{stand}, voll geladen", stand = pct),
        BatteryState::PendingCharge => {
            tr!("{stand}, angeschlossen, lädt gerade nicht", stand = pct)
        }
        _ => pct,
    }
}

/// Name of a device with a battery; some do not tell theirs.
pub fn device_name(d: &DeviceBattery) -> String {
    if !d.name.is_empty() {
        return d.name.clone();
    }
    match d.kind {
        DeviceKind::Mouse => tr("Maus"),
        DeviceKind::Keyboard => tr("Tastatur"),
        DeviceKind::Phone => tr("Telefon"),
        DeviceKind::Tablet => tr("Zeichentablett"),
        DeviceKind::Gamepad => tr("Gamepad"),
        DeviceKind::Touchpad => tr("Touchpad"),
        DeviceKind::Audio => tr("Kopfhörer"),
        DeviceKind::Other => tr("Gerät"),
    }
    .to_owned()
}

/// Charge of a device in the words of the battery.
fn device_battery(d: &DeviceBattery) -> Battery {
    Battery {
        percentage: d.percentage,
        state: d.state,
        ..Battery::default()
    }
}

/// The battery icon for a charge: the shell with its level and the face
/// that goes with it, in steps of ten percent.
pub fn battery_icon(b: &Battery) -> String {
    let level = ((b.percentage.clamp(0.0, 100.0) / 10.0).round() as u32) * 10;
    let charging = matches!(
        b.state,
        BatteryState::Charging | BatteryState::PendingCharge
    );
    if charging {
        format!("battery-level-{level}-charging")
    } else {
        format!("battery-level-{level}")
    }
}

pub fn profile_label(p: &PowerProfile) -> String {
    match p {
        PowerProfile::PowerSaver => tr("Energiesparen").into(),
        PowerProfile::Balanced => tr("Ausgewogen").into(),
        PowerProfile::Performance => tr("Leistung").into(),
        PowerProfile::Other(name) => name.clone(),
    }
}

/// Index of the offered time closest to `m`.
pub fn minutes_index(m: u32) -> usize {
    MINUTES
        .iter()
        .enumerate()
        .min_by_key(|(_, x)| x.abs_diff(m))
        .map_or(0, |(i, _)| i)
}

/// What decides the layout of the page; values within it change in place.
fn shape(p: &PowerState) -> Shape {
    let profiles = if p.profiles.is_available() {
        p.available_profiles.clone()
    } else {
        Vec::new()
    };
    let devices = p.devices.iter().map(|d| d.id.clone()).collect();
    (p.battery.is_some(), profiles, devices)
}

/// Battery of the machine, profiles on offer, devices with a battery.
type Shape = (bool, Vec<PowerProfile>, Vec<String>);

#[derive(Default)]
pub struct Power {
    shape: Shape,
    /// Icon and text of the devices with a battery, in their order.
    devices: Vec<(WidgetId, WidgetId)>,
    icon: Option<WidgetId>,
    bar: Option<WidgetId>,
    battery: Option<WidgetId>,
    profile: Option<WidgetId>,
    saver: Option<WidgetId>,
    thresholds: Vec<u32>,
    history: Option<History>,
    lock: Option<WidgetId>,
    screen_off: Option<WidgetId>,
    suspend_battery: Option<WidgetId>,
    suspend_mains: Option<WidgetId>,
    /// Choices of what logind does, with its keys.
    handling: Vec<(&'static str, WidgetId)>,
}

impl Power {
    fn show_handling(&self, app: &mut App, cx: &Ctx<'_>) {
        let h = cx.backend.snap.handling.clone().unwrap_or_default();
        for (key, id) in &self.handling {
            let value = match *key {
                LID => &h.lid,
                // Nothing of its own means what holds on battery.
                LID_MAINS => h
                    .lid_plugged_in
                    .as_ref()
                    .map_or(&h.lid, |_| &h.lid_plugged_in),
                _ => &h.power_key,
            };
            let at = logind::ACTIONS
                .iter()
                .position(|a| value.as_deref() == Some(a));
            set_choice(app, *id, at);
            set_disabled(app, *id, value.is_none());
        }
    }
}

impl Page for Power {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let state = cx.backend.snap.power.clone();
        self.shape = shape(&state);
        self.icon = None;
        self.bar = None;
        self.battery = None;
        self.profile = None;
        self.saver = None;
        self.history = None;

        let s = b.section(page, tr("Energie"));
        let row = b.row(s, "power.battery");
        match &state.battery {
            Some(bat) => {
                let line = b.line(row);
                self.icon = Some(b.add(line, Image::icon(&battery_icon(bat), 32.0)));
                let bar = b.add(line, ProgressBar::new(Some(bat.percentage / 100.0)));
                min_width(b.app, bar, 240.0);
                self.bar = Some(bar);
                self.battery = Some(b.add(row, Label::new(&battery_text(bat))));
            }
            None if state.upower.is_available() => {
                b.hint(row, tr("Dieses Gerät hat keinen Akku."));
            }
            None => {
                b.hint(row, tr("Der Energiedienst (UPower) läuft nicht."));
            }
        }

        self.devices.clear();
        if !state.devices.is_empty() {
            let row = b.row(s, "power.devices");
            for d in &state.devices {
                let line = b.line(row);
                let charge = device_battery(d);
                let icon = b.add(line, Image::icon(&battery_icon(&charge), 24.0));
                let name = b.add(line, Label::new(&device_name(d)));
                min_width(b.app, name, 200.0);
                let text = b.add(line, Label::new(&battery_text(&charge)));
                self.devices.push((icon, text));
            }
        }

        let row = b.row(s, "power.profile");
        if self.shape.1.is_empty() {
            b.hint(
                row,
                tr("Energieprofile sind auf diesem System nicht verfügbar."),
            );
        } else {
            let group = b.add(row, RadioGroup::new(Axis::Vertical));
            let active = self
                .shape
                .1
                .iter()
                .position(|p| Some(p) == state.active_profile.as_ref());
            for (i, p) in self.shape.1.iter().enumerate() {
                b.add(
                    group,
                    Radio::new(&profile_label(p)).checked(Some(i) == active),
                );
            }
            b.app
                .with_widget::<RadioGroup, _>(group, |w, c| w.select(c, active));
            self.profile = Some(group);
        }

        let idle = cx.load::<DesktopSettings>().idle;
        if state.battery.is_some() {
            let row = b.row(s, "power.saver");
            self.thresholds = THRESHOLDS.to_vec();
            if !self.thresholds.contains(&idle.saver_below) {
                self.thresholds.push(idle.saver_below);
                self.thresholds.sort_unstable();
            }
            let labels: Vec<String> = self
                .thresholds
                .iter()
                .map(|n| {
                    if *n == 0 {
                        tr("Aus").into()
                    } else {
                        format!("{n} %")
                    }
                })
                .collect();
            let at = self
                .thresholds
                .iter()
                .position(|n| *n == idle.saver_below)
                .unwrap_or(0);
            let saver = b.add(row, ComboBox::new(&labels).selected(at));
            let supported = self.shape.1.contains(&PowerProfile::PowerSaver);
            set_disabled(b.app, saver, !supported && idle.saver_below == 0);
            self.saver = Some(saver);
            b.hint(row, if supported {
                tr("Nur im Akkubetrieb. Am Netzteil gilt wieder das vorherige Profil. Eine manuelle Auswahl hat Vorrang.")
            } else {
                tr("Das Profil „Energiesparen“ ist nicht verfügbar.")
            });
            self.history = Some(History::build(b, s));
            cx.out.jobs.push(Job::LoadCharge);
        }
        let labels: Vec<String> = MINUTES.iter().map(|m| format::minutes(*m)).collect();
        let s = b.section(page, tr("Sperren und Bildschirm"));
        let row = b.row(s, "power.screen_off");
        self.screen_off = Some(b.add(
            row,
            ComboBox::new(&labels).selected(minutes_index(idle.screen_off_after_minutes)),
        ));
        let row = b.row(s, "power.lock");
        self.lock = Some(b.add(
            row,
            ComboBox::new(&labels).selected(minutes_index(idle.lock_after_minutes)),
        ));
        b.hint(
            row,
            tr("Gezählt ab der letzten Eingabe mit Maus oder Tastatur. Videos und Präsentationen halten beides auf."),
        );
        let row = b.row(s, "power.lock_sleep");
        b.text(
            row,
            tr("Vor der Bereitschaft und dem Ruhezustand wird der Bildschirm immer gesperrt, auch beim Zuklappen."),
        );

        let s = b.section(page, tr("Bereitschaft"));
        if state.battery.is_some() {
            let row = b.row(s, "power.suspend_battery");
            let at = minutes_index(idle.suspend_on_battery_after_minutes);
            self.suspend_battery = Some(b.add(row, ComboBox::new(&labels).selected(at)));
        }
        let row = b.row(s, "power.suspend_mains");
        let at = minutes_index(idle.suspend_plugged_in_after_minutes);
        self.suspend_mains = Some(b.add(row, ComboBox::new(&labels).selected(at)));
        b.hint(
            row,
            tr("Das Gerät schläft nach dieser Zeit ohne Eingabe ein, außer ein Video oder eine Übertragung läuft."),
        );

        let s = b.section(page, tr("Tasten und Deckel"));
        let actions: Vec<String> = logind::ACTIONS
            .iter()
            .map(|a| logind::action_label(a))
            .collect();
        self.handling.clear();
        for (row_key, key) in [
            ("power.lid", LID),
            ("power.lid_mains", LID_MAINS),
            ("power.power_key", POWER_KEY),
        ] {
            if key == LID_MAINS && state.battery.is_none() {
                continue;
            }
            let row = b.row(s, row_key);
            self.handling
                .push((key, b.add(row, ComboBox::new(&actions))));
        }
        b.hint(
            s,
            tr("Gilt für alle Benutzer des Geräts; ändern braucht das Passwort eines Administrators."),
        );
        self.show_handling(b.app, cx);
        if cx.backend.snap.handling.is_none() {
            cx.out.jobs.push(Job::LoadHandling);
        }
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        match &a.kind {
            ActionKind::Selected(Some(i)) if src == self.saver => {
                if let Some(&n) = self.thresholds.get(*i) {
                    cx.save::<DesktopSettings>(|d| d.idle.saver_below = n);
                    let saved = cx.load::<DesktopSettings>().idle.saver_below;
                    set_choice(
                        app,
                        a.source,
                        self.thresholds.iter().position(|v| *v == saved),
                    );
                }
            }
            ActionKind::Selected(Some(i))
                if self.history.as_ref().is_some_and(|h| h.choice == a.source) =>
            {
                if let Some(h) = &self.history {
                    h.show(app, *i, cx.load::<DesktopSettings>().panel.clock_24h);
                }
            }
            ActionKind::Clicked if self.history.as_ref().is_some_and(|h| h.refresh == a.source) => {
                set_disabled(app, a.source, true);
                cx.out.jobs.push(Job::LoadCharge);
            }
            ActionKind::Selected(Some(i)) if src == self.profile => {
                if let Some(p) = self.shape.1.get(*i).cloned() {
                    let r = cx.backend.set_profile(p);
                    cx.changed(r);
                }
            }
            ActionKind::Selected(Some(i)) if src == self.lock => {
                let m = MINUTES.get(*i).copied().unwrap_or(0);
                cx.save::<DesktopSettings>(|d| d.idle.lock_after_minutes = m);
            }
            ActionKind::Selected(Some(i)) if src == self.screen_off => {
                let m = MINUTES.get(*i).copied().unwrap_or(0);
                cx.save::<DesktopSettings>(|d| d.idle.screen_off_after_minutes = m);
            }
            ActionKind::Selected(Some(i)) if src == self.suspend_battery => {
                let m = MINUTES.get(*i).copied().unwrap_or(0);
                cx.save::<DesktopSettings>(|d| d.idle.suspend_on_battery_after_minutes = m);
            }
            ActionKind::Selected(Some(i)) if src == self.suspend_mains => {
                let m = MINUTES.get(*i).copied().unwrap_or(0);
                cx.save::<DesktopSettings>(|d| d.idle.suspend_plugged_in_after_minutes = m);
            }
            ActionKind::Selected(Some(i)) => {
                let Some((key, _)) = self.handling.iter().find(|(_, id)| Some(*id) == src) else {
                    return false;
                };
                if let Some(value) = logind::ACTIONS.get(*i) {
                    cx.out.jobs.push(Job::SetHandling(vec![(*key, *value)]));
                }
            }
            _ => return false,
        }
        true
    }

    fn done(&mut self, app: &mut App, cx: &mut Ctx<'_>, done: &Done) {
        if let (Some(h), Done::Charge(data)) = (&mut self.history, done) {
            h.data.clone_from(data);
            let names: Vec<_> = data.iter().map(|d| d.name.clone()).collect();
            set_hidden(app, h.choice, names.len() < 2);
            app.with_widget::<ComboBox, _>(h.choice, |w, c| {
                w.set_items(c, &names, (!names.is_empty()).then_some(0))
            });
            set_disabled(app, h.refresh, false);
            h.show(app, 0, cx.load::<DesktopSettings>().panel.clock_24h);
        }
        if let Done::HandlingSet(result) = done {
            if let Err(e) = result {
                cx.note(e.clone());
            }
            self.show_handling(app, cx);
        }
    }

    fn refresh(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        self.show_handling(app, cx);
        let state = &cx.backend.snap.power;
        if shape(state) != self.shape {
            cx.out.rebuild = true;
            return;
        }
        if let (Some(bat), Some(bar), Some(label)) = (&state.battery, self.bar, self.battery) {
            let v = bat.percentage / 100.0;
            app.with_widget::<ProgressBar, _>(bar, |w, c| w.set_value(c, Some(v)));
            set_text(app, label, &battery_text(bat));
            if let Some(icon) = self.icon {
                let name = battery_icon(bat);
                app.with_widget::<Image, _>(icon, |w, c| w.set_icon(c, &name));
            }
        }
        for (d, (icon, text)) in state.devices.iter().zip(&self.devices) {
            let charge = device_battery(d);
            set_text(app, *text, &battery_text(&charge));
            let name = battery_icon(&charge);
            app.with_widget::<Image, _>(*icon, |w, c| w.set_icon(c, &name));
        }
        if let Some(group) = self.profile {
            let active = self
                .shape
                .1
                .iter()
                .position(|p| Some(p) == state.active_profile.as_ref());
            app.with_widget::<RadioGroup, _>(group, |w, c| {
                if w.selected() != active {
                    w.select(c, active);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_icon_follows_level_and_charging() {
        let mut b = battery(BatteryState::Discharging);
        assert_eq!(battery_icon(&b), "battery-level-80");
        b.percentage = 64.0;
        assert_eq!(battery_icon(&b), "battery-level-60");
        b.percentage = 3.0;
        assert_eq!(battery_icon(&b), "battery-level-0");
        b.percentage = 100.0;
        b.state = BatteryState::Charging;
        assert_eq!(battery_icon(&b), "battery-level-100-charging");
    }

    fn battery(state: BatteryState) -> Battery {
        Battery {
            percentage: 78.4,
            state,
            time_to_empty: Some(Duration::from_secs(3 * 3600 + 12 * 60)),
            time_to_full: None,
            icon_name: String::new(),
            warning: Default::default(),
        }
    }

    #[test]
    fn battery_lines_read_naturally() {
        assert_eq!(
            battery_text(&battery(BatteryState::Discharging)),
            "78 %, reicht noch 3 Std. 12 Min."
        );
        assert_eq!(
            battery_text(&battery(BatteryState::Charging)),
            "78 %, wird geladen"
        );
        assert_eq!(
            battery_text(&battery(BatteryState::Full)),
            "78 %, voll geladen"
        );
    }

    #[test]
    fn idle_times_snap_to_the_offered_ones() {
        assert_eq!(minutes_index(0), 0);
        assert_eq!(minutes_index(5), 3);
        assert_eq!(minutes_index(7), 3);
        assert_eq!(minutes_index(500), MINUTES.len() - 1);
    }

    #[test]
    fn profiles_have_german_names() {
        assert_eq!(profile_label(&PowerProfile::Balanced), "Ausgewogen");
        assert_eq!(profile_label(&PowerProfile::Other("x".into())), "x");
    }
}
