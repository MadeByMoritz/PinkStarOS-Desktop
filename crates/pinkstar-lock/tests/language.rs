// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The language is process-wide. Keep this test isolated from the default locale.
#![allow(clippy::unwrap_used)]

use std::time::Instant;

use pinkstar_auth::protocol::Reply;
use pinkstar_i18n::{language, Language};
use pinkstar_kit::event::{Event, KeyEvent, Keysym, Modifiers};
use pinkstar_kit::geom::Size;
use pinkstar_kit::theme::Theme;
use pinkstar_kit::App;
use pinkstar_lock::{messages, Command, Effect, Flow, Mode, Screen, Spec, User};

#[test]
fn language_switch_preserves_the_password_and_the_conversation() {
    let spec = Spec {
        layouts: vec!["de".into()],
        ..Spec::default()
    };
    messages::init(&Default::default(), &spec.layouts);
    assert_eq!(language(), Language::German);
    let mut app = App::new(Theme::default(), Size::new(800.0, 600.0), 1.0).unwrap();
    let user = User {
        name: "demo".into(),
        display_name: "Demo".into(),
        icon: None,
        avatar: "cat".into(),
    };
    let mut screen = Screen::build(&mut app, Flow::new(Mode::Lock, vec![user]), &spec);
    screen.start(&mut app);
    screen.reply(
        &mut app,
        Reply::Prompt {
            echo: false,
            text: "Password: ".into(),
        },
    );
    app.render();
    let field = app.focus().unwrap();
    app.handle(Event::Key(KeyEvent::typed('x')), Instant::now());
    for (arrow, expected) in [
        (Keysym::DOWN, Language::English),
        (Keysym::UP, Language::German),
    ] {
        for key in [Keysym::TAB, Keysym::TAB, arrow] {
            app.handle(
                Event::Key(KeyEvent::press(key, Modifiers::NONE)),
                Instant::now(),
            );
            for action in app.take_actions() {
                assert!(screen.action(&mut app, &action).is_empty());
            }
            app.render();
        }
        assert_eq!(language(), expected);
        assert_eq!(app.focus(), Some(field));
    }
    app.handle(
        Event::Key(KeyEvent::press(Keysym::RETURN, Modifiers::NONE)),
        Instant::now(),
    );
    let effects: Vec<_> = app
        .take_actions()
        .iter()
        .flat_map(|a| screen.action(&mut app, a))
        .collect();
    match effects.as_slice() {
        [Effect::Auth(Command::Answer(secret))] => assert_eq!(secret.expose_str(), Some("x")),
        _ => panic!("expected exactly one answer"),
    }
}
