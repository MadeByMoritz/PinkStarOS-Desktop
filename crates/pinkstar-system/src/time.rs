// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Time zone and clock (timedated), system locale and keyboard (localed),
//! and the list of time zones from tzdata.
//!
//! timedated and localed are started on demand by the bus and quit when
//! idle. The module starts them once for the first snapshot, keeps that
//! snapshot while they are gone and refreshes when they come back, which is
//! exactly when something could have changed.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use crate::{
    dbus::{self, Activation},
    runtime::{Ctx, StateCell},
    ActionId, Availability, Error, Event,
};

const TIMEDATE: &str = "org.freedesktop.timedate1";
const TIMEDATE_PATH: &str = "/org/freedesktop/timedate1";
const LOCALE: &str = "org.freedesktop.locale1";
const LOCALE_PATH: &str = "/org/freedesktop/locale1";

/// Snapshot of the time module.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TimeState {
    /// Whether timedated can be reached.
    pub timedate: Availability,
    /// IANA zone name such as `Europe/Berlin`.
    pub timezone: String,
    /// The hardware clock runs in local time.
    pub local_rtc: bool,
    /// Network time can be switched on.
    pub can_ntp: bool,
    /// Network time is on.
    pub ntp: bool,
    /// The clock is synchronized. timedated sends no change signal for this
    /// value; it is refreshed whenever timedated reports anything else.
    pub ntp_synchronized: bool,
    /// Whether localed can be reached.
    pub locale_service: Availability,
    /// System locale assignments such as `LANG=de_DE.UTF-8`.
    pub locale: Vec<String>,
    /// System keyboard layout(s), comma separated.
    pub x11_layout: String,
    /// Keyboard model.
    pub x11_model: String,
    /// Layout variant(s).
    pub x11_variant: String,
    /// XKB options.
    pub x11_options: String,
    /// Console keymap.
    pub vconsole_keymap: String,
}

impl TimeState {
    /// Value of the `LANG` assignment.
    pub fn lang(&self) -> Option<&str> {
        self.locale.iter().find_map(|l| l.strip_prefix("LANG="))
    }
}

/// One entry of the tzdata zone table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeZone {
    /// IANA name, e.g. `Europe/Berlin`.
    pub name: String,
    /// ISO 3166 country codes the zone is used in.
    pub country_codes: Vec<String>,
    /// Latitude and longitude in ISO 6709 form.
    pub coordinates: String,
    /// Remark from the table, often a region.
    pub comment: String,
}

/// Directory of the time zone database (`TZDIR` or the standard path).
pub fn zoneinfo_dir() -> PathBuf {
    std::env::var_os("TZDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/share/zoneinfo"))
}

/// Parses a `zone1970.tab` or `zone.tab` file.
pub fn parse_zone_table(text: &str) -> Vec<TimeZone> {
    let mut zones: Vec<TimeZone> = text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| {
            let mut cols = l.split('\t');
            let codes = cols.next()?;
            let coordinates = cols.next()?;
            let name = cols.next()?;
            Some(TimeZone {
                name: name.to_owned(),
                country_codes: codes.split(',').map(str::to_owned).collect(),
                coordinates: coordinates.to_owned(),
                comment: cols.next().unwrap_or("").to_owned(),
            })
        })
        .collect();
    zones.sort_by(|a, b| a.name.cmp(&b.name));
    zones
}

/// All zones of the tzdata table in `dir`, sorted by name, plus `UTC`.
/// Empty if tzdata is not installed.
pub fn timezones_in(dir: &Path) -> Vec<TimeZone> {
    let text = std::fs::read_to_string(dir.join("zone1970.tab"))
        .or_else(|_| std::fs::read_to_string(dir.join("zone.tab")))
        .unwrap_or_default();
    let mut zones = parse_zone_table(&text);
    if !zones.is_empty() && !zones.iter().any(|z| z.name == "UTC") {
        zones.push(TimeZone {
            name: "UTC".into(),
            country_codes: Vec::new(),
            coordinates: String::new(),
            comment: String::new(),
        });
    }
    zones
}

/// All zones of the system's tzdata.
pub fn timezones() -> Vec<TimeZone> {
    timezones_in(&zoneinfo_dir())
}

/// Handle of the time module.
#[derive(Clone)]
pub struct Time {
    ctx: Ctx,
    state: Arc<StateCell<TimeState>>,
}

