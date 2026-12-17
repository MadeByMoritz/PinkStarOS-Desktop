// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Unlocking with a finger, next to the password and never instead of it.
//!
//! A PAM conversation of its own ([`SERVICE`]) waits for the finger on a
//! thread, so the field for the password stays usable all the time. After
//! too many wrong fingers only the password is left until the next lock.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use orbit_auth::pam::PamFactory;
use orbit_auth::{Event, FailureReason, Transaction, TransactionOptions};

/// `/etc/pam.d/orbit-lock-finger`.
pub const SERVICE: &str = "orbit-lock-finger";
const PAM: &str = "/etc/pam.d";
/// Ending sooner than this is no timeout but something that is missing.
const SOON: Duration = Duration::from_secs(3);
const PAUSE: Duration = Duration::from_secs(1);
/// So often in a row something may be wrong, for example after waking up.
const PATIENCE: u32 = 5;

/// What the lock screen hears of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    /// A finger can be put on the sensor.
    Ready,
    /// That was not the right one, or not clear enough.
    Missed,
    /// Enough: only the password is left.
    Refused,
    /// The sensor is gone.
    Gone,
    Matched,
}

/// Whether the system is set up to ask for the finger here. If it already
/// does so before every password, asking twice would make both wait.
fn set_up(pam: &Path) -> bool {
    let common = std::fs::read_to_string(pam.join("common-auth")).unwrap_or_default();
    let asked = common
        .lines()
        .any(|l| !l.trim_start().starts_with('#') && l.contains("pam_fprintd"));
    pam.join(SERVICE).is_file() && !asked
}

/// Whether there is a sensor that knows a finger of the user.
fn known() -> bool {
    matches!(orbit_auth::finger::reader(),
        orbit_auth::finger::Reader::Ready(fingers) if !fingers.is_empty())
}

/// Waits for a finger of `user` on a thread of its own.
pub fn watch(
    factory: Arc<dyn PamFactory>,
    user: String,
    tell: impl Fn(News) + Send + 'static,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("orbit-lock-finger".into())
        .spawn(move || {
            if set_up(Path::new(PAM)) && known() {
                wait(&factory, &user, &tell, PAUSE);
            }
        })
        .map(drop)
}

fn wait(factory: &Arc<dyn PamFactory>, user: &str, tell: &dyn Fn(News), pause: Duration) {
    let mut troubles = 0;
    tell(News::Ready);
    while troubles < PATIENCE {
        let since = Instant::now();
        let options = TransactionOptions::unlock(SERVICE, user);
        match ask(Transaction::start(factory.clone(), options), tell) {
            Ok(()) => return tell(News::Matched),
            Err(FailureReason::ServiceUnavailable) if since.elapsed() >= SOON => troubles = 0,
            Err(FailureReason::ServiceUnavailable) => {
                troubles += 1;
                std::thread::sleep(pause);
            }
            // Whatever else is wrong, the password will tell.
            Err(_) => return tell(News::Refused),
        }
    }
    tell(News::Gone);
}

