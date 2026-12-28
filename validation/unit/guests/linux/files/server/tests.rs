// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `guest_files::server`.

use proto::fs::{DirEntry, DirPage, Space};

use super::*;
use crate::request::tests::{body, request, words};
use crate::wire::{Reader, init};

impl Body<'_> {
    /// The body's bytes.
    pub fn bytes(&self) -> &[u8] {
        match self {
            Body::Owned(bytes) => bytes,
            Body::Borrowed(bytes) => bytes,
        }
    }
}

const HOUR: i64 = 3_600_000_000_000;
const SECOND: u64 = 1_000_000_000;

/// A file, a directory or a symbolic link of the VFS in memory.
#[derive(Default)]
struct Object {
    dir: bool,
    link: bool,
    /// Of a link, the path it holds.
    data: Vec<u8>,
    modified: u64,
    changed: u64,
    /// The permission bits it was given.
    mode: Option<u32>,
    owner: u32,
    group: u32,
}

/// A VFS in memory: files by number, names for them, and descriptors,
/// as the file system service has them.
pub(crate) struct Fake {
    objects: BTreeMap<u64, Object>,
    names: BTreeMap<String, u64>,
    /// The file and the flags of each descriptor.
    fds: BTreeMap<u32, (u64, u32)>,
    next_inode: u64,
    clock: u64,
    per_page: usize,
    pub(crate) read_only: bool,
    utc_offset: i64,
    /// What every call fails with.
    failing: Option<Failure>,
    /// Whole files are not to be had.
    no_wholes: bool,
    /// A file that is in the way of a new one is gone right after.
    vanishing: bool,
    /// Reads from here on in a file fail, as where a disk is damaged.
    damaged_from: Option<u64>,
    /// How often each call was made.
    calls: BTreeMap<&'static str, usize>,
}

impl Fake {
    pub(crate) fn new() -> Fake {
        let mut fake = Fake {
            objects: BTreeMap::new(),
            names: BTreeMap::new(),
            fds: BTreeMap::new(),
            next_inode: 10,
            clock: 1_000_000 * SECOND,
            per_page: 100,
            read_only: false,
            utc_offset: 0,
            failing: None,
            no_wholes: false,
            vanishing: false,
            damaged_from: None,
            calls: BTreeMap::new(),
        };
        fake.put("/", None);
        fake
    }

    /// Makes the file with `data` at `path`, or the directory without,
    /// as a program of Veda's would; returns its number.
    pub(crate) fn put(&mut self, path: &str, data: Option<&[u8]>) -> u64 {
        let data = data.map(<[u8]>::to_vec);
        self.make(path, Object { dir: data.is_none(), data: data.unwrap_or_default(), ..Object::default() })
    }

    /// Makes a symbolic link at `path` that holds `target`, likewise.
    pub(crate) fn put_link(&mut self, path: &str, target: &str) -> u64 {
        self.make(path, Object { link: true, data: target.into(), ..Object::default() })
    }

    fn make(&mut self, path: &str, object: Object) -> u64 {
        let inode = self.next_inode;
        self.next_inode += 1;
        self.clock += SECOND;
        let (time, user) = (self.clock, attr::USER);
        self.objects.insert(inode, Object { modified: time, changed: time, owner: user, group: user, ..object });
        self.names.insert(path.to_string(), inode);
        inode
    }

    /// The object at `path`, to look at.
    fn object(&self, path: &str) -> &Object {
        &self.objects[&self.names[path]]
    }

    /// The bytes of the file at `path`.
    fn data(&self, path: &str) -> &[u8] {
        &self.object(path).data
    }

    fn called(&mut self, call: &'static str) -> Result<(), Failure> {
        *self.calls.entry(call).or_default() += 1;
        self.failing.map_or(Ok(()), Err)
    }

    fn count(&self, call: &'static str) -> usize {
        self.calls.get(call).copied().unwrap_or(0)
    }

    fn changing(&mut self, call: &'static str) -> Result<(), Failure> {
        self.called(call)?;
        if self.read_only { Err(FsError::ReadOnly.into()) } else { Ok(()) }
    }

    fn find(&self, path: &str) -> Result<u64, Failure> {
        self.names.get(path).copied().ok_or(Failure::Fs(FsError::NotFound))
    }

    /// The names in directory `path`, in their order.
    fn children(&self, path: &str) -> Vec<(String, u64)> {
        let prefix = format!("{}/", path.trim_end_matches('/'));
        let child = |(full, inode): (&String, &u64)| {
            let name = full.strip_prefix(&prefix)?;
            (!name.is_empty() && !name.contains('/')).then(|| (name.to_string(), *inode))
        };
        self.names.iter().filter_map(child).collect()
    }

    /// Fails unless `path` is in a directory.
    fn in_directory(&self, path: &str) -> Result<(), Failure> {
        let above = path.rsplit_once('/').map_or("", |(above, _)| above);
        let inode = self.find(if above.is_empty() { "/" } else { above })?;
        if self.objects[&inode].dir { Ok(()) } else { Err(FsError::NotDir.into()) }
    }

    fn stat_of(&self, path: &str, inode: u64) -> Stat {
        let object = &self.objects[&inode];
        let program = object.data.starts_with(b"#!") || object.data.starts_with(b"\x7fELF");
        let mode = object.mode.unwrap_or(Stat::usual_mode(object.dir, program, self.read_only));
        Stat {
            size: if object.dir { self.children(path).len() as u64 } else { object.data.len() as u64 },
            is_dir: object.dir,
            read_only: self.read_only,
            modified: object.modified,
            inode,
            device: device::RAM,
            executable: program && mode & 0o111 != 0,
            symlink: object.link,
            mode,
            links: self.names.values().filter(|named| **named == inode).count() as u32,
            owner: object.owner,
            group: object.group,
            changed: object.changed,
            ..Stat::default()
        }
    }

    /// Fails unless something can be made at `path`.
    fn free(&self, path: &str) -> Result<(), Failure> {
        if self.find(path).is_ok() { Err(FsError::Exists.into()) } else { self.in_directory(path) }
    }

    fn written(&mut self, fd: u32) -> Result<&mut Object, Failure> {
        let (inode, flags) = *self.fds.get(&fd).ok_or(Failure::Fs(FsError::BadFd))?;
        if flags & open_flags::WRITE == 0 {
            return Err(FsError::BadFd.into());
        }
        self.clock += SECOND;
        let object = self.objects.get_mut(&inode).unwrap();
        (object.modified, object.changed) = (self.clock, self.clock);
        Ok(object)
    }
}

impl Vfs for Fake {
    type Whole = Vec<u8>;

    fn stat(&mut self, path: &str) -> Result<Stat, Failure> {
        self.called("stat")?;
        // The mount's root alone is asked for so: one link, absolute.
        let inode = self.find(path)?;
        let object = &self.objects[&inode];
        if !object.link {
            return Ok(self.stat_of(path, inode));
        }
        let target = core::str::from_utf8(&object.data).unwrap();
        Ok(self.stat_of(target, self.find(target)?))
    }

    fn stat_link(&mut self, path: &str) -> Result<Stat, Failure> {
        self.called("stat_link")?;
        Ok(self.stat_of(path, self.find(path)?))
    }

    fn open(&mut self, path: &str, flags: u32) -> Result<u32, Failure> {
        self.called("open")?;
        assert!(flags & open_flags::NO_FOLLOW != 0, "a link is the kernel's to follow");
        let changing = flags & (open_flags::WRITE | open_flags::CREATE | open_flags::TRUNCATE) != 0;
        if changing && self.read_only {
            return Err(FsError::ReadOnly.into());
        }
        // As many as the file system service gives a connection.
        if self.fds.len() >= 256 {
            return Err(FsError::TooMany.into());
        }
        let create = flags & open_flags::CREATE != 0;
        let inode = match self.find(path) {
            Ok(_) if create && flags & open_flags::EXCLUSIVE != 0 => {
                if self.vanishing {
                    self.names.remove(path);
                }
                return Err(FsError::Exists.into());
            }
            Ok(inode) => inode,
            Err(_) if create => {
                self.in_directory(path)?;
                self.put(path, Some(b""))
            }
            Err(e) => return Err(e),
        };
        let object = self.objects.get_mut(&inode).unwrap();
        if object.dir {
            return Err(FsError::IsDir.into());
        }
        if object.link {
            return Err(FsError::Loop.into());
        }
        if flags & open_flags::TRUNCATE != 0 {
            object.data.clear();
        }
        let fd = (1..).find(|fd| !self.fds.contains_key(fd)).unwrap();
        self.fds.insert(fd, (inode, flags));
        Ok(fd)
    }

    fn stat_open(&mut self, fd: u32) -> Result<Stat, Failure> {
        self.called("stat_open")?;
        let (inode, _) = *self.fds.get(&fd).ok_or(Failure::Fs(FsError::BadFd))?;
        Ok(self.stat_of("", inode))
    }

    fn close(&mut self, fd: u32) -> Result<(), Failure> {
        self.called("close")?;
        self.fds.remove(&fd).map(|_| ()).ok_or(FsError::BadFd.into())
    }

    fn read(&mut self, fd: u32, offset: u64, len: u32) -> Result<Vec<u8>, Failure> {
        self.called("read")?;
        assert!(len <= MAX_IO, "a read of more than a call carries");
        let (inode, _) = *self.fds.get(&fd).ok_or(Failure::Fs(FsError::BadFd))?;
        if self.damaged_from.is_some_and(|from| offset + len as u64 > from) {
            return Err(FsError::Io.into());
        }
        let data = &self.objects[&inode].data;
        let start = (offset as usize).min(data.len());
        Ok(data[start..(start + len as usize).min(data.len())].to_vec())
    }

    fn write(&mut self, fd: u32, offset: u64, data: &[u8]) -> Result<u32, Failure> {
        self.called("write")?;
        assert!(data.len() <= MAX_IO as usize, "a write of more than a call carries");
        let object = self.written(fd)?;
        let end = offset as usize + data.len();
        if object.data.len() < end {
            object.data.resize(end, 0);
        }
        object.data[offset as usize..end].copy_from_slice(data);
        Ok(data.len() as u32)
    }

    fn truncate(&mut self, fd: u32, len: u64) -> Result<(), Failure> {
        self.called("truncate")?;
        self.written(fd)?.data.resize(len as usize, 0);
        Ok(())
    }

    fn read_dir_page(&mut self, path: &str, after: &str) -> Result<DirPage, Failure> {
        self.called("read_dir_page")?;
        if !self.objects[&self.find(path)?].dir {
            return Err(FsError::NotDir.into());
        }
        let rest: Vec<_> = self.children(path).into_iter().filter(|(name, _)| name.as_str() > after).collect();
        let entry = |(name, inode): &(String, u64)| {
            let stat = self.stat_of(&format!("{}/{name}", path.trim_end_matches('/')), *inode);
            DirEntry {
                name: name.clone(),
                is_dir: stat.is_dir,
                size: stat.size,
                modified: stat.modified,
                inode: stat.inode,
                executable: stat.executable,
                socket: false,
                symlink: stat.symlink,
                mode: stat.mode,
                links: stat.links,
                owner: stat.owner,
                group: stat.group,
                changed: stat.changed,
            }
        };
        Ok(DirPage { entries: rest.iter().take(self.per_page).map(entry).collect(), more: rest.len() > self.per_page })
    }

    fn mkdir(&mut self, path: &str) -> Result<(), Failure> {
        self.changing("mkdir")?;
        self.free(path)?;
        self.put(path, None);
        Ok(())
    }

