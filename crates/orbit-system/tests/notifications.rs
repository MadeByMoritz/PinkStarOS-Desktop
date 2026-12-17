// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Notification server on a private bus, driven like a real client.

mod common;

use std::{collections::HashMap, sync::mpsc, time::Duration};

use common::*;
use futures_util::StreamExt;
use orbit_system::{
    notifications::{Image, NotificationEvent, ServerConfig, Urgency},
    Availability, Event, System,
};
use zbus::{OwnedVariant, Variant};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// Collects the server's signals as (member, id, extra) on a thread.
fn listen(address: &str) -> mpsc::Receiver<(String, u32, String)> {
    let (tx, rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel();
    let address = address.to_owned();
    std::thread::spawn(move || {
        zbus::block_on(async move {
            let conn = connect(&address).await;
            let rule = zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .interface(NAME)
                .build()
                .unwrap_or_else(|e| panic!("{e}"));
            let mut stream = zbus::MessageStream::for_match_rule(rule, &conn, None)
                .await
                .unwrap_or_else(|e| panic!("{e}"));
            let _ = ready_tx.send(());
            while let Some(Ok(msg)) = stream.next().await {
                let member = msg
                    .header()
                    .member()
                    .map(|m| m.to_string())
                    .unwrap_or_default();
                let (id, extra) = match member.as_str() {
                    "NotificationClosed" => msg
                        .body()
                        .deserialize::<(u32, u32)>()
                        .map(|(i, r)| (i, r.to_string()))
                        .unwrap_or_default(),
                    _ => msg
                        .body()
                        .deserialize::<(u32, String)>()
                        .unwrap_or_default(),
                };
                if tx.send((member, id, extra)).is_err() {
                    break;
                }
            }
        })
    });
    let _ = ready_rx.recv_timeout(Duration::from_secs(5));
    rx
}

fn notify(
    address: &str,
    replaces: u32,
    summary: &str,
    actions: &[&str],
    hints: HashMap<String, OwnedVariant>,
    timeout: i32,
) -> u32 {
    zbus::block_on(async {
        let conn = connect(address).await;
        let actions: Vec<String> = actions.iter().map(|s| (*s).to_owned()).collect();
        let reply = conn
            .call_method(
                Some(NAME),
                PATH,
                Some(NAME),
                "Notify",
                &(
                    "Mail",
                    replaces,
                    "mail-unread",
                    summary,
                    "<b>body</b>",
                    actions,
                    hints,
                    timeout,
                ),
            )
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        reply
            .body()
            .deserialize::<u32>()
            .unwrap_or_else(|e| panic!("{e}"))
    })
}

fn ov<'a>(v: impl Into<Variant<'a>>) -> OwnedVariant {
    OwnedVariant::try_from(v.into()).unwrap_or_else(|e| panic!("{e}"))
}

fn next_signal(rx: &mpsc::Receiver<(String, u32, String)>) -> (String, u32, String) {
    rx.recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|e| panic!("no signal: {e}"))
}

