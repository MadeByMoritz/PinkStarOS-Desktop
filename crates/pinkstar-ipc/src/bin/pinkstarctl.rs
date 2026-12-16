// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Command line client for the compositor IPC socket.

use std::process::ExitCode;

use pinkstar_ipc::client::Client;
use pinkstar_ipc::{quote_word, socket_path, Action, HeadInfo, Request, StateData};

const USAGE: &str = "\
Usage: pinkstarctl <command>

Commands:
  state [--json]            Show outputs, desktops and windows
  outputs [--json]          Show every connected screen with its modes
  output <name> <change>    Change a screen and remember it:
                            mode <WxH[@Hz]> | scale <s> | position <x> <y> |
                            enable | disable | mirror <name|off>
  action <action...>        Run an action, e.g. 'action desktop 2'
  screenshot <file> [out]   Save a PNG of an output
  inject-key <combo>        Headless only: type a key combination
  inject-pointer <x> <y> [left|middle|right | scroll <n>]
                            Headless only: move the pointer, click or scroll
  perf [--reset] [--json]   Frame statistics of the recent bursts of frames
  bench-drag <window> move|resize <dx> <dy> [ms]
                            Measuring: drag a window there and back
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
        "outputs" => Request::Outputs,
        "output" => {
            let text = std::iter::once("output".to_owned())
                .chain(rest.iter().map(|a| quote_word(a)))
                .collect::<Vec<_>>()
                .join(" ");
            text.parse::<Action>().map_err(|e| e.to_string())?;
            Request::Action { action: text }
        }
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
        "perf" => Request::Perf {
            reset: rest.iter().any(|a| a == "--reset"),
        },
        "bench-drag" => {
            let number = |i: usize, what: &str| -> Result<i64, String> {
                rest.get(i)
                    .ok_or(format!("bench-drag needs {what}"))?
                    .parse()
                    .map_err(|_| format!("{what} must be a whole number"))
            };
            let resize = match rest.get(1).map(String::as_str) {
                Some("move") => false,
                Some("resize") => true,
                _ => return Err("bench-drag needs 'move' or 'resize'".into()),
            };
            Request::BenchDrag {
                window: number(0, "a window id")? as u64,
                resize,
                dx: number(2, "dx")? as i32,
                dy: number(3, "dy")? as i32,
                ms: if rest.len() > 4 {
                    number(4, "a duration")?.clamp(1, 60_000) as u32
                } else {
                    1000
                },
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
        Request::Perf { .. } if !rest.iter().any(|a| a == "--json") => {
            print_perf(&response.data.unwrap_or_default());
        }
        Request::Outputs => {
            let data = response.data.unwrap_or_default();
            if rest.iter().any(|a| a == "--json") {
                println!("{data}");
            } else {
                let heads: Vec<HeadInfo> =
                    serde_json::from_value(data).map_err(|e| format!("bad answer: {e}"))?;
                print_heads(&heads);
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

fn print_heads(heads: &[HeadInfo]) {
    for head in heads {
        let status = match (&head.mirror, head.enabled) {
            (_, false) => "aus".to_owned(),
            (Some(source), true) => format!("spiegelt {source}"),
            (None, true) => "an".to_owned(),
        };
        let mode = head.mode.map(|m| m.text()).unwrap_or_else(|| "-".into());
        println!(
            "Bildschirm {} ({status}) {mode} +{}+{} Scale {}",
            head.name, head.x, head.y, head.scale
        );
        let maker: Vec<&str> = [&head.make, &head.model, &head.serial]
            .into_iter()
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .collect();
        if !maker.is_empty() {
            println!("  {}", maker.join(" / "));
        }
        if !head.edid.is_empty() {
            println!("  EDID-Kennung: {}", head.edid);
        }
        if head.physical_width_mm > 0 && head.physical_height_mm > 0 {
            println!(
                "  {} mm x {} mm",
                head.physical_width_mm, head.physical_height_mm
            );
        }
        for m in &head.modes {
            let current = if Some(*m) == head.mode { " *" } else { "" };
            let preferred = if m.preferred { " (bevorzugt)" } else { "" };
            println!("  {}{current}{preferred}", m.text());
        }
    }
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

/// One line per burst: frames, missed VBlanks, render times and the parts
/// of the slowest frame.
fn print_perf(data: &serde_json::Value) {
    let bursts = data.as_array().map(Vec::as_slice).unwrap_or_default();
    if bursts.is_empty() {
        println!("no frame bursts recorded");
        return;
    }
    let ms = |v: &serde_json::Value, key: &str| v[key].as_u64().unwrap_or(0) as f64 / 1000.0;
    for b in bursts {
        let frames = b["frames"].as_u64().unwrap_or(0).max(1) as f64;
        let renders = b["renders"].as_u64().unwrap_or(0).max(1) as f64;
        let (sum, worst) = (&b["sum"], &b["worst"]);
        println!(
            "{} frames={} missed={} max_interval={:.1}ms render avg={:.2}ms max={:.2}ms",
            b["output"].as_str().unwrap_or("?"),
            b["frames"],
            b["missed"],
            b["max_interval_ms"].as_f64().unwrap_or(0.0),
            b["avg_render_ms"].as_f64().unwrap_or(0.0),
            b["max_render_ms"].as_f64().unwrap_or(0.0),
        );
        println!(
            "  avg/frame: layout={:.2} deco={:.2} commit={:.2} build={:.2} composite={:.2} post={:.2} submit={:.2} ms, upload={:.0} KiB",
            ms(sum, "layout_us") / frames,
            ms(sum, "decoration_us") / frames,
            ms(sum, "commit_us") / frames,
            ms(sum, "build_us") / renders,
            ms(sum, "composite_us") / renders,
            ms(sum, "post_us") / renders,
            ms(sum, "submit_us") / renders,
            sum["upload_bytes"].as_u64().unwrap_or(0) as f64 / 1024.0 / frames,
        );
        println!(
            "  worst:     layout={:.2} deco={:.2} commit={:.2} build={:.2} composite={:.2} post={:.2} submit={:.2} ms (cpu {:.2}), upload={} KiB",
            ms(worst, "layout_us"),
            ms(worst, "decoration_us"),
            ms(worst, "commit_us"),
            ms(worst, "build_us"),
            ms(worst, "composite_us"),
            ms(worst, "post_us"),
            ms(worst, "submit_us"),
            ms(worst, "cpu_us"),
            worst["upload_bytes"].as_u64().unwrap_or(0) / 1024,
        );
    }
}