    fn symlink(&mut self, target: &str, path: &str) -> Result<(), Failure> {
        self.changing("symlink")?;
        self.free(path)?;
        self.put_link(path, target);
        Ok(())
    }

    fn read_link(&mut self, path: &str) -> Result<String, Failure> {
        self.called("read_link")?;
        let object = &self.objects[&self.find(path)?];
        if !object.link {
            return Err(FsError::Invalid.into());
        }
        Ok(String::from_utf8(object.data.clone()).unwrap())
    }

    fn link(&mut self, from: &str, to: &str) -> Result<(), Failure> {
        self.changing("link")?;
        let inode = self.find(from)?;
        if self.objects[&inode].dir {
            return Err(FsError::IsDir.into());
        }
        self.free(to)?;
        self.names.insert(to.to_string(), inode);
        Ok(())
    }

    fn set_attributes(&mut self, path: &str, changes: Attributes) -> Result<(), Failure> {
        self.changing("set_attributes")?;
        let inode = self.find(path)?;
        self.clock += SECOND;
        let object = self.objects.get_mut(&inode).unwrap();
        object.mode = changes.mode.or(object.mode);
        object.owner = changes.owner.unwrap_or(object.owner);
        object.group = changes.group.unwrap_or(object.group);
        object.changed = self.clock;
        Ok(())
    }

    fn remove(&mut self, path: &str) -> Result<(), Failure> {
        self.changing("remove")?;
        self.find(path)?;
        if !self.children(path).is_empty() {
            return Err(FsError::NotEmpty.into());
        }
        self.names.remove(path);
        Ok(())
    }

    fn rename(&mut self, from: &str, to: &str, replace: bool) -> Result<(), Failure> {
        self.changing("rename")?;
        let inode = self.find(from)?;
        // Two names of one file both stay.
        if replace && self.find(to) == Ok(inode) {
            return Ok(());
        }
        let below = format!("{from}/");
        if to.starts_with(&below) {
            return Err(FsError::Invalid.into());
        }
        self.in_directory(to)?;
        if self.find(to).is_ok() {
            if !replace {
                return Err(FsError::Exists.into());
            }
            if !self.children(to).is_empty() {
                return Err(FsError::NotEmpty.into());
            }
        }
        // The name moves, and every name below it.
        let moved: Vec<String> = self.names.keys().filter(|path| path.starts_with(&below)).cloned().collect();
        for path in moved {
            let inode = self.names.remove(&path).unwrap();
            self.names.insert(format!("{to}{}", &path[from.len()..]), inode);
        }
        self.names.remove(from);
        self.names.insert(to.to_string(), inode);
        Ok(())
    }

    fn set_modified(&mut self, path: &str, modified: u64) -> Result<(), Failure> {
        self.changing("set_modified")?;
        let inode = self.find(path)?;
        self.clock += SECOND;
        self.objects.get_mut(&inode).unwrap().modified = if modified == 0 { self.clock } else { modified };
        Ok(())
    }

    fn space(&mut self, path: &str) -> Result<Space, Failure> {
        self.called("space")?;
        self.find(path)?;
        Ok(Space { total: 1 << 30, used: 1 << 20, persistent: true })
    }

    fn sync(&mut self) -> Result<(), Failure> {
        self.called("sync")
    }

    fn whole(&mut self, path: &str) -> Result<Vec<u8>, Failure> {
        self.called("whole")?;
        if self.no_wholes {
            return Err(Failure::Map);
        }
        Ok(self.objects[&self.find(path)?].data.clone())
    }

    fn utc_offset(&self) -> i64 {
        self.utc_offset
    }
}

/// What a reply shows of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shown {
    node: u64,
    ino: u64,
    size: u64,
    /// Seconds.
    mtime: u64,
    ctime: u64,
    mode: u32,
    nlink: u32,
    uid: u32,
    gid: u32,
}

impl Shown {
    /// From a `fuse_attr`, for node `node`.
    fn of(node: u64, attr: &[u8]) -> Shown {
        let mut r = Reader::new(attr);
        let (ino, size) = (r.u64().unwrap(), r.u64().unwrap());
        // `blocks` and `atime`.
        r.take(16).unwrap();
        let (mtime, ctime) = (r.u64().unwrap(), r.u64().unwrap());
        // The three times' nanoseconds.
        r.take(12).unwrap();
        let (mode, nlink, uid, gid) = (r.u32().unwrap(), r.u32().unwrap(), r.u32().unwrap(), r.u32().unwrap());
        Shown { node, ino, size, mtime, ctime, mode, nlink, uid, gid }
    }

    /// From a `fuse_entry_out`.
    fn of_entry(entry: &[u8]) -> Shown {
        Shown::of(long(entry, 0), &entry[40..EntryOut::SIZE])
    }
}

/// The field of 64 bits at `at` in `bytes`.
fn long(bytes: &[u8], at: usize) -> u64 {
    u64::from_ne_bytes(bytes[at..at + 8].try_into().unwrap())
}

/// The field of 32 bits at `at` in `bytes`.
fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_ne_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// An entry of a listing.
#[derive(Debug)]
struct Listed {
    name: String,
    ino: u64,
    off: u64,
    kind: u32,
    /// With READDIRPLUS: the node.
    node: Option<u64>,
}

fn listing(bytes: &[u8], plus: bool) -> Vec<Listed> {
    let mut r = Reader::new(bytes);
    let mut entries = Vec::new();
    while r.remaining() > 0 {
        let node = plus.then(|| long(r.take(EntryOut::SIZE).unwrap(), 0));
        let (ino, off, len, kind) = (r.u64().unwrap(), r.u64().unwrap(), r.u32().unwrap() as usize, r.u32().unwrap());
        let name = String::from_utf8(r.take(len).unwrap().to_vec()).unwrap();
        r.take(wire::dirent_size(len) - 24 - len).unwrap();
        entries.push(Listed { name, ino, off, kind, node });
    }
    entries
}

/// The flags a kernel of today offers in INIT, and more.
const EVERYTHING: u64 = u64::MAX;

fn init_body(major: u32, minor: u32, flags: u64) -> Vec<u8> {
    let mut fields = vec![major, minor, 128 * 1024, flags as u32, (flags >> 32) as u32];
    fields.resize(16, 0);
    words(&fields)
}

/// A mount over a VFS in memory, and the kernel's side of it.
struct Kernel {
    server: Server<Fake>,
    unique: u64,
    now: u64,
    /// The nodes the mount said to ask about again.
    notified: Vec<u64>,
}

impl Kernel {
    /// A mount that has not agreed the protocol yet.
    fn unagreed(fake: Fake, options: Options) -> Kernel {
        Kernel { server: Server::new(fake, options, 0).unwrap(), unique: 1, now: 0, notified: Vec::new() }
    }

    fn mounted(fake: Fake, options: Options) -> Kernel {
        let mut kernel = Kernel::unagreed(fake, options);
        kernel.call(opcode::INIT, 0, &init_body(7, 45, EVERYTHING)).unwrap();
        kernel
    }

    /// Ada's home: a file, and a directory with a file in it.
    fn home_with(options: impl FnOnce(Options) -> Options) -> Kernel {
        let mut fake = Fake::new();
        fake.put("/home", None);
        fake.put("/home/ada", None);
        fake.put("/home/ada/notes.txt", Some(b"some notes\n"));
        fake.put("/home/ada/Documents", None);
        fake.put("/home/ada/Documents/letter.txt", Some(b"Dear Charles,\n"));
        Kernel::mounted(fake, options(Options::home("/home/ada", 1000, 100)))
    }

    fn home() -> Kernel {
        Kernel::home_with(|options| options)
    }

    /// A store: a directory of libraries.
    fn store_with(files: &[(&str, &[u8])], options: impl FnOnce(Options) -> Options) -> Kernel {
        let mut fake = Fake::new();
        fake.put("/system", None);
        fake.put("/system/lib", None);
        for (name, data) in files {
            fake.put(&format!("/system/lib/{name}"), Some(data));
        }
        fake.read_only = true;
        Kernel::mounted(fake, options(Options::store("/system")))
    }

    fn fake(&mut self) -> &mut Fake {
        &mut self.server.vfs
    }

    /// Sends a request; `None` if it is given no reply.
    fn send(&mut self, opcode: u32, node: u64, body: &[u8]) -> Option<Result<Vec<u8>, Errno>> {
        self.unique += 1;
        let bytes = request(opcode, self.unique, node, body);
        let reply = self.server.handle(&bytes, self.now)?;
        assert_eq!(reply.unique, self.unique);
        self.notified.extend(reply.notify);
        if reply.error == 0 {
            return Some(Ok(reply.body.bytes().to_vec()));
        }
        assert!(reply.body.bytes().is_empty(), "an error with a body");
        Some(Err(Errno::from_raw_os_error(-reply.error)))
    }

    fn call(&mut self, opcode: u32, node: u64, body: &[u8]) -> Result<Vec<u8>, Errno> {
        self.send(opcode, node, body).expect("a reply")
    }

    fn named(&mut self, opcode: u32, parent: u64, fields: &[u32], name: &[u8]) -> Result<Vec<u8>, Errno> {
        self.call(opcode, parent, &body(&[], fields, &[name, b"\0"].concat()))
    }

    fn lookup(&mut self, parent: u64, name: &str) -> Result<Shown, Errno> {
        self.named(opcode::LOOKUP, parent, &[], name.as_bytes()).map(|entry| Shown::of_entry(&entry))
    }

    fn forget(&mut self, node: u64, count: u64) {
        assert!(self.send(opcode::FORGET, node, &count.to_ne_bytes()).is_none());
    }

    fn getattr(&mut self, node: u64) -> Result<Shown, Errno> {
        self.call(opcode::GETATTR, node, &[0; 16]).map(|reply| Shown::of(node, &reply[16..]))
    }

    fn setattr(&mut self, node: u64, set: SetattrIn) -> Result<Shown, Errno> {
        let mut w = Writer::default();
        w.u32(set.valid);
        w.zeros(4 + 8);
        w.u64(set.size);
        w.zeros(8 + 8);
        w.u64(set.mtime.0);
        w.zeros(8 + 4);
        w.u32(set.mtime.1);
        w.u32(0);
        w.u32(set.mode);
        w.u32(0);
        w.u32(set.uid);
        w.u32(set.gid);
        w.u32(0);
        self.call(opcode::SETATTR, node, &w.finish()).map(|reply| Shown::of(node, &reply[16..]))
    }

    /// Opens node `node` with `open(2)`'s `flags`: the handle.
    fn open(&mut self, node: u64, flags: u32) -> Result<u64, Errno> {
        self.call(opcode::OPEN, node, &words(&[flags, 0])).map(|reply| long(&reply, 0))
    }

    fn create(&mut self, parent: u64, name: &[u8], flags: u32) -> Result<(Shown, u64), Errno> {
        self.create_with(parent, name, flags, 0o644)
    }

    fn create_with(&mut self, parent: u64, name: &[u8], flags: u32, mode: u32) -> Result<(Shown, u64), Errno> {
        let reply = self.named(opcode::CREATE, parent, &[flags, wire::kind::REGULAR | mode, 0o022, 0], name)?;
        assert_eq!(reply.len(), EntryOut::SIZE + wire::OPEN_OUT);
        Ok((Shown::of_entry(&reply), long(&reply, EntryOut::SIZE)))
    }

    fn read(&mut self, fh: u64, offset: u64, size: u32) -> Result<Vec<u8>, Errno> {
        self.call(opcode::READ, 0, &body(&[fh, offset], &[size, 0, 0, 0, 0, 0], b""))
    }

