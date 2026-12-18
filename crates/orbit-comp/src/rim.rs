// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Scrolling in circles along the rim of a touchpad. The service
//! `orbit-touchpadd` tells about circles; here they become scrolling, and
//! the pointer stays where it is meanwhile.

use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use orbit_settings::{CircleScroll, TouchpadUse};
use orbit_touchpad::message::{Event, Wanted, SOCKET};
use smithay::backend::input::{Axis, AxisSource, InputTime};
use smithay::input::pointer::AxisFrame;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{Interest, Mode, PostAction, RegistrationToken};
use tracing::{debug, info};

use crate::backend::Backend;
use crate::state::Comp;

/// Pixels for an angle of one radian; a whole round is about half a page.
const REACH: f64 = 80.0;

const AGAIN: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct Rim {
    retries: u8,
    service: Option<(Wanted, RegistrationToken)>,
    /// A finger goes round; the pointer rests.
    pub turning: bool,
}

/// Where the service listens. Tests and headless runs name a place, since
/// they have no touchpad.
fn place(comp: &Comp) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("ORBIT_TOUCHPAD_SOCKET") {
        return Some(path.into());
    }
    matches!(comp.backend, Backend::Udev(_)).then(|| SOCKET.into())
}

impl Comp {
    /// Asks the service for circles, as the settings want it.
    pub fn follow_touchpad(&mut self) {
        let touchpad = &self.settings.input.touchpad;
        let wanted = match touchpad.circle_scroll {
            _ if touchpad.enabled == TouchpadUse::Never => None,
            CircleScroll::Automatic => Some(Wanted::Round),
            CircleScroll::On => Some(Wanted::All),
            CircleScroll::Off => None,
        };
        if self.rim.service.as_ref().map(|s| s.0) == wanted {
            return;
        }
        if let Some((_, token)) = self.rim.service.take() {
            self.lh.remove(token);
            self.circle(Event::End);
        }
        let (Some(wanted), Some(place)) = (wanted, place(self)) else {
            return;
        };
        let connected = UnixStream::connect(&place).and_then(|mut s| {
            s.write_all(format!("{wanted}\n").as_bytes())?;
            s.set_nonblocking(true)?;
            Ok(s)
        });
        let stream = match connected {
            Ok(s) => {
                self.rim.retries = 0;
                s
            }
            Err(e) => {
                if self.rim.retries < 3 {
                    self.rim.retries += 1;
                    self.follow_touchpad_later();
                }
                debug!(place = %place.display(), "no circles on the touchpad: {e}");
                return;
            }
        };
        let mut rest = Vec::new();
        let inserted = self.lh.insert_source(
            Generic::new(stream, Interest::READ, Mode::Level),
            move |_, stream, comp| {
                let mut buf = [0u8; 1024];
                let mut reader: &UnixStream = stream;
                match reader.read(&mut buf) {
                    Ok(0) => {
                        info!("the touchpad service ended");
                        comp.rim.service = None;
                        comp.circle(Event::End);
                        comp.follow_touchpad_later();
                        return Ok(PostAction::Remove);
                    }
                    Ok(n) => rest.extend_from_slice(&buf[..n]),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                    Err(e) => {
                        debug!("touchpad connection lost: {e}");
                        comp.rim.service = None;
                        comp.circle(Event::End);
                        comp.follow_touchpad_later();
                        return Ok(PostAction::Remove);
                    }
                }
                while let Some(end) = rest.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = rest.drain(..=end).collect();
                    if let Ok(event) = String::from_utf8_lossy(&line).parse() {
                        comp.circle(event);
                    }
                }
                Ok(PostAction::Continue)
            },
        );
        if let Ok(token) = inserted {
            self.rim.service = Some((wanted, token));
        }
    }

    /// After an update the service is back in a moment.
    fn follow_touchpad_later(&mut self) {
        let timer = Timer::from_duration(AGAIN);
        let added = self.lh.insert_source(timer, |_, _, comp| {
            comp.follow_touchpad();
            TimeoutAction::Drop
        });
        if added.is_err() {
            debug!("cannot wait for the touchpad service");
        }
    }

    fn circle(&mut self, event: Event) {
        let frame = AxisFrame::new(InputTime::now()).source(AxisSource::Finger);
        let frame = match event {
            Event::Begin => {
                self.rim.turning = true;
                return;
            }
            Event::Turn(angle) => {
                self.activity();
                let factor = self.settings.input.touchpad.scroll_speed;
                frame.value(Axis::Vertical, angle * REACH * factor)
            }
            Event::End => {
                if !std::mem::take(&mut self.rim.turning) {
                    return;
                }
                frame.stop(Axis::Vertical)
            }
        };
        if let Some(pointer) = self.seat.get_pointer() {
            pointer.axis(self, frame);
            pointer.frame(self);
        }
    }
}
