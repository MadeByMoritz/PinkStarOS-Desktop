// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Pictures of the password dialog without a compositor or polkit:
//! `preview OUT_DIR`

use std::time::Instant;

use pinkstar_kit::event::{Event, KeyEvent, Keysym, Modifiers};
use pinkstar_kit::App;
use pinkstar_polkit::AuthId;
use pinkstar_polkit_agent::dialog::{AuthDialog, Input, SIZE};
use pinkstar_polkit_agent::model::{Note, View};
use pinkstar_shell::ui::common::shell_theme;

type Failure = Box<dyn std::error::Error>;

fn view(users: &[&str]) -> View {
    View {
        id: AuthId(1),
        message: "Legitimierung ist zum Ausführen von »/usr/bin/apt« als Benutzer root notwendig"
            .into(),
        icon: String::new(),
        detail: "/usr/bin/apt install ein-ziemlich-langer-paketname".into(),
        users: users.iter().map(|u| (*u).to_owned()).collect(),
        user: 0,
        question: Some(("Password:".into(), false)),
        note: None,
    }
}

fn main() -> Result<(), Failure> {
    let out = std::path::PathBuf::from(std::env::args().nth(1).ok_or("no directory")?);
    for scale in [1.0, 1.5] {
        let mut app = App::new(shell_theme(false), SIZE, scale).ok_or("no surface")?;
        let now = Instant::now();
        app.handle(Event::WindowFocus(true), now);
        let mut v = view(&["Vorname Nachname"]);
        let dialog = AuthDialog::build(&mut app, &v);
        for c in "geheim".chars() {
            app.handle(Event::Key(KeyEvent::typed(c)), now);
        }
        let save = |app: &mut App, name: &str| -> Result<(), Failure> {
            app.render();
            let path = out.join(format!("{name}@{scale}x.png"));
            Ok(app.frame().save_png(path)?)
        };
        save(&mut app, "typed")?;

        let key = |k| Event::Key(KeyEvent::press(k, Modifiers::NONE));
        app.handle(key(Keysym::RETURN), now);
        let answers: Vec<Input> = app
            .take_actions()
            .iter()
            .filter_map(|a| dialog.action(&mut app, a))
            .collect();
        let [Input::Answer(secret)] = answers.as_slice() else {
            return Err("Enter did not answer".into());
        };
        if secret.expose() != b"geheim" {
            return Err("the answer is not what was typed".into());
        }
        v.question = None;
        dialog.update(&mut app, &v);
        save(&mut app, "checking")?;

        v.question = Some(("Password:".into(), false));
        v.note = Some(Note::Error("Das Passwort stimmt nicht.".into()));
        dialog.update(&mut app, &v);
        save(&mut app, "wrong")?;
        app.handle(key(Keysym::ESCAPE), now);
        let cancelled = app
            .take_actions()
            .iter()
            .any(|a| matches!(dialog.action(&mut app, a), Some(Input::Cancel)));
        if !cancelled {
            return Err("Escape did not cancel".into());
        }

        let _ = AuthDialog::build(&mut app, &view(&["Vorname Nachname", "root"]));
        save(&mut app, "users")?;
    }
    println!("ok");
    Ok(())
}
