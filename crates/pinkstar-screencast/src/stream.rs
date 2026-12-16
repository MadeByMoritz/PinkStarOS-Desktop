// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The PipeWire side: one video stream that follows the capture.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_int;
use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use gbm::{BufferObjectFlags, Device, Format as GbmFormat, Modifier};
use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use pw::stream::{Stream, StreamFlags, StreamRc, StreamState};
use pw::sys::pw_buffer;
use spa::param::video::VideoInfoRaw;
use spa::param::ParamType;
use spa::pod::deserialize::PodDeserializer;
use spa::pod::Pod;
use spa::support::system::IoFlags;
use wayland_client::protocol::wl_buffer::WlBuffer;

use crate::format::{self, Agreed};
use crate::wl::{Frame, Wanted, Wl};
use crate::{Info, Source};

/// The compositor fills the buffer with its next picture, so it is asked
/// this long before.
const EARLY: Duration = Duration::from_millis(6);

/// One buffer of the stream. Its memory belongs to us.
struct Slot {
    wl: WlBuffer,
    stride: u32,
    size: u32,
    /// Keeps the memory alive as long as PipeWire uses its number.
    _fd: OwnedFd,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.wl.destroy();
    }
}

struct State {
    wl: Wl,
    wanted: Wanted,
    gpu: Option<Device<std::fs::File>>,
    /// Modifiers that give buffers with a single plane.
    modifiers: Vec<u64>,
    agreed: Agreed,
    /// Shortest time between two pictures.
    pace: Duration,
    /// When the next picture is due at that pace.
    due: Option<Instant>,
    slots: HashMap<usize, Slot>,
    /// The buffer the compositor is filling.
    filling: Option<usize>,
    streaming: bool,
    sequence: u64,
}

fn key(buffer: *mut pw_buffer) -> usize {
    buffer as usize
}

/// The render node with this device number.
fn open_gpu(device: u64) -> Option<Device<std::fs::File>> {
    use std::os::unix::fs::MetadataExt;
    let node = std::fs::read_dir("/dev/dri")
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| std::fs::metadata(p).is_ok_and(|m| m.rdev() == device))?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&node)
        .map_err(|e| tracing::info!("{}: {e}", node.display()))
        .ok()?;
    Device::new(file).ok()
}

struct GpuMemory {
    fd: OwnedFd,
    stride: u32,
    offset: u32,
    modifier: u64,
}

fn allocate(gpu: &Device<std::fs::File>, w: u32, h: u32, modifiers: &[u64]) -> Option<GpuMemory> {
    let bo = gpu
        .create_buffer_object_with_modifiers2::<()>(
            w,
            h,
            GbmFormat::Xrgb8888,
            modifiers.iter().map(|m| Modifier::from(*m)),
            BufferObjectFlags::RENDERING,
        )
        .ok()?;
    (bo.plane_count() == 1).then_some(())?;
    Some(GpuMemory {
        fd: bo.fd_for_plane(0).ok()?,
        stride: bo.stride_for_plane(0),
        offset: bo.offset(0),
        modifier: bo.modifier().into(),
    })
}

impl State {
    fn new(source: &Source, cursor: bool) -> Result<Self, String> {
        let mut wl = Wl::connect(source, cursor)?;
        let wanted = wl
            .take_events()
            .wanted
            .filter(|w| w.width > 0 && w.height > 0)
            .ok_or("nothing to capture")?;
        let gpu = wanted.device.and_then(open_gpu);
        let mut state = Self {
            wl,
            wanted,
            gpu,
            modifiers: Vec::new(),
            agreed: Agreed::Memory,
            pace: Duration::ZERO,
            due: None,
            slots: HashMap::new(),
            filling: None,
            streaming: false,
            sequence: 0,
        };
        state.find_modifiers();
        Ok(state)
    }