    fn write(&mut self, fh: u64, offset: u64, data: &[u8]) -> Result<u32, Errno> {
        let request = body(&[fh, offset], &[data.len() as u32, 0, 0, 0, 0, 0], data);
        self.call(opcode::WRITE, 0, &request).map(|reply| word(&reply, 0))
    }

    fn release(&mut self, fh: u64) {
        self.call(opcode::RELEASE, 0, &body(&[fh], &[0, 0, 0, 0], b"")).unwrap();
    }

    fn opendir(&mut self, node: u64) -> Result<u64, Errno> {
        self.call(opcode::OPENDIR, node, &words(&[0, 0])).map(|reply| long(&reply, 0))
    }

    fn readdir(&mut self, fh: u64, offset: u64, size: u32, plus: bool) -> Result<Vec<Listed>, Errno> {
        let opcode = if plus { opcode::READDIRPLUS } else { opcode::READDIR };
        self.call(opcode, 0, &body(&[fh, offset], &[size, 0, 0, 0, 0, 0], b"")).map(|reply| listing(&reply, plus))
    }

    fn mkdir(&mut self, parent: u64, name: &[u8]) -> Result<Shown, Errno> {
        self.named(opcode::MKDIR, parent, &[0o755, 0o022], name).map(|entry| Shown::of_entry(&entry))
    }

    fn symlink(&mut self, parent: u64, name: &[u8], target: &[u8]) -> Result<Shown, Errno> {
        let names = [name, b"\0", target, b"\0"].concat();
        self.call(opcode::SYMLINK, parent, &names).map(|entry| Shown::of_entry(&entry))
    }

    fn readlink(&mut self, node: u64) -> Result<String, Errno> {
        self.call(opcode::READLINK, node, b"").map(|target| String::from_utf8(target).unwrap())
    }

    fn link(&mut self, node: u64, parent: u64, name: &str) -> Result<Shown, Errno> {
        let request = body(&[node], &[], &[name.as_bytes(), b"\0"].concat());
        self.call(opcode::LINK, parent, &request).map(|entry| Shown::of_entry(&entry))
    }

    fn unlink(&mut self, parent: u64, name: &str) -> Result<(), Errno> {
        self.named(opcode::UNLINK, parent, &[], name.as_bytes()).map(|_| ())
    }

    fn rmdir(&mut self, parent: u64, name: &str) -> Result<(), Errno> {
        self.named(opcode::RMDIR, parent, &[], name.as_bytes()).map(|_| ())
    }

    fn rename(&mut self, parent: u64, name: &str, new_parent: u64, new_name: &str, flags: u32) -> Result<(), Errno> {
        let names = [name.as_bytes(), b"\0", new_name.as_bytes(), b"\0"].concat();
        self.call(opcode::RENAME2, parent, &body(&[new_parent], &[flags, 0], &names)).map(|_| ())
    }
}

/// `open(2)`'s flags, as the tests use them.
const O_RDONLY: u32 = 0;
const O_WRONLY: u32 = 1;
const O_RDWR: u32 = 2;
const O_CREAT: u32 = 0o100;

#[test]
fn the_protocol_is_agreed() {
    let home = init::ASYNC_READ
        | init::ATOMIC_O_TRUNC
        | init::BIG_WRITES
        | init::AUTO_INVAL_DATA
        | init::DO_READDIRPLUS
        | init::READDIRPLUS_AUTO
        | init::PARALLEL_DIROPS
        | init::MAX_PAGES;
    let mut kernel = Kernel::unagreed(Fake::new(), Options::home("/", 0, 0));
    // Nothing is served before, and a FORGET is passed over.
    assert_eq!(kernel.getattr(ROOT), Err(Errno::IO));
    assert!(kernel.send(opcode::FORGET, ROOT, &1u64.to_ne_bytes()).is_none());
    // A kernel of a later minor version is answered in the mount's.
    let reply = kernel.call(opcode::INIT, 0, &init_body(7, 60, EVERYTHING)).unwrap();
    assert_eq!(reply.len(), InitOut::SIZE);
    assert_eq!((word(&reply, 0), word(&reply, 4)), (7, 45));
    // `max_readahead` is the kernel's; `flags` what the mount takes.
    assert_eq!((word(&reply, 8), word(&reply, 12) as u64), (128 * 1024, home));
    // `max_write`, `time_gran`, `max_pages`, and nothing of `flags2`.
    assert_eq!((word(&reply, 20), word(&reply, 24), word(&reply, 28) & 0xffff, word(&reply, 32)), (1 << 20, 1, 256, 0));
    assert!(kernel.getattr(ROOT).is_ok());

    // An older one in its own, with no more than it offers.
    let mut kernel = Kernel::unagreed(Fake::new(), Options::home("/", 0, 0));
    let reply = kernel.call(opcode::INIT, 0, &init_body(7, 31, init::ASYNC_READ | init::MAX_PAGES)).unwrap();
    assert_eq!((word(&reply, 4), word(&reply, 12) as u64), (31, init::ASYNC_READ | init::MAX_PAGES));
    assert_eq!(kernel.server.refused(), None);

    // A store looks for no changes.
    let mut fake = Fake::new();
    fake.read_only = true;
    let mut kernel = Kernel::unagreed(fake, Options::store("/"));
    let reply = kernel.call(opcode::INIT, 0, &init_body(7, 45, EVERYTHING)).unwrap();
    assert_eq!(word(&reply, 12) as u64, home & !init::AUTO_INVAL_DATA);

    // One too old is refused.
    let mut kernel = Kernel::unagreed(Fake::new(), Options::home("/", 0, 0));
    assert_eq!(kernel.call(opcode::INIT, 0, &init_body(7, 27, EVERYTHING)), Err(Errno::PROTO));
    assert_eq!(kernel.server.refused(), Some((7, 27)));
    assert_eq!(kernel.getattr(ROOT), Err(Errno::IO));

    // One of a later major version is told the mount's, to ask again.
    let mut kernel = Kernel::unagreed(Fake::new(), Options::home("/", 0, 0));
    let reply = kernel.call(opcode::INIT, 0, &init_body(8, 0, EVERYTHING)).unwrap();
    assert_eq!((word(&reply, 0), kernel.server.refused()), (7, None));
    assert_eq!(kernel.getattr(ROOT), Err(Errno::IO));
    assert!(kernel.call(opcode::INIT, 0, &init_body(7, 45, EVERYTHING)).is_ok());
    assert!(kernel.getattr(ROOT).is_ok());
}

#[test]
fn a_mount_needs_a_directory_for_its_root() {
    let mut fake = Fake::new();
    fake.put("/file", Some(b""));
    assert!(matches!(Server::new(fake, Options::home("/file", 0, 0), 0), Err(Failure::Fs(FsError::NotDir))));
    assert!(matches!(Server::new(Fake::new(), Options::home("/none", 0, 0), 0), Err(Failure::Fs(FsError::NotFound))));
}

#[test]
fn names_are_looked_up_and_forgotten() {
    let mut kernel = Kernel::home();
    let root = kernel.getattr(ROOT).unwrap();
    assert_eq!((root.mode, root.uid, root.gid, root.nlink), (0o040755, 1000, 100, 1));
    let notes = kernel.lookup(ROOT, "notes.txt").unwrap();
    assert_eq!((notes.mode, notes.size, notes.uid, notes.nlink), (0o100644, 11, 1000, 1));
    assert_eq!(notes.ino, kernel.fake().names["/home/ada/notes.txt"]);
    assert_ne!(notes.node, ROOT);
    // The same file is the same node, and what is below a directory is
    // found through its node.
    assert_eq!(kernel.lookup(ROOT, "notes.txt").unwrap().node, notes.node);
    let documents = kernel.lookup(ROOT, "Documents").unwrap();
    assert_eq!((documents.mode, documents.size), (0o040755, 1));
    let letter = kernel.lookup(documents.node, "letter.txt").unwrap();
    assert_eq!(kernel.getattr(letter.node).unwrap(), letter);
    // Two lookups were counted: the node goes with the second.
    kernel.forget(notes.node, 1);
    assert!(kernel.getattr(notes.node).is_ok());
    kernel.forget(notes.node, 1);
    assert_eq!(kernel.getattr(notes.node), Err(Errno::STALE));
    // Several at once.
    let forgotten = body(&[], &[2, 0], &body(&[letter.node, 1, documents.node, 1], &[], b""));
    assert!(kernel.send(opcode::BATCH_FORGET, 0, &forgotten).is_none());
    assert_eq!(kernel.server.nodes.len(), 1);
}

#[test]
fn times_are_shown_in_utc() {
    let mut kernel = Kernel::home();
    let notes = kernel.lookup(ROOT, "notes.txt").unwrap();
    let modified = kernel.fake().objects[&notes.ino].modified;
    assert_eq!(notes.mtime, modified / SECOND);
    // The zone changes: within a minute the mount goes by it.
    kernel.fake().utc_offset = 2 * HOUR;
    kernel.now = 61 * SECOND;
    assert_eq!(kernel.getattr(notes.node).unwrap().mtime, modified / SECOND - 7200);
}

#[test]
fn a_name_that_is_not_there() {
    let mut kernel = Kernel::home();
    assert_eq!(kernel.lookup(ROOT, "nothing"), Err(Errno::NOENT));
    assert_eq!(kernel.lookup(999, "nothing"), Err(Errno::STALE));
    // A store has the kernel remember it: an entry without a node.
    let mut kernel = Kernel::store_with(&[], |options| options);
    let absent = kernel.named(opcode::LOOKUP, ROOT, &[], b"nothing").unwrap();
    assert_eq!((long(&absent, 0), long(&absent, 16)), (0, 3600));
    assert_eq!(kernel.server.nodes.len(), 1);
}

#[test]
fn a_file_is_created_written_and_read_back() {
    let mut kernel = Kernel::home();
    let (file, fh) = kernel.create(ROOT, b"data.bin", O_CREAT | O_WRONLY).unwrap();
    assert_eq!((file.size, file.mode), (0, 0o100644));
    // More than a call of the VFS carries, in one request.
    let data: Vec<u8> = (0..150_000u32).map(|i| (i % 253) as u8).collect();
    assert_eq!(kernel.write(fh, 0, &data), Ok(150_000));
    assert_eq!(kernel.fake().count("write"), 4);
    assert_eq!(kernel.fake().data("/home/ada/data.bin"), data);
    assert_eq!(kernel.getattr(file.node).unwrap().size, 150_000);
    // Read back in one request, through another handle on the file:
    // the mount has one descriptor of the VFS's for both.
    let reader = kernel.open(file.node, O_RDONLY).unwrap();
    assert_eq!(kernel.read(reader, 0, 1 << 20).unwrap(), data);
    assert_eq!(kernel.read(reader, 100_000, 4096).unwrap(), data[100_000..104_096]);
    assert_eq!(kernel.read(reader, 149_999, 4096).unwrap(), data[149_999..]);
    assert_eq!(kernel.read(reader, 150_000, 4096).unwrap(), b"");
    assert_eq!(kernel.fake().fds.len(), 1);
    // A write in the middle, and one past the end.
    assert_eq!(kernel.write(fh, 10, b"changed"), Ok(7));
    assert_eq!(kernel.write(fh, 150_010, b"end"), Ok(3));
    assert_eq!(kernel.read(reader, 8, 12).unwrap(), [&data[8..10], b"changed", &data[17..20]].concat());
    assert_eq!(kernel.getattr(file.node).unwrap().size, 150_013);
    // The descriptor goes with the last handle.
    kernel.release(fh);
    assert_eq!(kernel.fake().fds.len(), 1);
    kernel.release(reader);
    assert_eq!(kernel.fake().fds.len(), 0);
    assert_eq!(kernel.read(reader, 0, 16), Err(Errno::BADF));

    // CREATE of a file that is there opens it; exclusively, it fails.
    const O_TRUNC: u32 = 0o1000;
    assert_eq!(kernel.create(ROOT, b"data.bin", O_CREAT | O_EXCL | O_RDWR).map(|_| ()), Err(Errno::EXIST));
    let (again, fh) = kernel.create(ROOT, b"data.bin", O_CREAT | O_RDWR).unwrap();
    assert_eq!((again.node, again.size), (file.node, 150_013));
    kernel.release(fh);
    // `O_TRUNC` comes with OPEN.
    let fh = kernel.open(file.node, O_WRONLY | O_TRUNC).unwrap();
    assert_eq!(kernel.fake().data("/home/ada/data.bin"), b"");
    assert_eq!(kernel.getattr(file.node).unwrap().size, 0);
    kernel.release(fh);
    assert_eq!(kernel.fake().fds.len(), 0);
}

