// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Orientation updates from iio-sensor-proxy on a dedicated connection.

use crate::{dbus, Bus};
use futures_util::future::select;
use std::{io, sync::Arc, thread};

const NAME: &str = "net.hadess.SensorProxy";
const PATH: &str = "/net/hadess/SensorProxy";

/// Stop monitoring as soon as the user locks the orientation.
pub struct Sensor(zruntime::Event);

impl Drop for Sensor {
    fn drop(&mut self) {
        self.0.notify(1);
    }
}

fn degrees(value: &str) -> Option<u16> {
    match value {
        "normal" => Some(0),
        "left-up" => Some(90),
        "bottom-up" => Some(180),
        "right-up" => Some(270),
        _ => None,
    }
}

impl Sensor {
    /// Each claim belongs to its own bus connection, so a late release
    /// cannot cancel the next claim when toggling quickly.
    pub fn watch(bus: Bus, report: impl Fn(u16) + Send + Sync + 'static) -> io::Result<Self> {
        let stop = zruntime::Event::new();
        let stopped = stop.listen();
        let report = Arc::new(report);
        thread::Builder::new()
            .name("orientation".into())
            .spawn(move || {
                zruntime::block_on(async move {
                    let Some(conn) = dbus::connect(&bus).await else {
                        return;
                    };
                    let watch = dbus::supervise(
                        conn.clone(),
                        &[NAME],
                        dbus::Activation::OnDemand,
                        || {},
                        move |conn, _, owner| {
                            let report = report.clone();
                            async move {
                                let (): () = dbus::call(
                                    &conn,
                                    &owner,
                                    PATH,
                                    NAME,
                                    "ClaimAccelerometer",
                                    &(),
                                )
                                .await?;
                                let mut last = None;
                                dbus::watch_props(&conn, &owner, &owner, PATH, NAME, |props| {
                                    let angle = props
                                        .bool("HasAccelerometer")
                                        .then(|| degrees(&props.string("AccelerometerOrientation")))
                                        .flatten();
                                    if let Some(angle) = angle.filter(|a| Some(*a) != last) {
                                        report(angle);
                                    }
                                    last = angle;
                                })
                                .await
                            }
                        },
                    );
                    futures_util::pin_mut!(watch, stopped);
                    let _ = select(watch, stopped).await;
                    if let Some(owner) = dbus::name_owner(&conn, NAME).await {
                        let _ = dbus::call_quick::<_, ()>(
                            &conn,
                            &owner,
                            PATH,
                            NAME,
                            "ReleaseAccelerometer",
                            &(),
                        )
                        .await;
                    }
                });
            })?;
        Ok(Self(stop))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clockwise_screen_angles() {
        assert_eq!(degrees("normal"), Some(0));
        assert_eq!(degrees("left-up"), Some(90));
        assert_eq!(degrees("bottom-up"), Some(180));
        assert_eq!(degrees("right-up"), Some(270));
        assert_eq!(degrees("undefined"), None);
    }
}
