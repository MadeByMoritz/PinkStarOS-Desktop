// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Help with typing and pointing (`[accessibility]` of `desktop.toml`):
//! sticky, slow and bouncing keys, the pointer on the number pad, and the
//! magnifier. The keys go through [`Keys`] before anything else sees them.

use std::time::{Duration, Instant};

use orbit_settings::access::{Access, ZOOM};
use smithay::backend::input::{ButtonState, InputTime, KeyState};
use smithay::backend::renderer::element::solid::SolidColorBuffer;
use smithay::input::keyboard::Keycode;
use smithay::output::Output;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::RegistrationToken;
use smithay::utils::{Logical, Point};
use tracing::warn;

use crate::input::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT};
use crate::state::Comp;

/// X keycodes are evdev codes plus eight.
const OFFSET: u32 = 8;
/// How often the pointer moves while a key of the number pad is held.
const MOVE_STEP: Duration = Duration::from_millis(16);
/// Factor of one step of the magnifier keys.
const ZOOM_STEP: f64 = 1.25;

/// Keys that change what others mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Modifier {
    Shift,
    Ctrl,
    Alt,
    Super,
}

fn modifier(code: u32) -> Option<Modifier> {
    Some(match code.checked_sub(OFFSET)? {
        42 | 54 => Modifier::Shift,
        29 | 97 => Modifier::Ctrl,
        56 | 100 => Modifier::Alt,
        125 | 126 => Modifier::Super,
        _ => return None,
    })
}

/// What a key of the number pad does to the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pad {
    Move(i32, i32),
    Click,
    Double,
    Hold,
    Release,
    Choose(u32),
}

fn pad(code: u32) -> Option<Pad> {
    Some(match code.checked_sub(OFFSET)? {
        71 => Pad::Move(-1, -1),
        72 => Pad::Move(0, -1),
        73 => Pad::Move(1, -1),
        75 => Pad::Move(-1, 0),
        77 => Pad::Move(1, 0),
        79 => Pad::Move(-1, 1),
        80 => Pad::Move(0, 1),
        81 => Pad::Move(1, 1),
        76 => Pad::Click,
        78 => Pad::Double,
        82 => Pad::Hold,
        83 => Pad::Release,
        98 => Pad::Choose(BTN_LEFT),
        55 => Pad::Choose(BTN_MIDDLE),
        74 => Pad::Choose(BTN_RIGHT),
        _ => return None,
    })
}

/// A key event on its way.
type Key = (u32, bool);

/// A modifier that stays down by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Latch {
    code: u32,
    /// Until it is tapped again, not just for the next key.
    locked: bool,
}

/// The state behind sticky, slow and bouncing keys.
#[derive(Debug, Default)]
pub struct Keys {
    blocked: std::collections::BTreeSet<u32>,
    /// Keys held so far, waiting to count: code and when they will.
    waiting: Vec<(u32, Instant)>,
    /// Pressed keys that were swallowed; their release is, too.
    swallowed: Vec<u32>,
    released: Vec<(u32, Instant)>,
    latched: Vec<Latch>,
    /// A modifier that is down and nothing else was pressed with it.
    alone: Option<u32>,
    /// Modifiers held by a finger.
    held: Vec<u32>,
}

impl Keys {
    // Match releases to presses even if the user edits a held key.
    fn block(&mut self, raw: u32, down: bool, disabled: bool) -> bool {
        if !down {
            return self.blocked.remove(&raw);
        }
        if disabled {
            self.blocked.insert(raw);
        }
        self.blocked.contains(&raw)
    }
    /// Takes one event and tells what goes on to the programs.
    fn feed(&mut self, access: &Access, code: u32, down: bool, now: Instant) -> Vec<Key> {
        if down {
            let bounce = Duration::from_millis(u64::from(access.bounce_keys_ms));
            let again = self
                .released
                .iter()
                .any(|(c, at)| *c == code && now.duration_since(*at) < bounce);
            if again {
                self.swallowed.push(code);
                return Vec::new();
            }
            if access.slow_keys_ms > 0 && modifier(code).is_none() {
                let wait = Duration::from_millis(u64::from(access.slow_keys_ms));
                self.waiting.push((code, now + wait));
                return Vec::new();
            }
            return self.press(access, code);
        }
        self.released.retain(|(c, _)| *c != code);
        self.released.push((code, now));
        if let Some(at) = self.swallowed.iter().position(|c| *c == code) {
            self.swallowed.remove(at);
            return Vec::new();
        }
        if let Some(at) = self.waiting.iter().position(|(c, _)| *c == code) {
            // Let go too early.
            self.waiting.remove(at);
            return Vec::new();
        }
        self.release(access, code)
    }