#[test]
fn a_removed_file_goes_on_while_it_is_open() {
    let mut kernel = Kernel::home();
    let notes = kernel.lookup(ROOT, "notes.txt").unwrap();
    let fh = kernel.open(notes.node, O_RDWR).unwrap();
    assert_eq!(kernel.unlink(ROOT, "notes.txt"), Ok(()));
    assert_eq!(kernel.lookup(ROOT, "notes.txt"), Err(Errno::NOENT));
    // What has it open reads and writes it, and sees it has no name.
    assert_eq!(kernel.read(fh, 0, 100).unwrap(), b"some notes\n");
    assert_eq!(kernel.write(fh, 11, b"more\n"), Ok(5));
    let shown = kernel.getattr(notes.node).unwrap();
    assert_eq!((shown.nlink, shown.size, shown.ino), (0, 16, notes.ino));
    // A file made under the name is another.
    let (new, new_fh) = kernel.create(ROOT, b"notes.txt", O_CREAT | O_WRONLY).unwrap();
    assert_ne!(new.node, notes.node);
    assert_eq!(kernel.read(fh, 0, 100).unwrap(), b"some notes\nmore\n");
    kernel.release(new_fh);
    kernel.release(fh);
    assert_eq!(kernel.fake().fds.len(), 0);
    // Closed, it is gone.
    assert_eq!(kernel.getattr(notes.node), Err(Errno::STALE));
    assert_eq!(kernel.open(notes.node, O_RDONLY), Err(Errno::STALE));

    // A directory removed while open lists nothing more.
    let documents = kernel.lookup(ROOT, "Documents").unwrap();
    let dir = kernel.opendir(documents.node).unwrap();
    assert_eq!(kernel.rmdir(ROOT, "Documents"), Err(Errno::NOTEMPTY));
    assert_eq!(kernel.unlink(documents.node, "letter.txt"), Ok(()));
    assert_eq!(kernel.rmdir(ROOT, "Documents"), Ok(()));
    assert!(kernel.readdir(dir, 0, 4096, false).unwrap().is_empty());
    assert_eq!(kernel.lookup(documents.node, "letter.txt"), Err(Errno::STALE));
}

#[test]
fn a_directory_that_moves_takes_its_files_along() {
    const RENAME_NOREPLACE: u32 = 1;
    const RENAME_EXCHANGE: u32 = 2;
    let mut kernel = Kernel::home();
    let documents = kernel.lookup(ROOT, "Documents").unwrap();
    let letter = kernel.lookup(documents.node, "letter.txt").unwrap();
    let archive = kernel.mkdir(ROOT, b"Archive").unwrap();
    assert_eq!(archive.mode, 0o040755);
    assert_eq!(kernel.rename(ROOT, "Documents", archive.node, "2026", 0), Ok(()));
    assert_eq!(kernel.fake().data("/home/ada/Archive/2026/letter.txt"), b"Dear Charles,\n");
    // The nodes are what they were, at their new paths.
    assert_eq!(kernel.getattr(letter.node).unwrap().ino, letter.ino);
    let fh = kernel.open(letter.node, O_RDONLY).unwrap();
    assert_eq!(kernel.read(fh, 0, 100).unwrap(), b"Dear Charles,\n");
    assert_eq!(kernel.lookup(archive.node, "2026").unwrap().node, documents.node);
    assert_eq!(kernel.lookup(ROOT, "Documents"), Err(Errno::NOENT));

    // A file moved over another, which stays what it was while open.
    let notes = kernel.lookup(ROOT, "notes.txt").unwrap();
    assert_eq!(kernel.rename(ROOT, "notes.txt", documents.node, "letter.txt", RENAME_NOREPLACE), Err(Errno::EXIST));
    assert_eq!(kernel.rename(ROOT, "notes.txt", documents.node, "letter.txt", 0), Ok(()));
    assert_eq!(kernel.lookup(documents.node, "letter.txt").unwrap().node, notes.node);
    assert_eq!(kernel.read(fh, 0, 100).unwrap(), b"Dear Charles,\n");
    assert_eq!(kernel.getattr(letter.node).unwrap().nlink, 0);
    kernel.release(fh);
    assert_eq!(kernel.fake().fds.len(), 0);

    // What the VFS has no call for, and what it refuses.
    assert_eq!(kernel.rename(archive.node, "2026", ROOT, "Documents", RENAME_EXCHANGE), Err(Errno::INVAL));
    assert_eq!(kernel.rename(ROOT, "Archive", documents.node, "inside", 0), Err(Errno::INVAL));
    assert_eq!(kernel.rename(ROOT, "nothing", ROOT, "something", 0), Err(Errno::NOENT));
    assert_eq!(kernel.rename(archive.node, "2026", ROOT, "Documents", RENAME_NOREPLACE), Ok(()));
    assert_eq!(kernel.fake().data("/home/ada/Documents/letter.txt"), b"some notes\n");
}

#[test]
fn a_directory_is_listed_a_buffer_at_a_time() {
    let mut fake = Fake::new();
    fake.put("/big", None);
    for i in 0..250 {
        fake.put(&format!("/big/file-{i:03}"), Some(b"#!/bin/sh\n"));
    }
    fake.put("/big/sub", None);
    fake.per_page = 60;
    let mut kernel = Kernel::mounted(fake, Options::home("/", 1000, 100));
    let big = kernel.lookup(ROOT, "big").unwrap();
    let fh = kernel.opendir(big.node).unwrap();
    // A page of the kernel's at a time, from where the last ended.
    let mut names = Vec::new();
    let mut offset = 0;
    loop {
        let entries = kernel.readdir(fh, offset, 4096, false).unwrap();
        let Some(last) = entries.last() else { break };
        offset = last.off;
        names.extend(entries.into_iter().map(|e| (e.name, e.kind, e.ino)));
    }
    assert_eq!(names.len(), 253);
    assert_eq!((names[0].0.as_str(), names[0].1, names[0].2), (".", 4, big.ino));
    assert_eq!((names[1].0.as_str(), names[1].1), ("..", 4));
    assert_eq!((names[2].0.as_str(), names[2].1), ("file-000", 8));
    assert_eq!((names[251].0.as_str(), names[251].1), ("file-249", 8));
    assert_eq!((names[252].0.as_str(), names[252].1), ("sub", 4));
    // Five pages of the VFS's, each fetched once.
    assert_eq!(kernel.fake().count("read_dir_page"), 5);
    // Back to an entry read before (`seekdir`), and to the start.
    let again = kernel.readdir(fh, 100, 4096, false).unwrap();
    assert_eq!((again[0].name.as_str(), again[0].off), ("file-098", 101));
    let again = kernel.readdir(fh, 0, 100, false).unwrap();
    assert_eq!(again.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), [".", "..", "file-000"]);
    // Past the end there is nothing; a buffer no entry fits is refused.
    assert!(kernel.readdir(fh, 253, 4096, false).unwrap().is_empty());
    assert!(kernel.readdir(fh, u64::MAX, 4096, false).unwrap().is_empty());
    assert_eq!(kernel.readdir(fh, 0, 16, false).map(|_| ()), Err(Errno::INVAL));

    // With attributes: each entry is a node, with a lookup counted.
    let before = kernel.fake().count("stat_link");
    let entries = kernel.readdir(fh, 0, 4096, true).unwrap();
    assert_eq!(entries.len(), 4096 / wire::direntplus_size(8));
    assert_eq!((entries[0].node, entries[1].node), (Some(0), Some(0)));
    let first = entries[2].node.unwrap();
    assert_eq!(kernel.fake().count("stat_link"), before);
    assert_eq!(kernel.server.nodes.len(), 2 + entries.len() - 2);
    let shown = kernel.getattr(first).unwrap();
    assert_eq!((shown.ino, shown.mode, shown.size), (entries[2].ino, 0o100755, 10));
    assert_eq!(kernel.lookup(big.node, "file-000").unwrap().node, first);
    kernel.forget(first, 2);
    for entry in &entries[3..] {
        kernel.forget(entry.node.unwrap(), 1);
    }
    assert_eq!(kernel.server.nodes.len(), 2);
    kernel.call(opcode::RELEASEDIR, 0, &body(&[fh], &[0, 0, 0, 0], b"")).unwrap();
    assert_eq!(kernel.readdir(fh, 0, 4096, false).map(|_| ()), Err(Errno::BADF));
}

/// A library of `len` bytes.
fn library(len: usize) -> Vec<u8> {
    let mut data: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
    data[..4].copy_from_slice(b"\x7fELF");
    data
}

#[test]
fn a_store_is_read_whole() {
    let data = library(300_000);
    let mut kernel = Kernel::store_with(&[("libcuda.so", &data)], |options| options);
    let lib = kernel.lookup(ROOT, "lib").unwrap();
    let file = kernel.lookup(lib.node, "libcuda.so").unwrap();
    assert_eq!((file.mode, file.uid, lib.mode), (0o100555, 0, 0o040555));
    let fh = kernel.open(file.node, O_RDONLY).unwrap();
    assert_eq!(kernel.read(fh, 0, 131_072).unwrap(), data[..131_072]);
    assert_eq!(kernel.read(fh, 131_072, 1 << 20).unwrap(), data[131_072..]);
    assert_eq!(kernel.read(fh, 300_000, 4096).unwrap(), b"");
    assert_eq!(kernel.read(fh, u64::MAX, 4096).unwrap(), b"");
    // One call of the VFS in all, and no descriptor.
    let calls = |kernel: &mut Kernel| ["whole", "open", "read"].map(|call| kernel.fake().count(call));
    assert_eq!(calls(&mut kernel), [1, 0, 0]);
    // Not read for a while, the file is let go, and had again when it
    // is read.
    assert_eq!(kernel.server.next_expiry(), Some(2 * SECOND));
    kernel.now = SECOND;
    kernel.server.expire(kernel.now);
    assert_eq!(kernel.read(fh, 4096, 4096).unwrap(), data[4096..8192]);
    assert_eq!(kernel.server.next_expiry(), Some(3 * SECOND));
    kernel.now = 10 * SECOND;
    kernel.server.expire(kernel.now);
    assert_eq!(kernel.server.next_expiry(), None);
    assert_eq!(kernel.read(fh, 4096, 4096).unwrap(), data[4096..8192]);
    assert_eq!(calls(&mut kernel), [2, 0, 0]);
    // Closed, it is let go at once.
    kernel.release(fh);
    assert_eq!(kernel.server.next_expiry(), None);

    // The listing may be kept by the kernel.
    let reply = kernel.call(opcode::OPENDIR, lib.node, &words(&[0, 0])).unwrap();
    assert_eq!(word(&reply, 8), wire::opened::CACHE_DIR | wire::opened::KEEP_CACHE);
}

