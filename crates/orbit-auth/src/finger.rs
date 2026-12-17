// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Fingerprints through `fprintd`: which ones are known, adding and
//! removing them. Checking a finger is the business of PAM
//! (`pam_fprintd`), not of this module.

use std::pin::Pin;

use zbus::export::futures_core::Stream;
use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath, OwnedVariant, Variant};

const NAME: &str = "net.reactivated.Fprint";
const MANAGER: &str = "net.reactivated.Fprint.Manager";
const MANAGER_PATH: &str = "/net/reactivated/Fprint/Manager";
const DEVICE: &str = "net.reactivated.Fprint.Device";
/// Stands for whoever asks.
const MYSELF: &str = "";

/// The names `fprintd` has for fingers, the likely ones first.
pub const FINGERS: [&str; 10] = [
    "right-index-finger",
    "left-index-finger",
    "right-thumb",
    "left-thumb",
    "right-middle-finger",
    "left-middle-finger",
    "right-ring-finger",
    "left-ring-finger",
    "right-little-finger",
    "left-little-finger",
];

/// What there is to put a finger on.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Reader {
    /// `fprintd` is not installed.
    #[default]
    NoService,
    NoDevice,
    /// With the fingers known of the user.
    Ready(Vec<String>),
}

/// What happens while a finger is being learned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// One more touch was good, of so many.
    Good { done: u32, of: u32 },
    /// That one did not count.
    Again(Trouble),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    Unclear,
    TooShort,
    OffCentre,
    Lift,
}

/// Why a finger was not learned.
#[derive(Debug)]
pub enum Stop {
    Cancelled,
    /// The sensor knows this finger already.
    Known,
    /// The sensor cannot keep more.
    Full,
    Denied,
    /// Somebody else is using the sensor.
    Busy,
    Failed(String),
}

impl From<zbus::Error> for Stop {
    fn from(e: zbus::Error) -> Self {
        let name = match &e {
            zbus::Error::MethodError(name, _, _) => name.as_str(),
            zbus::Error::FDO(e) if matches!(**e, zbus::fdo::Error::AccessDenied(_)) => {
                return Stop::Denied
            }
            _ => "",
        };
        match name.rsplit('.').next() {
            Some("PermissionDenied") => Stop::Denied,
            Some("AlreadyInUse") => Stop::Busy,
            _ => Stop::Failed(e.to_string()),
        }
    }
}

/// Ends the learning from another thread.
#[derive(Debug, Clone)]
pub struct Canceller(Connection);

impl Canceller {
    pub fn cancel(self) {
        // The service lets go of the sensor when its user is gone.
        if let Err(e) = zbus::block_on(self.0.close()) {
            tracing::debug!(error = %e, "connection not closed");
        }
    }
}

fn missing(e: &zbus::Error) -> bool {
    matches!(e, zbus::Error::FDO(e) if matches!(**e, zbus::fdo::Error::ServiceUnknown(_)))
}

async fn device(conn: &Connection) -> zbus::Result<zbus::Proxy<'static>> {
    let manager = zbus::Proxy::new(conn, NAME, MANAGER_PATH, MANAGER).await?;
    let path: OwnedObjectPath = manager.call("GetDefaultDevice", &()).await?;
    zbus::Proxy::new(conn, NAME, path, DEVICE).await
}

async fn known(device: &zbus::Proxy<'_>) -> zbus::Result<Vec<String>> {
    match device.call("ListEnrolledFingers", &(MYSELF,)).await {
        Err(zbus::Error::MethodError(name, _, _))
            if name.as_str().ends_with(".NoEnrolledPrints") =>
        {
            Ok(Vec::new())
        }
        fingers => fingers,
    }
}

/// The sensor and the fingers of the current user.
pub fn reader() -> Reader {
    let found: zbus::Result<Vec<String>> = zbus::block_on(async {
        let conn = Connection::system().await?;
        known(&device(&conn).await?).await
    });
    match found {
        Ok(fingers) => Reader::Ready(fingers),
        Err(e) if missing(&e) => Reader::NoService,
        Err(e) => {
            tracing::info!(error = %e, "no fingerprint sensor");
            Reader::NoDevice
        }
    }
}

