// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Command line client for the compositor IPC socket.

use std::process::ExitCode;

use pinkstar_ipc::client::Client;
use pinkstar_ipc::{quote_word, socket_path, Action, Request, StateData};

const USAGE: &str = "\
Usage: pinkstarctl <command>

Commands:
  state [--json]            Show outputs, desktops and windows
  action <action...>        Run an action, e.g. 'action desktop 2'
  screenshot <file> [out]   Save a PNG of an output
  inject-key <combo>        Headless only: type a key combination
  inject-pointer <x> <y> [left|middle|right | scroll <n>]
                            Headless only: move the pointer, click or scroll
  subscribe                 Print events as JSON lines until interrupted
  reload                    Reload compositor.toml
  quit                      Leave the compositor

The socket is $PINKSTAR_SOCKET or $XDG_RUNTIME_DIR/pinkstaros/comp.sock.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("pinkstarctl: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let Some(command) = args.first() else {
        println!("{USAGE}");
        return Ok(());
    };
    let rest = &args[1..];
    let request = match command.as_str() {
        "state" => Request::State,
        "action" => {
            // Several arguments come from a shell that already split them;
            // quote them again so 'spawn sh -c "a b"' survives the trip.
            let text = match rest {
                [single] => single.clone(),
                [verb, args @ ..] => std::iter::once(verb.clone())
                    .chain(args.iter().map(|a| quote_word(a)))
                    .collect::<Vec<_>>()
                    .join(" "),
                [] => String::new(),
            };
            // Validate locally for a friendlier error before connecting.
            text.parse::<Action>().map_err(|e| e.to_string())?;
            Request::Action { action: text }
        }
        "screenshot" => {
            let path = rest.first().ok_or("screenshot needs a file name")?;
            let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
            Request::Screenshot {
                path: absolute.to_string_lossy().into_owned(),
                output: rest.get(1).cloned(),
                presented: false,
            }
        }
        "inject-key" => Request::InjectKey {
            combo: rest
                .first()
                .ok_or("inject-key needs a combination")?
                .clone(),
        },
        "inject-pointer" => {
            let coord = |i: usize| -> Result<f64, String> {
                rest.get(i)
                    .ok_or("inject-pointer needs x and y")?
                    .parse()
                    .map_err(|_| "x and y must be numbers".to_owned())
            };
            let (button, scroll) = match rest.get(2).map(String::as_str) {
                Some("scroll") => (
                    None,
                    rest.get(3)
                        .ok_or("scroll needs a number of notches")?
                        .parse()
                        .map_err(|_| "notches must be a whole number".to_owned())?,
                ),
                other => (other.map(str::to_owned), 0),
            };
            Request::InjectPointer {
                x: coord(0)?,
                y: coord(1)?,
                button,
                scroll,
            }
        }
        "subscribe" => Request::Subscribe,
        "reload" => Request::Reload,
        "quit" => Request::Quit,
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            return Ok(());
        }
        other => return Err(format!("unknown command '{other}'\n\n{USAGE}")),
    };

    let path = socket_path().ok_or("neither PINKSTAR_SOCKET nor XDG_RUNTIME_DIR is set")?;
    let mut client =
        Client::connect(&path).map_err(|e| format!("cannot connect to {}: {e}", path.display()))?;
    let response = client.request(&request).map_err(|e| e.to_string())?;
    if !response.ok {
        return Err(response.error.unwrap_or_else(|| "request failed".into()));
    }

    match request {
        Request::State => {
            let data = response.data.unwrap_or_default();
            if rest.iter().any(|a| a == "--json") {
                println!("{data}");
            } else {
                let state: StateData =
                    serde_json::from_value(data).map_err(|e| format!("bad state: {e}"))?;
                print_state(&state);
            }
        }
        Request::Subscribe => loop {
            let event = client.next_event().map_err(|e| e.to_string())?;
            println!(
                "{}",
                serde_json::to_string(&event).map_err(|e| e.to_string())?
            );
        },
        _ => {
            if let Some(data) = response.data {
                println!("{data}");
            }
        }
    }
    Ok(())
}

fn print_state(state: &StateData) {
    if state.locked {
        println!("Gesperrt");
    }
    for output in &state.outputs {
        println!(
            "Ausgabe {} {}x{}+{}+{} Scale {} Desktop {}{}",
            output.name,
            output.width,
            output.height,
            output.x,
            output.y,
            output.scale,
            output.active_desktop,
            if output.powered { "" } else { " (aus)" }
        );
        for desktop in output.desktops.iter().filter(|d| !d.windows.is_empty()) {
            let ids: Vec<String> = desktop.windows.iter().map(u64::to_string).collect();
            let mode = if desktop.tiling { "gekachelt" } else { "frei" };
            println!("  Desktop {} ({mode}): {}", desktop.index, ids.join(", "));
        }
    }
    for w in &state.windows {
        let mut flags = Vec::new();
        for (set, name) in [
            (w.focused, "fokussiert"),
            (w.floating, "schwebend"),
            (w.fullscreen, "vollbild"),
            (w.maximized, "maximiert"),
            (w.minimized, "minimiert"),
            (w.keep_above, "vorn"),
            (w.urgent, "dringend"),
            (w.xwayland, "x11"),
        ] {
            if set {
                flags.push(name);
            }
        }
        println!(
            "Fenster {} [{}] \"{}\" auf {}/{} {}x{}+{}+{} {}",
            w.id,
            w.app_id,
            w.title,
            w.output,
            w.desktop,
            w.width,
            w.height,
            w.x,
            w.y,
            flags.join(" ")
        );
    }
}