#[test]
fn whole_files_are_held_within_a_budget() {
    let (a, b, large) = (library(60_000), library(50_000), library(200_000));
    let files: [(&str, &[u8]); 3] = [("a.so", &a), ("b.so", &b), ("large.so", &large)];
    let mut kernel = Kernel::store_with(&files, |options| Options { map_budget: 100_000, ..options });
    let lib = kernel.lookup(ROOT, "lib").unwrap().node;
    let open = |kernel: &mut Kernel, name: &str| {
        let node = kernel.lookup(lib, name).unwrap().node;
        kernel.open(node, O_RDONLY).unwrap()
    };
    let (fa, fb, fl) = (open(&mut kernel, "a.so"), open(&mut kernel, "b.so"), open(&mut kernel, "large.so"));
    assert_eq!(kernel.read(fa, 0, 100).unwrap(), a[..100]);
    // The second does not fit beside the first, which goes.
    assert_eq!(kernel.read(fb, 0, 100).unwrap(), b[..100]);
    assert_eq!(kernel.read(fa, 100, 100).unwrap(), a[100..200]);
    assert_eq!(kernel.fake().count("whole"), 3);
    // One larger than the budget is read in pieces, the others staying.
    assert_eq!(kernel.read(fl, 0, 1 << 20).unwrap(), large);
    assert_eq!(kernel.read(fa, 200, 100).unwrap(), a[200..300]);
    assert_eq!((kernel.fake().count("whole"), kernel.fake().count("open"), kernel.fake().count("read")), (3, 1, 5));
    for fh in [fa, fb, fl] {
        kernel.release(fh);
    }
    assert_eq!(kernel.fake().fds.len(), 0);

    // A file that cannot be had whole is read in pieces too, and asked
    // for whole once.
    let mut kernel = Kernel::store_with(&files, |options| options);
    kernel.fake().no_wholes = true;
    assert_eq!(kernel.lookup(ROOT, "lib").unwrap().node, lib);
    let fa = open(&mut kernel, "a.so");
    assert_eq!(kernel.read(fa, 0, 1 << 20).unwrap(), a);
    assert_eq!(kernel.read(fa, 100, 100).unwrap(), a[100..200]);
    assert_eq!((kernel.fake().count("whole"), kernel.fake().count("open")), (1, 1));
}

#[test]
fn a_store_changes_nothing() {
    let data = library(1000);
    let mut kernel = Kernel::store_with(&[("libc.so", &data)], |options| options);
    let lib = kernel.lookup(ROOT, "lib").unwrap().node;
    let file = kernel.lookup(lib, "libc.so").unwrap().node;
    assert_eq!(kernel.create(lib, b"new", O_CREAT | O_WRONLY).map(|_| ()), Err(Errno::ROFS));
    assert_eq!(kernel.mkdir(lib, b"new").map(|_| ()), Err(Errno::ROFS));
    assert_eq!(kernel.symlink(lib, b"new", b"libc.so").map(|_| ()), Err(Errno::ROFS));
    assert_eq!(kernel.link(file, lib, "new").map(|_| ()), Err(Errno::ROFS));
    let chmod = SetattrIn { valid: wire::set::MODE, mode: 0o100600, ..SetattrIn::default() };
    assert_eq!(kernel.setattr(file, chmod).map(|_| ()), Err(Errno::ROFS));
    assert_eq!(kernel.named(opcode::MKNOD, lib, &[0o100644, 0, 0, 0], b"new").map(|_| ()), Err(Errno::ROFS));
    assert_eq!(kernel.unlink(lib, "libc.so"), Err(Errno::ROFS));
    assert_eq!(kernel.rmdir(ROOT, "lib"), Err(Errno::ROFS));
    assert_eq!(kernel.rename(lib, "libc.so", lib, "libd.so", 0), Err(Errno::ROFS));
    assert_eq!(kernel.open(file, O_RDWR), Err(Errno::ROFS));
    let truncate = SetattrIn { valid: wire::set::SIZE, size: 0, ..SetattrIn::default() };
    assert_eq!(kernel.setattr(file, truncate).map(|_| ()), Err(Errno::ROFS));
    let fh = kernel.open(file, O_RDONLY).unwrap();
    assert_eq!(kernel.write(fh, 0, b"x"), Err(Errno::ROFS));
    // Nothing reached the VFS, and nothing was synced.
    assert_eq!(kernel.call(opcode::FSYNC, file, &[0; 16]), Ok(vec![]));
    let changes = ["open", "mkdir", "remove", "rename", "truncate", "write", "set_modified", "sync"];
    assert_eq!(changes.map(|call| kernel.fake().count(call)), [0; 8]);
    assert_eq!(["symlink", "link", "set_attributes"].map(|call| kernel.fake().count(call)), [0; 3]);
    assert_eq!(kernel.call(opcode::ACCESS, file, &words(&[wire::access::WRITE, 0])), Err(Errno::ROFS));
    assert_eq!(kernel.call(opcode::ACCESS, file, &words(&[wire::access::EXECUTE | 4, 0])), Ok(vec![]));
}

#[test]
fn what_is_malformed_is_answered_with_an_error() {
    let mut kernel = Kernel::home();
    // Too short for a header: nothing to answer.
    assert!(kernel.server.handle(&[0; 39], 0).is_none());
    assert!(kernel.server.handle(&[], 0).is_none());
    // A length that is not the request's.
    let mut bytes = request(opcode::GETATTR, 9, ROOT, &[0; 16]);
    bytes.push(0);
    let reply = kernel.server.handle(&bytes, 0).unwrap();
    assert_eq!((reply.unique, reply.error, reply.body.bytes().len()), (9, -5, 0));
    // Bodies cut short, a name without its end, and more than a
    // request carries.
    assert_eq!(kernel.call(opcode::GETATTR, ROOT, &[0; 8]), Err(Errno::INVAL));
    assert_eq!(kernel.call(opcode::LOOKUP, ROOT, b"notes.txt"), Err(Errno::INVAL));
    assert_eq!(kernel.call(opcode::RENAME, ROOT, &body(&[ROOT], &[], b"a\0b")), Err(Errno::INVAL));
    assert_eq!(kernel.read(1, 0, wire::MAX_TRANSFER + 1), Err(Errno::INVAL));
    let lying = body(&[1, 0], &[100, 0, 0, 0, 0, 0], b"short");
    assert_eq!(kernel.call(opcode::WRITE, 0, &lying), Err(Errno::INVAL));
    // A FORGET takes no reply, whatever is wrong with it.
    assert!(kernel.send(opcode::FORGET, ROOT, &[0; 4]).is_none());
    assert!(kernel.send(opcode::BATCH_FORGET, 0, &words(&[1000, 0])).is_none());
    // Handles and nodes the mount never gave.
    assert_eq!(kernel.read(77, 0, 4096), Err(Errno::BADF));
    assert_eq!(kernel.write(77, 0, b"x"), Err(Errno::BADF));
    assert_eq!(kernel.readdir(77, 0, 4096, true).map(|_| ()), Err(Errno::BADF));
    kernel.release(77);
    assert_eq!(kernel.getattr(999), Err(Errno::STALE));
    assert_eq!(kernel.open(999, O_RDONLY), Err(Errno::STALE));
    assert_eq!(kernel.opendir(999), Err(Errno::STALE));
    assert_eq!(kernel.mkdir(999, b"new").map(|_| ()), Err(Errno::STALE));
    kernel.forget(999, 1);
    // A handle of the other kind.
    let notes = kernel.lookup(ROOT, "notes.txt").unwrap().node;
    let (file, dir) = (kernel.open(notes, O_RDONLY).unwrap(), kernel.opendir(ROOT).unwrap());
    assert_eq!(kernel.read(dir, 0, 4096), Err(Errno::ISDIR));
    assert_eq!(kernel.write(dir, 0, b"x"), Err(Errno::ISDIR));
    assert_eq!(kernel.readdir(file, 0, 4096, false).map(|_| ()), Err(Errno::NOTDIR));
    assert_eq!(kernel.open(ROOT, O_RDONLY), Err(Errno::ISDIR));
    assert_eq!(kernel.opendir(notes), Err(Errno::NOTDIR));
}

#[test]
fn names_the_vfs_cannot_have_are_refused() {
    let mut kernel = Kernel::home();
    for name in [&b""[..], b".", b"..", b"a/b"] {
        assert_eq!(kernel.create(ROOT, name, O_CREAT | O_WRONLY).map(|_| ()), Err(Errno::INVAL));
        assert_eq!(kernel.mkdir(ROOT, name).map(|_| ()), Err(Errno::INVAL));
        assert_eq!(kernel.named(opcode::LOOKUP, ROOT, &[], name).map(|_| ()), Err(Errno::NOENT));
    }
    // Not UTF-8: no file is called so, and none can be made.
    assert_eq!(kernel.create(ROOT, b"caf\xe9", O_CREAT | O_WRONLY).map(|_| ()), Err(Errno::ILSEQ));
    assert_eq!(kernel.named(opcode::LOOKUP, ROOT, &[], b"caf\xe9").map(|_| ()), Err(Errno::NOENT));
    assert_eq!(kernel.unlink(ROOT, "a/b"), Err(Errno::INVAL));
    assert_eq!(kernel.rename(ROOT, "notes.txt", ROOT, "..", 0), Err(Errno::INVAL));
    // The longest name, and one longer.
    let longest = [b'n'; 255];
    let (_, fh) = kernel.create(ROOT, &longest, O_CREAT | O_WRONLY).unwrap();
    kernel.release(fh);
    let longer = [b'n'; 256];
    assert_eq!(kernel.create(ROOT, &longer, O_CREAT | O_WRONLY).map(|_| ()), Err(Errno::NAMETOOLONG));
    assert_eq!(kernel.named(opcode::LOOKUP, ROOT, &[], &longer).map(|_| ()), Err(Errno::NAMETOOLONG));
    // A path longer than the VFS takes.
    let directory = [b'd'; 255];
    let mut parent = ROOT;
    let mut deepest = Ok(());
    for _ in 0..20 {
        match kernel.mkdir(parent, &directory) {
            Ok(made) => parent = made.node,
            Err(errno) => {
                deepest = Err(errno);
                break;
            }
        }
    }
    assert_eq!(deepest, Err(Errno::NAMETOOLONG));
    assert_eq!(kernel.fake().count("mkdir"), 15);
}

