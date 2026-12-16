// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The on-screen display at the bottom centre: what it shows and when it
//! fades out. Volume and brightness come from comparing system snapshots,
//! so a change from the keyboard, the panel or another program shows the
//! same way; the first snapshot after start never shows anything.

use pinkstar_i18n::tr;
use std::time::{Duration, Instant};

/// How long the display stays after the last change.
pub const SHOW: Duration = Duration::from_millis(1500);
/// Fade out time.
pub const FADE: Duration = Duration::from_millis(160);

#[derive(Debug, Clone, PartialEq)]
pub enum OsdKind {
    Volume { level: f64, muted: bool },
    Microphone { muted: bool },
    Brightness(f64),
    Layout(String),
    CapsLock(bool),
}

impl OsdKind {
    pub fn icon(&self) -> String {
        match self {
            OsdKind::Volume { level, muted } => {
                super::status::volume_icon(*level, *muted).to_owned()
            }
            OsdKind::Microphone { muted: true } => "microphone-sensitivity-muted".into(),
            OsdKind::Microphone { muted: false } => "microphone-sensitivity-high".into(),
            OsdKind::Brightness(v) if *v < 0.34 => "display-brightness-low".into(),
            OsdKind::Brightness(v) if *v < 0.67 => "display-brightness-medium".into(),
            OsdKind::Brightness(_) => "display-brightness-high".into(),
            OsdKind::Layout(_) => "input-keyboard".into(),
            OsdKind::CapsLock(_) => "caps-lock".into(),
        }
    }

    /// Bar fill from 0 to 1, if this kind has a bar.
    pub fn level(&self) -> Option<f64> {
        match self {
            OsdKind::Volume { level, muted } => {
                Some(if *muted { 0.0 } else { level.clamp(0.0, 1.5) })
            }
            OsdKind::Brightness(v) => Some(v.clamp(0.0, 1.0)),
            _ => None,
        }
    }

    pub fn text(&self) -> String {
        match self {
            OsdKind::Volume { muted: true, .. } => tr("Stumm").into(),
            OsdKind::Volume { level, .. } => super::status::percent(*level),
            OsdKind::Microphone { muted: true } => tr("Mikrofon stumm").into(),
            OsdKind::Microphone { muted: false } => tr("Mikrofon an").into(),
            OsdKind::Brightness(v) => super::status::percent(*v),
            OsdKind::Layout(l) => tr!("Tastatur: {belegung}", belegung = l.to_uppercase()),
            OsdKind::CapsLock(true) => tr("Feststelltaste an").into(),
            OsdKind::CapsLock(false) => tr("Feststelltaste aus").into(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Osd {
    shown: Option<(OsdKind, Instant)>,
    quiet_until: Option<Instant>,
    last_volume: Option<(f64, bool)>,
    last_mic: Option<bool>,
    last_brightness: Option<f64>,
}

impl Osd {
    pub fn show(&mut self, kind: OsdKind, now: Instant) {
        self.shown = Some((kind, now));
    }

    /// Ignore volume and brightness changes for a while, for example while
    /// the panel's own slider is dragged.
    pub fn quiet(&mut self, until: Instant) {
        self.quiet_until = Some(until);
    }

    fn loud(&self, now: Instant) -> bool {
        self.quiet_until.is_none_or(|q| now >= q)
    }

    /// A new output volume; shows the display when it changed.
    pub fn volume(&mut self, level: f64, muted: bool, now: Instant) -> bool {
        let new = Some((level, muted));
        let prev = std::mem::replace(&mut self.last_volume, new);
        match prev {
            Some((l, m)) if (l - level).abs() > 0.004 || m != muted => {
                if self.loud(now) {
                    self.show(OsdKind::Volume { level, muted }, now);
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    pub fn microphone(&mut self, muted: bool, now: Instant) -> bool {
        let prev = self.last_mic.replace(muted);
        if prev.is_some_and(|m| m != muted) && self.loud(now) {
            self.show(OsdKind::Microphone { muted }, now);
            return true;
        }
        false
    }

    pub fn brightness(&mut self, fraction: f64, now: Instant) -> bool {
        let prev = self.last_brightness.replace(fraction);
        if prev.is_some_and(|b| (b - fraction).abs() > 0.004) && self.loud(now) {
            self.show(OsdKind::Brightness(fraction), now);
            return true;
        }
        false
    }

    pub fn current(&self) -> Option<&OsdKind> {
        self.shown.as_ref().map(|(k, _)| k)
    }

    /// Opacity now, `None` when hidden.
    pub fn opacity(&self, now: Instant, animate: bool) -> Option<f32> {
        let (_, at) = self.shown.as_ref()?;
        let age = now.saturating_duration_since(*at);
        if age < SHOW {
            return Some(1.0);
        }
        if !animate {
            return None;
        }
        let t = (age - SHOW).as_secs_f32() / FADE.as_secs_f32();
        (t < 1.0).then_some(1.0 - t)
    }

    /// Drop the display after it faded; returns the next deadline.
    pub fn tick(&mut self, now: Instant, animate: bool) -> Option<Instant> {
        let (_, at) = self.shown.as_ref()?;
        let at = *at;
        if self.opacity(now, animate).is_none() {
            self.shown = None;
            return None;
        }
        if now < at + SHOW {
            Some(at + SHOW)
        } else {
            Some(now + Duration::from_millis(16))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_snapshot_is_silent_changes_show() {
        let t = Instant::now();
        let mut o = Osd::default();
        assert!(!o.volume(0.5, false, t));
        assert!(!o.volume(0.5, false, t));
        assert!(o.volume(0.55, false, t));
        assert_eq!(o.current().map(OsdKind::text), Some("55 %".into()));
        assert!(o.volume(0.55, true, t));
        assert_eq!(o.current().and_then(OsdKind::level), Some(0.0));
        assert!(!o.brightness(0.3, t));
        assert!(o.brightness(0.4, t));
        assert_eq!(
            o.current().map(OsdKind::icon),
            Some("display-brightness-medium".into())
        );
    }

    #[test]
    fn quiet_suppresses_and_fading_ends() {
        let t = Instant::now();
        let mut o = Osd::default();
        o.volume(0.5, false, t);
        o.quiet(t + Duration::from_secs(1));
        assert!(!o.volume(0.7, false, t));
        assert!(o.volume(0.8, false, t + Duration::from_secs(2)));
        let s = t + Duration::from_secs(2);
        assert_eq!(o.opacity(s, true), Some(1.0));
        assert_eq!(o.tick(s, true), Some(s + SHOW));
        let fading = s + SHOW + FADE / 2;
        assert!(o.opacity(fading, true).is_some_and(|v| v > 0.0 && v < 1.0));
        assert_eq!(o.tick(s + SHOW + FADE, true), None);
        assert!(o.current().is_none());
        o.show(OsdKind::CapsLock(true), s);
        assert_eq!(o.opacity(s + SHOW, false), None);
    }
}
