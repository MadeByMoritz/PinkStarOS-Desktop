// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `org.freedesktop.FileManager1`: browsers and other programs ask through
//! it to show a file in its folder. D-Bus starts us with `--dbus` if no file
//! manager runs; then the first request opens the first window.

use std::collections::HashMap;
use std::path::PathBuf;

use pinkstar_xdg::uri::uri_to_path;

use super::{with, with_current, Files, Location, Runtime};
use crate::args::Start;

const NAME: &str = "org.freedesktop.FileManager1";
const PATH: &str = "/org/freedesktop/FileManager1";

#[derive(Debug, PartialEq)]
enum Request {
    Open(Vec<Start>),
    Properties(Vec<PathBuf>),
}

/// One place for each folder, in the order they were named. With `items`
/// the paths are entries to select in their folders.
fn group(paths: Vec<PathBuf>, items: bool) -> Vec<Start> {
    let mut tabs = Vec::new();
    let mut index = HashMap::new();
    for path in paths {
        let item = items.then(|| path.parent().zip(path.file_name())).flatten();
        let dir = item.map_or(path.as_path(), |(d, _)| d);
        let i = *index.entry(dir.to_owned()).or_insert_with(|| {
            tabs.push(Start {
                location: Location::Dir(dir.to_owned()),
                select: Vec::new(),
            });
            tabs.len() - 1
        });
        if let Some((_, name)) = item {
            tabs[i].select.push(name.to_owned());
        }
    }
    tabs
}

/// The local files among the addresses.
fn decode(uris: &[String]) -> Vec<PathBuf> {
    uris.iter().filter_map(|s| uri_to_path(s)).collect()
}

/// Takes the calls; the second value is the caller's activation token.
struct Service(Box<dyn Fn(Request, String) + Send + Sync>);
#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl Service {
    fn show_items(&self, uris: Vec<String>, startup_id: String) {
        (self.0)(Request::Open(group(decode(&uris), true)), startup_id);
    }

    fn show_folders(&self, uris: Vec<String>, startup_id: String) {
        (self.0)(Request::Open(group(decode(&uris), false)), startup_id);
    }

    fn show_item_properties(&self, uris: Vec<String>, startup_id: String) {
        (self.0)(Request::Properties(decode(&uris)), startup_id);
    }
}

async fn register(
    builder: zbus::conn::Builder<'_>,
    service: Service,
) -> zbus::Result<zbus::Connection> {
    let conn = builder.serve_at(PATH, service).build().await?;
    // Whoever came first answers; the next in line takes over when it ends.
    conn.request_name_with_flags(NAME, zbus::fdo::RequestNameFlags::empty())
        .await?;
    Ok(conn)
}

impl Files {
    pub(super) fn install_bus(&self, rt: &mut Runtime) -> Result<(), pinkstar_kit::wayland::Error> {
        let weak = self.weak();
        let tx = rt.channel(move |rt, (req, id)| with(&weak, |f| f.handle_bus(rt, req, id)))?;
        let activated = self.opts.dbus;
        rt.spawn(
            move || {
                zbus::block_on(async move {
                    let service = Service(Box::new(move |req, id| {
                        tx.send((req, id));
                    }));
                    let conn = register(zbus::conn::Builder::session(), service).await?;
                    conn.closed().await;
                    Ok::<_, zbus::Error>(())
                })
            },
            move |rt, result| {
                if let Err(e) = result {
                    tracing::warn!("not reachable for other programs: {e}");
                }
                if activated {
                    with_current(|f| f.quit_if_idle(rt));
                }
            },
        )
    }
    /// Started for a request and nothing came of it: nobody sees us.
    fn quit_if_idle(&mut self, rt: &mut Runtime) {
        if self.wins.is_empty() && self.dialogs.is_empty() && self.jobs.is_empty() {
            rt.quit();
        }
    }

    fn handle_bus(&mut self, rt: &mut Runtime, req: Request, token: String) {
        match req {
            Request::Properties(paths) if !paths.is_empty() => {
                let before = self.dialogs.len();
                self.open_properties(rt, paths);
                let opened = self.dialogs.get(before).map(|d| d.win);
                if let Some(w) = opened.filter(|_| !token.is_empty()) {
                    rt.activate_with_token(w, token);
                }
            }
            Request::Open(tabs) if !tabs.is_empty() => self.show(rt, tabs, token),
            _ => {}
        }
        self.quit_if_idle(rt);
    }

