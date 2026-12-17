// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A phone on USB and what can be asked of it.

use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use nusb::transfer::{Buffer, Bulk, ControlOut, ControlType, In, Interrupt, Out, Recipient};
use nusb::{Endpoint, Interface, MaybeFuture};
use tracing::{debug, trace, warn};

use crate::proto::{
    answer, objects, op, prop, text, DeviceInfo, Header, Kind, Object, Reader, StorageInfo, HEADER,
    TOP,
};

/// Bytes of one transfer.
const CHUNK: usize = 512 * 1024;
const TIMEOUT: Duration = Duration::from_secs(8);
/// Phones write what they got to their storage before they answer.
const LONG_TIMEOUT: Duration = Duration::from_secs(120);
const SESSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Pulled out, or the phone left the mode for files.
    Gone,
    /// The phone said no, with its reason.
    Refused(u16),
    /// What came makes no sense.
    Nonsense,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Gone => f.write_str("the phone is gone"),
            Error::Refused(code) => write!(f, "the phone refused ({code:#06x})"),
            Error::Nonsense => f.write_str("the phone sent something unexpected"),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub struct Phone {
    interface: Interface,
    input: Endpoint<Bulk, In>,
    output: Endpoint<Bulk, Out>,
    transaction: u32,
    pub info: DeviceInfo,
    /// Set when the phone says that something changed on it.
    pub news: Arc<AtomicBool>,
}

/// Takes the events a phone sends. They have to be taken: some phones wait
/// with everything else until they are.
fn listen(mut events: Endpoint<Interrupt, In>, news: Arc<AtomicBool>) {
    let spawned = std::thread::Builder::new()
        .name("phone-events".into())
        .spawn(move || {
            let packet = events.max_packet_size().max(1);
            loop {
                while events.pending() < 4 {
                    events.submit(Buffer::new(64usize.div_ceil(packet) * packet));
                }
                let Some(done) = events.wait_next_complete(Duration::from_secs(3600)) else {
                    continue;
                };
                if done.status.is_err() {
                    return;
                }
                if let Some(h) = Header::read(&done.buffer) {
                    trace!(code = format!("{:#06x}", h.code), "event");
                    news.store(true, Ordering::Relaxed);
                }
            }
        });
    if let Err(e) = spawned {
        warn!("events are not read: {e}");
    }
}

/// Whether an interface is that of a phone offering files: the class for
/// cameras, or the one Android had before.
pub fn speaks_mtp(class: u8, subclass: u8, protocol: u8, name: Option<&str>) -> bool {
    match (class, subclass, protocol) {
        (6, 1, 1) => true,
        (0xFF, 0xFF, 0) => name.is_some_and(|n| n.contains("MTP")),
        _ => false,
    }
}

/// The phone at `bus` and `address`, or the first one.
pub fn find(place: Option<(u8, u8)>) -> Option<nusb::DeviceInfo> {
    nusb::list_devices().wait().ok()?.find(|d| {
        place.is_none_or(|(b, a)| d.busnum() == b && d.device_address() == a)
            && d.interfaces()
                .any(|i| speaks_mtp(i.class(), i.subclass(), i.protocol(), i.interface_string()))
    })
}