#[test]
fn notification_server_protocol_and_model() {
    let Some(bus) = TestBus::start() else { return };
    let (sys, rx) = System::start(orbit_system::Config {
        notifications: Some(ServerConfig {
            max_popups: 2,
            ..ServerConfig::default()
        }),
        ..bus.config()
    })
    .unwrap_or_else(|e| panic!("{e}"));
    let n = sys.notifications();
    wait_until(&rx, "serving", || {
        n.state().serving == Availability::Available
    });

    let (caps, info) = zbus::block_on(async {
        let conn = connect(&bus.address).await;
        let caps: Vec<String> = conn
            .call_method(Some(NAME), PATH, Some(NAME), "GetCapabilities", &())
            .await
            .and_then(|m| m.body().deserialize())
            .unwrap_or_default();
        let info: (String, String, String, String) = conn
            .call_method(Some(NAME), PATH, Some(NAME), "GetServerInformation", &())
            .await
            .and_then(|m| m.body().deserialize())
            .unwrap_or_default();
        (caps, info)
    });
    assert!(caps.contains(&"actions".to_owned()) && caps.contains(&"persistence".to_owned()));
    assert_eq!(info.3, "1.2");

    let signals = listen(&bus.address);
    let image = zbus::Structure::builder()
        .add_field(2i32)
        .add_field(2i32)
        .add_field(8i32)
        .add_field(true)
        .add_field(8i32)
        .add_field(4i32)
        .add_field(vec![7u8; 16])
        .build()
        .unwrap_or_else(|e| panic!("{e}"));
    let hints = HashMap::from([
        ("urgency".to_owned(), ov(1u8)),
        ("image-data".to_owned(), ov(Variant::Structure(image))),
        ("desktop-entry".to_owned(), ov("org.example.Mail")),
    ]);
    let id = notify(
        &bus.address,
        0,
        "Hello",
        &["default", "Open", "later", "Later"],
        hints,
        -1,
    );
    let arrived = wait_for(&rx, "arrived", |e| match e {
        Event::Notifications(NotificationEvent::Arrived {
            notification,
            popup,
        }) => Some((notification.clone(), *popup)),
        _ => None,
    });
    assert!(arrived.1);
    assert_eq!(arrived.0.id, id);
    assert_eq!(arrived.0.urgency, Urgency::Normal);
    assert_eq!(arrived.0.body_plain(), "body");
    match &arrived.0.image {
        Some(Image::Data(d)) => assert_eq!((d.width, d.height, d.data.len()), (2, 2, 16)),
        other => panic!("unexpected image {other:?}"),
    }
    wait_until(&rx, "popup", || n.state().popups.len() == 1);

    let same = notify(
        &bus.address,
        id,
        "Updated",
        &["default", "Open"],
        HashMap::new(),
        -1,
    );
    assert_eq!(same, id);
    wait_until(&rx, "replaced", || {
        n.state()
            .popups
            .first()
            .is_some_and(|p| p.summary == "Updated")
    });

    assert_eq!(
        action_result(&rx, n.invoke_action(id, "default", Some("token-1".into()))),
        Ok(())
    );
    assert_eq!(
        next_signal(&signals),
        ("ActivationToken".into(), id, "token-1".into())
    );
    assert_eq!(
        next_signal(&signals),
        ("ActionInvoked".into(), id, "default".into())
    );
    assert_eq!(
        next_signal(&signals),
        ("NotificationClosed".into(), id, "2".into())
    );
    wait_until(&rx, "closed", || n.state().popups.is_empty());

    // A short timeout moves the popup into the history without closing it.
    let short = notify(&bus.address, 0, "Short", &[], HashMap::new(), 50);
    wait_until(&rx, "expired into history", || {
        let s = n.state();
        s.popups.is_empty() && s.history.iter().any(|h| h.id == short)
    });
    assert!(signals.recv_timeout(Duration::from_millis(100)).is_err());

    // CloseNotification from the application.
    zbus::block_on(async {
        let conn = connect(&bus.address).await;
        conn.call_method(Some(NAME), PATH, Some(NAME), "CloseNotification", &short)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
    });
    assert_eq!(
        next_signal(&signals),
        ("NotificationClosed".into(), short, "3".into())
    );
    wait_until(&rx, "history empty", || n.state().history.is_empty());

    // Do not disturb sends normal notifications straight to the history.
    assert_eq!(action_result(&rx, n.set_do_not_disturb(true)), Ok(()));
    let quiet = notify(&bus.address, 0, "Quiet", &[], HashMap::new(), -1);
    wait_until(&rx, "quiet in history", || {
        let s = n.state();
        s.popups.is_empty() && s.history.iter().any(|h| h.id == quiet)
    });
    assert_eq!(action_result(&rx, n.dismiss(quiet)), Ok(()));
    assert_eq!(
        next_signal(&signals),
        ("NotificationClosed".into(), quiet, "2".into())
    );
}

#[test]
fn notification_server_waits_for_the_name() {
    let Some(bus) = TestBus::start() else { return };
    let address = bus.address.clone();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let (owned_tx, owned_rx) = mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        zbus::block_on(async move {
            let conn = connect(&address).await;
            conn.request_name(NAME)
                .await
                .unwrap_or_else(|e| panic!("{e}"));
            let _ = owned_tx.send(());
            let _ = release_rx.recv();
            let _ = conn.release_name(NAME).await;
        })
    });
    // The other server owns the name first.
    owned_rx
        .recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|e| panic!("{e}"));
    let (sys, rx) = System::start(orbit_system::Config {
        notifications: Some(ServerConfig::default()),
        ..bus.config()
    })
    .unwrap_or_else(|e| panic!("{e}"));
    let n = sys.notifications();
    while rx.recv_timeout(Duration::from_millis(300)).is_some() {}
    assert_eq!(n.state().serving, Availability::Unavailable);
    let _ = release_tx.send(());
    let _ = holder.join();
    wait_until(&rx, "name acquired", || {
        n.state().serving == Availability::Available
    });
}

#[test]
fn messages_of_the_desktop_replace_each_other() {
    let Some(bus) = TestBus::start() else { return };
    let (server, rx) = System::start(orbit_system::Config {
        notifications: Some(ServerConfig::default()),
        ..bus.config()
    })
    .unwrap_or_else(|e| panic!("{e}"));
    let (sender, _events) = System::start(bus.config()).unwrap_or_else(|e| panic!("{e}"));
    let message = |title: &str| orbit_system::messages::Message {
        title: title.into(),
        critical: true,
        ..Default::default()
    };
    let active = || server.notifications().state().popups;
    let messages = sender.messages();
    messages.show("battery", message("low"));
    wait_until(&rx, "first message", || active().len() == 1);
    assert_eq!(active()[0].urgency, Urgency::Critical);
    // The answer with the id has to be back before it can be replaced.
    std::thread::sleep(Duration::from_millis(200));
    messages.show("battery", message("empty"));
    wait_until(&rx, "second message", || {
        active().iter().any(|n| n.summary == "empty")
    });
    assert_eq!(active().len(), 1);
    std::thread::sleep(Duration::from_millis(200));
    messages.close("battery");
    wait_until(&rx, "message gone", || active().is_empty());
}