    /// New tabs in the window that is there, or a window of their own:
    /// without a token nobody may bring the old one to the front, but a new
    /// one gets there by itself.
    fn show(&mut self, rt: &mut Runtime, tabs: Vec<Start>, token: String) {
        if self.wins.is_empty() || token.is_empty() {
            let tabs = tabs.into_iter().map(|t| (t.location, t.select)).collect();
            self.open_main(rt, tabs);
            if let Some(w) = self.wins.last().filter(|_| !token.is_empty()) {
                rt.activate_with_token(w.win, token);
            }
            return;
        }
        let first = self.wins[0].tabs.len();
        for start in tabs {
            let mut tab = self.new_tab(start.location.clone());
            tab.select = start.select;
            let ti = self.wins[0].tabs.push(tab);
            self.watch_location(&start.location);
            self.load_tab(rt, 0, ti);
        }
        self.switch_tab(rt, 0, first);
        rt.activate_with_token(self.wins[0].win, token);
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    fn uris(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    fn start(dir: &str, select: &[&str]) -> Start {
        Start {
            location: Location::Dir(dir.into()),
            select: select.iter().map(OsString::from).collect(),
        }
    }

    #[test]
    fn only_local_addresses_are_taken() {
        assert_eq!(
            decode(&uris(&[
                "file:///a/Mein%20B%C3%BCro/100%25.txt",
                "https://example.org/a",
                "file://localhost/b",
                "nonsense",
            ])),
            [
                PathBuf::from("/a/Mein B\u{fc}ro/100%.txt"),
                PathBuf::from("/b")
            ]
        );
    }

    #[test]
    fn every_folder_gets_one_place() {
        let paths = ["/a/x", "/b/y", "/a/z", "/"].map(PathBuf::from).to_vec();
        assert_eq!(
            group(paths, true),
            [
                start("/a", &["x", "z"]),
                start("/b", &["y"]),
                start("/", &[])
            ]
        );
        let paths = ["/a", "/b", "/a"].map(PathBuf::from).to_vec();
        assert_eq!(group(paths, false), [start("/a", &[]), start("/b", &[])]);
    }

    #[test]
    fn calls_arrive_over_a_bus() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let spawned = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .arg(format!(
                "--address=unix:path={}",
                dir.path().join("bus").display()
            ))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut daemon) = spawned else {
            eprintln!("dbus-daemon not installed, skipping this bus test");
            return;
        };
        let mut address = String::new();
        if let Some(out) = daemon.stdout.take() {
            let _ = BufReader::new(out).read_line(&mut address);
        }
        let (tx, rx) = mpsc::channel();
        let connect = || zbus::conn::Builder::address(address.trim());
        let result = zbus::block_on(async {
            let service = |tx: mpsc::Sender<_>| {
                Service(Box::new(move |r, t| {
                    let _ = tx.send((r, t));
                }))
            };
            let first = register(connect(), service(tx.clone())).await?;
            // Waits in line and hears nothing until the first one ends.
            let (late, waiting) = mpsc::channel();
            let _second = register(connect(), service(late)).await?;
            let caller = connect().build().await?;
            for (method, uri) in [
                ("ShowItems", "file:///a/x"),
                ("ShowFolders", "file:///a"),
                ("ShowItemProperties", "file:///a/x"),
            ] {
                caller
                    .call_method(Some(NAME), PATH, Some(NAME), method, &(vec![uri], "token"))
                    .await?;
            }
            assert!(waiting.try_recv().is_err());
            first.close().await?;
            caller
                .call_method(
                    Some(NAME),
                    PATH,
                    Some(NAME),
                    "ShowItems",
                    &(uris(&["file:///b"]), ""),
                )
                .await?;
            assert!(waiting.recv_timeout(Duration::from_secs(2)).is_ok());
            Ok::<_, zbus::Error>(())
        });
        let _ = daemon.kill();
        let _ = daemon.wait();
        result.unwrap_or_else(|e| panic!("{e}"));
        let mut got = std::iter::from_fn(|| rx.recv_timeout(Duration::from_secs(2)).ok());
        for want in [
            Request::Open(vec![start("/a", &["x"])]),
            Request::Open(vec![start("/a", &[])]),
            Request::Properties(vec!["/a/x".into()]),
        ] {
            assert_eq!(got.next(), Some((want, "token".to_owned())));
        }
    }
}
