// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Clipboard, primary selection and drag and drop between programs.
//!
//! Text the kit copies stays with its source on the loop until another
//! program takes the selection; requests for it are written out in small
//! chunks without ever blocking. Selections of other programs are read
//! through a pipe on the loop and handed to every window, so a paste in
//! the kit is synchronous. Keys typed while such a read runs wait for it
//! (see `Runtime::deliver_key`), which makes a quick Ctrl+V right after a
//! copy elsewhere paste the new text.
//!
//! Drags run at the compositor, so they can end in other programs. A drag
//! between windows of this process hands its payload over directly; the
//! wire only carries a marker type that identifies the process.

use std::io::{ErrorKind, Read, Write};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use smithay_client_toolkit::data_device_manager::data_device::{DataDeviceData, DataDeviceHandler};
use smithay_client_toolkit::data_device_manager::data_offer::{DataOfferHandler, DragOffer};
use smithay_client_toolkit::data_device_manager::data_source::{
    CopyPasteSource, DataSourceHandler, DragSource,
};
use smithay_client_toolkit::data_device_manager::{ReadPipe, WritePipe};
use smithay_client_toolkit::primary_selection::device::{
    PrimarySelectionDeviceData, PrimarySelectionDeviceHandler,
};
use smithay_client_toolkit::primary_selection::selection::{
    PrimarySelectionSource, PrimarySelectionSourceHandler,
};
use smithay_client_toolkit::reexports::calloop::{PostAction, RegistrationToken};
use smithay_client_toolkit::reexports::client::protocol::wl_data_device::WlDataDevice;
use smithay_client_toolkit::reexports::client::protocol::wl_data_device_manager::DndAction;
use smithay_client_toolkit::reexports::client::protocol::wl_data_source::WlDataSource;
use smithay_client_toolkit::reexports::client::protocol::wl_surface::WlSurface;
use smithay_client_toolkit::reexports::client::{Connection, Proxy, QueueHandle};
use smithay_client_toolkit::reexports::protocols::wp::primary_selection::zv1::client::zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1;
use smithay_client_toolkit::reexports::protocols::wp::primary_selection::zv1::client::zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1;
use tiny_skia::Pixmap;

use super::handlers::Ignore;
use super::surface::Canvas;
use super::{Runtime, Window};
use crate::event::Event;
use crate::geom::{IRect, Point};
use crate::widget::{Copied, DragPayload, WidgetId, FILE_MIMES, URI_LIST_MIME as URI_LIST};
use crate::App;

/// Text formats in the order the kit prefers them when reading; it offers
/// all of them when writing.
const TEXT_MIMES: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "TEXT",
    "STRING",
];
/// The X11 format that is Latin-1 rather than UTF-8.
const LATIN1_MIME: &str = "STRING";
const TEXT_KIT_MIME: &str = "text/plain";
/// Start of the type that marks selections and drags of a kit process.
const MARKER_PREFIX: &str = "application/x-pinkstar-kit-";
/// How long keys wait for a clipboard read before they go out anyway.
const HOLD: Duration = Duration::from_millis(250);
/// Longer selections are not text anyone means to paste.
const MAX_TEXT: usize = 16 << 20;
/// A pipe that reports itself writable has room for at least a page, so
/// writes of this size never block.
const WRITE_CHUNK: usize = 4096;
const READ_CHUNK: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Selection {
    Clipboard,
    Primary,
    /// The file list of the clipboard, read next to its text.
    Files,
}

impl Selection {
    fn index(self) -> usize {
        match self {
            Selection::Clipboard => 0,
            Selection::Primary => 1,
            Selection::Files => 2,
        }
    }

    /// The format to read of those on offer.
    fn pick(self, offered: &[String]) -> Option<&'static str> {
        match self {
            Selection::Clipboard | Selection::Primary => text_mime(offered),
            Selection::Files => FILE_MIMES
                .into_iter()
                .find(|t| offered.iter().any(|o| o == t)),
        }
    }
}

