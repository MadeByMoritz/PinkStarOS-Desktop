// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Adding and removing fingerprints. Learning a finger takes as long as
//! the user does, so it has a thread of its own and can be cancelled.

use std::sync::{Mutex, PoisonError};

use orbit_auth::finger::{self, Canceller, Reader, Step, Stop, Trouble};
use orbit_i18n::tr;

#[derive(Debug, Clone)]
pub enum Order {
    Load,
    Learn(String),
    Cancel,
    Remove(String),
}

#[derive(Debug, Clone)]
pub enum Answer {
    Step(Step),
    /// It is over, with what went wrong, and these are the fingers now.
    State(Result<(), String>, Reader),
}

static RUNNING: Mutex<Option<Canceller>> = Mutex::new(None);

fn running() -> std::sync::MutexGuard<'static, Option<Canceller>> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn trouble(t: Trouble) -> &'static str {
    match t {
        Trouble::Unclear => tr("Nicht gut zu erkennen. Bitte noch einmal auflegen."),
        Trouble::TooShort => tr("Zu kurz. Bitte noch einmal auflegen."),
        Trouble::OffCentre => tr("Den Finger mittig auflegen."),
        Trouble::Lift => tr("Den Finger abheben und noch einmal auflegen."),
    }
}

fn told(result: Result<(), Stop>) -> Result<(), String> {
    let text = match result {
        Ok(()) | Err(Stop::Cancelled) => return Ok(()),
        Err(Stop::Known) => tr("Dieser Finger ist schon erfasst."),
        Err(Stop::Full) => tr("Der Sensor kann keine weiteren Finger speichern."),
        Err(Stop::Denied) => tr("Die Berechtigung fehlt."),
        Err(Stop::Busy) => tr("Ein anderes Programm benutzt gerade den Sensor."),
        Err(Stop::Failed(e)) => {
            tracing::warn!("fingerprint: {e}");
            tr("Das hat nicht geklappt. Bitte noch einmal versuchen.")
        }
    };
    Err(text.to_owned())
}

pub fn run(order: Order, tell: impl Fn(Answer) + Send + 'static) {
    let work = move || {
        let result = match order {
            Order::Load => Ok(()),
            Order::Cancel => {
                // The thread that learns tells how it ended.
                let running = running().take();
                if let Some(c) = running {
                    c.cancel();
                }
                return;
            }
            Order::Remove(finger) => told(finger::remove(&finger)),
            Order::Learn(finger) => {
                let result =
                    finger::enroll(&finger, |c| *running() = Some(c), |s| tell(Answer::Step(s)));
                running().take();
                told(result)
            }
        };
        tell(Answer::State(result, finger::reader()));
    };
    let thread = std::thread::Builder::new().name("orbit-finger".into());
    if let Err(e) = thread.spawn(work) {
        tracing::warn!("fingerprints are not available: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelling_is_no_mistake() {
        assert_eq!(told(Ok(())), Ok(()));
        assert_eq!(told(Err(Stop::Cancelled)), Ok(()));
        assert!(told(Err(Stop::Known)).is_err());
        assert!(told(Err(Stop::Failed("x".into()))).is_err());
    }
}