    /// Keys that have been held long enough by `now`.
    fn due(&mut self, access: &Access, now: Instant) -> Vec<Key> {
        let mut ready = Vec::new();
        self.waiting.retain(|(code, at)| {
            let wait = *at > now;
            if !wait {
                ready.push(*code);
            }
            wait
        });
        ready
            .into_iter()
            .flat_map(|code| self.press(access, code))
            .collect()
    }

    /// When the next waiting key counts.
    fn next(&self) -> Option<Instant> {
        self.waiting.iter().map(|(_, at)| *at).min()
    }

    fn press(&mut self, access: &Access, code: u32) -> Vec<Key> {
        if !access.sticky_keys {
            return vec![(code, true)];
        }
        if modifier(code).is_none() {
            self.alone = None;
            return vec![(code, true)];
        }
        // Two modifiers together are one combination of fingers.
        self.alone = self.held.is_empty().then_some(code);
        self.held.push(code);
        if self.latched.iter().any(|l| l.code == code) {
            // It is down already; what happens is decided on release.
            return Vec::new();
        }
        vec![(code, true)]
    }

    fn release(&mut self, access: &Access, code: u32) -> Vec<Key> {
        if !access.sticky_keys {
            return vec![(code, false)];
        }
        let Some(kind) = modifier(code) else {
            let mut out = vec![(code, false)];
            let held = &self.held;
            self.latched.retain(|l| {
                let stays = l.locked || held.contains(&l.code);
                if !stays {
                    out.push((l.code, false));
                }
                stays
            });
            return out;
        };
        self.held.retain(|c| *c != code);
        let tapped = self.alone.take() == Some(code);
        let at = self.latched.iter().position(|l| l.code == code);
        match (at, tapped) {
            // Tapped: it stays down for the next key.
            (None, true) => {
                self.latched.push(Latch {
                    code,
                    locked: false,
                });
                Vec::new()
            }
            // A second tap locks it. Super opens the start menu instead,
            // as a tap does without this help.
            (Some(at), true) if !self.latched[at].locked && kind != Modifier::Super => {
                self.latched[at].locked = true;
                Vec::new()
            }
            (Some(at), true) => {
                self.latched.remove(at);
                vec![(code, false)]
            }
            (Some(_), false) => Vec::new(),
            (None, false) => vec![(code, false)],
        }
    }

    /// Everything that is down by itself goes up, when the help is
    /// switched off.
    fn clear(&mut self) -> Vec<Key> {
        let up = self.latched.iter().map(|l| (l.code, false)).collect();
        *self = Self::default();
        up
    }
}

/// What the compositor remembers for these helpers.
#[derive(Default)]
pub struct Helpers {
    keys: Keys,
    slow_timer: Option<RegistrationToken>,
    /// Keys of the number pad that move the pointer, and since when.
    moving: Vec<(u32, i32, i32)>,
    moving_since: Option<Instant>,
    /// Button the number pad presses.
    button: Option<u32>,
    /// Magnification now; the keys change it, the settings set it.
    pub zoom: Zoom,
    /// When the screens last lit up, and what paints it.
    flash: Option<Instant>,
    pub flash_buffer: SolidColorBuffer,
    /// The screen reader for programs of other makers.
    reader: Option<std::process::Child>,
}

/// How long the light of a flash takes to fade.
const FLASH: Duration = Duration::from_millis(350);
/// Flashes that follow each other faster than this can harm people, so they
/// are left out.
const FLASH_PAUSE: Duration = Duration::from_millis(600);