/// How a message of the service goes on: the step, whether that was the
/// last one, and with what result.
fn read(result: &str) -> Result<Option<Trouble>, Option<Stop>> {
    Ok(match result {
        "enroll-stage-passed" => None,
        "enroll-completed" => return Err(None),
        "enroll-retry-scan" => Some(Trouble::Unclear),
        "enroll-swipe-too-short" => Some(Trouble::TooShort),
        "enroll-finger-not-centered" => Some(Trouble::OffCentre),
        "enroll-remove-and-retry" => Some(Trouble::Lift),
        "enroll-duplicate" => return Err(Some(Stop::Known)),
        "enroll-data-full" => return Err(Some(Stop::Full)),
        other => return Err(Some(Stop::Failed(other.to_owned()))),
    })
}

/// Learns a finger of the current user. Hands out the way to cancel it
/// first, then tells every step. Blocks until it is over.
pub fn enroll(
    finger: &str,
    started: impl FnOnce(Canceller),
    step: impl Fn(Step),
) -> Result<(), Stop> {
    let conn = zbus::block_on(Connection::system())?;
    let (device, stages, mut signals) = zbus::block_on(async {
        let device = device(&conn).await?;
        device.call::<_, _, ()>("Claim", &(MYSELF,)).await?;
        let get = zbus::Proxy::new(
            &conn,
            NAME,
            device.path().to_owned(),
            "org.freedesktop.DBus.Properties",
        )
        .await?;
        let stages: OwnedVariant = get.call("Get", &(DEVICE, "num-enroll-stages")).await?;
        let stages = match &*stages {
            Variant::I32(n) => u32::try_from(*n).unwrap_or(0),
            _ => 0,
        };
        let rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(DEVICE)
            .member("EnrollStatus")
            .path(device.path().to_owned())
            .build()?;
        let signals = MessageStream::for_match_rule(rule, &conn, None).await?;
        device.call::<_, _, ()>("EnrollStart", &(finger,)).await?;
        zbus::Result::Ok((device, stages, signals))
    })?;
    started(Canceller(conn.clone()));
    let mut done = 0;
    let result = loop {
        let next = zbus::block_on(std::future::poll_fn(|cx| {
            Pin::new(&mut signals).poll_next(cx)
        }));
        let Some(Ok(message)) = next else {
            return Err(Stop::Cancelled);
        };
        let Ok((result, last)) = message.body().deserialize::<(String, bool)>() else {
            continue;
        };
        match read(&result) {
            Ok(None) => {
                done += 1;
                step(Step::Good { done, of: stages });
            }
            Ok(Some(trouble)) => step(Step::Again(trouble)),
            Err(None) => break Ok(()),
            Err(Some(stop)) => break Err(stop),
        }
        if last {
            break Err(Stop::Failed(result));
        }
    };
    let left = zbus::block_on(async {
        device.call::<_, _, ()>("EnrollStop", &()).await?;
        device.call::<_, _, ()>("Release", &()).await
    });
    if let Err(e) = left {
        tracing::debug!(error = %e, "sensor not released");
    }
    result
}

/// Forgets a finger of the current user.
pub fn remove(finger: &str) -> Result<(), Stop> {
    zbus::block_on(async {
        let conn = Connection::system().await?;
        let device = device(&conn).await?;
        device.call::<_, _, ()>("Claim", &(MYSELF,)).await?;
        let removed = device
            .call::<_, _, ()>("DeleteEnrolledFinger", &(finger,))
            .await;
        // The connection ends here, and with it the claim.
        Ok(removed?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_of_the_service_are_understood() {
        assert!(matches!(read("enroll-stage-passed"), Ok(None)));
        assert!(matches!(
            read("enroll-swipe-too-short"),
            Ok(Some(Trouble::TooShort))
        ));
        assert!(matches!(read("enroll-completed"), Err(None)));
        assert!(matches!(read("enroll-duplicate"), Err(Some(Stop::Known))));
        // Whatever is new does not count as success.
        for other in ["enroll-failed", "enroll-disconnected", "", "enroll-great"] {
            assert!(matches!(read(other), Err(Some(Stop::Failed(_)))), "{other}");
        }
    }
}