fn ask(mut t: Transaction, tell: &dyn Fn(News)) -> Result<(), FailureReason> {
    loop {
        match t.next_event() {
            Ok(Event::Finished(result)) => {
                return result.map(drop).map_err(|failure| {
                    tracing::info!(%failure, "no finger");
                    failure.reason
                })
            }
            Ok(Event::Error(_)) => tell(News::Missed),
            // Nobody types here, so there is no answer to give.
            Ok(Event::Prompt { .. }) => t.cancel(),
            Ok(_) => {}
            Err(_) => return Err(FailureReason::ServiceUnavailable),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use orbit_auth::pam::{
        Converse, CredAction, Item, MockAccount, MockPam, Pam, PamError, PamErrorKind,
    };

    #[test]
    fn a_question_for_a_password_is_never_answered() {
        let pam = MockPam::new(
            vec![MockAccount::new("alice", "geheim")],
            Duration::from_millis(5),
        );
        let heard = Mutex::new(Vec::new());
        wait(
            &(Arc::new(pam) as Arc<dyn PamFactory>),
            "alice",
            &|n| heard.lock().unwrap().push(n),
            Duration::ZERO,
        );
        let heard = heard.into_inner().unwrap();
        assert_eq!(heard.first(), Some(&News::Ready));
        assert!(!heard.contains(&News::Matched));
        assert_eq!(heard.last(), Some(&News::Refused));
    }

    /// A sensor that does what the list says, one entry for each round.
    struct Sensor(Arc<Mutex<Vec<Does>>>);

    /// Messages, then how it ends.
    type Does = (Vec<&'static str>, Option<PamErrorKind>);

    struct Round {
        conv: Box<dyn Converse>,
        does: Does,
    }

    impl PamFactory for Sensor {
        fn start(
            &self,
            service: &str,
            user: Option<&str>,
            conv: Box<dyn Converse>,
        ) -> Result<Box<dyn Pam>, PamError> {
            assert_eq!((service, user), (SERVICE, Some("alice")));
            let does = self.0.lock().unwrap().remove(0);
            Ok(Box::new(Round { conv, does }))
        }
    }

    impl Pam for Round {
        fn set_item(&mut self, _: Item<'_>) -> Result<(), PamError> {
            Ok(())
        }
        fn user(&self) -> Option<String> {
            Some("alice".into())
        }
        fn authenticate(&mut self, _: bool) -> Result<(), PamError> {
            for text in &self.does.0 {
                let _ = self.conv.error(text);
            }
            match self.does.1 {
                Some(kind) => Err(PamError::new(kind, "x")),
                None => Ok(()),
            }
        }
        fn acct_mgmt(&mut self, _: bool) -> Result<(), PamError> {
            Ok(())
        }
        fn chauthtok(&mut self, _: bool) -> Result<(), PamError> {
            Ok(())
        }
        fn setcred(&mut self, _: CredAction) -> Result<(), PamError> {
            Ok(())
        }
        fn open_session(&mut self) -> Result<(), PamError> {
            Ok(())
        }
        fn close_session(&mut self) -> Result<(), PamError> {
            Ok(())
        }
        fn putenv(&mut self, _: &str, _: &str) -> Result<(), PamError> {
            Ok(())
        }
        fn env(&self) -> Vec<(String, String)> {
            Vec::new()
        }
    }

    fn rounds(list: Vec<Does>) -> (Vec<News>, usize) {
        let left = Arc::new(Mutex::new(list));
        let heard = Mutex::new(Vec::new());
        wait(
            &(Arc::new(Sensor(left.clone())) as Arc<dyn PamFactory>),
            "alice",
            &|n| heard.lock().unwrap().push(n),
            Duration::ZERO,
        );
        let left = left.lock().unwrap().len();
        (heard.into_inner().unwrap(), left)
    }

    #[test]
    fn the_right_finger_unlocks_also_after_a_wrong_one() {
        let gone = Some(PamErrorKind::AuthinfoUnavail);
        let (heard, left) = rounds(vec![(vec![], gone), (vec!["no match"], None)]);
        assert_eq!(heard, [News::Ready, News::Missed, News::Matched]);
        assert_eq!(left, 0);
    }

    #[test]
    fn too_many_wrong_fingers_end_it() {
        let wrong = (vec!["no"; 3], Some(PamErrorKind::MaxTries));
        let (heard, left) = rounds(vec![wrong, (vec![], None)]);
        assert_eq!(heard.last(), Some(&News::Refused));
        assert!(!heard.contains(&News::Matched));
        assert_eq!(left, 1, "nobody asks the sensor again");
    }

    #[test]
    fn a_missing_sensor_is_not_asked_forever() {
        let gone = (vec![], Some(PamErrorKind::AuthinfoUnavail));
        let (heard, left) = rounds(vec![gone; 9]);
        assert_eq!(heard, [News::Ready, News::Gone]);
        assert_eq!(left, 9 - PATIENCE as usize);
    }

    #[test]
    fn needs_its_service_and_no_second_question() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(!set_up(tmp.path()));
        std::fs::write(tmp.path().join(SERVICE), "").unwrap();
        assert!(set_up(tmp.path()));
        let common = tmp.path().join("common-auth");
        std::fs::write(&common, "# pam_fprintd.so\nauth required pam_unix.so\n").unwrap();
        assert!(set_up(tmp.path()));
        std::fs::write(
            &common,
            "auth [success=2 default=ignore] pam_fprintd.so max-tries=1\n",
        )
        .unwrap();
        assert!(!set_up(tmp.path()));
    }
}