/// How bright a flash is after `since`.
fn flash_light(since: Duration) -> Option<f32> {
    let left = 1.0 - since.as_secs_f32() / FLASH.as_secs_f32();
    (left > 0.0).then(|| (left * 1.4).min(1.0) * 0.6)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zoom(pub f64);

impl Default for Zoom {
    fn default() -> Self {
        Self(1.0)
    }
}

/// How far the picture moves so that the pointer stays where it is while
/// everything around it grows: at the edges the edge stays in sight.
pub fn zoom_offset(pointer: (f64, f64), zoom: f64) -> (i32, i32) {
    let move_by = |p: f64| -(p * (zoom - 1.0)).round() as i32;
    (move_by(pointer.0), move_by(pointer.1))
}

/// Steps the pointer makes after it has been moving for a while.
fn speed(since: Duration) -> f64 {
    let t = since.as_secs_f64();
    (1.0 + t * 14.0).min(18.0)
}

impl Comp {
    /// Lights the screens up for a moment.
    pub fn flash(&mut self) {
        let now = Instant::now();
        let soon = self
            .helpers
            .flash
            .is_some_and(|last| now.duration_since(last) < FLASH_PAUSE);
        if !soon {
            self.helpers.flash = Some(now);
            crate::backend::queue_redraw_all(self);
        }
    }

    /// How bright the screens are lit right now.
    pub fn flash_light(&self) -> Option<f32> {
        self.helpers.flash.and_then(|at| flash_light(at.elapsed()))
    }

    /// A program rang the bell.
    pub fn bell(&mut self) {
        if self.settings.desktop.accessibility.flash {
            self.flash();
        }
        self.ipc_broadcast(orbit_ipc::Event::Bell);
    }

    /// Feeds a key through the helpers, then to the bindings and programs.
    pub fn help_key(&mut self, code: Keycode, state: KeyState, time: InputTime) {
        let access = self.settings.desktop.accessibility.clone();
        let down = state == KeyState::Pressed;
        let raw = code.raw();
        let disabled = raw
            .checked_sub(OFFSET)
            .is_some_and(|code| self.keyboard_settings().disabled(code));
        if self.helpers.keys.block(raw, down, disabled) {
            return;
        }
        if access.mouse_keys && !self.lock.is_locked() && self.pad_key(raw, down) {
            self.activity();
            return;
        }
        let keys = self.helpers.keys.feed(&access, raw, down, Instant::now());
        self.pass_on(keys, time);
        self.wait_for_slow_keys();
    }

    fn pass_on(&mut self, keys: Vec<Key>, time: InputTime) {
        for (code, down) in keys {
            let state = if down {
                KeyState::Pressed
            } else {
                KeyState::Released
            };
            self.handle_key(Keycode::new(code), state, time);
        }
    }

    fn wait_for_slow_keys(&mut self) {
        if let Some(token) = self.helpers.slow_timer.take() {
            self.lh.remove(token);
        }
        let Some(at) = self.helpers.keys.next() else {
            return;
        };
        let timer = self
            .lh
            .insert_source(Timer::from_deadline(at), |_, _, comp| {
                comp.helpers.slow_timer = None;
                let access = comp.settings.desktop.accessibility.clone();
                let keys = comp.helpers.keys.due(&access, Instant::now());
                comp.pass_on(keys, InputTime::now());
                comp.wait_for_slow_keys();
                TimeoutAction::Drop
            });
        match timer {
            Ok(token) => self.helpers.slow_timer = Some(token),
            Err(e) => warn!("slow keys: {e}"),
        }
    }

    /// Moves or clicks with the number pad; returns whether the key was one
    /// of it.
    fn pad_key(&mut self, code: u32, down: bool) -> bool {
        let Some(what) = pad(code) else {
            return false;
        };
        let button = self.helpers.button.unwrap_or(BTN_LEFT);
        let now = InputTime::now();
        match (what, down) {
            (Pad::Move(x, y), true) => {
                let idle = self.helpers.moving.is_empty();
                if !self.helpers.moving.iter().any(|(c, ..)| *c == code) {
                    self.helpers.moving.push((code, x, y));
                }
                if idle {
                    self.helpers.moving_since = Some(Instant::now());
                    self.pad_step();
                    let timer =
                        self.lh
                            .insert_source(Timer::from_duration(MOVE_STEP), |_, _, comp| {
                                if comp.helpers.moving.is_empty() {
                                    return TimeoutAction::Drop;
                                }
                                comp.pad_step();
                                TimeoutAction::ToDuration(MOVE_STEP)
                            });
                    if let Err(e) = timer {
                        warn!("mouse keys: {e}");
                    }
                }
            }
            (Pad::Move(..), false) => self.helpers.moving.retain(|(c, ..)| *c != code),
            (Pad::Click, down) => {
                let state = if down {
                    ButtonState::Pressed
                } else {
                    ButtonState::Released
                };
                self.on_button(button, state, now);
            }
            (Pad::Double, true) => {
                for _ in 0..2 {
                    self.on_button(button, ButtonState::Pressed, now);
                    self.on_button(button, ButtonState::Released, now);
                }
            }
            (Pad::Hold, true) => self.on_button(button, ButtonState::Pressed, now),
            (Pad::Release, true) => self.on_button(button, ButtonState::Released, now),
            (Pad::Choose(b), true) => self.helpers.button = Some(b),
            (_, false) => {}
        }
        true
    }

    fn pad_step(&mut self) {
        let since = self.helpers.moving_since.map(|t| t.elapsed());
        let far = speed(since.unwrap_or_default());
        let (x, y) = self
            .helpers
            .moving
            .iter()
            .fold((0, 0), |(x, y), (_, dx, dy)| (x + dx, y + dy));
        let delta =
            Point::<f64, Logical>::from((f64::from(x.signum()) * far, f64::from(y.signum()) * far));
        self.pointer_relative(delta, delta, InputTime::now());
    }

    /// `[accessibility]` changed, or the session just began.
    pub fn follow_access(&mut self, old: &Access) {
        let new = self.settings.desktop.accessibility.clone();
        if !new.sticky_keys || new.slow_keys_ms == 0 {
            let up = self.helpers.keys.clear();
            self.pass_on(up, InputTime::now());
            self.wait_for_slow_keys();
        }
        if !new.mouse_keys {
            self.helpers.moving.clear();
        }
        if old.zoom != new.zoom || self.helpers.zoom.0 != new.zoom {
            self.set_zoom(new.zoom);
        }
        // The keyboard on the screen ends by itself with the setting.
        if new.screen_keyboard && !old.screen_keyboard && !self.greeter {
            if let Err(e) = self.spawn(&["orbit-osk".to_owned()]) {
                warn!("no keyboard on the screen: {e}");
            }
        }
        if old.colour_filter != new.colour_filter {
            self.apply_night();
        }
        // The login screen has no sound service of its own.
        if !self.greeter {
            self.run_reader(new.screen_reader);
        }
    }

    /// Orca reads the programs of other makers; our own speak by
    /// themselves.
    fn run_reader(&mut self, on: bool) {
        let running = match &mut self.helpers.reader {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => false,
        };
        if on && !running {
            let started = self
                .command(&["orca".to_owned()])
                .and_then(|mut c| c.spawn().map_err(|e| e.to_string()));
            match started {
                Ok(child) => self.helpers.reader = Some(child),
                Err(e) => warn!("no screen reader for other programs: {e}"),
            }
        } else if let Some(mut child) = self.helpers.reader.take().filter(|_| !on) {
            // It only ends on a signal; the thread collects what is left.
            let _ = child.kill();
            std::thread::spawn(move || child.wait());
        }
    }

    pub fn set_zoom(&mut self, zoom: f64) {
        // Close to nothing is nothing.
        let zoom = zoom.clamp(*ZOOM.start(), *ZOOM.end());
        let zoom = if zoom < 1.05 { 1.0 } else { zoom };
        if self.helpers.zoom.0 != zoom {
            self.helpers.zoom.0 = zoom;
            crate::backend::queue_redraw_all(self);
        }
    }

    /// One step closer (`true`) or back, or all the way back (`None`).
    pub fn step_zoom(&mut self, closer: Option<bool>) {
        let now = self.helpers.zoom.0;
        self.set_zoom(match closer {
            Some(true) => now * ZOOM_STEP,
            Some(false) => now / ZOOM_STEP,
            None => 1.0,
        });
    }

    /// How the magnifier shows `output`, in the terms of a mirrored screen;
    /// `None` without magnification or on a screen without the pointer.
    pub fn zoom_fit(&self, output: &Output) -> Option<(Output, f64, (i32, i32))> {
        let zoom = self.helpers.zoom.0;
        if zoom <= 1.0 {
            return None;
        }
        let area = self.space.output_geometry(output)?;
        let pointer = self.pointer_location();
        if !area.to_f64().contains(pointer) {
            return None;
        }
        let scale = output.current_scale().fractional_scale();
        let at = (pointer - area.loc.to_f64()).to_physical(scale);
        Some((output.clone(), zoom, zoom_offset((at.x, at.y), zoom)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flash_fades_and_ends() {
        let at = |ms| flash_light(Duration::from_millis(ms));
        assert!(at(0) > at(200) && at(200) > Some(0.0));
        assert_eq!(at(350), None);
        assert!(FLASH_PAUSE > FLASH);
    }

    const SHIFT: u32 = 42 + OFFSET;
    const CTRL: u32 = 29 + OFFSET;
    const SUPER: u32 = 125 + OFFSET;
    const A: u32 = 30 + OFFSET;

    fn sticky() -> Access {
        Access {
            sticky_keys: true,
            ..Access::default()
        }
    }

    fn tap(keys: &mut Keys, access: &Access, code: u32) -> Vec<Key> {
        let now = Instant::now();
        let mut out = keys.feed(access, code, true, now);
        out.extend(keys.feed(access, code, false, now));
        out
    }

    #[test]
    fn disabled_press_and_release_are_paired() {
        let mut keys = Keys::default();
        assert!(keys.block(49, true, true));
        assert!(keys.block(49, false, false));
        assert!(!keys.block(49, true, false));
        assert!(!keys.block(49, false, true));
    }
    #[test]
    fn without_help_keys_pass_as_they_are() {
        let (mut k, a) = (Keys::default(), Access::default());
        assert_eq!(tap(&mut k, &a, SHIFT), [(SHIFT, true), (SHIFT, false)]);
        assert_eq!(tap(&mut k, &a, A), [(A, true), (A, false)]);
    }

    #[test]
    fn a_tapped_modifier_counts_for_the_next_key() {
        let (mut k, a) = (Keys::default(), sticky());
        assert_eq!(tap(&mut k, &a, CTRL), [(CTRL, true)]);
        assert_eq!(tap(&mut k, &a, SHIFT), [(SHIFT, true)]);
        assert_eq!(
            tap(&mut k, &a, A),
            [(A, true), (A, false), (CTRL, false), (SHIFT, false)]
        );
        assert_eq!(tap(&mut k, &a, A), [(A, true), (A, false)]);
    }

    #[test]
    fn tapped_twice_it_stays_until_the_third_time() {
        let (mut k, a) = (Keys::default(), sticky());
        tap(&mut k, &a, SHIFT);
        assert_eq!(tap(&mut k, &a, SHIFT), []);
        assert_eq!(tap(&mut k, &a, A), [(A, true), (A, false)]);
        assert_eq!(tap(&mut k, &a, SHIFT), [(SHIFT, false)]);
        // Super goes up the second time, which opens the start menu.
        tap(&mut k, &a, SUPER);
        assert_eq!(tap(&mut k, &a, SUPER), [(SUPER, false)]);
    }

    #[test]
    fn held_modifiers_work_as_ever() {
        let (mut k, a) = (Keys::default(), sticky());
        let now = Instant::now();
        assert_eq!(k.feed(&a, CTRL, true, now), [(CTRL, true)]);
        assert_eq!(tap(&mut k, &a, A), [(A, true), (A, false)]);
        assert_eq!(k.feed(&a, CTRL, false, now), [(CTRL, false)]);
        tap(&mut k, &a, CTRL);
        assert_eq!(k.clear(), [(CTRL, false)]);
    }

    #[test]
    fn slow_keys_have_to_be_held() {
        let mut k = Keys::default();
        let a = Access {
            slow_keys_ms: 300,
            ..Access::default()
        };
        let t = Instant::now();
        assert_eq!(k.feed(&a, A, true, t), []);
        assert_eq!(k.feed(&a, A, false, t + Duration::from_millis(100)), []);
        assert_eq!(k.due(&a, t + Duration::from_secs(1)), []);
        assert_eq!(k.feed(&a, A, true, t), []);
        assert_eq!(k.next(), Some(t + Duration::from_millis(300)));
        assert_eq!(k.due(&a, t + Duration::from_millis(300)), [(A, true)]);
        assert_eq!(
            k.feed(&a, A, false, t + Duration::from_secs(1)),
            [(A, false)]
        );
        // Modifiers are held with others anyway.
        assert_eq!(k.feed(&a, SHIFT, true, t), [(SHIFT, true)]);
    }

    #[test]
    fn a_trembling_finger_types_once() {
        let mut k = Keys::default();
        let a = Access {
            bounce_keys_ms: 200,
            ..Access::default()
        };
        let t = Instant::now();
        let ms = Duration::from_millis;
        assert_eq!(k.feed(&a, A, true, t), [(A, true)]);
        assert_eq!(k.feed(&a, A, false, t + ms(50)), [(A, false)]);
        assert_eq!(k.feed(&a, A, true, t + ms(100)), []);
        assert_eq!(k.feed(&a, A, false, t + ms(120)), []);
        assert_eq!(k.feed(&a, A, true, t + ms(400)), [(A, true)]);
    }

    #[test]
    fn the_magnifier_keeps_the_pointer_in_place() {
        assert_eq!(zoom_offset((0.0, 0.0), 2.0), (0, 0));
        assert_eq!(zoom_offset((1920.0, 1080.0), 2.0), (-1920, -1080));
        // A point under the pointer is where it was.
        let (x, _) = zoom_offset((500.0, 10.0), 3.0);
        assert_eq!(500 * 3 + x, 500);
    }
}