/// A selection read in flight.
struct Pending {
    which: Selection,
    id: u64,
    started: Instant,
    token: RegistrationToken,
}

/// The surface that follows the pointer during a drag.
struct Icon {
    canvas: Canvas,
}

impl Drop for Icon {
    fn drop(&mut self) {
        if let Some(v) = self.canvas.viewport.take() {
            v.destroy();
        }
        self.canvas.surface.destroy();
    }
}

/// A drag one of our windows started.
struct DragOut {
    /// Destroying the source ends the drag at the compositor.
    source: DragSource,
    window: Window,
    payload: DragPayload,
    icon: Option<Icon>,
}

/// A drag over one of our windows.
struct DragIn {
    window: Window,
    popup: Option<WidgetId>,
    pos: Point,
    /// Format read from the offer and the kit format it becomes; `None`
    /// when nothing on offer fits.
    mime: Option<(String, String)>,
    /// The drag comes from this process.
    own: bool,
    /// What the offer was last told.
    accepted: Option<bool>,
}

pub(super) struct DataState {
    marker: String,
    clipboard: Option<(CopyPasteSource, Copied)>,
    primary: Option<(PrimarySelectionSource, String)>,
    /// Clipboard text, primary text and clipboard files as the windows know
    /// them, for windows opened later.
    contents: [Option<String>; 3],
    reads: Vec<Pending>,
    next_read: u64,
    drag_out: Option<DragOut>,
    drag_in: Option<DragIn>,
}

impl Default for DataState {
    fn default() -> Self {
        Self {
            marker: marker(),
            clipboard: None,
            primary: None,
            contents: [None, None, None],
            reads: Vec::new(),
            next_read: 0,
            drag_out: None,
            drag_in: None,
        }
    }
}

impl DataState {
    /// When held keys go out even though a read still runs.
    pub(super) fn hold_deadline(&self) -> Option<Instant> {
        self.reads.iter().map(|r| r.started + HOLD).min()
    }

    /// A selection read runs and keys should still wait for it.
    pub(super) fn reading(&self, now: Instant) -> bool {
        self.hold_deadline().is_some_and(|t| t > now)
    }

    /// A window closed: its drag ends, a drag over it is forgotten.
    pub(super) fn forget(&mut self, w: Window) {
        if self.drag_out.as_ref().is_some_and(|d| d.window == w) {
            self.drag_out = None;
        }
        if self.drag_in.as_ref().is_some_and(|d| d.window == w) {
            self.drag_in = None;
        }
    }

    pub(super) fn frame_done(&mut self, surface: &WlSurface) {
        if let Some(icon) = self.drag_out.as_mut().and_then(|d| d.icon.as_mut()) {
            if &icon.canvas.surface == surface {
                icon.canvas.frame_pending = false;
            }
        }
    }

    /// Give a new window the selections known so far.
    pub(super) fn seed(&self, app: &mut App) {
        app.set_clipboard_contents(self.contents[0].clone());
        app.set_primary_contents(self.contents[1].clone());
        app.set_clipboard_files(self.contents[2].clone());
    }
}

/// A marker type unique to this process: the pid alone repeats across
/// sandboxes with their own pid namespace, the start time does not.
fn marker() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    format!("{MARKER_PREFIX}{}-{nanos}", std::process::id())
}

/// The text format to read from what is on offer.
fn text_mime(offered: &[String]) -> Option<&'static str> {
    TEXT_MIMES
        .into_iter()
        .find(|t| offered.iter().any(|o| o == t))
}

/// The formats a drag of `kit` data offers: plain text in every common
/// spelling, file lists also as text, other kinds as they are; the marker
/// last so programs that take the first type they know never pick it.
fn drag_mimes(kit: &str, marker: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if kit == URI_LIST {
        out.push(URI_LIST.to_owned());
    }
    if kit == URI_LIST || kit == TEXT_KIT_MIME {
        out.extend(TEXT_MIMES.iter().map(|m| (*m).to_owned()));
    } else {
        out.push(kit.to_owned());
    }
    out.push(marker.to_owned());
    out
}