impl Phone {
    pub fn open(device: &nusb::DeviceInfo) -> std::result::Result<Self, String> {
        let number = device
            .interfaces()
            .find(|i| speaks_mtp(i.class(), i.subclass(), i.protocol(), i.interface_string()))
            .map(nusb::InterfaceInfo::interface_number)
            .ok_or("no interface for files")?;
        let device = device.open().wait().map_err(|e| e.to_string())?;
        let interface = device
            .detach_and_claim_interface(number)
            .wait()
            .map_err(|e| e.to_string())?;
        let (mut input, mut output, mut events) = (None, None, None);
        for e in interface
            .descriptor()
            .into_iter()
            .flat_map(|d| d.endpoints().collect::<Vec<_>>())
        {
            use nusb::descriptors::TransferType;
            use nusb::transfer::Direction;
            match (e.transfer_type(), e.direction()) {
                (TransferType::Bulk, Direction::In) => input = Some(e.address()),
                (TransferType::Bulk, Direction::Out) => output = Some(e.address()),
                (TransferType::Interrupt, Direction::In) => events = Some(e.address()),
                _ => {}
            }
        }
        let (Some(input), Some(output)) = (input, output) else {
            return Err("no way for data".into());
        };
        let mut phone = Self {
            input: interface.endpoint(input).map_err(|e| e.to_string())?,
            output: interface.endpoint(output).map_err(|e| e.to_string())?,
            news: Arc::default(),
            interface,
            transaction: 0,
            info: DeviceInfo::default(),
        };
        if let Some(e) = events.and_then(|a| phone.interface.endpoint(a).ok()) {
            listen(e, Arc::clone(&phone.news));
        }
        if phone.start().is_err() {
            // A program before may have stopped in the middle.
            debug!("starting over");
            phone.reset();
            phone.start().map_err(|e| e.to_string())?;
        }
        Ok(phone)
    }

    fn start(&mut self) -> Result<()> {
        self.transaction = 0;
        match self.run(op::OPEN_SESSION, &[SESSION]) {
            Ok(_) => {}
            Err(Error::Refused(answer::SESSION_OPEN)) => {
                let _ = self.run(op::CLOSE_SESSION, &[]);
                self.transaction = 0;
                self.run(op::OPEN_SESSION, &[SESSION])?;
            }
            Err(e) => return Err(e),
        }
        let info = self.ask(op::DEVICE_INFO, &[])?;
        self.info = DeviceInfo::parse(&info).ok_or(Error::Nonsense)?;
        Ok(())
    }

    /// The reset of the class for cameras, and clear pipes.
    fn reset(&mut self) {
        let request = ControlOut {
            control_type: ControlType::Class,
            recipient: Recipient::Interface,
            request: 0x66,
            value: 0,
            index: u16::from(self.interface.interface_number()),
            data: &[],
        };
        let _ = self.interface.control_out(request, TIMEOUT).wait();
        let _ = self.input.clear_halt().wait();
        let _ = self.output.clear_halt().wait();
        // What was still on its way.
        while self.receive(CHUNK, Duration::from_millis(200)).is_ok() {}
    }

    fn send(&mut self, bytes: &[u8]) -> Result<()> {
        let done = self
            .output
            .transfer_blocking(Buffer::from(bytes.to_vec()), TIMEOUT);
        done.status.map_err(|e| {
            debug!("sending: {e}");
            Error::Gone
        })
    }

    fn receive(&mut self, most: usize, timeout: Duration) -> Result<Vec<u8>> {
        let packet = self.input.max_packet_size().max(1);
        let length = most.clamp(1, CHUNK).div_ceil(packet) * packet;
        let done = self.input.transfer_blocking(Buffer::new(length), timeout);
        let n = done.actual_len;
        done.status.map_err(|e| {
            debug!("receiving: {e}");
            Error::Gone
        })?;
        let mut bytes = done.buffer.into_vec();
        bytes.truncate(n);
        Ok(bytes)
    }

    fn command(&mut self, code: u16, params: &[u32]) -> Result<()> {
        if code != op::OPEN_SESSION {
            self.transaction = self.transaction.wrapping_add(1).max(1);
        }
        let payload = params.len() as u64 * 4;
        let mut bytes = Header::write(Kind::Command, code, self.transaction, payload);
        for p in params {
            bytes.extend(p.to_le_bytes());
        }
        trace!(code = format!("{code:#06x}"), ?params, "order");
        self.send(&bytes)
    }

    /// The next container: its data, or the parameters of a response.
    fn container(&mut self, timeout: Duration) -> Result<(Header, Vec<u8>)> {
        let mut bytes = self.receive(CHUNK, timeout)?;
        // An empty packet ends data that fills its last one.
        while bytes.is_empty() {
            bytes = self.receive(CHUNK, timeout)?;
        }
        let header = Header::read(&bytes).ok_or(Error::Nonsense)?;
        let total = header.length as usize;
        if total < HEADER {
            return Err(Error::Nonsense);
        }
        let mut body = bytes.split_off(HEADER);
        while body.len() < total - HEADER {
            let more = self.receive(total - HEADER - body.len(), TIMEOUT)?;
            if more.is_empty() {
                break;
            }
            body.extend(more);
        }
        Ok((header, body))
    }