#[test]
fn attributes_are_set_as_far_as_the_vfs_keeps_them() {
    // Local time is two hours ahead of UTC.
    let mut kernel = Kernel::home();
    kernel.fake().utc_offset = 2 * HOUR;
    kernel.now = 61 * SECOND;
    let notes = kernel.lookup(ROOT, "notes.txt").unwrap();
    // The size, of a file that nothing has open: no descriptor stays.
    let set = SetattrIn { valid: wire::set::SIZE, size: 4, ..SetattrIn::default() };
    assert_eq!(kernel.setattr(notes.node, set).unwrap().size, 4);
    assert_eq!(kernel.fake().data("/home/ada/notes.txt"), b"some");
    assert_eq!(kernel.fake().fds.len(), 0);
    // And of one that is open, by the descriptor held.
    let fh = kernel.open(notes.node, O_RDONLY).unwrap();
    let set = SetattrIn { valid: wire::set::SIZE, size: 8, ..SetattrIn::default() };
    assert_eq!(kernel.setattr(notes.node, set).unwrap().size, 8);
    assert_eq!(kernel.read(fh, 0, 100).unwrap(), b"some\0\0\0\0");
    kernel.release(fh);
    assert_eq!(kernel.fake().fds.len(), 0);
    // The time of change: UTC from the kernel, local time to the VFS.
    let set = SetattrIn { valid: wire::set::MTIME, mtime: (1_700_000_000, 5), ..SetattrIn::default() };
    assert_eq!(kernel.setattr(notes.node, set).unwrap().mtime, 1_700_000_000);
    assert_eq!(kernel.fake().objects[&notes.ino].modified, 1_700_000_000 * SECOND + 5 + 2 * HOUR as u64);
    let set = SetattrIn { valid: wire::set::MTIME | wire::set::MTIME_NOW, ..SetattrIn::default() };
    kernel.setattr(notes.node, set).unwrap();
    let clock = kernel.fake().clock;
    assert_eq!(kernel.fake().objects[&notes.ino].modified, clock);
    // The time of access is not kept: setting it changes nothing.
    let before = kernel.fake().count("set_modified");
    assert!(kernel.setattr(notes.node, SetattrIn { valid: 1 << 4, ..SetattrIn::default() }).is_ok());
    assert_eq!(kernel.fake().count("set_modified"), before);

    // A directory has no size to set.
    let set = SetattrIn { valid: wire::set::SIZE, size: 0, ..SetattrIn::default() };
    assert_eq!(kernel.setattr(ROOT, set), Err(Errno::ISDIR));
}

const O_EXCL: u32 = 0o200;

fn chmod(mode: u32) -> SetattrIn {
    SetattrIn { valid: wire::set::MODE, mode, ..SetattrIn::default() }
}

fn chown(uid: Option<u32>, gid: Option<u32>) -> SetattrIn {
    let valid = uid.map_or(0, |_| wire::set::UID) | gid.map_or(0, |_| wire::set::GID);
    SetattrIn { valid, uid: uid.unwrap_or(0), gid: gid.unwrap_or(0), ..SetattrIn::default() }
}

#[test]
fn modes_and_owners_are_kept() {
    let mut kernel = Kernel::home_with(|options| Options { uid: 1003, gid: 100, ..options });
    let notes = kernel.lookup(ROOT, "notes.txt").unwrap();
    // The VFS's one user's files are the mount's user's.
    assert_eq!((notes.mode, notes.uid, notes.gid), (0o100644, 1003, 100));
    let shown = kernel.setattr(notes.node, chmod(0o100600)).unwrap();
    assert_eq!((shown.mode, shown.uid, shown.mtime), (0o100600, 1003, notes.mtime));
    assert!(shown.ctime > notes.ctime);
    assert_eq!(kernel.fake().object("/home/ada/notes.txt").mode, Some(0o600));
    // Given to root and back, each half alone.
    let shown = kernel.setattr(notes.node, chown(Some(0), None)).unwrap();
    assert_eq!((shown.uid, shown.gid, shown.mode), (0, 100, 0o100600));
    let owners = |kernel: &mut Kernel| {
        let object = kernel.fake().object("/home/ada/notes.txt");
        (object.owner, object.group)
    };
    assert_eq!(owners(&mut kernel), (0, attr::USER));
    assert_eq!(kernel.setattr(notes.node, chown(None, Some(5))).unwrap().gid, 5);
    assert_eq!(owners(&mut kernel), (0, 5));
    let shown = kernel.setattr(notes.node, chown(Some(1003), Some(100))).unwrap();
    assert_eq!((shown.uid, shown.gid), (1003, 100));
    assert_eq!(owners(&mut kernel), (attr::USER, attr::USER));

    // What is made has the mode it is made with: with the usual one, no
    // call more is made for it.
    let (file, fh) = kernel.create(ROOT, b"usual", O_CREAT | O_WRONLY).unwrap();
    assert_eq!((file.mode, kernel.fake().count("open"), kernel.fake().count("set_attributes")), (0o100644, 1, 4));
    kernel.release(fh);
    assert_eq!(kernel.mkdir(ROOT, b"directory").unwrap().mode, 0o040755);
    assert_eq!(kernel.fake().count("set_attributes"), 4);
    let (file, fh) = kernel.create_with(ROOT, b"private", O_CREAT | O_WRONLY, 0o600).unwrap();
    assert_eq!((file.mode, kernel.fake().count("open")), (0o100600, 2));
    kernel.release(fh);
    let made = kernel.named(opcode::MKDIR, ROOT, &[0o1700, 0o022], b"sticky").unwrap();
    assert_eq!(Shown::of_entry(&made).mode, 0o041700);
    let made = kernel.named(opcode::MKNOD, ROOT, &[0o100755, 0, 0o022, 0], b"node").unwrap();
    assert_eq!(Shown::of_entry(&made).mode, 0o100755);
    // One that is there is opened, and keeps its own.
    let (file, fh) = kernel.create_with(ROOT, b"private", O_CREAT | O_WRONLY, 0o777).unwrap();
    assert_eq!(file.mode, 0o100600);
    kernel.release(fh);
    let exclusive = kernel.create_with(ROOT, b"private", O_CREAT | O_EXCL | O_WRONLY, 0o777);
    assert_eq!(exclusive.map(|_| ()), Err(Errno::EXIST));
    // One that goes while it is looked for is made anew.
    kernel.fake().vanishing = true;
    let (new, fh) = kernel.create_with(ROOT, b"usual", O_CREAT | O_WRONLY, 0o600).unwrap();
    assert_eq!(new.size, 0);
    kernel.release(fh);
    kernel.fake().vanishing = false;

    // A file without a name shows what is set for as long as it is open.
    let fh = kernel.open(file.node, O_RDWR).unwrap();
    kernel.unlink(ROOT, "private").unwrap();
    let shown = kernel.setattr(file.node, chmod(0o100640)).unwrap();
    assert_eq!((shown.mode, shown.nlink), (0o100640, 0));
    assert_eq!(kernel.setattr(file.node, chown(Some(7), None)).unwrap().uid, 7);
    assert_eq!((kernel.getattr(file.node).unwrap().mode, kernel.getattr(file.node).unwrap().uid), (0o100640, 7));
    kernel.release(fh);

    // What the VFS refuses, it does before anything else is changed.
    kernel.fake().read_only = true;
    let set = SetattrIn { valid: wire::set::MODE | wire::set::SIZE, mode: 0o100755, ..SetattrIn::default() };
    assert_eq!(kernel.setattr(notes.node, set), Err(Errno::ROFS));
    assert_eq!(kernel.fake().count("truncate"), 0);
}

#[test]
fn a_private_mount_is_shut_at_its_root() {
    let mut kernel = Kernel::home_with(|options| Options { private: true, ..options });
    assert_eq!(kernel.getattr(ROOT).unwrap().mode, 0o040700);
    // Files below are shown with the bits they have, which copies and
    // archives of them keep.
    assert_eq!(kernel.lookup(ROOT, "notes.txt").unwrap().mode, 0o100644);
    assert_eq!(kernel.lookup(ROOT, "Documents").unwrap().mode, 0o040755);
    // Its own bits may say less, not more.
    kernel.fake().objects.values_mut().filter(|object| object.dir).for_each(|object| object.mode = Some(0o577));
    assert_eq!(kernel.getattr(ROOT).unwrap().mode, 0o040500);
}

#[test]
fn symbolic_links_are_the_kernels_to_follow() {
    let mut kernel = Kernel::home();
    let link = kernel.symlink(ROOT, b"link", b"Documents/letter.txt").unwrap();
    assert_eq!((link.mode, link.size, link.nlink), (0o120777, 20, 1));
    assert_eq!(kernel.readlink(link.node).unwrap(), "Documents/letter.txt");
    assert_eq!(kernel.lookup(ROOT, "link").unwrap(), link);
    assert_eq!(kernel.getattr(link.node).unwrap(), link);
    // Whatever it holds is held as it is, and need not lead anywhere:
    // nothing is asked of the VFS but the link.
    for target in ["/home/ada/notes.txt", "../../etc/passwd", "nowhere", "link//."] {
        let made = kernel.symlink(ROOT, b"another", target.as_bytes()).unwrap();
        assert_eq!(kernel.readlink(made.node).unwrap(), target);
        assert_eq!(kernel.unlink(ROOT, "another"), Ok(()));
    }
    assert_eq!(kernel.symlink(ROOT, b"link", b"other").map(|_| ()), Err(Errno::EXIST));
    assert_eq!(kernel.symlink(ROOT, b"bad", b"caf\xe9").map(|_| ()), Err(Errno::ILSEQ));
    assert_eq!(kernel.symlink(ROOT, b"..", b"other").map(|_| ()), Err(Errno::INVAL));
    // One a program of Veda's made, and listed for what it is.
    kernel.fake().put_link("/home/ada/veda", "/home/ada/Documents");
    let fh = kernel.opendir(ROOT).unwrap();
    let listed = kernel.readdir(fh, 0, 4096, true).unwrap();
    let entry = listed.iter().find(|entry| entry.name == "veda").unwrap();
    assert_eq!(entry.kind, 10);
    assert_eq!(kernel.readlink(entry.node.unwrap()).unwrap(), "/home/ada/Documents");

    // It moves and goes itself, and what it leads to stays.
    assert_eq!(kernel.rename(ROOT, "link", ROOT, "moved", 0), Ok(()));
    assert_eq!(kernel.readlink(link.node).unwrap(), "Documents/letter.txt");
    assert_eq!(kernel.unlink(ROOT, "moved"), Ok(()));
    assert_eq!(kernel.rmdir(ROOT, "veda"), Err(Errno::NOTDIR));
    assert_eq!(kernel.unlink(ROOT, "veda"), Ok(()));
    assert_eq!(kernel.fake().data("/home/ada/Documents/letter.txt"), b"Dear Charles,\n");
    assert_eq!(kernel.readlink(link.node), Err(Errno::STALE));
    // Nor is it taken for a directory when the kernel has not looked.
    kernel.fake().put_link("/home/ada/unseen", "/home/ada/Documents");
    assert_eq!(kernel.rmdir(ROOT, "unseen"), Err(Errno::NOTDIR));
    assert_eq!(kernel.unlink(ROOT, "unseen"), Ok(()));
    // Only a link can be read as one, and none is opened.
    let notes = kernel.lookup(ROOT, "notes.txt").unwrap();
    assert_eq!(kernel.readlink(notes.node), Err(Errno::INVAL));
    let link = kernel.symlink(ROOT, b"link", b"notes.txt").unwrap();
    assert_eq!(kernel.open(link.node, O_RDONLY), Err(Errno::LOOP));

    // Its owner is its own; its time is not the VFS's to set, and that
    // of what it leads to is left alone.
    assert_eq!(kernel.setattr(link.node, chown(Some(0), None)).unwrap().uid, 0);
    assert_eq!(kernel.getattr(notes.node).unwrap().uid, 1000);
    let set = SetattrIn { valid: wire::set::MTIME, mtime: (1_700_000_000, 0), ..SetattrIn::default() };
    assert_eq!(kernel.setattr(link.node, set).unwrap().mtime, link.mtime);
    assert_eq!(kernel.fake().count("set_modified"), 0);

    // The longest path one can hold, and one the kernel has no room for.
    kernel.fake().put_link("/home/ada/long", &"x".repeat(4095));
    let long = kernel.lookup(ROOT, "long").unwrap();
    assert_eq!(kernel.readlink(long.node).unwrap().len(), 4095);
    kernel.fake().put_link("/home/ada/longer", &"x".repeat(4096));
    let longer = kernel.lookup(ROOT, "longer").unwrap();
    assert_eq!(kernel.readlink(longer.node), Err(Errno::NAMETOOLONG));
}