/// What to read from a drag of another program: file lists first, then
/// text, then any other format a kit program may have offered. Returns the
/// format on the wire and the kit format it becomes.
fn drag_mime(offered: &[String]) -> Option<(String, String)> {
    if offered.iter().any(|o| o == URI_LIST) {
        return Some((URI_LIST.to_owned(), URI_LIST.to_owned()));
    }
    if let Some(t) = text_mime(offered) {
        return Some((t.to_owned(), TEXT_KIT_MIME.to_owned()));
    }
    offered
        .iter()
        .find(|o| !o.starts_with(MARKER_PREFIX))
        .map(|o| (o.clone(), o.clone()))
}

/// The bytes that answer a request for `mime`.
fn serve(mime: &str, text: &str, marker: &str) -> Vec<u8> {
    if mime == marker {
        Vec::new()
    } else if mime == LATIN1_MIME {
        text.chars()
            .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
            .collect()
    } else {
        text.as_bytes().to_vec()
    }
}

/// Text from the bytes of `mime`; broken UTF-8 keeps what it can.
fn decode(bytes: Vec<u8>, mime: &str) -> String {
    if mime == LATIN1_MIME {
        return bytes.into_iter().map(char::from).collect();
    }
    match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

/// The formats a copy offers: its own ones first, then plain text in every
/// spelling, the marker last.
fn copy_mimes(data: &Copied, marker: &str) -> Vec<String> {
    let own = data.formats.iter().map(|(m, _)| m.as_str());
    let text = TEXT_MIMES.into_iter().filter(|t| data.format(t).is_none());
    own.chain(text).chain([marker]).map(str::to_owned).collect()
}

/// The bytes that answer a request for `mime` of something copied.
fn serve_copied(mime: &str, data: &Copied, marker: &str) -> Vec<u8> {
    match data.format(mime) {
        Some(content) => content.as_bytes().to_vec(),
        None => serve(mime, &data.text, marker),
    }
}

fn drag_offer(device: &WlDataDevice) -> Option<DragOffer> {
    device.data::<DataDeviceData>()?.drag_offer()
}

impl Runtime {
    /// Make `copied` the clipboard of the session.
    pub(super) fn offer_clipboard(&mut self, copied: Copied) {
        self.data.clipboard = None;
        if let (Some(manager), Some(seat)) = (&self.g.data_manager, &self.seat) {
            if let (Some(device), Some(serial)) = (&seat.data_device, seat.serial) {
                let mimes = copy_mimes(&copied, &self.data.marker);
                let source = manager.create_copy_paste_source(&self.qh, mimes);
                source.set_selection(device, serial);
                self.data.clipboard = Some((source, copied.clone()));
            }
        }
        // A read of the selection before this one must not overwrite it.
        self.cancel_read(Selection::Clipboard);
        self.cancel_read(Selection::Files);
        self.broadcast(Selection::Files, copied.files().map(str::to_owned));
        self.broadcast(Selection::Clipboard, Some(copied.text));
    }

    /// Make `text` the primary selection of the session.
    pub(super) fn offer_primary(&mut self, text: String) {
        self.data.primary = None;
        if let (Some(manager), Some(seat)) = (&self.g.primary_manager, &self.seat) {
            if let (Some(device), Some(serial)) = (&seat.primary_device, seat.serial) {
                let mimes = TEXT_MIMES
                    .iter()
                    .copied()
                    .chain([self.data.marker.as_str()]);
                let source = manager.create_selection_source(&self.qh, mimes);
                source.set_selection(device, serial);
                self.data.primary = Some((source, text.clone()));
            }
        }
        self.broadcast(Selection::Primary, Some(text));
    }

    fn broadcast(&mut self, which: Selection, text: Option<String>) {
        for e in self
            .windows
            .iter_mut()
            .filter_map(|s| s.entry.as_deref_mut())
        {
            match which {
                Selection::Clipboard => e.app.set_clipboard_contents(text.clone()),
                Selection::Primary => e.app.set_primary_contents(text.clone()),
                Selection::Files => e.app.set_clipboard_files(text.clone()),
            }
        }
        self.data.contents[which.index()] = text;
    }

    /// Hand a drag that started in `w` to the compositor. Without a press
    /// to start it from it ends right away.
    pub(super) fn start_drag(&mut self, w: Window, payload: DragPayload) {
        self.data.drag_out = None;
        let press = self
            .seat
            .as_ref()
            .and_then(|s| s.press.clone())
            .filter(|(p, _, _)| *p == w);
        let ready = self.g.data_manager.is_some()
            && self.seat.as_ref().is_some_and(|s| s.data_device.is_some());
        let (Some((_, origin, serial)), true) = (press, ready) else {
            self.deliver(w, Event::DragEnd);
            return;
        };
        let mut icon = self.drag_icon(w, &payload);
        let (Some(manager), Some(device)) = (
            &self.g.data_manager,
            self.seat.as_ref().and_then(|s| s.data_device.as_ref()),
        ) else {
            return;
        };
        let mimes = drag_mimes(&payload.mime, &self.data.marker);
        let source = manager.create_drag_and_drop_source(&self.qh, mimes, DndAction::Copy);
        source.start_drag(
            device,
            &origin,
            icon.as_ref().map(|(i, _)| &i.canvas.surface),
            serial,
        );
        // The icon gets its role with the drag; its first buffer follows.
        if let Some((i, pixmap)) = &mut icon {
            let full = IRect::new(0, 0, pixmap.width() as i32, pixmap.height() as i32);
            match i
                .canvas
                .present(&mut self.pool, self.format, &self.qh, pixmap, &[full])
            {
                Ok(Some(_)) => i.canvas.surface.commit(),
                Ok(None) => {}
                Err(e) => {
                    self.fatal.get_or_insert(e);
                }
            }
        }
        self.data.drag_out = Some(DragOut {
            source,
            window: w,
            payload,
            icon: icon.map(|(i, _)| i),
        });
    }

    /// The label of a drag on a surface of its own, at the scale of the
    /// window it comes from.
    fn drag_icon(&mut self, w: Window, payload: &DragPayload) -> Option<(Icon, Pixmap)> {
        let e = self.entry_mut(w)?;
        let int_scale = e.int_scale;
        let (pixmap, logical) = e.app.render_drag_icon(payload)?;
        let surface = self.g.compositor.create_surface(&self.qh);
        let viewport = self
            .g
            .viewporter
            .as_ref()
            .map(|v| v.get_viewport(&surface, &self.qh, Ignore));
        let mut canvas = Canvas::new(surface, viewport, None);
        canvas.scale_to(
            (logical.w.round() as i32, logical.h.round() as i32),
            int_scale,
        );
        Some((Icon { canvas }, pixmap))
    }

    fn end_drag(&mut self, source: &WlDataSource) {
        if self
            .data
            .drag_out
            .as_ref()
            .is_some_and(|d| d.source.inner() == source)
        {
            if let Some(d) = self.data.drag_out.take() {
                self.deliver(d.window, Event::DragEnd);
            }
        }
    }

    /// Tell the offer whether the widget under the drag takes it.
    fn update_acceptance(&mut self, device: &WlDataDevice) {
        let Some(d) = &self.data.drag_in else {
            return;
        };
        let accepts = d.mime.is_some()
            && self
                .entry(d.window)
                .is_some_and(|e| e.app.drag_target_accepts());
        if d.accepted == Some(accepts) {
            return;
        }
        let Some(offer) = drag_offer(device) else {
            return;
        };
        let wire = d.mime.as_ref().map(|(wire, _)| wire.clone());
        if accepts {
            offer.accept_mime_type(offer.serial, wire);
            offer.set_actions(DndAction::Copy, DndAction::Copy);
        } else {
            offer.accept_mime_type(offer.serial, None);
            offer.set_actions(DndAction::empty(), DndAction::empty());
        }
        if let Some(d) = &mut self.data.drag_in {
            d.accepted = Some(accepts);
        }
    }

    /// Read `pipe` to its end on the loop and hand the bytes to `done`,
    /// `None` when reading failed or the data is too long.
    fn read_pipe(
        &mut self,
        pipe: ReadPipe,
        done: impl FnOnce(&mut Runtime, Option<Vec<u8>>) + 'static,
    ) -> Option<RegistrationToken> {
        let mut buf = Vec::new();
        let mut done = Some(done);
        self.handle
            .insert_source(pipe, move |(), file, rt| {
                let start = buf.len();
                buf.resize(start + READ_CHUNK, 0);
                let result = match (&**file).read(&mut buf[start..]) {
                    Ok(0) => {
                        buf.truncate(start);
                        Some(Some(std::mem::take(&mut buf)))
                    }
                    Ok(n) if start + n > MAX_TEXT => Some(None),
                    Ok(n) => {
                        buf.truncate(start + n);
                        None
                    }
                    Err(e)
                        if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) =>
                    {
                        buf.truncate(start);
                        None
                    }
                    Err(_) => Some(None),
                };
                match result {
                    Some(bytes) => {
                        if let Some(f) = done.take() {
                            f(rt, bytes);
                        }
                        PostAction::Remove
                    }
                    None => PostAction::Continue,
                }
            })
            .ok()
    }

    /// Write `bytes` into `pipe` on the loop, a chunk whenever it has room.
    fn write_pipe(&mut self, pipe: WritePipe, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        let mut offset = 0;
        // A failed insert drops the pipe, which ends the transfer empty.
        self.handle
            .insert_source(pipe, move |(), file, _| {
                let end = (offset + WRITE_CHUNK).min(bytes.len());
                match (&**file).write(&bytes[offset..end]) {
                    Ok(n) => {
                        offset += n;
                        if offset >= bytes.len() || n == 0 {
                            PostAction::Remove
                        } else {
                            PostAction::Continue
                        }
                    }
                    Err(e)
                        if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) =>
                    {
                        PostAction::Continue
                    }
                    Err(_) => PostAction::Remove,
                }
            })
            .ok();
    }

    fn cancel_read(&mut self, which: Selection) {
        let (stale, keep) = std::mem::take(&mut self.data.reads)
            .into_iter()
            .partition(|r| r.which == which);
        self.data.reads = keep;
        for r in stale {
            self.handle.remove(r.token);
        }
    }

    /// Read a selection of another program and give it to the windows.
    fn read_selection(&mut self, which: Selection, pipe: ReadPipe, mime: &'static str) {
        self.cancel_read(which);
        let id = self.data.next_read;
        self.data.next_read += 1;
        let token = self.read_pipe(pipe, move |rt, bytes| {
            if let Some(i) = rt.data.reads.iter().position(|r| r.id == id) {
                rt.data.reads.remove(i);
                rt.broadcast(which, bytes.map(|b| decode(b, mime)));
            }
        });
        match token {
            Some(token) => self.data.reads.push(Pending {
                which,
                id,
                started: Instant::now(),
                token,
            }),
            None => self.broadcast(which, None),
        }
    }

    /// A new selection of `which` with `offered` formats arrived; `receive`
    /// opens a pipe for one of them.
    fn selection_changed(
        &mut self,
        which: Selection,
        offered: Option<Vec<String>>,
        receive: impl FnOnce(&str) -> Option<ReadPipe>,
    ) {
        let Some(offered) = offered else {
            self.cancel_read(which);
            self.broadcast(which, None);
            return;
        };
        // Our own selection: the windows know its text already.
        if offered.contains(&self.data.marker) {
            return;
        }
        let pipe = which
            .pick(&offered)
            .and_then(|m| receive(m).map(|p| (p, m)));
        match pipe {
            Some((pipe, mime)) => self.read_selection(which, pipe, mime),
            None => {
                self.cancel_read(which);
                self.broadcast(which, None);
            }
        }
    }

    fn deliver_drop(&mut self, w: Window, pos: Point, mime: String, data: Option<String>) {
        let event = match data {
            Some(data) => Event::Drop {
                pos,
                payload: DragPayload {
                    mime,
                    data,
                    label: String::new(),
                    icon: None,
                },
            },
            None => Event::DragLeave,
        };
        self.deliver(w, event);
    }
}

