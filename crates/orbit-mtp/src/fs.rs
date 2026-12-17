// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The phone as folders. Reading fetches pieces as they are needed.
//! Phones take new files only as a whole, so what is written is gathered
//! in a file here and sent when the program closes it.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fuser::{
    BsdFileFlags, Errno, FileAttr, FileHandle, FileType, Filesystem, FopenFlags, Generation,
    INodeNo, InitFlags, KernelConfig, LockOwner, OpenAccMode, OpenFlags, Owner, RenameFlags,
    ReplyAttr, ReplyCreate, ReplyData, ReplyDirectory, ReplyEmpty, ReplyEntry, ReplyOpen,
    ReplyStatfs, ReplyWrite, Request, TimeOrNow, WriteFlags,
};
use tracing::{debug, warn};

use crate::device::{self, Phone};
use crate::proto::{answer, Object, StorageInfo, TOP};

/// How long the kernel may rely on what it was told.
const TTL: Duration = Duration::from_secs(1);
/// After this long a folder is read again: the phone takes pictures.
const FRESH: Duration = Duration::from_secs(4);
/// Reading goes ahead by this much.
const BLOCK: u64 = 1 << 20;
const BLOCKS_KEPT: usize = 4;
const ROOT: u64 = 1;

#[derive(Debug, Clone, PartialEq)]
enum What {
    Root,
    Storage(u32, StorageInfo),
    /// `None` for a file that was not sent yet.
    Thing(Option<u32>, Object),
}

#[derive(Debug, Clone)]
struct Node {
    parent: u64,
    name: String,
    what: What,
    children: Option<(Instant, Vec<u64>)>,
}

/// A file being written.
struct Staged {
    file: File,
    dirty: bool,
    users: u32,
}

struct Opened {
    ino: u64,
    /// Pieces read last, by their number.
    blocks: Vec<(u64, Vec<u8>)>,
}

pub struct State {
    phone: Phone,
    nodes: HashMap<u64, Node>,
    places: HashMap<(u32, u32), u64>,
    staged: HashMap<u64, Staged>,
    opened: HashMap<u64, Opened>,
    next: u64,
    /// When something changed on the phone last.
    newest: Instant,
    gone: Arc<AtomicBool>,
    cache: PathBuf,
}

type Result<T> = std::result::Result<T, Errno>;

pub struct Files(Mutex<State>);

/// A name a phone can have as a file name here.
fn clean(name: &str) -> String {
    let name = name.replace(['/', '\0'], "_");
    match name.as_str() {
        "" | "." | ".." => "_".into(),
        _ => name,
    }
}