#[test]
fn a_link_put_where_the_kernel_knows_a_file_is_not_followed() {
    let mut kernel = Kernel::home();
    let notes = kernel.lookup(ROOT, "notes.txt").unwrap();
    kernel.fake().names.remove("/home/ada/notes.txt");
    kernel.fake().put_link("/home/ada/notes.txt", "Documents/letter.txt");
    // The kernel is told to look again.
    assert_eq!(kernel.open(notes.node, O_RDWR), Err(Errno::STALE));
    let truncate = SetattrIn { valid: wire::set::SIZE, size: 0, ..SetattrIn::default() };
    assert_eq!(kernel.setattr(notes.node, truncate), Err(Errno::STALE));
    assert_eq!(kernel.create(ROOT, b"notes.txt", O_CREAT | O_WRONLY).map(|_| ()), Err(Errno::STALE));
    assert_eq!(kernel.create_with(ROOT, b"notes.txt", O_CREAT, 0o600).map(|_| ()), Err(Errno::STALE));
    assert_eq!(kernel.getattr(notes.node), Err(Errno::STALE));
    assert_eq!(kernel.lookup(ROOT, "notes.txt").unwrap().mode, 0o120777);
    assert_eq!(kernel.fake().data("/home/ada/Documents/letter.txt"), b"Dear Charles,\n");
}

#[test]
fn a_file_has_several_names() {
    let mut kernel = Kernel::home();
    let notes = kernel.lookup(ROOT, "notes.txt").unwrap();
    let documents = kernel.lookup(ROOT, "Documents").unwrap();
    let fh = kernel.open(notes.node, O_RDWR).unwrap();
    // One file, one node: what is known of it by one name is known by
    // the other.
    let other = kernel.link(notes.node, documents.node, "other.txt").unwrap();
    assert_eq!((other.node, other.ino, other.nlink), (notes.node, notes.ino, 2));
    assert_eq!(kernel.getattr(notes.node).unwrap().nlink, 2);
    assert_eq!(kernel.write(fh, 0, b"SOME"), Ok(4));
    assert_eq!(kernel.fake().data("/home/ada/Documents/other.txt"), b"SOME notes\n");
    let listing = kernel.opendir(documents.node).unwrap();
    let listed = kernel.readdir(listing, 0, 4096, true).unwrap();
    assert_eq!(listed.iter().find(|entry| entry.name == "other.txt").unwrap().node, Some(notes.node));

    // One name goes, and the file is reached by the other, whatever its
    // descriptor.
    assert_eq!(kernel.unlink(documents.node, "other.txt"), Ok(()));
    assert_eq!(kernel.getattr(notes.node).unwrap().nlink, 1);
    kernel.link(notes.node, documents.node, "again.txt").unwrap();
    assert_eq!(kernel.unlink(ROOT, "notes.txt"), Ok(()));
    let shown = kernel.getattr(notes.node).unwrap();
    assert_eq!((shown.nlink, shown.size), (1, 11));
    assert_eq!(kernel.setattr(notes.node, chmod(0o100600)).unwrap().mode, 0o100600);
    assert_eq!(kernel.fake().object("/home/ada/Documents/again.txt").mode, Some(0o600));

    // Behind the guest's back: a name goes, and the next one counts.
    kernel.link(notes.node, ROOT, "third.txt").unwrap();
    kernel.fake().names.remove("/home/ada/third.txt");
    assert_eq!(kernel.getattr(notes.node).unwrap().nlink, 1);
    // With the last, the descriptor is what is left of the file, until
    // it is found by another name.
    kernel.fake().names.remove("/home/ada/Documents/again.txt");
    assert_eq!(kernel.getattr(notes.node).unwrap().nlink, 0);
    assert_eq!(kernel.read(fh, 0, 100).unwrap(), b"SOME notes\n");
    kernel.fake().names.insert("/home/ada/found.txt".into(), notes.ino);
    let found = kernel.lookup(ROOT, "found.txt").unwrap();
    assert_eq!((found.node, found.nlink), (notes.node, 1));

    // What cannot have another name.
    assert_eq!(kernel.link(documents.node, ROOT, "directory").map(|_| ()), Err(Errno::PERM));
    assert_eq!(kernel.link(notes.node, ROOT, "Documents").map(|_| ()), Err(Errno::EXIST));
    assert_eq!(kernel.link(notes.node, ROOT, ".").map(|_| ()), Err(Errno::INVAL));
    assert_eq!(kernel.link(999, ROOT, "name").map(|_| ()), Err(Errno::STALE));
}

#[test]
fn a_mounts_root_may_be_reached_by_a_link() {
    let mut fake = Fake::new();
    fake.put("/disk", None);
    fake.put("/disk/ada", None);
    fake.put_link("/home", "/disk/ada");
    let mut kernel = Kernel::mounted(fake, Options::home("/home", 1000, 100));
    assert_eq!(kernel.getattr(ROOT).unwrap().mode, 0o040755);
    assert_eq!(kernel.call(opcode::ACCESS, ROOT, &words(&[wire::access::EXECUTE, 0])), Ok(vec![]));
    // Gone, it is that, and no more is asked.
    kernel.fake().names.remove("/home");
    assert_eq!(kernel.getattr(ROOT), Err(Errno::STALE));
    let mut fake = Fake::new();
    fake.put_link("/nowhere", "/disk/bob");
    assert!(matches!(Server::new(fake, Options::home("/nowhere", 0, 0), 0), Err(Failure::Fs(FsError::NotFound))));
}

#[test]
fn another_file_at_a_name_is_another_node() {
    let mut kernel = Kernel::home();
    let notes = kernel.lookup(ROOT, "notes.txt").unwrap();
    let fh = kernel.open(notes.node, O_RDONLY).unwrap();
    // A program of Veda's writes the file anew, under the same name.
    kernel.fake().names.remove("/home/ada/notes.txt");
    kernel.fake().put("/home/ada/notes.txt", Some(b"other"));
    // What has the old one open goes on with it.
    let shown = kernel.getattr(notes.node).unwrap();
    assert_eq!((shown.nlink, shown.ino), (0, notes.ino));
    assert_eq!(kernel.read(fh, 0, 100).unwrap(), b"some notes\n");
    let other = kernel.lookup(ROOT, "notes.txt").unwrap();
    assert_ne!(other.node, notes.node);
    assert_eq!((other.size, kernel.getattr(other.node).unwrap().nlink), (5, 1));
    kernel.release(fh);
    assert_eq!(kernel.getattr(notes.node), Err(Errno::STALE));
    // And removes it: the node the kernel has names nothing.
    kernel.fake().names.remove("/home/ada/notes.txt");
    assert_eq!(kernel.getattr(other.node), Err(Errno::STALE));
    assert_eq!(kernel.open(other.node, O_RDONLY), Err(Errno::STALE));
    assert_eq!(kernel.lookup(ROOT, "notes.txt"), Err(Errno::NOENT));
    assert_eq!(kernel.fake().fds.len(), 0);
}

#[test]
fn descriptors_are_given_up_and_had_again() {
    let mut fake = Fake::new();
    for i in 0..200 {
        fake.put(&format!("/file-{i:03}"), Some(format!("file {i}").as_bytes()));
    }
    let mut kernel = Kernel::mounted(fake, Options::home("/", 1000, 100));
    let mut handles = Vec::new();
    for i in 0..200 {
        kernel.now += 1;
        let node = kernel.lookup(ROOT, &format!("file-{i:03}")).unwrap().node;
        handles.push(kernel.open(node, O_RDONLY).unwrap());
    }
    // As many descriptors as the mount holds, the first files' given up.
    assert_eq!(kernel.fake().fds.len(), MAX_DESCRIPTORS as usize);
    kernel.now += 1;
    assert_eq!(kernel.read(handles[0], 0, 100).unwrap(), b"file 0");
    assert_eq!(kernel.fake().fds.len(), MAX_DESCRIPTORS as usize);
    // A file removed while open gets its descriptor back first, and
    // keeps it whatever else is opened.
    assert_eq!(kernel.unlink(ROOT, "file-001"), Ok(()));
    for (i, fh) in handles.iter().enumerate().skip(2) {
        kernel.now += 1;
        assert_eq!(kernel.read(*fh, 0, 100).unwrap(), format!("file {i}").as_bytes());
    }
    assert_eq!(kernel.read(handles[1], 0, 100).unwrap(), b"file 1");
    assert_eq!(kernel.fake().fds.len(), MAX_DESCRIPTORS as usize);
    for fh in handles {
        kernel.release(fh);
    }
    assert_eq!(kernel.fake().fds.len(), 0);
    assert!(kernel.server.handles.is_empty());
}

/// Opens as many more files as the mount keeps descriptors, which takes
/// the others' away.
fn open_many(kernel: &mut Kernel) {
    for i in 0..MAX_DESCRIPTORS {
        kernel.fake().put(&format!("/home/ada/many{i}"), Some(b""));
        let node = kernel.lookup(ROOT, &format!("many{i}")).unwrap().node;
        kernel.open(node, O_RDONLY).unwrap();
    }
}

#[test]
fn what_is_written_reaches_no_other_file_that_took_the_name() {
    let mut kernel = Kernel::home();
    let notes = kernel.lookup(ROOT, "notes.txt").unwrap().node;
    let fh = kernel.open(notes, O_RDWR).unwrap();
    assert_eq!(kernel.write(fh, 0, b"S"), Ok(1));
    open_many(&mut kernel);
    // A program of Veda's saves the file anew, as an editor does.
    kernel.fake().put("/home/ada/notes.txt", Some(b"other notes\n"));
    assert_eq!(kernel.write(fh, 0, b"mine"), Err(Errno::STALE));
    assert_eq!(kernel.read(fh, 0, 100), Err(Errno::STALE));
    let empty = SetattrIn { valid: wire::set::SIZE, ..SetattrIn::default() };
    assert_eq!(kernel.setattr(notes, empty), Err(Errno::STALE));
    assert_eq!(kernel.fake().data("/home/ada/notes.txt"), b"other notes\n");
    // The kernel looks again, and finds the other one.
    let other = kernel.lookup(ROOT, "notes.txt").unwrap();
    assert_ne!(other.node, notes);
    let fh = kernel.open(other.node, O_RDWR).unwrap();
    assert_eq!(kernel.write(fh, 0, b"mine!"), Ok(5));
    assert_eq!(kernel.fake().data("/home/ada/notes.txt"), b"mine! notes\n");
}

#[test]
fn a_file_is_opened_only_as_what_the_kernel_knows() {
    let mut kernel = Kernel::home();
    let notes = kernel.lookup(ROOT, "notes.txt").unwrap().node;
    let letter = kernel.lookup(ROOT, "Documents").unwrap().node;
    let letter = kernel.lookup(letter, "letter.txt").unwrap().node;
    let reading = kernel.open(letter, O_RDONLY).unwrap();
    for path in ["/home/ada/notes.txt", "/home/ada/Documents/letter.txt"] {
        kernel.fake().put(path, Some(b"another"));
    }
    // The kernel has not looked since: it does by itself, told so.
    for flags in [O_RDONLY, O_WRONLY, O_WRONLY | wire::open::TRUNCATE] {
        assert_eq!(kernel.open(notes, flags), Err(Errno::STALE));
    }
    let empty = SetattrIn { valid: wire::set::SIZE, ..SetattrIn::default() };
    assert_eq!(kernel.setattr(notes, empty), Err(Errno::STALE));
    assert_eq!(kernel.fake().data("/home/ada/notes.txt"), b"another");
    // What is open to read stays so, and is not opened to write anew.
    assert_eq!(kernel.open(letter, O_WRONLY), Err(Errno::STALE));
    assert_eq!(kernel.read(reading, 0, 100).unwrap(), b"Dear Charles,\n");
    assert_eq!(kernel.fake().data("/home/ada/Documents/letter.txt"), b"another");
    // No descriptor is left behind.
    kernel.release(reading);
    assert_eq!(kernel.fake().fds.len(), 0);
}