    fn response(&mut self, timeout: Duration) -> Result<Vec<u32>> {
        loop {
            let (header, body) = self.container(timeout)?;
            if header.kind != Kind::Response as u16 {
                // Left over from something given up.
                continue;
            }
            if header.code != answer::OK {
                return Err(Error::Refused(header.code));
            }
            let mut r = Reader::new(&body);
            let mut params = Vec::new();
            while let Some(p) = r.u32() {
                params.push(p);
            }
            return Ok(params);
        }
    }

    /// An order without data.
    fn run(&mut self, code: u16, params: &[u32]) -> Result<Vec<u32>> {
        self.command(code, params)?;
        self.response(TIMEOUT)
    }

    /// An order that brings data.
    fn ask(&mut self, code: u16, params: &[u32]) -> Result<Vec<u8>> {
        self.command(code, params)?;
        let (header, body) = self.container(TIMEOUT)?;
        if header.kind == Kind::Response as u16 {
            return Err(Error::Refused(header.code));
        }
        self.response(TIMEOUT)?;
        Ok(body)
    }

    /// An order that takes `length` bytes of `data` along.
    fn tell(
        &mut self,
        code: u16,
        params: &[u32],
        data: &mut dyn Read,
        length: u64,
    ) -> Result<Vec<u32>> {
        self.command(code, params)?;
        let mut head = Header::write(Kind::Data, code, self.transaction, length);
        let mut left = length;
        loop {
            let room = (CHUNK - head.len()) as u64;
            let n = left.min(room);
            let before = head.len();
            data.take(n)
                .read_to_end(&mut head)
                .map_err(|_| Error::Nonsense)?;
            // A file that got shorter is filled up: the length was told.
            head.resize(before + n as usize, 0);
            self.send(&head)?;
            left -= n;
            if left == 0 {
                break;
            }
            head.clear();
        }
        let packet = self.output.max_packet_size().max(1) as u64;
        if (length + HEADER as u64).is_multiple_of(packet) {
            self.send(&[])?;
        }
        self.response(LONG_TIMEOUT)
    }

    pub fn storages(&mut self) -> Result<Vec<(u32, StorageInfo)>> {
        let data = self.ask(op::STORAGE_IDS, &[])?;
        let ids = Reader::new(&data).u32s().ok_or(Error::Nonsense)?;
        let mut out = Vec::new();
        // A storage whose lower half is 0 has no medium.
        for id in ids.into_iter().filter(|id| id & 0xFFFF != 0) {
            let data = self.ask(op::STORAGE_INFO, &[id])?;
            out.push((id, StorageInfo::parse(&data).ok_or(Error::Nonsense)?));
        }
        Ok(out)
    }