impl Time {
    pub(crate) fn start(ctx: &Ctx, enabled: bool) -> Self {
        let this = Self {
            ctx: ctx.clone(),
            state: StateCell::new(TimeState::default(), ctx.events().clone(), Event::Time),
        };
        if let (true, Some(conn)) = (enabled, ctx.system()) {
            let s = this.state.clone();
            let down = s.clone();
            ctx.spawn(
                "timedated",
                dbus::supervise(
                    conn.clone(),
                    &[TIMEDATE],
                    Activation::OnDemand,
                    move || down.update(|st| st.timedate = Availability::Unavailable),
                    move |conn, _, owner| {
                        let s = s.clone();
                        async move {
                            dbus::watch_props(
                                &conn,
                                &owner,
                                TIMEDATE,
                                TIMEDATE_PATH,
                                TIMEDATE,
                                |p| {
                                    s.update(|st| {
                                        st.timedate = Availability::Available;
                                        st.timezone = p.string("Timezone");
                                        st.local_rtc = p.bool("LocalRTC");
                                        st.can_ntp = p.bool("CanNTP");
                                        st.ntp = p.bool("NTP");
                                        st.ntp_synchronized = p.bool("NTPSynchronized");
                                    })
                                },
                            )
                            .await
                        }
                    },
                ),
            );
            let s = this.state.clone();
            let down = s.clone();
            ctx.spawn(
                "localed",
                dbus::supervise(
                    conn,
                    &[LOCALE],
                    Activation::OnDemand,
                    move || down.update(|st| st.locale_service = Availability::Unavailable),
                    move |conn, _, owner| {
                        let s = s.clone();
                        async move {
                            dbus::watch_props(&conn, &owner, LOCALE, LOCALE_PATH, LOCALE, |p| {
                                s.update(|st| {
                                    st.locale_service = Availability::Available;
                                    st.locale = p.strs("Locale");
                                    st.x11_layout = p.string("X11Layout");
                                    st.x11_model = p.string("X11Model");
                                    st.x11_variant = p.string("X11Variant");
                                    st.x11_options = p.string("X11Options");
                                    st.vconsole_keymap = p.string("VConsoleKeymap");
                                })
                            })
                            .await
                        }
                    },
                ),
            );
        }
        this
    }

    /// Current snapshot.
    pub fn state(&self) -> TimeState {
        self.state.get()
    }

    fn call<B>(
        &self,
        name: &'static str,
        dest: &'static str,
        path: &'static str,
        method: &'static str,
        body: B,
    ) -> ActionId
    where
        B: serde::Serialize + zbus::DynamicType + Send + Sync + 'static,
    {
        let conn = self.ctx.system();
        self.ctx.action(name, async move {
            let conn = conn.ok_or(Error::Unavailable)?;
            dbus::call_interactive::<_, ()>(&conn, dest, path, dest, method, &body).await?;
            Ok(())
        })
    }

    /// Sets the system time zone.
    pub fn set_timezone(&self, zone: &str) -> ActionId {
        self.call(
            "set-timezone",
            TIMEDATE,
            TIMEDATE_PATH,
            "SetTimezone",
            (zone.to_owned(), true),
        )
    }

    /// Switches network time synchronization.
    pub fn set_ntp(&self, on: bool) -> ActionId {
        self.call("set-ntp", TIMEDATE, TIMEDATE_PATH, "SetNTP", (on, true))
    }

    /// Sets the clock; only allowed while network time is off.
    pub fn set_time(&self, time: SystemTime) -> ActionId {
        let usec = match time.duration_since(SystemTime::UNIX_EPOCH) {
            Ok(d) => i64::try_from(d.as_micros()).unwrap_or(i64::MAX),
            Err(e) => -i64::try_from(e.duration().as_micros()).unwrap_or(i64::MAX),
        };
        self.call(
            "set-time",
            TIMEDATE,
            TIMEDATE_PATH,
            "SetTime",
            (usec, false, true),
        )
    }

    /// Sets the system locale, e.g. `["LANG=de_DE.UTF-8"]`.
    pub fn set_locale(&self, assignments: Vec<String>) -> ActionId {
        self.call(
            "set-locale",
            LOCALE,
            LOCALE_PATH,
            "SetLocale",
            (assignments, true),
        )
    }

    /// Sets the system keyboard layout; localed also derives the console
    /// keymap from it.
    pub fn set_keyboard(
        &self,
        layout: &str,
        model: &str,
        variant: &str,
        options: &str,
    ) -> ActionId {
        self.call(
            "set-keyboard",
            LOCALE,
            LOCALE_PATH,
            "SetX11Keyboard",
            (
                layout.to_owned(),
                model.to_owned(),
                variant.to_owned(),
                options.to_owned(),
                true,
                true,
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_zone_tables() {
        let text = "# comment\nAD\t+4230+00131\tEurope/Andorra\nAE,OM\t+2518+05518\tAsia/Dubai\tCrozet\n\n";
        let zones = parse_zone_table(text);
        assert_eq!(zones.len(), 2);
        assert_eq!(zones[0].name, "Asia/Dubai");
        assert_eq!(
            zones[0].country_codes,
            vec!["AE".to_owned(), "OM".to_owned()]
        );
        assert_eq!(zones[0].comment, "Crozet");
        assert_eq!(zones[1].comment, "");
    }

    #[test]
    fn reads_tables_from_dir() -> std::io::Result<()> {
        let tmp = tempfile::tempdir()?;
        assert!(timezones_in(tmp.path()).is_empty());
        std::fs::write(
            tmp.path().join("zone.tab"),
            "DE\t+5230+01322\tEurope/Berlin\n",
        )?;
        let zones = timezones_in(tmp.path());
        assert_eq!(zones.len(), 2);
        assert!(zones.iter().any(|z| z.name == "UTC"));
        Ok(())
    }

    #[test]
    fn lang_lookup() {
        let s = TimeState {
            locale: vec!["LC_TIME=C".into(), "LANG=de_DE.UTF-8".into()],
            ..Default::default()
        };
        assert_eq!(s.lang(), Some("de_DE.UTF-8"));
    }
}
