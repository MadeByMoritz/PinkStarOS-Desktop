// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Minimal ext-session-lock client for the tests: locks, covers every
//! output with one colour and unlocks on request. Never part of a release.

use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_keyboard, wl_output, wl_registry, wl_seat, wl_shm, wl_shm_pool,
    wl_surface,
};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, QueueHandle};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1, ext_session_lock_surface_v1, ext_session_lock_v1,
};

use super::Compositor;

#[derive(Default)]
pub struct LockState {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    manager: Option<ext_session_lock_manager_v1::ExtSessionLockManagerV1>,
    outputs: Vec<wl_output::WlOutput>,
    pub locked: bool,
    pub finished: bool,
    /// Configures received (serial, width, height) not yet answered.
    configures: Vec<(
        ext_session_lock_surface_v1::ExtSessionLockSurfaceV1,
        u32,
        u32,
        u32,
    )>,
    pub keys: Vec<u32>,
    pub keyboard_focus: bool,
}

pub struct LockClient {
    pub conn: Connection,
    pub queue: EventQueue<LockState>,
    pub state: LockState,
    lock: Option<ext_session_lock_v1::ExtSessionLockV1>,
    surfaces: Vec<(
        wl_surface::WlSurface,
        ext_session_lock_surface_v1::ExtSessionLockSurfaceV1,
    )>,
    colour: [u8; 4],
}

impl LockClient {
    /// Connect and ask for the lock; surfaces are drawn in `bgra`.
    pub fn lock(comp: &Compositor, bgra: [u8; 4]) -> LockClient {
        Self::lock_socket(&comp.dir.join("wayland-1"), bgra)
    }

    /// Same as [`LockClient::lock`] on any Wayland socket.
    pub fn lock_socket(socket: &std::path::Path, bgra: [u8; 4]) -> LockClient {
        let stream = UnixStream::connect(socket).unwrap_or_else(|e| panic!("{e}"));
        let conn = Connection::from_socket(stream).unwrap_or_else(|e| panic!("{e}"));
        let mut queue = conn.new_event_queue();
        let qh = queue.handle();
        conn.display().get_registry(&qh, ());
        let mut state = LockState::default();
        queue
            .roundtrip(&mut state)
            .unwrap_or_else(|e| panic!("{e}"));
        let manager = state
            .manager
            .clone()
            .unwrap_or_else(|| panic!("no session lock"));
        let compositor = state
            .compositor
            .clone()
            .unwrap_or_else(|| panic!("no compositor"));
        let lock = manager.lock(&qh, ());
        let mut surfaces = Vec::new();
        for output in state.outputs.clone() {
            let surface = compositor.create_surface(&qh, ());
            let lock_surface = lock.get_lock_surface(&surface, &output, &qh, ());
            surfaces.push((surface, lock_surface));
        }
        let mut client = LockClient {
            conn,
            queue,
            state,
            lock: Some(lock),
            surfaces,
            colour: bgra,
        };
        client.pump();
        client
    }

    /// Answer configures and process events.
    pub fn pump(&mut self) {
        let _ = self.queue.roundtrip(&mut self.state);
        for (lock_surface, serial, w, h) in std::mem::take(&mut self.state.configures) {
            lock_surface.ack_configure(serial);
            if let Some((surface, _)) = self.surfaces.iter().find(|(_, l)| *l == lock_surface) {
                let surface = surface.clone();
                self.draw(&surface, w as i32, h as i32);
            }
        }
        let _ = self.conn.flush();
        let _ = self.queue.roundtrip(&mut self.state);
    }

    fn draw(&mut self, surface: &wl_surface::WlSurface, w: i32, h: i32) {
        let qh = self.queue.handle();
        let Some(shm) = self.state.shm.clone() else {
            panic!("no shm");
        };
        let fd = rustix::fs::memfd_create("pinkstar-lock-test", rustix::fs::MemfdFlags::CLOEXEC)
            .unwrap_or_else(|e| panic!("{e}"));
        let mut file = std::fs::File::from(fd);
        let data: Vec<u8> = std::iter::repeat_n(self.colour, (w * h) as usize)
            .flatten()
            .collect();
        file.write_all(&data).unwrap_or_else(|e| panic!("{e}"));
        let pool = shm.create_pool(file.as_fd(), w * h * 4, &qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, &qh, ());
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, w, h);
        surface.commit();
    }

    pub fn wait(&mut self, what: &str, done: impl Fn(&LockState) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done(&self.state) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
            self.pump();
        }
    }

    pub fn unlock(mut self) {
        if let Some(lock) = self.lock.take() {
            lock.unlock_and_destroy();
        }
        let _ = self.conn.flush();
        let _ = self.queue.roundtrip(&mut self.state);
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for LockState {
    fn event(
        state: &mut Self,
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
                "wl_compositor" => state.compositor = Some(registry.bind(name, 4, qh, ())),
                "wl_shm" => state.shm = Some(registry.bind(name, 1, qh, ())),
                "wl_output" => state.outputs.push(registry.bind(name, 3, qh, ())),
                "wl_seat" => {
                    registry.bind::<wl_seat::WlSeat, _, _>(name, 5, qh, ());
                }
                "ext_session_lock_manager_v1" => {
                    state.manager = Some(registry.bind(name, 1, qh, ()));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for LockState {
    fn event(
        _: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: wayland_client::WEnum::Value(caps),
        } = event
        {
            if caps.contains(wl_seat::Capability::Keyboard) {
                seat.get_keyboard(qh, ());
            }
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for LockState {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Enter { .. } => state.keyboard_focus = true,
            wl_keyboard::Event::Leave { .. } => state.keyboard_focus = false,
            wl_keyboard::Event::Key { key, .. } => state.keys.push(key),
            _ => {}
        }
    }
}

impl Dispatch<ext_session_lock_v1::ExtSessionLockV1, ()> for LockState {
    fn event(
        state: &mut Self,
        _: &ext_session_lock_v1::ExtSessionLockV1,
        event: ext_session_lock_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_session_lock_v1::Event::Locked => state.locked = true,
            ext_session_lock_v1::Event::Finished => state.finished = true,
            _ => {}
        }
    }
}

impl Dispatch<ext_session_lock_surface_v1::ExtSessionLockSurfaceV1, ()> for LockState {
    fn event(
        state: &mut Self,
        surface: &ext_session_lock_surface_v1::ExtSessionLockSurfaceV1,
        event: ext_session_lock_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_session_lock_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            state
                .configures
                .push((surface.clone(), serial, width, height));
        }
    }
}

delegate_noop!(LockState: ignore wl_compositor::WlCompositor);
delegate_noop!(LockState: ignore wl_shm::WlShm);
delegate_noop!(LockState: ignore wl_shm_pool::WlShmPool);
delegate_noop!(LockState: ignore wl_buffer::WlBuffer);
delegate_noop!(LockState: ignore wl_surface::WlSurface);
delegate_noop!(LockState: ignore wl_output::WlOutput);
delegate_noop!(LockState: ignore ext_session_lock_manager_v1::ExtSessionLockManagerV1);