    /// What lies in a folder; [`TOP`] is the top of the storage.
    pub fn children(&mut self, storage: u32, parent: u32) -> Result<Vec<Object>> {
        let data = self.ask(op::OBJECT_HANDLES, &[storage, 0, parent])?;
        let handles = Reader::new(&data).u32s().ok_or(Error::Nonsense)?;
        // Everything at once is much faster in folders full of pictures.
        // For the top, phones disagree about what to ask.
        if handles.len() > 3 && parent != TOP && self.info.can(op::PROPERTY_LIST) {
            match self.children_at_once(storage, parent) {
                Ok(list) if list.len() == handles.len() => return Ok(list),
                Ok(list) => debug!(all = handles.len(), got = list.len(), "one by one"),
                Err(Error::Gone) => return Err(Error::Gone),
                Err(e) => {
                    warn!("listing one by one: {e}");
                    let slow = op::PROPERTY_LIST;
                    self.info.operations.retain(|o| *o != slow);
                }
            }
        }
        let mut out = Vec::with_capacity(handles.len());
        for handle in handles {
            match self.ask(op::OBJECT_INFO, &[handle]) {
                Ok(data) => {
                    let Some(mut object) = Object::parse(handle, &data) else {
                        continue;
                    };
                    if object.size == u64::from(u32::MAX) {
                        object.size = self.size(handle)?;
                    }
                    out.push(object);
                }
                // Deleted on the phone meanwhile.
                Err(Error::Refused(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }

    /// The size of a file of four gigabytes and more.
    fn size(&mut self, handle: u32) -> Result<u64> {
        match self.ask(op::PROPERTY, &[handle, u32::from(prop::SIZE)]) {
            Ok(data) => Reader::new(&data).u64().ok_or(Error::Nonsense),
            Err(Error::Refused(_)) => Ok(u64::from(u32::MAX)),
            Err(e) => Err(e),
        }
    }

    fn children_at_once(&mut self, storage: u32, parent: u32) -> Result<Vec<Object>> {
        let data = self.ask(op::PROPERTY_LIST, &[parent, 0, u32::MAX, 0, 1])?;
        trace!(bytes = data.len(), start = ?data.get(..60), "properties");
        let list = objects(&data).ok_or(Error::Nonsense)?;
        // Some answer with the folder itself among its contents.
        Ok(list
            .into_iter()
            .map(|(o, _)| o)
            .filter(|o| o.handle != parent && !o.name.is_empty())
            .filter(|o| o.storage == storage || o.storage == 0)
            .collect())
    }

    /// Part of a file, at most as much as asked for.
    pub fn read(&mut self, handle: u32, offset: u64, size: u32) -> Result<Vec<u8>> {
        if self.info.can(op::PARTIAL_64) {
            let (low, high) = (offset as u32, (offset >> 32) as u32);
            return self.ask(op::PARTIAL_64, &[handle, low, high, size]);
        }
        let Ok(offset) = u32::try_from(offset) else {
            return Err(Error::Refused(answer::DENIED));
        };
        self.ask(op::PARTIAL, &[handle, offset, size])
    }

    /// A new file or folder; returns its handle.
    pub fn create(
        &mut self,
        storage: u32,
        parent: u32,
        name: &str,
        content: Option<(&mut dyn Read, u64)>,
    ) -> Result<u32> {
        let size = content.as_ref().map_or(0, |(_, n)| *n);
        let info = Object::announce(storage, parent, name, size, content.is_none());
        let length = info.len() as u64;
        let params = self.tell(
            op::SEND_INFO,
            &[storage, parent],
            &mut info.as_slice(),
            length,
        )?;
        let handle = params.get(2).copied().ok_or(Error::Nonsense)?;
        if let Some((data, size)) = content {
            self.tell(op::SEND, &[], data, size)?;
        }
        Ok(handle)
    }

    pub fn delete(&mut self, handle: u32) -> Result<()> {
        self.run(op::DELETE, &[handle, 0]).map(|_| ())
    }

    pub fn rename(&mut self, handle: u32, name: &str) -> Result<()> {
        let data = text(name);
        let length = data.len() as u64;
        let params = [handle, u32::from(prop::NAME)];
        self.tell(op::SET_PROPERTY, &params, &mut data.as_slice(), length)
            .map(|_| ())
    }

    pub fn can_move(&self) -> bool {
        self.info.can(op::MOVE)
    }

    pub fn move_to(&mut self, handle: u32, storage: u32, parent: u32) -> Result<()> {
        let parent = if parent == TOP { 0 } else { parent };
        self.run(op::MOVE, &[handle, storage, parent]).map(|_| ())
    }

    pub fn close(&mut self) {
        let _ = self.run(op::CLOSE_SESSION, &[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phones_are_told_from_other_devices() {
        assert!(speaks_mtp(6, 1, 1, None));
        assert!(speaks_mtp(0xFF, 0xFF, 0, Some("MTP")));
        assert!(!speaks_mtp(0xFF, 0xFF, 0, Some("ADB Interface")));
        assert!(!speaks_mtp(0xFF, 0xFF, 0, None));
        assert!(!speaks_mtp(8, 6, 80, Some("MTP")));
    }
}