impl DataDeviceHandler for Runtime {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &WlDataDevice,
        x: f64,
        y: f64,
        surface: &WlSurface,
    ) {
        self.data.drag_in = None;
        let (Some((w, popup)), Some(offer)) = (self.locate(surface), drag_offer(device)) else {
            return;
        };
        let offered = offer.with_mime_types(<[String]>::to_vec);
        let own_payload = self
            .data
            .drag_out
            .as_ref()
            .filter(|_| offered.contains(&self.data.marker))
            .map(|d| d.payload.clone());
        let own = own_payload.is_some();
        let (mime, payload) = match own_payload {
            Some(p) => (Some((self.data.marker.clone(), p.mime.clone())), Some(p)),
            None => {
                let mime = drag_mime(&offered);
                let payload = mime.as_ref().map(|(_, kit)| DragPayload {
                    mime: kit.clone(),
                    data: String::new(),
                    label: String::new(),
                    icon: None,
                });
                (mime, payload)
            }
        };
        let pos = self.to_window(w, popup, (x, y));
        self.data.drag_in = Some(DragIn {
            window: w,
            popup,
            pos,
            mime,
            own,
            accepted: None,
        });
        if let Some(payload) = payload {
            self.deliver(w, Event::DragEnter { pos, payload });
        }
        self.update_acceptance(device);
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        // After a drop the drag is gone already; the drop delivers itself.
        if let Some(d) = self.data.drag_in.take() {
            if d.mime.is_some() {
                self.deliver(d.window, Event::DragLeave);
            }
        }
    }

    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &WlDataDevice,
        x: f64,
        y: f64,
    ) {
        let Some((w, popup, fits)) = self
            .data
            .drag_in
            .as_ref()
            .map(|d| (d.window, d.popup, d.mime.is_some()))
        else {
            return;
        };
        let pos = self.to_window(w, popup, (x, y));
        if let Some(d) = &mut self.data.drag_in {
            d.pos = pos;
        }
        if fits {
            self.deliver(w, Event::DragMove(pos));
            self.update_acceptance(device);
        }
    }

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        let offer = device
            .data::<DataDeviceData>()
            .and_then(|d| d.selection_offer());
        let offered = offer
            .as_ref()
            .map(|o| o.with_mime_types(<[String]>::to_vec));
        for which in [Selection::Clipboard, Selection::Files] {
            self.selection_changed(which, offered.clone(), |mime| {
                offer.as_ref()?.receive(mime.to_owned()).ok()
            });
        }
    }

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        let Some(d) = self.data.drag_in.take() else {
            return;
        };
        let Some((wire, kit)) = d.mime else {
            return;
        };
        let offer = drag_offer(device);
        let usable = offer
            .as_ref()
            .filter(|o| d.accepted == Some(true) && !o.selected_action.is_empty());
        let Some(offer) = usable.cloned() else {
            self.deliver(d.window, Event::DragLeave);
            if let Some(o) = offer {
                o.destroy();
            }
            return;
        };
        if d.own {
            let payload = self.data.drag_out.as_ref().map(|o| o.payload.clone());
            match payload {
                Some(payload) => self.deliver(
                    d.window,
                    Event::Drop {
                        pos: d.pos,
                        payload,
                    },
                ),
                None => self.deliver(d.window, Event::DragLeave),
            }
            offer.finish();
            offer.destroy();
            return;
        }
        let (w, pos) = (d.window, d.pos);
        let pipe = offer.receive(wire.clone());
        let started = pipe.ok().and_then(|pipe| {
            let o = offer.clone();
            self.read_pipe(pipe, move |rt, bytes| {
                let text = bytes.map(|b| decode(b, &wire));
                let ok = text.is_some();
                rt.deliver_drop(w, pos, kit, text);
                if ok {
                    o.finish();
                }
                o.destroy();
            })
        });
        if started.is_none() {
            self.deliver(w, Event::DragLeave);
            offer.destroy();
        }
    }
}

