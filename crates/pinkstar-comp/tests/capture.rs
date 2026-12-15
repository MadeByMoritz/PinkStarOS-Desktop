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
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_image_capture_source_v1, ext_output_image_capture_source_manager_v1,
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
