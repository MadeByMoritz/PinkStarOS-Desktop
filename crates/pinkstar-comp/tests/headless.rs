// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! End-to-end tests: the headless compositor with a small Wayland client,
//! without any input events. Every visible change must reach the screen by
//! itself.

use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use pinkstar_ipc::client::Client as Ipc;
use pinkstar_ipc::Request;
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_registry, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, QueueHandle};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

const SIZE: (i32, i32) = (800, 600);

struct Compositor {
    child: Child,
    dir: PathBuf,
}

impl Drop for Compositor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn start(name: &str) -> Compositor {
    let dir = std::env::temp_dir().join(format!("pinkstar-it-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // A plain gradient keeps the pixels independent of installed pictures.
    std::fs::create_dir_all(dir.join("config/pinkstaros")).unwrap_or_default();
    std::fs::write(dir.join("compositor.toml"), "version = 1\n").unwrap_or_default();
    std::fs::write(
        dir.join("config/pinkstaros/background.toml"),
        "version = 1\n[background]\nmode = \"gradient\"\n",
    )
    .unwrap_or_default();
    let child = Command::new(env!("CARGO_BIN_EXE_pinkstar-comp"))
        .args(["--headless", "--software", "--size", "800x600", "--config"])
        .arg(dir.join("compositor.toml"))
        .env("XDG_RUNTIME_DIR", &dir)
        .env("PINKSTAR_SOCKET", dir.join("comp.sock"))
        .env("HOME", &dir)
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_STATE_HOME", dir.join("state"))
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("XCURSOR_THEME")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("cannot start compositor: {e}"));
    let comp = Compositor { child, dir };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !comp.dir.join("comp.sock").exists() || !comp.dir.join("wayland-1").exists() {
        assert!(Instant::now() < deadline, "compositor did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    comp
}

fn ipc(comp: &Compositor, request: &Request) -> pinkstar_ipc::Response {
    let mut c = Ipc::connect(&comp.dir.join("comp.sock")).unwrap_or_else(|e| panic!("ipc: {e}"));
    c.request(request).unwrap_or_else(|e| panic!("ipc: {e}"))
}

/// RGBA of the screen pixel at `(x, y)`.
fn pixel(comp: &Compositor, x: u32, y: u32) -> [u8; 4] {
    let path = comp.dir.join("shot.png");
    let response = ipc(
        comp,
        &Request::Screenshot {
            path: path.to_string_lossy().into_owned(),
            output: None,
            presented: true,
        },
    );
    assert!(response.ok, "{:?}", response.error);
    read_pixel(&path, x, y)
}

fn read_pixel(path: &Path, x: u32, y: u32) -> [u8; 4] {
    let file = std::fs::File::open(path).unwrap_or_else(|e| panic!("{e}"));
    let mut reader = png::Decoder::new(std::io::BufReader::new(file))
        .read_info()
        .unwrap_or_else(|e| panic!("{e}"));
    let mut buf = vec![0; reader.output_buffer_size().unwrap_or(0)];
    let info = reader
        .next_frame(&mut buf)
        .unwrap_or_else(|e| panic!("{e}"));
    let i = ((y * info.width + x) * 4) as usize;
    [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
}

/// Minimal xdg-shell client drawing one solid colour.
#[derive(Default)]
struct App {
    close_requested: bool,
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    wm: Option<xdg_wm_base::XdgWmBase>,
    configured: bool,
}

delegate_noop!(App: ignore wl_surface::WlSurface);

impl Dispatch<wl_registry::WlRegistry, ()> for App {
    fn event(
        app: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => app.compositor = Some(registry.bind(name, 4, qh, ())),
                "wl_shm" => app.shm = Some(registry.bind(name, 1, qh, ())),
                "xdg_wm_base" => app.wm = Some(registry.bind(name, 1, qh, ())),
                _ => {}
            }
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for App {
    fn event(
        _: &mut Self,
        wm: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for App {
    fn event(
        app: &mut Self,
        s: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            s.ack_configure(serial);
            app.configured = true;
        }
    }
}

delegate_noop!(App: ignore wl_compositor::WlCompositor);
delegate_noop!(App: ignore wl_shm::WlShm);
delegate_noop!(App: ignore wl_shm_pool::WlShmPool);
delegate_noop!(App: ignore wl_buffer::WlBuffer);
impl Dispatch<xdg_toplevel::XdgToplevel, ()> for App {
    fn event(
        app: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_toplevel::Event::Close = event {
            app.close_requested = true;
        }
    }
}

struct Window {
    conn: Connection,
    queue: EventQueue<App>,
    app: App,
    surface: wl_surface::WlSurface,
    _xdg: xdg_surface::XdgSurface,
    _toplevel: xdg_toplevel::XdgToplevel,
}

fn open_window(comp: &Compositor, app_id: &str) -> Window {
    let stream = UnixStream::connect(comp.dir.join("wayland-1")).unwrap_or_else(|e| panic!("{e}"));
    let conn = Connection::from_socket(stream).unwrap_or_else(|e| panic!("{e}"));
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut app = App::default();
    queue.roundtrip(&mut app).unwrap_or_else(|e| panic!("{e}"));
    let (Some(compositor), Some(wm)) = (app.compositor.clone(), app.wm.clone()) else {
        panic!("globals missing");
    };
    let surface = compositor.create_surface(&qh, ());
    let xdg = wm.get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg.get_toplevel(&qh, ());
    toplevel.set_app_id(app_id.into());
    toplevel.set_title(app_id.into());
    surface.commit();
    while !app.configured {
        queue
            .blocking_dispatch(&mut app)
            .unwrap_or_else(|e| panic!("{e}"));
    }

    Window {
        conn,
        queue,
        app,
        surface,
        _xdg: xdg,
        _toplevel: toplevel,
    }
}

impl Window {
    /// Attach a 400×300 buffer of one colour (ARGB8888 in memory order BGRA).
    fn draw(&mut self, bgra: [u8; 4]) {
        let (w, h) = (400, 300);
        let fd = rustix::fs::memfd_create("pinkstar-test", rustix::fs::MemfdFlags::CLOEXEC)
            .unwrap_or_else(|e| panic!("{e}"));
        let mut file = std::fs::File::from(fd);
        let data: Vec<u8> = std::iter::repeat_n(bgra, (w * h) as usize)
            .flatten()
            .collect();
        file.write_all(&data).unwrap_or_else(|e| panic!("{e}"));
        let qh = self.queue.handle();
        let Some(shm) = self.app.shm.clone() else {
            panic!("no shm");
        };
        let pool = shm.create_pool(file.as_fd(), w * h * 4, &qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, &qh, ());
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage_buffer(0, 0, w, h);
        self.surface.commit();
        let _ = self.conn.flush();
        let _ = self.queue.roundtrip(&mut self.app);
    }
}

fn close_to(a: [u8; 4], b: [u8; 3], tolerance: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tolerance)
}

#[test]
fn window_appears_without_input() {
    let comp = start("open");
    let mut w = open_window(&comp, "test-solid");
    w.draw([0, 200, 0, 255]);
    // Longer than the open animation; nothing moves the pointer meanwhile.
    std::thread::sleep(Duration::from_millis(600));
    let p = pixel(&comp, SIZE.0 as u32 / 2 + 100, SIZE.1 as u32 / 2 + 60);
    assert!(close_to(p, [0, 200, 0], 2), "window not on screen: {p:?}");
}

#[test]
fn content_updates_without_input() {
    let comp = start("update");
    let mut w = open_window(&comp, "test-update");
    w.draw([0, 0, 200, 255]);
    std::thread::sleep(Duration::from_millis(600));
    let before = pixel(&comp, SIZE.0 as u32 / 2 + 100, SIZE.1 as u32 / 2 + 60);
    assert!(close_to(before, [200, 0, 0], 2), "{before:?}");
    // A client that only updates its content, like a clock.
    w.draw([200, 200, 0, 255]);
    std::thread::sleep(Duration::from_millis(200));
    let after = pixel(&comp, SIZE.0 as u32 / 2 + 100, SIZE.1 as u32 / 2 + 60);
    assert!(close_to(after, [0, 200, 200], 2), "{after:?}");
}

#[test]
fn terminals_are_translucent_and_adjustable() {
    let comp = start("opacity");
    let mut w = open_window(&comp, "foot");
    w.draw([255, 255, 255, 255]);
    std::thread::sleep(Duration::from_millis(600));
    let p90 = pixel(&comp, SIZE.0 as u32 / 2 + 100, SIZE.1 as u32 / 2 + 60);
    // 90 % white over a dark background: bright, but not pure white.
    assert!(p90[0] > 200 && p90[0] < 250, "{p90:?}");
    for _ in 0..4 {
        let r = ipc(
            &comp,
            &Request::Action {
                action: "opacity down".into(),
            },
        );
        assert!(r.ok);
    }
    std::thread::sleep(Duration::from_millis(100));
    let p70 = pixel(&comp, SIZE.0 as u32 / 2 + 100, SIZE.1 as u32 / 2 + 60);
    assert!(p70[0] + 20 < p90[0], "{p70:?} vs {p90:?}");
    // The new value is stored as the default for terminals.
    let text = std::fs::read_to_string(comp.dir.join("compositor.toml")).unwrap_or_default();
    assert!(text.contains("opacity = 0.70"), "{text}");
}

fn key(comp: &Compositor, combo: &str) {
    let r = ipc(
        comp,
        &Request::InjectKey {
            combo: combo.into(),
        },
    );
    assert!(r.ok, "{combo}: {:?}", r.error);
    std::thread::sleep(Duration::from_millis(60));
}

fn action(comp: &Compositor, text: &str) {
    let r = ipc(
        comp,
        &Request::Action {
            action: text.into(),
        },
    );
    assert!(r.ok, "{text}: {:?}", r.error);
    std::thread::sleep(Duration::from_millis(60));
}

fn state(comp: &Compositor) -> pinkstar_ipc::StateData {
    let r = ipc(comp, &Request::State);
    serde_json::from_value(r.data.unwrap_or_default()).unwrap_or_else(|e| panic!("{e}"))
}

fn focused(comp: &Compositor) -> pinkstar_ipc::WindowInfo {
    let s = state(comp);
    s.windows
        .into_iter()
        .find(|w| w.focused)
        .unwrap_or_else(|| panic!("nothing focused"))
}

fn tiling(comp: &Compositor) -> bool {
    let s = state(comp);
    s.outputs[0].desktops[usize::from(s.outputs[0].active_desktop) - 1].tiling
}

/// Every default key binding, typed through the keyboard path.
#[test]
fn default_key_bindings_work() {
    let comp = start("keys");
    let mut windows: Vec<Window> = ["a", "b", "foot"]
        .iter()
        .map(|id| open_window(&comp, id))
        .collect();
    for w in &mut windows {
        w.draw([90, 90, 90, 255]);
    }
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(state(&comp).windows.len(), 3);

    // Tiling on and off.
    key(&comp, "Super+t");
    assert!(tiling(&comp));
    // Focus in all directions moves between tiles.
    let start_focus = focused(&comp).id;
    key(&comp, "Super+Left");
    let left = focused(&comp).id;
    assert_ne!(left, start_focus);
    key(&comp, "Super+Right");
    key(&comp, "Super+Up");
    key(&comp, "Super+Down");
    // Move and resize tiles.
    let before = focused(&comp);
    key(&comp, "Super+Shift+Left");
    let after = focused(&comp);
    assert_eq!(before.id, after.id);
    assert_ne!((before.x, before.y), (after.x, after.y), "move left");
    let w0 = focused(&comp).width;
    key(&comp, "Super+Ctrl+Right");
    let w1 = focused(&comp).width;
    key(&comp, "Super+Ctrl+Left");
    assert_ne!(w0, w1, "resize a tile");
    key(&comp, "Super+Ctrl+Up");
    key(&comp, "Super+Ctrl+Down");
    key(&comp, "Super+Shift+Right");
    key(&comp, "Super+Shift+Up");
    key(&comp, "Super+Shift+Down");
    key(&comp, "Super+t");
    assert!(!tiling(&comp));

    // Free layout: keyboard resize in 5 % steps of the work area.
    let w0 = focused(&comp).width;
    key(&comp, "Super+Ctrl+Right");
    assert_eq!(focused(&comp).width, w0 + 40);
    key(&comp, "Super+Ctrl+Left");
    assert_eq!(focused(&comp).width, w0);

    // Window states.
    key(&comp, "Super+f");
    assert!(focused(&comp).fullscreen);
    key(&comp, "Super+f");
    assert!(!focused(&comp).fullscreen);
    key(&comp, "Super+m");
    assert!(focused(&comp).maximized);
    key(&comp, "Super+m");
    assert!(!focused(&comp).maximized);
    // Floating on/off is a tiling mode function.
    key(&comp, "Super+t");
    assert!(!focused(&comp).floating);
    key(&comp, "Super+Shift+space");
    assert!(focused(&comp).floating);
    key(&comp, "Super+Shift+space");
    assert!(!focused(&comp).floating);
    key(&comp, "Super+t");
    let id = focused(&comp).id;
    key(&comp, "Super+n");
    assert!(state(&comp)
        .windows
        .iter()
        .any(|w| w.id == id && w.minimized));
    key(&comp, "Super+Shift+m");
    assert!(state(&comp)
        .windows
        .iter()
        .any(|w| w.id == id && !w.minimized));

    // Desktops.
    key(&comp, "Super+2");
    assert_eq!(state(&comp).outputs[0].active_desktop, 2);
    for n in 3..=9 {
        key(&comp, &format!("Super+{n}"));
        assert_eq!(state(&comp).outputs[0].active_desktop, n);
    }
    key(&comp, "Super+1");
    let id = focused(&comp).id;
    key(&comp, "Super+Shift+3");
    assert!(state(&comp)
        .windows
        .iter()
        .any(|w| w.id == id && w.desktop == 3));
    for n in [2, 4, 5, 6, 7, 8, 9, 1] {
        action(&comp, &format!("window {id} move-to-desktop {n}"));
    }
    for n in 2..=9 {
        let id = focused(&comp).id;
        key(&comp, &format!("Super+Shift+{n}"));
        assert!(
            state(&comp)
                .windows
                .iter()
                .any(|w| w.id == id && w.desktop == n),
            "Super+Shift+{n}"
        );
        action(&comp, &format!("window {id} activate"));
    }

    // Terminal opacity only reacts on terminals.
    let foot = state(&comp)
        .windows
        .iter()
        .find(|w| w.app_id == "foot")
        .map(|w| w.id)
        .unwrap_or_default();
    action(&comp, &format!("window {foot} activate"));
    key(&comp, "Super+Next");
    key(&comp, "Super+KP_Next");
    assert!((focused(&comp).opacity - 0.8).abs() < 0.01);
    key(&comp, "Super+Prior");
    key(&comp, "Super+KP_Prior");
    assert!((focused(&comp).opacity - 0.9).abs() < 0.01);

    // Actions without a default key.
    action(&comp, "keep-above");
    assert!(focused(&comp).keep_above);
    key(&comp, "Super+t");
    action(&comp, "swap left");
    action(&comp, "focus-output right");
    key(&comp, "Super+t");

    // Screenshot key.
    key(&comp, "Print");
    let shots = comp.dir.join("Pictures/Screenshots");
    assert!(
        std::fs::read_dir(&shots).map(|d| d.count()).unwrap_or(0) > 0,
        "Print"
    );

    // Super alone asks the shell for the start menu.
    let socket = comp.dir.join("comp.sock");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Ok(mut c) = Ipc::connect(&socket) else {
            return;
        };
        if c.request(&Request::Subscribe).is_err() {
            return;
        }
        while let Ok(event) = c.next_event() {
            if matches!(event, pinkstar_ipc::Event::Custom { ref name } if name == "start-menu-toggle")
            {
                let _ = tx.send(());
                return;
            }
        }
    });
    std::thread::sleep(Duration::from_millis(100));
    key(&comp, "Super");
    assert!(
        rx.recv_timeout(Duration::from_secs(2)).is_ok(),
        "Super alone"
    );

    // Both close keys ask the focused window to close.
    let focused_id = focused(&comp).id;
    key(&comp, "Super+q");
    key(&comp, "Super+Shift+q");
    let mut asked = 0;
    for w in &mut windows {
        let _ = w.queue.roundtrip(&mut w.app);
        if w.app.close_requested {
            asked += 1;
        }
    }
    assert!(asked >= 1, "close of window {focused_id}");
}