    fn find_modifiers(&mut self) {
        self.modifiers = match &self.gpu {
            Some(gpu) => self
                .wanted
                .modifiers
                .iter()
                .copied()
                .filter(|m| allocate(gpu, 256, 256, &[*m]).is_some())
                .collect(),
            None => Vec::new(),
        };
    }

    /// Formats in the order of preference; `fixed` is a choice just made.
    fn offers(&self, fixed: Option<u64>) -> Vec<Vec<u8>> {
        let (w, h) = (self.wanted.width, self.wanted.height);
        let mut out = Vec::new();
        out.extend(fixed.and_then(|m| format::offer(w, h, &[m])));
        if !self.modifiers.is_empty() {
            out.extend(format::offer(w, h, &self.modifiers));
        }
        out.extend(format::offer(w, h, &[]));
        out
    }

    /// The format was agreed on. Returns the parameters that answer it.
    fn format_agreed(&mut self, agreed: Agreed, info: VideoInfoRaw) -> Vec<Vec<u8>> {
        let (w, h) = (self.wanted.width, self.wanted.height);
        if (info.size().width, info.size().height) != (w, h) {
            // An old offer; the one with the new size is on its way.
            return Vec::new();
        }
        let rate = info.max_framerate();
        self.pace = if rate.num > 0 {
            Duration::from_secs_f64(f64::from(rate.denom) / f64::from(rate.num))
        } else {
            Duration::ZERO
        };
        if let Agreed::Open(list) = &agreed {
            let found = self
                .gpu
                .as_ref()
                .and_then(|gpu| allocate(gpu, w, h, list))
                .map(|m| m.modifier);
            if found.is_none() {
                self.modifiers.clear();
            }
            return self.offers(found);
        }
        tracing::debug!(?agreed, w, h, "format agreed");
        let gpu = matches!(agreed, Agreed::Gpu(_));
        self.agreed = agreed;
        let stride = w * 4;
        [format::buffers(stride * h, stride, gpu), format::header()]
            .into_iter()
            .flatten()
            .collect()
    }

    fn make_slot(&self) -> Option<(Slot, u32, u32, RawFd)> {
        let (w, h) = (self.wanted.width, self.wanted.height);
        let (wl, fd, stride, offset, kind) = match self.agreed {
            Agreed::Gpu(modifier) => {
                let m = allocate(self.gpu.as_ref()?, w, h, &[modifier])?;
                let wl = self
                    .wl
                    .gpu_buffer(m.fd.as_fd(), w, h, m.stride, m.offset, m.modifier)?;
                (wl, m.fd, m.stride, m.offset, spa::sys::SPA_DATA_DmaBuf)
            }
            _ => {
                let fd = rustix::fs::memfd_create(
                    "pinkstar-screencast",
                    rustix::fs::MemfdFlags::CLOEXEC | rustix::fs::MemfdFlags::ALLOW_SEALING,
                )
                .ok()?;
                let stride = w * 4;
                rustix::fs::ftruncate(&fd, u64::from(stride) * u64::from(h)).ok()?;
                // The receiver relies on the memory not getting smaller.
                let _ = rustix::fs::fcntl_add_seals(&fd, rustix::fs::SealFlags::SHRINK);
                let wl = self.wl.shm_buffer(fd.as_fd(), w, h, stride);
                (wl, fd, stride, 0, spa::sys::SPA_DATA_MemFd)
            }
        };
        self.wl.flush();
        let raw = fd.as_raw_fd();
        let slot = Slot {
            wl,
            stride,
            size: stride * h,
            _fd: fd,
        };
        Some((slot, offset, kind, raw))
    }

    /// How long to wait before the next picture may be asked for.
    fn due_in(&self) -> Duration {
        self.due
            .map(|t| t.saturating_duration_since(Instant::now() + EARLY))
            .unwrap_or_default()
    }
}