impl Files {
    pub fn new(phone: Phone, cache: PathBuf, gone: Arc<AtomicBool>) -> Self {
        let root = Node {
            parent: ROOT,
            name: String::new(),
            what: What::Root,
            children: None,
        };
        Self(Mutex::new(State {
            phone,
            nodes: HashMap::from([(ROOT, root)]),
            places: HashMap::new(),
            staged: HashMap::new(),
            opened: HashMap::new(),
            next: ROOT + 1,
            newest: Instant::now(),
            gone,
            cache,
        }))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl State {
    fn fail(&self, e: device::Error) -> Errno {
        debug!("{e}");
        match e {
            device::Error::Gone => {
                self.gone.store(true, Ordering::Relaxed);
                Errno::ENODEV
            }
            device::Error::Nonsense => Errno::EIO,
            device::Error::Refused(code) => match code {
                answer::BAD_HANDLE => Errno::ENOENT,
                answer::FULL => Errno::ENOSPC,
                answer::READ_ONLY => Errno::EROFS,
                answer::PROTECTED | answer::DENIED => Errno::EACCES,
                answer::BUSY => Errno::EBUSY,
                answer::SESSION_NOT_OPEN => {
                    self.gone.store(true, Ordering::Relaxed);
                    Errno::ENODEV
                }
                _ => Errno::EIO,
            },
        }
    }

    fn node(&self, ino: u64) -> Result<&Node> {
        self.nodes.get(&ino).ok_or(Errno::ENOENT)
    }

    /// Storage and handle new things in this folder are put under.
    fn folder(&self, ino: u64) -> Result<(u32, u32)> {
        match &self.node(ino)?.what {
            What::Root => Err(Errno::EACCES),
            What::Storage(id, _) => Ok((*id, TOP)),
            What::Thing(Some(handle), o) if o.folder => Ok((o.storage, *handle)),
            What::Thing(..) => Err(Errno::ENOTDIR),
        }
    }

    fn thing(&self, ino: u64) -> Result<(u32, &Object)> {
        match &self.node(ino)?.what {
            What::Thing(Some(handle), o) => Ok((*handle, o)),
            What::Thing(None, _) => Err(Errno::ENOENT),
            _ => Err(Errno::EACCES),
        }
    }

    fn add(&mut self, parent: u64, name: String, what: What) -> u64 {
        let place = match &what {
            What::Root => None,
            What::Storage(id, _) => Some((*id, TOP)),
            What::Thing(handle, o) => handle.map(|h| (o.storage, h)),
        };
        let known = place.and_then(|p| self.places.get(&p).copied());
        let ino = known.unwrap_or_else(|| {
            self.next += 1;
            self.next - 1
        });
        if let Some(place) = place {
            self.places.insert(place, ino);
        }
        match self.nodes.get_mut(&ino) {
            Some(node) => {
                node.parent = parent;
                node.name = name;
                // What is being written here is newer than what it says.
                if !self.staged.contains_key(&ino) {
                    node.what = what;
                }
            }
            None => {
                self.nodes.insert(
                    ino,
                    Node {
                        parent,
                        name,
                        what,
                        children: None,
                    },
                );
            }
        }
        ino
    }

    fn children(&mut self, ino: u64) -> Result<Vec<u64>> {
        if self.phone.news.swap(false, Ordering::Relaxed) {
            // Which folder it was takes as long to find out as reading it.
            self.newest = Instant::now();
        }
        if let Some((at, list)) = &self.node(ino)?.children {
            if at.elapsed() < FRESH && *at > self.newest {
                return Ok(list.clone());
            }
        }
        let found: Vec<(String, What)> = match &self.node(ino)?.what {
            What::Root => {
                let list = self.phone.storages().map_err(|e| self.fail(e))?;
                let mut names = Vec::new();
                for (id, info) in list {
                    let mut name = clean(if info.name.is_empty() {
                        "Speicher"
                    } else {
                        &info.name
                    });
                    if names.contains(&name) {
                        name = format!("{name} {}", names.len() + 1);
                    }
                    names.push(name.clone());
                    // The description may change; the number of free bytes
                    // does all the time.
                    self.nodes.entry(ino).and_modify(|n| n.children = None);
                    let what = What::Storage(id, info);
                    self.add(ino, name.clone(), what.clone());
                }
                let mut now: Vec<u64> = self
                    .nodes
                    .iter()
                    .filter(|(_, n)| names.contains(&n.name) && matches!(n.what, What::Storage(..)))
                    .map(|(i, _)| *i)
                    .collect();
                now.sort_unstable();
                return self.keep(ino, now);
            }
            _ => {
                let (storage, handle) = self.folder(ino)?;
                self.phone
                    .children(storage, handle)
                    .map_err(|e| self.fail(e))?
                    .into_iter()
                    .map(|mut o| {
                        o.storage = storage;
                        (clean(&o.name), What::Thing(Some(o.handle), o))
                    })
                    .collect()
            }
        };
        let mut now: Vec<u64> = found
            .into_iter()
            .map(|(name, what)| self.add(ino, name, what))
            .collect();
        // Files still being written are not on the phone yet.
        let waiting = self.nodes.iter().filter(|(i, n)| {
            n.parent == ino && matches!(n.what, What::Thing(None, _)) && !now.contains(i)
        });
        let waiting: Vec<u64> = waiting.map(|(i, _)| *i).collect();
        now.extend(waiting);
        self.keep(ino, now)
    }

    /// Remembers the contents of a folder and forgets what left it.
    fn keep(&mut self, ino: u64, now: Vec<u64>) -> Result<Vec<u64>> {
        let node = self.nodes.get_mut(&ino).ok_or(Errno::ENOENT)?;
        let old = node.children.replace((Instant::now(), now.clone()));
        for left in old.into_iter().flat_map(|(_, l)| l) {
            if !now.contains(&left) && self.nodes.get(&left).is_some_and(|n| n.parent == ino) {
                self.forget(left);
            }
        }
        Ok(now)
    }

    fn forget(&mut self, ino: u64) {
        if let Some(node) = self.nodes.remove(&ino) {
            if let What::Thing(Some(h), o) = &node.what {
                self.places.remove(&(o.storage, *h));
            }
            for child in node.children.into_iter().flat_map(|(_, l)| l) {
                self.forget(child);
            }
        }
    }

    fn find(&mut self, parent: u64, name: &OsStr) -> Result<u64> {
        let name = name.to_str().ok_or(Errno::ENOENT)?;
        self.children(parent)?
            .into_iter()
            .find(|i| self.nodes.get(i).is_some_and(|n| n.name == name))
            .ok_or(Errno::ENOENT)
    }

    /// A change in a folder: what is known of it stays but for this.
    fn changed(&mut self, folder: u64, add: Option<u64>, remove: Option<u64>) {
        if let Some((_, list)) = self
            .nodes
            .get_mut(&folder)
            .and_then(|n| n.children.as_mut())
        {
            list.retain(|i| Some(*i) != remove && Some(*i) != add);
            list.extend(add);
        }
    }

    fn attributes(&self, ino: u64) -> Result<FileAttr> {
        let node = self.node(ino)?;
        let (kind, size, modified, writable) = match &node.what {
            What::Root => (FileType::Directory, 0, None, false),
            What::Storage(_, info) => (FileType::Directory, 0, None, info.writable),
            What::Thing(_, o) if o.folder => (FileType::Directory, 0, o.modified, true),
            What::Thing(_, o) => {
                let staged = self.staged.get(&ino).and_then(|s| s.file.metadata().ok());
                let size = staged.map_or(o.size, |m| m.len());
                (FileType::RegularFile, size, o.modified, true)
            }
        };
        let time = modified.unwrap_or(UNIX_EPOCH);
        let folder = kind == FileType::Directory;
        Ok(FileAttr {
            ino: INodeNo(ino),
            size,
            blocks: size.div_ceil(512),
            atime: time,
            mtime: time,
            ctime: time,
            crtime: time,
            kind,
            perm: match (folder, writable) {
                (true, true) => 0o755,
                (true, false) => 0o555,
                (false, _) => 0o644,
            },
            nlink: if folder { 2 } else { 1 },
            uid: rustix::process::getuid().as_raw(),
            gid: rustix::process::getgid().as_raw(),
            rdev: 0,
            blksize: 4096,
            flags: 0,
        })
    }

    fn open(&mut self, ino: u64) -> u64 {
        self.next += 1;
        let handle = self.next;
        self.opened.insert(
            handle,
            Opened {
                ino,
                blocks: Vec::new(),
            },
        );
        handle
    }

    /// Prepares a file for being written; with its content unless `empty`.
    fn stage(&mut self, ino: u64, empty: bool) -> Result<()> {
        if let Some(s) = self.staged.get_mut(&ino) {
            s.users += 1;
            if empty {
                s.file.set_len(0).map_err(|_| Errno::EIO)?;
                s.dirty = true;
            }
            return Ok(());
        }
        let mut file = scratch(&self.cache)?;
        if !empty {
            let (handle, o) = self.thing(ino)?;
            let size = o.size;
            let mut at = 0;
            while at < size {
                let n = (size - at).min(BLOCK) as u32;
                let part = self.phone.read(handle, at, n).map_err(|e| self.fail(e))?;
                if part.is_empty() {
                    break;
                }
                file.write_all(&part).map_err(|_| Errno::EIO)?;
                at += part.len() as u64;
            }
        }
        self.staged.insert(
            ino,
            Staged {
                file,
                dirty: empty,
                users: 1,
            },
        );
        Ok(())
    }

    /// Sends what was written to the phone.
    fn finish(&mut self, ino: u64) -> Result<()> {
        let Some(staged) = self.staged.get_mut(&ino).filter(|s| s.dirty) else {
            return Ok(());
        };
        staged.dirty = false;
        let mut file = staged.file.try_clone().map_err(|_| Errno::EIO)?;
        let result = self.send(ino, &mut file);
        if result.is_err() {
            if let Some(s) = self.staged.get_mut(&ino) {
                s.dirty = true;
            }
        }
        result
    }

    fn send(&mut self, ino: u64, file: &mut File) -> Result<()> {
        let io = |_| Errno::EIO;
        let size = file.seek(SeekFrom::End(0)).map_err(io)?;
        file.seek(SeekFrom::Start(0)).map_err(io)?;
        let (parent, name) = {
            let n = self.node(ino)?;
            (n.parent, n.name.clone())
        };
        let (storage, folder) = self.folder(parent)?;
        let old = match &self.node(ino)?.what {
            What::Thing(h, _) => *h,
            _ => return Err(Errno::EISDIR),
        };
        // The old content goes once the new one is there, if the phone can
        // rename; a cable pulled in between then costs nothing.
        let safe = old.is_some() && self.phone.info.can(crate::proto::op::SET_PROPERTY);
        let first = if safe {
            format!(".{name}.orbit-neu")
        } else {
            if let Some(h) = old {
                self.phone.delete(h).map_err(|e| self.fail(e))?;
            }
            name.clone()
        };
        let handle = self
            .phone
            .create(storage, folder, &first, Some((file, size)))
            .map_err(|e| self.fail(e))?;
        if let (true, Some(h)) = (safe, old) {
            self.phone.delete(h).map_err(|e| self.fail(e))?;
            self.phone.rename(handle, &name).map_err(|e| self.fail(e))?;
        }
        if let Some(h) = old {
            self.places.remove(&(storage, h));
        }
        self.places.insert((storage, handle), ino);
        if let Some(n) = self.nodes.get_mut(&ino) {
            n.what = What::Thing(
                Some(handle),
                Object {
                    handle,
                    storage,
                    name,
                    folder: false,
                    size,
                    modified: Some(SystemTime::now()),
                },
            );
        }
        Ok(())
    }

    fn read(&mut self, fh: u64, offset: u64, size: u32) -> Result<Vec<u8>> {
        let ino = self.opened.get(&fh).ok_or(Errno::EBADF)?.ino;
        if let Some(s) = self.staged.get(&ino) {
            let mut buffer = vec![0; size as usize];
            let n = s
                .file
                .read_at(&mut buffer, offset)
                .map_err(|_| Errno::EIO)?;
            buffer.truncate(n);
            return Ok(buffer);
        }
        let (handle, o) = self.thing(ino)?;
        let end = (offset + u64::from(size)).min(o.size);
        let mut out = Vec::with_capacity(size as usize);
        let mut at = offset;
        while at < end {
            let number = at / BLOCK;
            let kept = self
                .opened
                .get(&fh)
                .and_then(|f| f.blocks.iter().find(|(n, _)| *n == number));
            if kept.is_none() {
                let data = self
                    .phone
                    .read(handle, number * BLOCK, BLOCK as u32)
                    .map_err(|e| self.fail(e))?;
                let f = self.opened.get_mut(&fh).ok_or(Errno::EBADF)?;
                if f.blocks.len() >= BLOCKS_KEPT {
                    f.blocks.remove(0);
                }
                f.blocks.push((number, data));
            }
            let block = self
                .opened
                .get(&fh)
                .and_then(|f| f.blocks.iter().find(|(n, _)| *n == number))
                .map(|(_, d)| d.as_slice())
                .unwrap_or_default();
            let from = (at - number * BLOCK) as usize;
            let to = ((end - number * BLOCK) as usize).min(block.len());
            if from >= to {
                // Shorter than the phone said.
                break;
            }
            out.extend_from_slice(&block[from..to]);
            at += (to - from) as u64;
        }
        Ok(out)
    }

    fn delete(&mut self, parent: u64, name: &OsStr, folder: bool) -> Result<()> {
        let ino = self.find(parent, name)?;
        if let What::Thing(None, _) = self.node(ino)?.what {
            self.changed(parent, None, Some(ino));
            self.forget(ino);
            return Ok(());
        }
        let (handle, o) = self.thing(ino)?;
        match (folder, o.folder) {
            (true, false) => return Err(Errno::ENOTDIR),
            (false, true) => return Err(Errno::EISDIR),
            _ => {}
        }
        // Phones delete folders with all that is in them.
        if folder && !self.children(ino)?.is_empty() {
            return Err(Errno::ENOTEMPTY);
        }
        self.phone.delete(handle).map_err(|e| self.fail(e))?;
        self.changed(parent, None, Some(ino));
        self.forget(ino);
        Ok(())
    }

    fn rename(&mut self, from: (u64, &OsStr), to: (u64, &OsStr), keep: bool) -> Result<()> {
        let ino = self.find(from.0, from.1)?;
        let name = to.1.to_str().ok_or(Errno::EINVAL)?.to_owned();
        match self.find(to.0, to.1) {
            Ok(there) if there == ino => return Ok(()),
            Ok(_) if keep => return Err(Errno::EEXIST),
            Ok(there) => {
                let folder = matches!(&self.node(there)?.what, What::Thing(_, o) if o.folder);
                self.delete(to.0, to.1, folder)?;
            }
            Err(_) => {}
        }
        if let What::Thing(Some(handle), o) = self.node(ino)?.what.clone() {
            let (storage, folder) = self.folder(to.0)?;
            if from.0 != to.0 {
                // Programs copy and delete when this does not work.
                if !self.phone.can_move() || storage != o.storage {
                    return Err(Errno::EXDEV);
                }
                self.phone
                    .move_to(handle, storage, folder)
                    .map_err(|e| match e {
                        device::Error::Refused(_) => Errno::EXDEV,
                        e => self.fail(e),
                    })?;
            }
            if from.1 != to.1 {
                self.phone.rename(handle, &name).map_err(|e| self.fail(e))?;
            }
        }
        if let Some(n) = self.nodes.get_mut(&ino) {
            n.parent = to.0;
            n.name = name.clone();
            if let What::Thing(_, o) = &mut n.what {
                o.name = name;
            }
        }
        self.changed(from.0, None, Some(ino));
        self.changed(to.0, Some(ino), None);
        Ok(())
    }

    fn new_folder(&mut self, parent: u64, name: &OsStr) -> Result<u64> {
        let (storage, folder) = self.folder(parent)?;
        let name = name.to_str().ok_or(Errno::EINVAL)?.to_owned();
        let handle = self
            .phone
            .create(storage, folder, &name, None)
            .map_err(|e| self.fail(e))?;
        let object = Object {
            handle,
            storage,
            name: name.clone(),
            folder: true,
            size: 0,
            modified: Some(SystemTime::now()),
        };
        let ino = self.add(parent, name, What::Thing(Some(handle), object));
        self.changed(parent, Some(ino), None);
        Ok(ino)
    }

    fn new_file(&mut self, parent: u64, name: &OsStr) -> Result<u64> {
        let (storage, _) = self.folder(parent)?;
        let name = name.to_str().ok_or(Errno::EINVAL)?.to_owned();
        let object = Object {
            handle: 0,
            storage,
            name: name.clone(),
            folder: false,
            size: 0,
            modified: Some(SystemTime::now()),
        };
        let ino = self.add(parent, name, What::Thing(None, object));
        self.stage(ino, true)?;
        self.changed(parent, Some(ino), None);
        Ok(ino)
    }

    fn release(&mut self, fh: u64) -> Result<()> {
        let Some(f) = self.opened.remove(&fh) else {
            return Ok(());
        };
        let mut result = Ok(());
        if let Some(s) = self.staged.get_mut(&f.ino) {
            s.users = s.users.saturating_sub(1);
            if s.users == 0 {
                result = self.finish(f.ino);
                self.staged.remove(&f.ino);
                if let Ok(What::Thing(None, _)) = self.node(f.ino).map(|n| n.what.clone()) {
                    // It never arrived.
                    let parent = self.node(f.ino)?.parent;
                    self.changed(parent, None, Some(f.ino));
                    self.forget(f.ino);
                }
            }
        }
        result
    }
}

/// A file without a name, gone with the program.
fn scratch(folder: &std::path::Path) -> Result<File> {
    use rustix::fs::{open, Mode, OFlags};
    let flags = OFlags::TMPFILE | OFlags::RDWR | OFlags::CLOEXEC;
    open(folder, flags, Mode::RUSR | Mode::WUSR)
        .map(File::from)
        .map_err(|e| {
            warn!(folder = %folder.display(), "nothing can be written: {e}");
            Errno::EIO
        })
}

impl Filesystem for Files {
    fn init(&mut self, _req: &Request, config: &mut KernelConfig) -> std::io::Result<()> {
        // Opening with truncation in one step saves sending an empty file.
        let _ = config.add_capabilities(InitFlags::FUSE_ATOMIC_O_TRUNC);
        Ok(())
    }

    fn lookup(&self, _req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEntry) {
        let mut s = self.state();
        let found = s.find(parent.0, name).and_then(|i| s.attributes(i));
        match found {
            Ok(a) => reply.entry(&TTL, &a, Generation(0)),
            Err(e) => reply.error(e),
        }
    }

    fn getattr(&self, _req: &Request, ino: INodeNo, _fh: Option<FileHandle>, reply: ReplyAttr) {
        match self.state().attributes(ino.0) {
            Ok(a) => reply.attr(&TTL, &a),
            Err(e) => reply.error(e),
        }
    }

    fn setattr(
        &self,
        _req: &Request,
        ino: INodeNo,
        _mode: Option<u32>,
        _uid: Option<u32>,
        _gid: Option<u32>,
        size: Option<u64>,
        _atime: Option<TimeOrNow>,
        _mtime: Option<TimeOrNow>,
        _ctime: Option<SystemTime>,
        _fh: Option<FileHandle>,
        _crtime: Option<SystemTime>,
        _chgtime: Option<SystemTime>,
        _bkuptime: Option<SystemTime>,
        _flags: Option<BsdFileFlags>,
        _kill_suid_gid: bool,
        reply: ReplyAttr,
    ) {
        let mut s = self.state();
        // Times and rights are the phone's business; saying so would only
        // make every copy end with a complaint.
        let mut resize = |size: u64| -> Result<()> {
            let ino = ino.0;
            let alone = !s.staged.contains_key(&ino);
            if alone {
                s.stage(ino, size == 0)?;
            }
            if let Some(f) = s.staged.get_mut(&ino) {
                f.file.set_len(size).map_err(|_| Errno::EIO)?;
                f.dirty = true;
            }
            if alone {
                let sent = s.finish(ino);
                s.staged.remove(&ino);
                sent?;
            }
            Ok(())
        };
        let result = size.map_or(Ok(()), &mut resize);
        match result.and_then(|()| s.attributes(ino.0)) {
            Ok(a) => reply.attr(&TTL, &a),
            Err(e) => reply.error(e),
        }
    }

    fn mkdir(
        &self,
        _req: &Request,
        parent: INodeNo,
        name: &OsStr,
        _mode: u32,
        _umask: u32,
        _owner: Owner,
        reply: ReplyEntry,
    ) {
        let mut s = self.state();
        let made = s.new_folder(parent.0, name).and_then(|i| s.attributes(i));
        match made {
            Ok(a) => reply.entry(&TTL, &a, Generation(0)),
            Err(e) => reply.error(e),
        }
    }

    fn unlink(&self, _req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        done(self.state().delete(parent.0, name, false), reply);
    }

    fn rmdir(&self, _req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        done(self.state().delete(parent.0, name, true), reply);
    }

    fn rename(
        &self,
        _req: &Request,
        parent: INodeNo,
        name: &OsStr,
        newparent: INodeNo,
        newname: &OsStr,
        flags: RenameFlags,
        _owner: Option<Owner>,
        reply: ReplyEmpty,
    ) {
        if flags.contains(RenameFlags::RENAME_EXCHANGE) {
            reply.error(Errno::EINVAL);
            return;
        }
        let keep = flags.contains(RenameFlags::RENAME_NOREPLACE);
        let result = self
            .state()
            .rename((parent.0, name), (newparent.0, newname), keep);
        done(result, reply);
    }

    fn open(
        &self,
        _req: &Request,
        ino: INodeNo,
        flags: OpenFlags,
        _kill_suid_gid: bool,
        reply: ReplyOpen,
    ) {
        let mut s = self.state();
        let writes = flags.acc_mode() != OpenAccMode::O_RDONLY;
        let empty = flags.0 & libc::O_TRUNC != 0;
        if writes || s.staged.contains_key(&ino.0) {
            if let Err(e) = s.stage(ino.0, empty && writes) {
                reply.error(e);
                return;
            }
        }
        let fh = s.open(ino.0);
        reply.opened(FileHandle(fh), FopenFlags::empty());
    }

    fn read(
        &self,
        _req: &Request,
        _ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        size: u32,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        reply: ReplyData,
    ) {
        match self.state().read(fh.0, offset, size) {
            Ok(data) => reply.data(&data),
            Err(e) => reply.error(e),
        }
    }

    fn write(
        &self,
        _req: &Request,
        ino: INodeNo,
        _fh: FileHandle,
        offset: u64,
        data: &[u8],
        _write_flags: WriteFlags,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        reply: ReplyWrite,
    ) {
        let mut s = self.state();
        let Some(staged) = s.staged.get_mut(&ino.0) else {
            reply.error(Errno::EBADF);
            return;
        };
        match staged.file.write_all_at(data, offset) {
            Ok(()) => {
                staged.dirty = true;
                reply.written(data.len() as u32);
            }
            Err(e) if e.raw_os_error() == Some(libc::ENOSPC) => reply.error(Errno::ENOSPC),
            Err(_) => reply.error(Errno::EIO),
        }
    }

    fn flush(
        &self,
        _req: &Request,
        ino: INodeNo,
        _fh: FileHandle,
        _lock_owner: LockOwner,
        reply: ReplyEmpty,
    ) {
        // Here the program still hears when it did not work. Shells close a
        // copy of the file before they write: nothing to send yet.
        let mut s = self.state();
        let empty = s
            .staged
            .get(&ino.0)
            .and_then(|f| f.file.metadata().ok())
            .is_some_and(|m| m.len() == 0);
        let result = if empty { Ok(()) } else { s.finish(ino.0) };
        done(result, reply);
    }

    fn release(
        &self,
        _req: &Request,
        _ino: INodeNo,
        fh: FileHandle,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        _flush: bool,
        reply: ReplyEmpty,
    ) {
        done(self.state().release(fh.0), reply);
    }

    fn fsync(
        &self,
        _req: &Request,
        _ino: INodeNo,
        _fh: FileHandle,
        _datasync: bool,
        reply: ReplyEmpty,
    ) {
        // A phone takes a file only as a whole, on closing.
        reply.ok();
    }

    fn readdir(
        &self,
        _req: &Request,
        ino: INodeNo,
        _fh: FileHandle,
        offset: u64,
        mut reply: ReplyDirectory,
    ) {
        let mut s = self.state();
        let list = match s.children(ino.0) {
            Ok(l) => l,
            Err(e) => {
                reply.error(e);
                return;
            }
        };
        let parent = s.node(ino.0).map_or(ROOT, |n| n.parent);
        let dots = [(ino.0, "."), (parent, "..")].map(|(i, n)| (i, n.to_owned(), true));
        let entries = list.into_iter().filter_map(|i| {
            let n = s.nodes.get(&i)?;
            let folder = !matches!(&n.what, What::Thing(_, o) if !o.folder);
            Some((i, n.name.clone(), folder))
        });
        for (place, (i, name, folder)) in dots
            .into_iter()
            .chain(entries)
            .enumerate()
            .skip(offset as usize)
        {
            let kind = if folder {
                FileType::Directory
            } else {
                FileType::RegularFile
            };
            if reply.add(INodeNo(i), place as u64 + 1, kind, &name) {
                break;
            }
        }
        reply.ok();
    }

    fn statfs(&self, _req: &Request, ino: INodeNo, reply: ReplyStatfs) {
        let mut s = self.state();
        // Free space changes with every picture taken.
        let storage = {
            let mut at = ino.0;
            loop {
                match s.nodes.get(&at).map(|n| (&n.what, n.parent)) {
                    Some((What::Storage(id, _), _)) => break Some(*id),
                    Some((What::Thing(..), parent)) => at = parent,
                    _ => break None,
                }
            }
        };
        let list = s.phone.storages().unwrap_or_default();
        let (size, free) = list
            .iter()
            .filter(|(id, _)| storage.is_none_or(|s| s == *id))
            .fold((0, 0), |(a, b), (_, i)| (a + i.size, b + i.free));
        let blocks = |n: u64| n / 4096;
        reply.statfs(
            blocks(size),
            blocks(free),
            blocks(free),
            0,
            0,
            4096,
            255,
            4096,
        );
    }

    fn create(
        &self,
        _req: &Request,
        parent: INodeNo,
        name: &OsStr,
        _mode: u32,
        _umask: u32,
        _flags: i32,
        _kill_suid_gid: bool,
        _owner: Owner,
        reply: ReplyCreate,
    ) {
        let mut s = self.state();
        let made = s.new_file(parent.0, name).and_then(|i| {
            let fh = s.open(i);
            Ok((s.attributes(i)?, fh))
        });
        match made {
            Ok((a, fh)) => {
                reply.created(&TTL, &a, Generation(0), FileHandle(fh), FopenFlags::empty())
            }
            Err(e) => reply.error(e),
        }
    }

    fn destroy(&self) {
        self.state().phone.close();
    }
}

fn done(result: Result<()>, reply: ReplyEmpty) {
    match result {
        Ok(()) => reply.ok(),
        Err(e) => reply.error(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_fit_into_a_folder() {
        assert_eq!(clean("Bild 1.jpg"), "Bild 1.jpg");
        assert_eq!(clean("AC/DC"), "AC_DC");
        assert_eq!(clean(".."), "_");
        assert_eq!(clean(""), "_");
    }
}
