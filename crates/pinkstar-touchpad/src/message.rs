// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What the service and the compositor say to each other: one line each over
//! a socket. The compositor opens with `all` (circles on every touchpad) or
//! `round` (only where the touchpad is round).

use std::fmt;
use std::str::FromStr;

pub const SOCKET: &str = "/run/pinkstar-touchpad.sock";

/// Which touchpads scroll in circles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    Round,
    All,
}

impl fmt::Display for Wanted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Wanted::Round => "round",
            Wanted::All => "all",
        })
    }
}

impl FromStr for Wanted {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, ()> {
        match s.trim() {
            "round" => Ok(Wanted::Round),
            "all" => Ok(Wanted::All),
            _ => Err(()),
        }
    }
}

/// What a finger does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// It goes round now: the pointer stays where it is.
    Begin,
    /// It went on by this angle in radians, clockwise counted up.
    Turn(f64),
    End,
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Event::Begin => f.write_str("begin"),
            Event::Turn(a) => write!(f, "turn {a:.5}"),
            Event::End => f.write_str("end"),
        }
    }
}

impl FromStr for Event {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, ()> {
        let s = s.trim();
        match s {
            "begin" => Ok(Event::Begin),
            "end" => Ok(Event::End),
            _ => s
                .strip_prefix("turn ")
                .and_then(|a| a.parse::<f64>().ok())
                .filter(|a| a.is_finite())
                .map(Event::Turn)
                .ok_or(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_read_back() {
        for e in [Event::Begin, Event::Turn(-0.25), Event::End] {
            assert_eq!(e.to_string().parse(), Ok(e));
        }
        assert_eq!("turn nan".parse::<Event>(), Err(()));
        assert_eq!("turn".parse::<Event>(), Err(()));
        assert_eq!("all\n".parse(), Ok(Wanted::All));
        assert_eq!(Wanted::Round.to_string().parse(), Ok(Wanted::Round));
    }
}
