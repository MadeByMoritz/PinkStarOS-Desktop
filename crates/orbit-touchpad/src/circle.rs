// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Telling circles along the rim from everything else a finger does.

use std::f64::consts::PI;

use crate::message::Event;

/// A finger has to touch down this far outside (the rim is at 1) ...
const START: f64 = 0.68;
/// ... and stay at least this far outside until it counts as a circle. After
/// that it may cut corners as much as it likes, but not cross the middle.
const STAY: f64 = 0.55;
const MIDDLE: f64 = 0.2;
/// So far it has to go along the rim, in radians.
const DECIDE: f64 = 0.16;
/// Going inwards or outwards by more than this first is no circle.
const ASTRAY: f64 = 0.16;
/// Between two reports nobody turns this far; the finger was lost.
const JUMP: f64 = 1.2;

/// The part of a touchpad that feels, in the units of the device.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pad {
    pub x: (f64, f64),
    pub y: (f64, f64),
    /// Width divided by height in real life.
    pub aspect: f64,
}

impl Pad {
    /// Square ones are made for round touchpads; others are wider.
    pub fn is_round(&self) -> bool {
        (0.9..=1.12).contains(&self.aspect)
    }

    /// The place of a finger with the middle at 0 and the rim at 1. On a
    /// wide touchpad the circle is stretched with it.
    fn place(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let part = |v: f64, (from, to): (f64, f64)| {
            let half = (to - from) / 2.0;
            if half > 0.0 {
                (v - from - half) / half
            } else {
                0.0
            }
        };
        (part(x, self.x), part(y, self.y))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Up,
    /// Down at the rim; where it began and how far it went round.
    Maybe {
        radius: f64,
        angle: f64,
        turned: f64,
    },
    Circle {
        angle: f64,
    },
    /// Something else until the finger lifts.
    Other,
}

/// Follows the fingers on one touchpad.
#[derive(Debug, Clone)]
pub struct Circle {
    pad: Pad,
    state: State,
}

/// The way from one angle to another, the short way round.
fn between(from: f64, to: f64) -> f64 {
    let mut d = (to - from) % (2.0 * PI);
    if d > PI {
        d -= 2.0 * PI;
    } else if d < -PI {
        d += 2.0 * PI;
    }
    d
}

impl Circle {
    pub fn new(pad: Pad) -> Self {
        Self {
            pad,
            state: State::Up,
        }
    }

    /// The state of the touchpad after a report: where the finger is, if
    /// exactly one is down. `None` for no finger and for several.
    pub fn report(&mut self, finger: Option<(f64, f64)>) -> Option<Event> {
        let was = self.state;
        let Some(at) = finger else {
            self.state = State::Up;
            return matches!(was, State::Circle { .. }).then_some(Event::End);
        };
        let (x, y) = self.pad.place(at);
        let radius = x.hypot(y);
        // The y axis points down, so this counts clockwise.
        let angle = y.atan2(x);
        match was {
            State::Up => {
                self.state = if radius >= START {
                    State::Maybe {
                        radius,
                        angle,
                        turned: 0.0,
                    }
                } else {
                    State::Other
                };
                None
            }
            State::Maybe {
                radius: began,
                angle: last,
                turned,
            } => {
                let step = between(last, angle);
                let turned = turned + step;
                if step.abs() > JUMP || radius < STAY || (radius - began).abs() > ASTRAY {
                    self.state = State::Other;
                    None
                } else if turned.abs() >= DECIDE {
                    self.state = State::Circle { angle };
                    Some(Event::Begin)
                } else {
                    self.state = State::Maybe {
                        radius: began,
                        angle,
                        turned,
                    };
                    None
                }
            }
            State::Circle { angle: last } => {
                let step = between(last, angle);
                if radius < MIDDLE || step.abs() > JUMP {
                    // Near the middle angles mean nothing.
                    self.state = State::Other;
                    return Some(Event::End);
                }
                self.state = State::Circle { angle };
                (step != 0.0).then_some(Event::Turn(step))
            }
            State::Other => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAD: Pad = Pad {
        x: (0.0, 1000.0),
        y: (0.0, 1000.0),
        aspect: 1.0,
    };

    fn at(radius: f64, degrees: f64) -> Option<(f64, f64)> {
        let a = degrees.to_radians();
        Some((
            500.0 + 500.0 * radius * a.cos(),
            500.0 + 500.0 * radius * a.sin(),
        ))
    }

    fn run(path: impl IntoIterator<Item = Option<(f64, f64)>>) -> Vec<Event> {
        let mut c = Circle::new(PAD);
        path.into_iter().filter_map(|p| c.report(p)).collect()
    }

    fn turned(events: &[Event]) -> f64 {
        events
            .iter()
            .map(|e| if let Event::Turn(a) = e { *a } else { 0.0 })
            .sum()
    }

    #[test]
    fn a_round_scrolls_all_the_way() {
        // One and a half rounds, over the place where the angle jumps.
        let path = (0..=180).map(|i| at(0.85, f64::from(i) * 3.0 + 90.0));
        let events = run(path.chain([None]));
        assert_eq!(events.first(), Some(&Event::Begin));
        assert_eq!(events.last(), Some(&Event::End));
        let want = 540f64.to_radians();
        assert!((turned(&events) - want).abs() < 0.25, "{}", turned(&events));
        // The other way round counts down.
        let back = run((0..100).map(|i| at(0.85, f64::from(i) * -3.0)));
        assert!(turned(&back) < -4.0);
    }

    #[test]
    fn pointing_stays_pointing() {
        // From the middle to the rim and then along it.
        let out = (0..20).map(|i| at(0.05 * f64::from(i), 10.0));
        let along = (0..60).map(|i| at(0.95, 10.0 + 3.0 * f64::from(i)));
        assert_eq!(run(out.chain(along)), []);
        // From the rim straight across.
        assert_eq!(run((0..40).map(|i| at(0.9 - 0.04 * f64::from(i), 0.0))), []);
        // A straight line near the edge leaves the rim, too.
        let line = (0..50).map(|i| Some((90.0, 250.0 - 4.0 * f64::from(i))));
        assert!(run(line).len() < 50);
    }

    #[test]
    fn jumps_cannot_capture_or_hold_the_pointer() {
        assert!(run([at(0.95, 0.), at(0.95, 130.), None]).is_empty());
        for end in [at(0.05, 80.), at(0.95, 220.)] {
            let mut c = Circle::new(PAD);
            for i in 0..20 {
                c.report(at(0.95, f64::from(i) * 4.));
            }
            assert_eq!(c.report(end), Some(Event::End));
            assert_eq!(c.report(None), None);
        }
    }

    #[test]
    fn a_second_finger_ends_it() {
        let mut c = Circle::new(PAD);
        for i in 0..20 {
            c.report(at(0.9, f64::from(i) * 4.0));
        }
        assert_eq!(c.report(None), Some(Event::End));
        assert_eq!(c.report(None), None);
    }

    #[test]
    fn a_tap_at_the_rim_is_a_tap() {
        assert_eq!(run([at(0.9, 0.0), at(0.9, 1.0), at(0.91, 1.0), None]), []);
    }

    #[test]
    fn only_square_touchpads_are_round() {
        assert!(PAD.is_round());
        assert!(!Pad { aspect: 1.6, ..PAD }.is_round());
    }
}