/// Fills in what PipeWire needs to know about a new buffer.
fn add_buffer(state: &Rc<RefCell<State>>, buffer: *mut pw_buffer) {
    let mut s = state.borrow_mut();
    let Some((slot, offset, kind, fd)) = s.make_slot() else {
        tracing::warn!("no memory for a picture");
        return;
    };
    // SAFETY: PipeWire passes a valid buffer whose descriptions stay in
    // place until `remove_buffer`; we asked for one block per buffer and
    // check that there is one.
    unsafe {
        let spa_buffer = (*buffer).buffer;
        if spa_buffer.is_null() || (*spa_buffer).n_datas < 1 {
            return;
        }
        let data = &mut *(*spa_buffer).datas;
        data.type_ = kind;
        data.flags = spa::sys::SPA_DATA_FLAG_READWRITE;
        data.fd = i64::from(fd);
        data.mapoffset = 0;
        data.maxsize = slot.size;
        data.data = std::ptr::null_mut();
        if !data.chunk.is_null() {
            (*data.chunk).offset = offset;
            (*data.chunk).size = slot.size;
            (*data.chunk).stride = slot.stride as i32;
            (*data.chunk).flags = spa::sys::SPA_CHUNK_FLAG_NONE as c_int;
        }
    }
    s.slots.insert(key(buffer), slot);
}

fn remove_buffer(state: &Rc<RefCell<State>>, buffer: *mut pw_buffer) {
    let mut s = state.borrow_mut();
    if s.filling == Some(key(buffer)) {
        s.filling = None;
        s.wl.forget_frame();
    }
    s.slots.remove(&key(buffer));
    s.wl.flush();
}

/// Asks for the next picture if nothing is in the way. Returns how long
/// to wait when it is too early or every buffer is in use.
fn next(state: &Rc<RefCell<State>>, stream: &Stream) -> Option<Duration> {
    {
        let s = state.borrow();
        if !s.streaming || s.filling.is_some() {
            return None;
        }
        let wait = s.due_in();
        if !wait.is_zero() {
            return Some(wait);
        }
    }
    // SAFETY: the buffer is either given back with `queue_raw_buffer` in
    // `deliver` or taken back by PipeWire through `remove_buffer`.
    let buffer = unsafe { stream.dequeue_raw_buffer() };
    if buffer.is_null() {
        return Some(Duration::from_millis(8));
    }
    let mut s = state.borrow_mut();
    let s = &mut *s;
    let slot = s.slots.get(&key(buffer))?;
    s.wl.capture(&slot.wl, s.wanted.width, s.wanted.height);
    s.filling = Some(key(buffer));
    None
}

/// Hands the filled buffer to the receiver.
fn deliver(state: &Rc<RefCell<State>>, stream: &Stream, good: bool) {
    let buffer = {
        let mut s = state.borrow_mut();
        s.wl.forget_frame();
        let Some(k) = s.filling.take() else {
            return;
        };
        let Some((size, stride)) = s.slots.get(&k).map(|b| (b.size, b.stride)) else {
            return;
        };
        if good {
            let now = Instant::now();
            // Counted from when it was due, so that small delays do not
            // add up; after a pause the count starts anew.
            let from = s.due.filter(|d| *d + s.pace > now).unwrap_or(now);
            s.due = Some(from + s.pace);
            s.sequence += 1;
        }
        let buffer = k as *mut pw_buffer;
        // SAFETY: the buffer is still among the slots, so PipeWire has not
        // removed it; it was dequeued in `next` and is ours until queued.
        unsafe {
            let spa_buffer = (*buffer).buffer;
            let data = &mut *(*spa_buffer).datas;
            if !data.chunk.is_null() {
                (*data.chunk).size = if good { size } else { 0 };
                (*data.chunk).stride = stride as i32;
                (*data.chunk).flags = if good {
                    spa::sys::SPA_CHUNK_FLAG_NONE
                } else {
                    spa::sys::SPA_CHUNK_FLAG_CORRUPTED
                } as c_int;
            }
            let header = spa::sys::spa_buffer_find_meta_data(
                spa_buffer,
                spa::sys::SPA_META_Header,
                std::mem::size_of::<spa::sys::spa_meta_header>(),
            )
            .cast::<spa::sys::spa_meta_header>();
            if !header.is_null() {
                let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
                (*header).pts = now.tv_sec * 1_000_000_000 + now.tv_nsec;
                (*header).flags = if good {
                    0
                } else {
                    spa::sys::SPA_META_HEADER_FLAG_CORRUPTED
                };
                (*header).seq = s.sequence;
                (*header).dts_offset = 0;
            }
        }
        buffer
    };
    // SAFETY: dequeued from this stream, see above.
    unsafe { stream.queue_raw_buffer(buffer) };
}

