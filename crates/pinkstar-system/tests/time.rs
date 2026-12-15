// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Time module against mock timedated and localed.

mod common;

use common::*;
use pinkstar_system::{Availability, System};
use zbus::{interface, object_server::SignalEmitter};

struct Timedate {
    zone: String,
    ntp: bool,
}

#[interface(name = "org.freedesktop.timedate1")]
impl Timedate {
    #[zbus(property)]
    fn timezone(&self) -> String {
        self.zone.clone()
    }
    #[zbus(property, name = "NTP")]
    fn ntp(&self) -> bool {
        self.ntp
    }
    #[zbus(property, name = "CanNTP")]
    fn can_ntp(&self) -> bool {
        true
    }
    #[zbus(property, name = "NTPSynchronized")]
    fn ntp_synchronized(&self) -> bool {
        true
    }
    #[zbus(property, name = "LocalRTC")]
    fn local_rtc(&self) -> bool {
        false
    }
    async fn set_timezone(
        &mut self,
        #[zbus(signal_emitter)] e: SignalEmitter<'_>,
        zone: String,
        _interactive: bool,
    ) {
        self.zone = zone;
        let _ = self.timezone_changed(&e).await;
    }
    #[zbus(name = "SetNTP")]
    async fn set_ntp(
        &mut self,
        #[zbus(signal_emitter)] e: SignalEmitter<'_>,
        on: bool,
        _interactive: bool,
    ) {
        self.ntp = on;
        let _ = self.n_t_p_changed(&e).await;
    }
}

struct Locale;

#[interface(name = "org.freedesktop.locale1")]
impl Locale {
    #[zbus(property)]
    fn locale(&self) -> Vec<String> {
        vec!["LANG=de_DE.UTF-8".into()]
    }
    #[zbus(property, name = "X11Layout")]
    fn x11_layout(&self) -> String {
        "de".into()
    }
    #[zbus(property, name = "X11Variant")]
    fn x11_variant(&self) -> String {
        "nodeadkeys".into()
    }
}

#[test]
fn time_and_locale() {
    let Some(bus) = TestBus::start() else { return };
    let (sys, rx) = System::start(pinkstar_system::Config {
        time: true,
        ..bus.config()
    })
    .unwrap_or_else(|e| panic!("{e}"));
    let time = sys.time();
    // Not activatable on the test bus: unavailable until it appears.
    wait_until(&rx, "settled", || {
        time.state().timedate == Availability::Unavailable
    });
    let address = bus.address.clone();
    let _mock = Mock::start(move || async move {
        let conn = connect(&address).await;
        conn.object_server()
            .at(
                "/org/freedesktop/timedate1",
                Timedate {
                    zone: "Europe/Berlin".into(),
                    ntp: true,
                },
            )
            .await
            .ok();
        conn.object_server()
            .at("/org/freedesktop/locale1", Locale)
            .await
            .ok();
        conn.request_name("org.freedesktop.timedate1")
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        conn.request_name("org.freedesktop.locale1")
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        conn
    });
    wait_until(&rx, "time services", || {
        let s = time.state();
        s.timedate.is_available() && s.locale_service.is_available()
    });
    let s = time.state();
    assert_eq!(s.timezone, "Europe/Berlin");
    assert!(s.ntp && s.can_ntp && s.ntp_synchronized);
    assert_eq!(s.lang(), Some("de_DE.UTF-8"));
    assert_eq!(s.x11_layout, "de");
    assert_eq!(s.x11_variant, "nodeadkeys");

    assert_eq!(action_result(&rx, time.set_timezone("Asia/Tokyo")), Ok(()));
    wait_until(&rx, "zone change", || time.state().timezone == "Asia/Tokyo");
    assert_eq!(action_result(&rx, time.set_ntp(false)), Ok(()));
    wait_until(&rx, "ntp change", || !time.state().ntp);
}