impl DataOfferHandler for Runtime {
    // SCTK calls these with the offer locked, so they must not look at
    // the drag offer; the drop reads the selected action afterwards.
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }

    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

impl DataSourceHandler for Runtime {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        mime: String,
        pipe: WritePipe,
    ) {
        let marker = &self.data.marker;
        let bytes = match (&self.data.clipboard, &self.data.drag_out) {
            (Some((s, copied)), _) if s.inner() == source => serve_copied(&mime, copied, marker),
            (_, Some(d)) if d.source.inner() == source => serve(&mime, &d.payload.data, marker),
            _ => return,
        };
        self.write_pipe(pipe, bytes);
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if self
            .data
            .clipboard
            .as_ref()
            .is_some_and(|(s, _)| s.inner() == source)
        {
            self.data.clipboard = None;
        }
        self.end_drag(source);
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        self.end_drag(source);
    }

    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

impl PrimarySelectionDeviceHandler for Runtime {
    fn selection(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &ZwpPrimarySelectionDeviceV1,
    ) {
        let offer = device
            .data::<PrimarySelectionDeviceData>()
            .and_then(|d| d.selection_offer());
        let offered = offer
            .as_ref()
            .map(|o| o.with_mime_types(<[String]>::to_vec));
        self.selection_changed(Selection::Primary, offered, |mime| {
            offer.as_ref()?.receive(mime.to_owned()).ok()
        });
    }
}

