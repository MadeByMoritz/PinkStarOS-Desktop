// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A private bus and a simulated convertible. No device is opened.
mod common;

use common::*;
use orbit_system::{sensor::Sensor, Bus};
use std::{sync::mpsc, time::Duration};
use zbus::{interface, object_server::SignalEmitter};

const NAME: &str = "net.hadess.SensorProxy";
const PATH: &str = "/net/hadess/SensorProxy";

struct Proxy {
    calls: Calls,
    angle: String,
}

#[interface(name = "net.hadess.SensorProxy")]
impl Proxy {
    fn claim_accelerometer(&self) {
        record(&self.calls, "claim");
    }
    fn release_accelerometer(&self) {
        record(&self.calls, "release");
    }
    #[zbus(property)]
    fn has_accelerometer(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn accelerometer_orientation(&self) -> String {
        self.angle.clone()
    }
    async fn turn(&mut self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>, angle: String) {
        self.angle = angle;
        let _ = self.accelerometer_orientation_changed(&emitter).await;
    }
}

fn mock(bus: &TestBus, calls: Calls) -> Mock {
    let addr = bus.address.clone();
    Mock::start(move || async move {
        let conn = connect(&addr).await;
        conn.object_server()
            .at(
                PATH,
                Proxy {
                    calls,
                    angle: "normal".into(),
                },
            )
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        conn.request_name(NAME)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        conn
    })
}

#[test]
fn follows_changes_reclaims_after_restart_and_releases_when_locked() {
    let Some(bus) = TestBus::start() else { return };
    let first = calls();
    let service = mock(&bus, first.clone());
    let (tx, rx) = mpsc::channel();
    let monitor = Sensor::watch(Bus::Address(bus.address.clone()), move |angle| {
        let _ = tx.send(angle);
    })
    .unwrap_or_else(|e| panic!("{e}"));
    let next = || rx.recv_timeout(Duration::from_secs(8));
    assert_eq!(next(), Ok(0));
    wait_call(&first, "claim");
    for angle in ["normal", "undefined", "right-up"] {
        drive(&bus.address, NAME, PATH, NAME, "Turn", &angle);
    }
    assert_eq!(next(), Ok(270));
    drop(service);
    let second = calls();
    let _service = mock(&bus, second.clone());
    assert_eq!(next(), Ok(0));
    wait_call(&second, "claim");
    drop(monitor);
    wait_call(&second, "release");
}