fn update(stream: &Stream, params: &[Vec<u8>]) {
    let mut pods: Vec<&Pod> = params.iter().filter_map(|p| Pod::from_bytes(p)).collect();
    if pods.is_empty() {
        return;
    }
    if let Err(e) = stream.update_params(&mut pods) {
        tracing::warn!("stream parameters refused: {e}");
    }
}

/// Wakes the loop when the compositor sent something.
struct Socket(RawFd);

impl AsRawFd for Socket {
    fn as_raw_fd(&self) -> RawFd {
        self.0
    }
}

/// Why a stream is over.
pub enum End {
    /// [`crate::Cast`] was dropped.
    Asked,
    /// The window or screen is gone.
    Gone,
}

pub fn run(
    source: &Source,
    cursor: bool,
    stopped: pw::channel::Receiver<()>,
    tell: Sender<Result<Info, String>>,
) -> Result<End, String> {
    let text = |e: pw::Error| e.to_string();
    pw::init();
    let state = Rc::new(RefCell::new(State::new(source, cursor)?));
    let main = pw::main_loop::MainLoopRc::new(None).map_err(text)?;
    let context = pw::context::ContextRc::new(&main, None).map_err(text)?;
    let core = context.connect_rc(None).map_err(text)?;
    let stream = StreamRc::new(
        core.clone(),
        "pinkstar-screencast",
        properties! {
            *pw::keys::MEDIA_CLASS => "Video/Source",
            *pw::keys::MEDIA_ROLE => "Screen",
            *pw::keys::NODE_NAME => "pinkstar-screencast",
        },
    )
    .map_err(text)?;

    // Asks again after a pause: for the pace, or when the receiver holds
    // every buffer.
    let retry = {
        let (state, weak) = (Rc::clone(&state), stream.downgrade());
        let again: Rc<Cell<Option<Duration>>> = Rc::default();
        let slot = Rc::clone(&again);
        let timer = main.loop_().add_timer(move |_| {
            if let Some(stream) = weak.upgrade() {
                slot.set(next(&state, &stream));
            }
        });
        (timer, again)
    };
    let (timer, again) = retry;
    let arm = |wait: Option<Duration>| {
        if let Some(wait) = wait {
            let wait = wait.max(Duration::from_millis(1));
            let _ = timer.update_timer(Some(wait), None).into_result();
        }
    };

    let ended: Rc<Cell<Option<String>>> = Rc::default();
    let told = Cell::new(false);
    let size = {
        let s = state.borrow();
        (s.wanted.width, s.wanted.height)
    };
    // Set by the callbacks, acted on between two turns of the loop.
    let wake = Rc::new(Cell::new(false));
    let quit = Rc::new(Cell::new(false));
    let asked = Rc::new(Cell::new(false));

    let _listener = stream
        .add_local_listener::<()>()
        .state_changed({
            let (state, quit, ended, wake) = (
                Rc::clone(&state),
                Rc::clone(&quit),
                Rc::clone(&ended),
                Rc::clone(&wake),
            );
            move |stream, (), _, new| {
                match &new {
                    StreamState::Paused if !told.replace(true) => {
                        let _ = tell.send(Ok(Info {
                            node: stream.node_id(),
                            width: size.0,
                            height: size.1,
                        }));
                    }
                    StreamState::Error(e) => {
                        ended.set(Some(e.clone()));
                        quit.set(true);
                    }
                    _ => {}
                }
                let streaming = matches!(new, StreamState::Streaming);
                if let Ok(mut s) = state.try_borrow_mut() {
                    s.streaming = streaming;
                    if streaming {
                        // Whoever joins gets a picture at once.
                        s.due = None;
                    }
                }
                wake.set(true);
            }
        })
        .param_changed({
            let state = Rc::clone(&state);
            move |stream, (), id, param| {
                let Some(param) = param.filter(|_| id == ParamType::Format.as_raw()) else {
                    return;
                };
                let mut info = VideoInfoRaw::new();
                let value = PodDeserializer::deserialize_any_from(param.as_bytes()).ok();
                let agreed = value.and_then(|(_, v)| format::agreed(&v));
                let (Some(agreed), true) = (agreed, info.parse(param).is_ok()) else {
                    tracing::warn!("format not understood");
                    return;
                };
                let answer = state.borrow_mut().format_agreed(agreed, info);
                update(stream, &answer);
            }
        })
        .add_buffer({
            let state = Rc::clone(&state);
            move |_, (), buffer| add_buffer(&state, buffer)
        })
        .remove_buffer({
            let state = Rc::clone(&state);
            move |_, (), buffer| remove_buffer(&state, buffer)
        })
        .process({
            let wake = Rc::clone(&wake);
            move |_, ()| wake.set(true)
        })
        .register()
        .map_err(text)?;

    let offers = state.borrow().offers(None);
    let mut pods: Vec<&Pod> = offers.iter().filter_map(|p| Pod::from_bytes(p)).collect();
    stream
        .connect(
            spa::utils::Direction::Output,
            None,
            StreamFlags::DRIVER | StreamFlags::ALLOC_BUFFERS,
            &mut pods,
        )
        .map_err(text)?;

    // The connection lives in `state`, which outlives this source.
    let socket = Socket(state.borrow().wl.fd().as_raw_fd());
    let _wayland = main.loop_().add_io(socket, IoFlags::IN, {
        let (state, weak) = (Rc::clone(&state), stream.downgrade());
        let (quit, ended, wake) = (Rc::clone(&quit), Rc::clone(&ended), Rc::clone(&wake));
        move |_| {
            let Some(stream) = weak.upgrade() else {
                return;
            };
            let events = {
                let mut s = state.borrow_mut();
                if let Err(e) = s.wl.read() {
                    ended.set(Some(e));
                    quit.set(true);
                    return;
                }
                s.wl.take_events()
            };
            if events.stopped {
                quit.set(true);
                return;
            }
            if let Some(frame) = events.frame {
                deliver(&state, &stream, frame == Frame::Ready);
            }
            if let Some(wanted) = events.wanted {
                let offers = {
                    let mut s = state.borrow_mut();
                    (s.wanted != wanted).then(|| {
                        s.wanted = wanted;
                        s.find_modifiers();
                        s.offers(None)
                    })
                };
                if let Some(offers) = offers {
                    update(&stream, &offers);
                }
            }
            wake.set(true);
        }
    });
    let _stop = stopped.attach(main.loop_(), {
        let (quit, asked) = (Rc::clone(&quit), Rc::clone(&asked));
        move |()| {
            asked.set(true);
            quit.set(true);
        }
    });
    while !quit.get() {
        main.loop_().iterate(pw::loop_::Timeout::Infinite);
        // After the callbacks, which only leave notes: PipeWire calls them
        // from inside the functions used here.
        if wake.replace(false) {
            arm(next(&state, &stream));
        }
        arm(again.take());
    }
    let _ = stream.disconnect();
    match ended.take() {
        _ if asked.get() => Ok(End::Asked),
        Some(e) => Err(e),
        None => Ok(End::Gone),
    }
}