impl PrimarySelectionSourceHandler for Runtime {
    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &ZwpPrimarySelectionSourceV1,
        mime: String,
        pipe: WritePipe,
    ) {
        if let Some((s, text)) = &self.data.primary {
            if s.inner() == source {
                let bytes = serve(&mime, text, &self.data.marker);
                self.write_pipe(pipe, bytes);
            }
        }
    }

    fn cancelled(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &ZwpPrimarySelectionSourceV1,
    ) {
        if self
            .data
            .primary
            .as_ref()
            .is_some_and(|(s, _)| s.inner() == source)
        {
            self.data.primary = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn utf8_text_is_preferred() {
        let offered = strings(&["STRING", "text/plain", "text/plain;charset=utf-8"]);
        assert_eq!(text_mime(&offered), Some("text/plain;charset=utf-8"));
        assert_eq!(text_mime(&strings(&["TEXT", "STRING"])), Some("TEXT"));
        assert_eq!(text_mime(&strings(&["image/png"])), None);
    }

    #[test]
    fn drags_offer_text_in_every_spelling() {
        let m = drag_mimes("text/plain", "application/x-pinkstar-kit-1-2");
        assert_eq!(m.len(), TEXT_MIMES.len() + 1);
        assert_eq!(m[0], "text/plain;charset=utf-8");
        assert_eq!(
            m.last().map(String::as_str),
            Some("application/x-pinkstar-kit-1-2")
        );
    }

    #[test]
    fn file_lists_also_go_out_as_text() {
        let m = drag_mimes(URI_LIST, "marker");
        assert_eq!(m[0], URI_LIST);
        assert!(m.iter().any(|x| x == "UTF8_STRING"));
        assert_eq!(
            drag_mimes("application/x-own", "marker"),
            strings(&["application/x-own", "marker"])
        );
    }

    #[test]
    fn copies_offer_their_formats_before_text() {
        let files = Copied::text("/tmp/a")
            .with("x-special/gnome-copied-files", "cut\nfile:///tmp/a")
            .with(URI_LIST, "file:///tmp/a\r\n");
        let m = copy_mimes(&files, "marker");
        assert_eq!(m[0], "x-special/gnome-copied-files");
        assert_eq!(m[1], URI_LIST);
        assert!(m.iter().any(|x| x == "text/plain"));
        assert_eq!(m.last().map(String::as_str), Some("marker"));
        assert_eq!(
            serve_copied(URI_LIST, &files, "marker"),
            b"file:///tmp/a\r\n"
        );
        assert_eq!(serve_copied("UTF8_STRING", &files, "marker"), b"/tmp/a");
        assert!(serve_copied("marker", &files, "marker").is_empty());
        // The cut flag is only in the GNOME format, so it is read first.
        assert_eq!(files.files(), Some("cut\nfile:///tmp/a"));
        assert_eq!(
            Selection::Files.pick(&m),
            Some("x-special/gnome-copied-files")
        );
        assert_eq!(Selection::Files.pick(&strings(&["text/plain"])), None);
    }

    #[test]
    fn a_text_format_of_its_own_is_not_offered_twice() {
        let m = copy_mimes(&Copied::text("a").with("text/plain", "b"), "marker");
        assert_eq!(m.iter().filter(|x| *x == "text/plain").count(), 1);
    }

    #[test]
    fn foreign_drags_prefer_file_lists() {
        let files = strings(&["text/plain", URI_LIST]);
        assert_eq!(
            drag_mime(&files),
            Some((URI_LIST.to_owned(), URI_LIST.to_owned()))
        );
        let text = strings(&["UTF8_STRING", "text/html"]);
        assert_eq!(
            drag_mime(&text),
            Some(("UTF8_STRING".to_owned(), "text/plain".to_owned()))
        );
    }

    #[test]
    fn foreign_kit_formats_pass_but_markers_do_not() {
        let other = strings(&["application/x-pinkstar-kit-7-9", "application/x-files"]);
        assert_eq!(
            drag_mime(&other),
            Some((
                "application/x-files".to_owned(),
                "application/x-files".to_owned()
            ))
        );
        assert_eq!(
            drag_mime(&strings(&["application/x-pinkstar-kit-7-9"])),
            None
        );
    }

    #[test]
    fn markers_differ_from_text_and_carry_the_prefix() {
        let m = marker();
        assert!(m.starts_with(MARKER_PREFIX));
        assert!(!TEXT_MIMES.contains(&m.as_str()));
        assert!(serve(&m, "geheim", &m).is_empty());
    }

    #[test]
    fn latin1_round_trips_and_replaces_what_it_cannot_hold() {
        let bytes = serve(LATIN1_MIME, "Grüße €", "m");
        assert_eq!(bytes, b"Gr\xfc\xdfe ?");
        assert_eq!(decode(bytes, LATIN1_MIME), "Grüße ?");
        assert_eq!(serve("UTF8_STRING", "ä", "m"), "ä".as_bytes());
    }

    #[test]
    fn broken_utf8_keeps_the_rest() {
        assert_eq!(decode(b"ab\xffcd".to_vec(), "text/plain"), "ab\u{fffd}cd");
        assert_eq!(decode("ok".as_bytes().to_vec(), "UTF8_STRING"), "ok");
    }

    #[test]
    fn keys_wait_only_while_a_read_is_young() {
        let mut state = DataState::default();
        assert!(!state.reading(Instant::now()));
        assert_eq!(state.hold_deadline(), None);
        let t = Instant::now();
        let mut lp = smithay_client_toolkit::reexports::calloop::EventLoop::<()>::try_new()
            .unwrap_or_else(|e| panic!("loop: {e}"));
        let token = lp
            .handle()
            .insert_source(
                smithay_client_toolkit::reexports::calloop::timer::Timer::immediate(),
                |_, _, _| smithay_client_toolkit::reexports::calloop::timer::TimeoutAction::Drop,
            )
            .unwrap_or_else(|e| panic!("source: {e}"));
        state.reads.push(Pending {
            which: Selection::Clipboard,
            id: 0,
            started: t,
            token,
        });
        assert!(state.reading(t));
        assert_eq!(state.hold_deadline(), Some(t + HOLD));
        assert!(!state.reading(t + HOLD));
        lp.dispatch(Some(Duration::ZERO), &mut ())
            .unwrap_or_else(|e| panic!("dispatch: {e}"));
    }
}