#[test]
fn attributes_are_given_to_no_other_file_that_took_the_name() {
    let mut kernel = Kernel::home();
    let notes = kernel.lookup(ROOT, "notes.txt").unwrap().node;
    let documents = kernel.lookup(ROOT, "Documents").unwrap().node;
    let letter = kernel.lookup(documents, "letter.txt").unwrap().node;
    let fh = kernel.open(letter, O_RDONLY).unwrap();
    let paths = ["/home/ada/notes.txt", "/home/ada/Documents/letter.txt"];
    for path in paths {
        kernel.fake().put(path, Some(b"another"));
    }
    let valid = wire::set::MODE | wire::set::UID | wire::set::MTIME;
    let set = || SetattrIn { valid, mode: 0o600, uid: 7, mtime: (5, 0), ..SetattrIn::default() };
    assert_eq!(kernel.setattr(notes, set()), Err(Errno::STALE));
    // One that is open is still there, and shows them.
    let shown = kernel.setattr(letter, set()).unwrap();
    assert_eq!((shown.mode & 0o7777, shown.uid), (0o600, 7));
    for path in paths {
        let other = kernel.fake().object(path);
        assert_eq!((other.mode, other.owner), (None, attr::USER), "{path}");
        assert_ne!(other.modified, 5 * SECOND, "{path}");
    }
    kernel.release(fh);
}

#[test]
fn a_file_is_reached_by_the_name_it_still_has() {
    let mut kernel = Kernel::home();
    let notes = kernel.lookup(ROOT, "notes.txt").unwrap().node;
    let fh = kernel.open(notes, O_RDWR).unwrap();
    assert_eq!(kernel.link(notes, ROOT, "copy.txt").unwrap().node, notes);
    open_many(&mut kernel);
    kernel.fake().put("/home/ada/copy.txt", Some(b"another"));
    assert_eq!(kernel.write(fh, 0, b"SOME"), Ok(4));
    assert_eq!(kernel.fake().data("/home/ada/notes.txt"), b"SOME notes\n");
    assert_eq!(kernel.fake().data("/home/ada/copy.txt"), b"another");
}

#[test]
fn a_read_that_fails_on_the_way_is_no_shorter_file() {
    let mut kernel = Kernel::home();
    let len = 3 * MAX_IO as usize;
    kernel.fake().put("/home/ada/film", Some(&vec![7; len]));
    kernel.fake().damaged_from = Some(2 * MAX_IO as u64);
    let film = kernel.lookup(ROOT, "film").unwrap().node;
    let fh = kernel.open(film, O_RDONLY).unwrap();
    assert_eq!(kernel.read(fh, 0, len as u32), Err(Errno::IO));
    // What is in front of the damage can be had by itself.
    assert_eq!(kernel.read(fh, 0, 2 * MAX_IO).unwrap().len(), 2 * MAX_IO as usize);
}

#[test]
fn a_file_found_again_gives_its_descriptor_up_in_its_turn() {
    let mut fake = Fake::new();
    let inode = fake.put("/file", Some(b"text"));
    for i in 0..MAX_DESCRIPTORS {
        fake.put(&format!("/other-{i}"), Some(b"other"));
    }
    let mut kernel = Kernel::mounted(fake, Options::home("/", 1000, 100));
    let node = kernel.lookup(ROOT, "file").unwrap().node;
    let fh = kernel.open(node, O_RDONLY).unwrap();
    // Without a name it keeps its descriptor, until it has one again.
    assert_eq!(kernel.unlink(ROOT, "file"), Ok(()));
    kernel.fake().names.insert("/found".into(), inode);
    assert_eq!(kernel.lookup(ROOT, "found").unwrap().node, node);
    for i in 0..MAX_DESCRIPTORS {
        kernel.now += 1;
        let other = kernel.lookup(ROOT, &format!("other-{i}")).unwrap().node;
        kernel.open(other, O_RDONLY).unwrap();
    }
    assert!(kernel.fake().fds.values().all(|open| open.0 != inode));
    assert_eq!(kernel.read(fh, 0, 100).unwrap(), b"text");
}

#[test]
fn a_reply_that_did_not_arrive_is_taken_back() {
    let mut kernel = Kernel::home();
    let bytes = request(opcode::LOOKUP, 5, ROOT, b"notes.txt\0");
    let undo = kernel.server.handle(&bytes, 0).unwrap().undo;
    assert_eq!(kernel.server.nodes.len(), 2);
    kernel.server.unsent(undo);
    assert_eq!(kernel.server.nodes.len(), 1);
    // A file made stays made; its node and its handle do not.
    let bytes = request(opcode::CREATE, 6, ROOT, &body(&[], &[O_CREAT | O_WRONLY, 0o100644, 0, 0], b"new\0"));
    let undo = kernel.server.handle(&bytes, 0).unwrap().undo;
    assert_eq!((kernel.server.nodes.len(), kernel.server.handles.len(), kernel.fake().fds.len()), (2, 1, 1));
    kernel.server.unsent(undo);
    assert_eq!((kernel.server.nodes.len(), kernel.server.handles.len(), kernel.fake().fds.len()), (1, 0, 0));
    assert!(kernel.lookup(ROOT, "new").is_ok());
    // A listing with attributes counted a lookup of each entry.
    let fh = kernel.opendir(ROOT).unwrap();
    let bytes = request(opcode::READDIRPLUS, 7, ROOT, &body(&[fh, 0], &[4096, 0, 0, 0, 0, 0], b""));
    let undo = kernel.server.handle(&bytes, 0).unwrap().undo;
    assert_eq!(kernel.server.nodes.len(), 4);
    kernel.server.unsent(undo);
    assert_eq!(kernel.server.nodes.len(), 2);
}

#[test]
fn a_files_first_bytes_have_the_kernel_ask_for_its_mode_again() {
    let mut kernel = Kernel::home();
    let (script, fh) = kernel.create(ROOT, b"run.sh", O_CREAT | O_WRONLY).unwrap();
    assert_eq!(script.mode, 0o100644);
    assert_eq!(kernel.write(fh, 0, b"#!/bin/sh\n"), Ok(10));
    assert_eq!(kernel.notified, [script.node]);
    assert_eq!(kernel.write(fh, 10, b"echo done\n"), Ok(10));
    assert_eq!(kernel.notified, [script.node]);
    // A program, by what it starts with.
    assert_eq!(kernel.getattr(script.node).unwrap().mode, 0o100755);
    assert_eq!(kernel.call(opcode::ACCESS, script.node, &words(&[wire::access::EXECUTE, 0])), Ok(vec![]));
    let notes = kernel.lookup(ROOT, "notes.txt").unwrap().node;
    assert_eq!(kernel.call(opcode::ACCESS, notes, &words(&[wire::access::EXECUTE, 0])), Err(Errno::ACCESS));
    assert_eq!(kernel.call(opcode::ACCESS, notes, &words(&[wire::access::WRITE, 0])), Ok(vec![]));
}

#[test]
fn the_vfs_going_away_ends_the_mount() {
    let mut kernel = Kernel::home();
    // A call that fails is an error of that request.
    kernel.fake().failing = Some(Failure::Ipc(IpcError::TooLarge));
    assert_eq!(kernel.getattr(ROOT), Err(Errno::IO));
    assert_eq!(kernel.server.lost(), None);
    kernel.fake().failing = Some(Failure::Fs(FsError::Denied));
    assert_eq!(kernel.lookup(ROOT, "notes.txt"), Err(Errno::ACCESS));
    // The VFS gone is the end of the mount.
    kernel.fake().failing = Some(Failure::Ipc(IpcError::PeerClosed));
    assert_eq!(kernel.getattr(ROOT), Err(Errno::IO));
    assert_eq!(kernel.server.lost(), Some(IpcError::PeerClosed));
}

#[test]
fn what_the_vfs_cannot_do_fails_as_linux_expects() {
    let mut kernel = Kernel::home();
    let notes = kernel.lookup(ROOT, "notes.txt").unwrap().node;
    let documents = kernel.lookup(ROOT, "Documents").unwrap().node;
    // What is neither a file, a directory nor a link.
    assert_eq!(kernel.named(opcode::MKNOD, ROOT, &[0o010644, 0, 0, 0], b"fifo").map(|_| ()), Err(Errno::PERM));
    // A regular file made without being opened.
    let made = kernel.named(opcode::MKNOD, ROOT, &[0o100644, 0, 0, 0], b"made").unwrap();
    assert_eq!(Shown::of_entry(&made).mode, 0o100644);
    assert_eq!(kernel.named(opcode::MKNOD, ROOT, &[0o100644, 0, 0, 0], b"made").map(|_| ()), Err(Errno::EXIST));
    assert_eq!(kernel.fake().fds.len(), 0);
    // What the kernel stops asking for once it is told so.
    let (flush, interrupt, setxattr, getlk, fallocate) = (opcode::FLUSH, opcode::INTERRUPT, 21, 31, 43);
    for unserved in [flush, interrupt, setxattr, getlk, fallocate, 9999] {
        assert_eq!(kernel.call(unserved, notes, &[0; 32]), Err(Errno::NOSYS));
    }
    assert_eq!(kernel.call(opcode::IOCTL, notes, &[0; 32]), Err(Errno::NOTTY));
    // UNLINK is for files and RMDIR for directories, which the VFS
    // does not tell apart.
    assert_eq!(kernel.unlink(ROOT, "Documents"), Err(Errno::ISDIR));
    assert_eq!(kernel.rmdir(ROOT, "notes.txt"), Err(Errno::NOTDIR));
    assert_eq!(kernel.rmdir(ROOT, "Documents"), Err(Errno::NOTEMPTY));
    assert_eq!(kernel.unlink(documents, "nothing"), Err(Errno::NOENT));
    assert_eq!(kernel.mkdir(ROOT, b"Documents").map(|_| ()), Err(Errno::EXIST));
    // How full the VFS is, in blocks of 4 KiB.
    let statfs = kernel.call(opcode::STATFS, ROOT, b"").unwrap();
    assert_eq!(statfs.len(), Statfs::SIZE);
    assert_eq!((long(&statfs, 0), long(&statfs, 8), long(&statfs, 16)), (262_144, 261_888, 261_888));
    assert_eq!((word(&statfs, 40), word(&statfs, 44), word(&statfs, 48)), (4096, 255, 4096));
    // FSYNC has the VFS save.
    assert_eq!(kernel.call(opcode::FSYNC, notes, &[0; 16]), Ok(vec![]));
    assert_eq!(kernel.call(opcode::FSYNCDIR, ROOT, &[0; 16]), Ok(vec![]));
    assert_eq!(kernel.fake().count("sync"), 2);
    // DESTROY ends the mount.
    assert!(!kernel.server.ended());
    assert_eq!(kernel.call(opcode::DESTROY, 0, b""), Ok(vec![]));
    assert!(kernel.server.ended());
}
