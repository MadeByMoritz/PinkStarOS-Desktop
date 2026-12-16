// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! ext-image-copy-capture with an output source, as screenshot tools and
//! the desktop portal use it.

mod common;

use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use common::*;
use wayland_client::protocol::{wl_buffer, wl_output, wl_registry, wl_shm, wl_shm_pool};
use wayland_client::{delegate_noop, Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1, ext_foreign_toplevel_list_v1,
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1, ext_image_capture_source_v1,
    ext_output_image_capture_source_manager_v1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1, ext_image_copy_capture_manager_v1,
    ext_image_copy_capture_session_v1,
};

#[derive(Default)]
struct Grab {
    shm: Option<wl_shm::WlShm>,
    output: Option<wl_output::WlOutput>,
    sources:
        Option<ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1>,
    copy: Option<ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1>,
    list: Option<ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1>,
    windows: Option<
        ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
    >,
    toplevels: Vec<(ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1, String)>,
    stopped: bool,
    size: Option<(u32, u32)>,
    argb: bool,
    constraints_done: bool,
    ready: bool,
    failed: bool,
}

impl Dispatch<wl_registry::WlRegistry, ()> for Grab {
    fn event(
        g: &mut Self,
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
                "wl_shm" => g.shm = Some(registry.bind(name, 1, qh, ())),
                "wl_output" if g.output.is_none() => {
                    g.output = Some(registry.bind(name, 3, qh, ()))
                }
                "ext_output_image_capture_source_manager_v1" => {
                    g.sources = Some(registry.bind(name, 1, qh, ()))
                }
                "ext_foreign_toplevel_list_v1" => g.list = Some(registry.bind(name, 1, qh, ())),
                "ext_foreign_toplevel_image_capture_source_manager_v1" => {
                    g.windows = Some(registry.bind(name, 1, qh, ()))
                }
                "ext_image_copy_capture_manager_v1" => {
                    g.copy = Some(registry.bind(name, 1, qh, ()))
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1, ()> for Grab {
    fn event(
        g: &mut Self,
        _: &ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event as E;
        match event {
            E::BufferSize { width, height } => g.size = Some((width, height)),
            E::ShmFormat {
                format: WEnum::Value(wl_shm::Format::Argb8888),
            } => g.argb = true,
            E::Done => g.constraints_done = true,
            E::Stopped => g.stopped = true,
            _ => {}
        }
    }
}

impl Dispatch<ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1, ()> for Grab {
    fn event(
        g: &mut Self,
        _: &ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_image_copy_capture_frame_v1::Event::Ready => g.ready = true,
            ext_image_copy_capture_frame_v1::Event::Failed { .. } => g.failed = true,
            _ => {}
        }
    }
}

impl Dispatch<ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1, ()> for Grab {
    fn event(
        g: &mut Self,
        _: &ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            g.toplevels.push((toplevel, String::new()));
        }
    }

    wayland_client::event_created_child!(Grab, ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1, ()> for Grab {
    fn event(
        g: &mut Self,
        handle: &ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_handle_v1::Event::AppId { app_id } = event {
            if let Some((_, id)) = g.toplevels.iter_mut().find(|(h, _)| h == handle) {
                *id = app_id;
            }
        }
    }
}

delegate_noop!(Grab: ignore ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(Grab: ignore wl_shm::WlShm);
delegate_noop!(Grab: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Grab: ignore wl_buffer::WlBuffer);
delegate_noop!(Grab: ignore wl_output::WlOutput);
delegate_noop!(Grab: ignore ext_image_capture_source_v1::ExtImageCaptureSourceV1);
delegate_noop!(Grab: ignore ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(Grab: ignore ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1);

#[test]
fn output_capture_copies_the_screen() {
    let comp = start("capture");
    let mut w = open_window(&comp, "captured");
    w.draw([0, 200, 0, 255]);
    let center = (SIZE.0 as u32 / 2 + 100, SIZE.1 as u32 / 2 + 60);
    wait_pixel(&comp, center.0, center.1, [0, 200, 0], "window");

    let stream = UnixStream::connect(comp.dir.join("wayland-1")).unwrap_or_else(|e| panic!("{e}"));
    let conn = Connection::from_socket(stream).unwrap_or_else(|e| panic!("{e}"));
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut g = Grab::default();
    queue.roundtrip(&mut g).unwrap_or_else(|e| panic!("{e}"));
    let (Some(sources), Some(copy), Some(output), Some(shm)) = (
        g.sources.clone(),
        g.copy.clone(),
        g.output.clone(),
        g.shm.clone(),
    ) else {
        panic!("capture globals missing");
    };
    let source = sources.create_source(&output, &qh, ());
    let session = copy.create_session(
        &source,
        ext_image_copy_capture_manager_v1::Options::empty(),
        &qh,
        (),
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while !g.constraints_done {
        assert!(Instant::now() < deadline, "no constraints");
        queue
            .blocking_dispatch(&mut g)
            .unwrap_or_else(|e| panic!("{e}"));
    }
    let (width, height) = g.size.unwrap_or_else(|| panic!("no size"));
    assert_eq!((width, height), (SIZE.0 as u32, SIZE.1 as u32));
    assert!(g.argb);

    let len = (width * height * 4) as usize;
    let fd = rustix::fs::memfd_create("capture-test", rustix::fs::MemfdFlags::CLOEXEC)
        .unwrap_or_else(|e| panic!("{e}"));
    let mut file = std::fs::File::from(fd);
    file.write_all(&vec![0u8; len])
        .unwrap_or_else(|e| panic!("{e}"));
    let pool = shm.create_pool(file.as_fd(), len as i32, &qh, ());
    let buffer = pool.create_buffer(
        0,
        width as i32,
        height as i32,
        width as i32 * 4,
        wl_shm::Format::Argb8888,
        &qh,
        (),
    );
    let frame = session.create_frame(&qh, ());
    frame.attach_buffer(&buffer);
    frame.damage_buffer(0, 0, width as i32, height as i32);
    frame.capture();
    while !g.ready && !g.failed {
        assert!(Instant::now() < deadline, "no frame");
        queue
            .blocking_dispatch(&mut g)
            .unwrap_or_else(|e| panic!("{e}"));
    }
    assert!(g.ready, "capture failed");
    let mut data = vec![0u8; len];
    std::os::unix::fs::FileExt::read_exact_at(&file, &mut data, 0)
        .unwrap_or_else(|e| panic!("{e}"));
    let i = ((center.1 * width + center.0) * 4) as usize;
    // Memory order B, G, R, A.
    assert_eq!(&data[i..i + 4], &[0, 200, 0, 255]);
}

/// A window is captured alone, and a second frame only comes once the
/// picture changed.
#[test]
fn window_capture_waits_for_changes() {
    let comp = start("capture-window");
    let mut back = open_window(&comp, "shared");
    back.draw([200, 0, 0, 255]);
    let mut front = open_window(&comp, "covers");
    front.draw([0, 0, 200, 255]);
    front.wait_for("focus", |a| a.keyboard_focus);
    // Windows fade in.
    std::thread::sleep(Duration::from_millis(500));

    let stream = UnixStream::connect(comp.dir.join("wayland-1")).unwrap_or_else(|e| panic!("{e}"));
    let conn = Connection::from_socket(stream).unwrap_or_else(|e| panic!("{e}"));
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut g = Grab::default();
    for _ in 0..3 {
        queue.roundtrip(&mut g).unwrap_or_else(|e| panic!("{e}"));
    }
    let (Some(windows), Some(copy), Some(shm)) = (g.windows.clone(), g.copy.clone(), g.shm.clone())
    else {
        panic!("capture globals missing");
    };
    let handle = g
        .toplevels
        .iter()
        .find(|(_, id)| id == "shared")
        .map(|(h, _)| h.clone())
        .unwrap_or_else(|| panic!("window not announced: {:?}", g.toplevels));
    let source = windows.create_source(&handle, &qh, ());
    let session = copy.create_session(
        &source,
        ext_image_copy_capture_manager_v1::Options::empty(),
        &qh,
        (),
    );
    while !g.constraints_done {
        queue
            .blocking_dispatch(&mut g)
            .unwrap_or_else(|e| panic!("{e}"));
    }
    let (width, height) = g.size.unwrap_or_else(|| panic!("no size"));
    let len = (width * height * 4) as usize;
    let fd = rustix::fs::memfd_create("capture-test", rustix::fs::MemfdFlags::CLOEXEC)
        .unwrap_or_else(|e| panic!("{e}"));
    let file = std::fs::File::from(fd);
    file.set_len(len as u64).unwrap_or_else(|e| panic!("{e}"));
    let pool = shm.create_pool(file.as_fd(), len as i32, &qh, ());
    let buffer = pool.create_buffer(
        0,
        width as i32,
        height as i32,
        width as i32 * 4,
        wl_shm::Format::Argb8888,
        &qh,
        (),
    );
    let ask = |g: &mut Grab| {
        g.ready = false;
        let frame = session.create_frame(&qh, ());
        frame.attach_buffer(&buffer);
        frame.damage_buffer(0, 0, width as i32, height as i32);
        frame.capture();
        frame
    };
    let middle = || {
        let mut px = [0u8; 4];
        let at = u64::from((height / 2 * width + width / 2) * 4);
        std::os::unix::fs::FileExt::read_exact_at(&file, &mut px, at)
            .unwrap_or_else(|e| panic!("{e}"));
        px
    };
    let frame = ask(&mut g);
    while !g.ready && !g.failed {
        queue
            .blocking_dispatch(&mut g)
            .unwrap_or_else(|e| panic!("{e}"));
    }
    // The blue window, although the red one lies over it.
    assert_eq!(middle(), [200, 0, 0, 255]);

    frame.destroy();
    let _second = ask(&mut g);
    for _ in 0..5 {
        queue.roundtrip(&mut g).unwrap_or_else(|e| panic!("{e}"));
        std::thread::sleep(Duration::from_millis(40));
    }
    assert!(!g.ready && !g.failed, "a frame without a change");
    back.draw([0, 200, 0, 255]);
    while !g.ready && !g.failed {
        queue
            .blocking_dispatch(&mut g)
            .unwrap_or_else(|e| panic!("{e}"));
    }
    assert_eq!(middle(), [0, 200, 0, 255]);

    // The shell knows, and the bar with which Chromium says the same is no
    // window; another flat window of the same program is one.
    let shared = state(&comp)
        .windows
        .iter()
        .find(|w| w.app_id == "shared")
        .map(|w| w.id)
        .unwrap_or_default();
    assert_eq!(
        state(&comp).sharing,
        vec![pinkstar_ipc::Shared::Window(shared)]
    );
    front.open_second("", "page is sharing your screen", (558, 62));
    assert_eq!(state(&comp).windows.len(), 2, "the notice is hidden");
    assert_eq!(state(&comp).focused, focused_before(&comp));
    front.open_second("covers", "a toolbar", (558, 62));
    assert_eq!(state(&comp).windows.len(), 3);

    // The window closes: the capture ends instead of hanging.
    drop(back);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !g.stopped {
        assert!(Instant::now() < deadline, "not stopped");
        queue.roundtrip(&mut g).unwrap_or_else(|e| panic!("{e}"));
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn focused_before(comp: &Compositor) -> Option<u64> {
    state(comp)
        .windows
        .iter()
        .find(|w| w.app_id == "covers")
        .map(|w| w.id)
}
