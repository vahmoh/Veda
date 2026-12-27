// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A mount's state, and what each of the kernel's requests becomes: the
//! calls of the VFS that answer it, and the reply.
//!
//! [`Server::handle`] takes the bytes of one request and gives its reply.
//! It touches nothing but its own state and the VFS, which it has behind
//! [`Vfs`]: its tests serve whole mounts from a VFS in memory.
//!
//! **One request at a time.** A request has all of the mount's state while
//! it is served, and is served to its end before the next is read. All of
//! that state is this one structure, so a second worker would share it
//! behind a lock, with a connection to the VFS of its own (a
//! `vfs::Client` is one caller's) or the lock held across the VFS's calls.
//!
//! **Descriptors.** The mount holds at most one descriptor of the VFS's for
//! a node, however many times the guest has the file open: opened for
//! reading, and opened anew for reading and writing when the first write
//! needs it. It is closed when the last handle on the node is. The VFS
//! gives a connection a bounded number of descriptors, so the mount holds
//! no more than [`MAX_DESCRIPTORS`] ([`crate::lru`]): the one unused the
//! longest is closed to make room, and opened again by its path when it is
//! next needed. A program of Veda's may have put another file there behind
//! the guest's back: what is opened by a path is the node's file or is not
//! used ([`Server::open_node`]). A node whose last name is gone (removed, or
//! moved over, while open) has no path to open it by: its descriptor is
//! pinned, and is all that is left of the file.
//!
//! **Symbolic links** are the kernel's to follow: it asks what one holds
//! (READLINK), and looks the names in that up one by one. So every call
//! about a node is about what is at its path itself, and a link that a
//! program of Veda's put where the kernel knows a file is `ESTALE`, for
//! which the kernel looks again.
//!
//! **Whole files.** On a mount whose files do not change, a file is read as
//! one piece of memory (`vfs.read_file`) which READ replies are taken from
//! without a call to the VFS. See the crate's documentation.
//!
//! **What a reply promises.** A reply that names a node counts one lookup
//! of it, which the kernel gives back with FORGET, and a reply to OPEN or
//! CREATE gives a handle, which it gives back with RELEASE. A reply the
//! kernel did not take (the program that asked was interrupted) promised
//! nothing: [`Server::unsent`] takes back what its [`Undo`] says.

use std::collections::{BTreeMap, BTreeSet};

use ipc::IpcError;
use proto::fs::{Attributes, FsError, MAX_IO, MAX_PATH, Stat, device, open_flags};

use crate::attr;
use crate::dir::{self, Step, Stream};
use crate::errno::{self, Errno, Failure};
use crate::lru::{Lru, Room};
use crate::nodes::{self, Nodes, ROOT, Refused};
use crate::options::Options;
use crate::request::{self, Malformed, Operation};
use crate::vfs::Vfs;
use crate::wire::{self, Attr, EntryOut, InHeader, InitIn, InitOut, SetattrIn, Statfs, Writer, opcode};

/// The most nodes the table holds: as many files as the kernel may have in
/// mind at once.
const MAX_NODES: usize = 1 << 20;
/// The most files and directories open at once.
const MAX_HANDLES: usize = 1 << 16;
/// The most descriptors of the VFS's the mount holds at once: fewer than
/// the 256 the file system service gives a connection, which leaves room
/// for those a request opens and closes within itself.
pub const MAX_DESCRIPTORS: u64 = 192;
/// The longest name the VFS takes, which is Linux's longest too.
const MAX_NAME: usize = 255;
/// The block STATFS counts in.
const BLOCK: u64 = 4096;
/// How long the mount goes by what it read of the clocks: a change of the
/// time zone shows in files' times within this.
const CLOCK_TIMEOUT: u64 = 60_000_000_000;

/// A reply's body.
pub enum Body<'s> {
    /// Bytes made for the reply.
    Owned(Vec<u8>),
    /// Bytes of a whole file the mount holds, which are Veda's memory,
    /// mapped: a READ answered from them. The kernel does not take a reply
    /// straight from such memory, so whoever writes the reply copies them
    /// first.
    Borrowed(&'s [u8]),
}

/// What a reply gives the kernel that the mount keeps count of, to be taken
/// back if the reply does not reach it ([`Server::unsent`]).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Undo {
    /// The nodes it names: a lookup of each.
    lookups: Vec<u64>,
    /// The handle it opens.
    handle: Option<u64>,
}

/// The reply to a request.
pub struct Reply<'s> {
    /// The request it answers.
    pub unique: u64,
    /// 0, or an errno negated; with an error there is no body.
    pub error: i32,
    /// What follows the reply's header.
    pub body: Body<'s>,
    /// What to take back if the kernel does not take the reply.
    pub undo: Undo,
    /// A node whose attributes the kernel is to be told are stale, once
    /// the reply is written ([`wire::invalidate_attributes`]).
    pub notify: Option<u64>,
}

impl Reply<'_> {
    fn failed(unique: u64, errno: Errno) -> Reply<'static> {
        Reply { unique, error: errno::code(errno), body: Body::Owned(Vec::new()), undo: Undo::default(), notify: None }
    }
}

/// What a request is answered with, before it is a reply.
#[derive(Default)]
struct Answer {
    body: Vec<u8>,
    undo: Undo,
    notify: Option<u64>,
}

impl Answer {
    fn of(w: Writer) -> Answer {
        Answer { body: w.finish(), ..Answer::default() }
    }

    /// An entry: the reply to LOOKUP, MKDIR, MKNOD, SYMLINK and LINK, and
    /// the start of CREATE's. It counts a lookup of the node it names.
    fn entry(entry: &EntryOut) -> Answer {
        let mut w = Writer::with_capacity(EntryOut::SIZE + wire::OPEN_OUT);
        entry.write(&mut w);
        let lookups = if entry.nodeid == 0 { Vec::new() } else { vec![entry.nodeid] };
        Answer { body: w.finish(), undo: Undo { lookups, handle: None }, notify: None }
    }
}

/// What a handle of the kernel's is open on.
enum Open {
    /// A file; `write` if it was opened to be written.
    File { node: u64, write: bool },
    /// A directory, and where its listing is.
    Dir { node: u64, stream: Stream },
}

/// A descriptor of the VFS's.
struct Descriptor {
    fd: u32,
    /// Opened for writing too.
    write: bool,
}

/// A mount's state.
pub struct Server<V: Vfs> {
    vfs: V,
    options: Options,
    /// The VFS path of the root, without the `/` that ends it.
    prefix: String,
    nodes: Nodes,
    /// What the kernel has open, by handle.
    handles: BTreeMap<u64, Open>,
    next_handle: u64,
    /// The VFS's descriptors of open files, by node.
    descriptors: Lru<Descriptor>,
    /// The whole files held, by node.
    wholes: Lru<V::Whole>,
    /// The open nodes whose files are not to be had whole: larger than the
    /// mount may hold, or refused when asked for.
    pieces: BTreeSet<u64>,
    /// How far local time is ahead of UTC, and when that was read.
    utc_offset: i64,
    clock_read: u64,
    /// The protocol's minor version agreed with the kernel.
    minor: Option<u32>,
    /// The version of a kernel the mount cannot speak to.
    refused: Option<(u32, u32)>,
    /// The kernel said the mount is over (DESTROY).
    ended: bool,
    /// The VFS is gone.
    lost: Option<IpcError>,
}

/// The name in `bytes`, if it is one the VFS could have: `EINVAL` for what
/// names nothing (empty, `.`, `..`, or with a `/`), `ENAMETOOLONG` past the
/// longest name, `EILSEQ` for what is not UTF-8, which every name of the
/// VFS's is.
fn name_of(bytes: &[u8]) -> Result<&str, Errno> {
    if bytes.is_empty() || bytes == b"." || bytes == b".." || bytes.contains(&b'/') || bytes.contains(&0) {
        return Err(Errno::INVAL);
    }
    if bytes.len() > MAX_NAME {
        return Err(Errno::NAMETOOLONG);
    }
    core::str::from_utf8(bytes).map_err(|_| Errno::ILSEQ)
}

/// The error for a request the mount does not serve.
fn unserved(opcode: u32) -> Errno {
    match opcode {
        opcode::IOCTL => Errno::NOTTY,
        // A request is served to its end before the next is read, so
        // there is never one to abandon. The kernel stops asking.
        opcode::INTERRUPT => Errno::NOSYS,
        // Extended attributes, locks (which the kernel keeps itself, not
        // having been told otherwise), `fallocate`, `lseek` for holes,
        // `copy_file_range`, `poll`, and what newer kernels ask. The
        // kernel notes the answer and stops asking, where it can do
        // without.
        _ => Errno::NOSYS,
    }
}

impl<V: Vfs> Server<V> {
    /// A mount of `vfs` as `options` say, at time `now` (nanoseconds of a
    /// clock that only goes forward). Fails if the root is no directory
    /// the VFS shows.
    pub fn new(mut vfs: V, options: Options, now: u64) -> Result<Server<V>, Failure> {
        let prefix = options.root_prefix().to_string();
        let stat = vfs.stat(if prefix.is_empty() { "/" } else { &prefix })?;
        if !stat.is_dir {
            return Err(Failure::Fs(FsError::NotDir));
        }
        let mut nodes = Nodes::new(MAX_NODES);
        nodes.set_stat(ROOT, stat);
        let utc_offset = vfs.utc_offset();
        Ok(Server {
            wholes: Lru::new(options.map_budget),
            vfs,
            options,
            prefix,
            nodes,
            handles: BTreeMap::new(),
            next_handle: 1,
            descriptors: Lru::new(MAX_DESCRIPTORS),
            pieces: BTreeSet::new(),
            utc_offset,
            clock_read: now,
            minor: None,
            refused: None,
            ended: false,
            lost: None,
        })
    }

    /// Whether the kernel said the mount is over.
    pub fn ended(&self) -> bool {
        self.ended
    }

    /// The error that says the VFS is gone, once it is: nothing can be
    /// served any more.
    pub fn lost(&self) -> Option<IpcError> {
        self.lost
    }

    /// The protocol version (major, minor) of a kernel the mount could not
    /// agree with.
    pub fn refused(&self) -> Option<(u32, u32)> {
        self.refused
    }

    /// When the first of the whole files held is due to be let go, if
    /// nothing reads it before; `None` while none is held.
    pub fn next_expiry(&self) -> Option<u64> {
        self.wholes.oldest().map(|used| used.saturating_add(self.idle()))
    }

    /// Lets go of the whole files that nothing has read for as long as the
    /// mount keeps them.
    pub fn expire(&mut self, now: u64) {
        // Dropped, which unmaps them.
        self.wholes.expire(now.saturating_sub(self.idle()));
    }

    fn idle(&self) -> u64 {
        u64::try_from(self.options.map_idle.as_nanos()).unwrap_or(u64::MAX)
    }

    /// Takes back what a reply that did not reach the kernel gave it.
    pub fn unsent(&mut self, undo: Undo) {
        if let Some(fh) = undo.handle {
            self.release(fh);
        }
        for node in undo.lookups {
            self.nodes.forget(node, 1);
        }
    }

    /// Serves the request in `bytes` (all that one read of the device
    /// gave) at time `now`. `None` where the kernel takes no reply: FORGET,
    /// and what is too short to be a request.
    pub fn handle<'s>(&'s mut self, bytes: &[u8], now: u64) -> Option<Reply<'s>> {
        let (header, operation) = match request::decode(bytes) {
            Ok(decoded) => decoded,
            Err(Malformed::Short) => return None,
            Err(Malformed::Framing(header)) => return Self::refuse(&header, Errno::IO),
            Err(Malformed::Body(header)) => return Self::refuse(&header, Errno::INVAL),
        };
        // Nothing is asked before the protocol is agreed.
        if self.minor.is_none() && !matches!(operation, Operation::Init(_)) {
            return Self::refuse(&header, Errno::IO);
        }
        if now.saturating_sub(self.clock_read) >= CLOCK_TIMEOUT {
            self.utc_offset = self.vfs.utc_offset();
            self.clock_read = now;
        }
        let answer = match operation {
            Operation::Forget { count } => {
                self.nodes.forget(header.nodeid, count);
                return None;
            }
            Operation::BatchForget(forgotten) => {
                for (node, count) in forgotten {
                    self.nodes.forget(node, count);
                }
                return None;
            }
            // The one request whose reply may be the mount's own memory.
            Operation::Read { fh, offset, size } => return Some(self.read(header.unique, fh, offset, size, now)),
            operation => self.serve(&header, operation, now),
        };
        Some(match answer {
            Ok(answer) => Reply {
                unique: header.unique,
                error: 0,
                body: Body::Owned(answer.body),
                undo: answer.undo,
                notify: answer.notify,
            },
            Err(errno) => Reply::failed(header.unique, errno),
        })
    }

    /// The reply to a request that is not served; none to a FORGET, which
    /// the kernel does not wait for.
    fn refuse(header: &InHeader, errno: Errno) -> Option<Reply<'static>> {
        match header.opcode {
            opcode::FORGET | opcode::BATCH_FORGET => None,
            _ => Some(Reply::failed(header.unique, errno)),
        }
    }

    fn serve(&mut self, header: &InHeader, operation: Operation<'_>, now: u64) -> Result<Answer, Errno> {
        let node = header.nodeid;
        match operation {
            Operation::Init(init) => self.init(init),
            Operation::Destroy => {
                self.ended = true;
                Ok(Answer::default())
            }
            Operation::Lookup { name } => self.lookup(node, name),
            Operation::Getattr => {
                let attr = self.getattr(node)?;
                Ok(self.attributes(&attr))
            }
            Operation::Setattr(set) => {
                let attr = self.setattr(node, &set, now)?;
                Ok(self.attributes(&attr))
            }
            Operation::Open { flags } => self.open(node, flags, now),
            Operation::Create { flags, mode, name } => self.create(node, name, flags, mode, now),
            Operation::Write { fh, offset, data } => self.write(fh, offset, data, now),
            Operation::Release { fh } | Operation::Releasedir { fh } => {
                self.release(fh);
                Ok(Answer::default())
            }
            // Nothing is kept back until a file is closed: every write has
            // reached the VFS when it is answered. The kernel stops asking.
            Operation::Flush => Err(Errno::NOSYS),
            Operation::Sync => self.sync(),
            Operation::Opendir => self.opendir(node),
            Operation::Readdir { fh, offset, size, plus } => self.readdir(fh, offset, size, plus),
            Operation::Mkdir { mode, name } => self.mkdir(node, name, mode),
            Operation::Mknod { mode, name } => self.mknod(node, name, mode),
            Operation::Symlink { name, target } => self.symlink(node, name, target),
            Operation::Readlink => self.readlink(node),
            Operation::Link { node: old, name } => self.link(old, node, name),
            Operation::Unlink { name } => self.remove(node, name, false, now),
            Operation::Rmdir { name } => self.remove(node, name, true, now),
            Operation::Rename { new_parent, flags, name, new_name } => {
                self.rename(node, name, new_parent, new_name, flags, now)
            }
            Operation::Statfs => self.statfs(),
            Operation::Access { mask } => self.access(node, mask),
            Operation::Other => Err(unserved(header.opcode)),
            // Answered by `handle` itself.
            Operation::Forget { .. } | Operation::BatchForget(_) | Operation::Read { .. } => Err(Errno::NOSYS),
        }
    }

    /// Notes a call of the VFS that failed, and gives the errno for it.
    /// With the VFS gone the mount is over.
    fn failed(&mut self, failure: Failure) -> Errno {
        if failure == Failure::Ipc(IpcError::PeerClosed) {
            self.lost = Some(IpcError::PeerClosed);
        }
        failure.errno()
    }

    /// `EROFS` on a mount that changes nothing.
    fn writable(&self) -> Result<(), Errno> {
        if self.options.read_only { Err(Errno::ROFS) } else { Ok(()) }
    }

    /// Whether the mount reads files whole.
    fn maps(&self) -> bool {
        self.options.stable && self.options.map_budget > 0
    }

    /// The VFS's path of what is at `below` the root.
    fn full(&self, below: String) -> Result<String, Errno> {
        let path = match (self.prefix.is_empty(), below.is_empty()) {
            (true, true) => "/".to_string(),
            (true, false) => below,
            (false, _) => format!("{}{}", self.prefix, below),
        };
        if path.len() > MAX_PATH { Err(Errno::NAMETOOLONG) } else { Ok(path) }
    }

    /// The VFS's path of node `node`; `ESTALE` for a node that has none.
    fn path(&self, node: u64) -> Result<String, Errno> {
        self.full(self.nodes.path(node).ok_or(Errno::STALE)?)
    }

    /// The VFS's path of `name` in directory `parent`.
    fn child_path(&self, parent: u64, name: &str) -> Result<String, Errno> {
        let mut below = self.nodes.path(parent).ok_or(Errno::STALE)?;
        below.push('/');
        below.push_str(name);
        self.full(below)
    }

    /// What the VFS says of node `node`, which is at `path`. The root may be
    /// at the end of links; below it the kernel follows them.
    fn stat(&mut self, node: u64, path: &str) -> Result<Stat, Failure> {
        if node == ROOT { self.vfs.stat(path) } else { self.vfs.stat_link(path) }
    }

    /// What the mount shows of node `node`, a file the VFS says `stat` of.
    fn attr(&self, node: u64, stat: &Stat) -> Attr {
        let mut attr = attr::attr(stat, &self.options, self.utc_offset);
        if node == ROOT && self.options.private {
            attr.mode &= !0o077;
        }
        attr
    }

    /// The reply to GETATTR and SETATTR.
    fn attributes(&self, attr: &Attr) -> Answer {
        let mut w = Writer::with_capacity(wire::ATTR_OUT);
        wire::attr_out(&mut w, self.options.attr_timeout, attr);
        Answer::of(w)
    }

    /// The entry the kernel is given for `name` in directory `parent`,
    /// where the VFS says `stat` is: its node, with one more lookup.
    fn entry(&mut self, parent: u64, name: &str, stat: Stat) -> Result<EntryOut, Errno> {
        let found = self.nodes.lookup(parent, name, stat).map_err(|refused| match refused {
            Refused::Full => Errno::NFILE,
            Refused::NoParent => Errno::STALE,
        })?;
        if let Some(old) = found.displaced {
            self.detached(old);
        }
        // It may have had no name left until now.
        self.descriptors.unpin(found.id);
        Ok(EntryOut {
            nodeid: found.id,
            entry_valid: self.options.entry_timeout,
            attr_valid: self.options.attr_timeout,
            attr: self.attr(found.id, &stat),
        })
    }

    /// The entry of what the mount has just made at `path`, `name` in
    /// directory `parent`.
    fn made(&mut self, parent: u64, name: &str, path: &str) -> Result<EntryOut, Errno> {
        let stat = self.vfs.stat_link(path).map_err(|f| self.failed(f))?;
        self.entry(parent, name, stat)
    }

    /// Gives what the mount has just made at `path` the permission bits of
    /// `mode`, if they are not the usual ones, which it has. It is made,
    /// whatever becomes of its bits.
    fn give_bits(&mut self, path: &str, mode: u32, usual: u32) {
        let mode = mode & 0o7777;
        if mode != usual
            && let Err(failure) =
                self.vfs.set_attributes(path, Attributes { mode: Some(mode), ..Attributes::default() })
        {
            self.failed(failure);
        }
    }

    /// Node `node` is about to lose a name, which may be its last. If it is
    /// open, the VFS's descriptor is all that will be left of its file: one
    /// is opened now if the mount holds none. If that fails, what has the
    /// file open is told `ESTALE` when it next uses it.
    fn hold(&mut self, node: u64, now: u64) {
        let open = self.nodes.get(node).is_some_and(|n| n.is_open() && !n.stat().is_dir);
        if !open {
            return;
        }
        let written = self.handles.values().any(|h| matches!(h, Open::File { node: n, write: true } if *n == node));
        let _ = self.descriptor(node, written && !self.options.read_only, now);
    }

    /// Node `node` lost its last name: its descriptor cannot be had again.
    fn detached(&mut self, node: u64) {
        self.descriptors.pin(node);
    }

    /// Closes a descriptor of the VFS's.
    fn close(&mut self, fd: u32) {
        if let Err(failure) = self.vfs.close(fd) {
            self.failed(failure);
        }
    }

    /// Makes room for one more descriptor; `ENFILE` if all that are held
    /// are of files without names.
    fn room(&mut self) -> Result<(), Errno> {
        let Room { evicted, fits } = self.descriptors.make_room(1);
        for old in evicted {
            self.close(old.fd);
        }
        if fits { Ok(()) } else { Err(Errno::NFILE) }
    }

    /// The VFS's descriptor of node `node`'s file, one that writes too if
    /// `write`: the one held, or one opened by the node's path.
    fn descriptor(&mut self, node: u64, write: bool, now: u64) -> Result<u32, Errno> {
        if let Some(held) = self.descriptors.get(node, now)
            && (held.write || !write)
        {
            return Ok(held.fd);
        }
        self.room()?;
        let flags = if write { open_flags::READ | open_flags::WRITE } else { open_flags::READ };
        let fd = self.open_node(node, flags)?;
        if let Some(old) = self.descriptors.insert(node, Descriptor { fd, write }, 1, now) {
            self.close(old.fd);
        }
        Ok(fd)
    }

    /// The VFS's descriptor of node `node`'s file, opened with `flags` by a
    /// name that is the file's still. One that another file has by now, or
    /// that is gone, is its no more, and the next one is tried: what is meant
    /// for this file must not reach that one. `ESTALE` if it has none left,
    /// for which the kernel looks again.
    fn open_node(&mut self, node: u64, flags: u32) -> Result<u32, Errno> {
        loop {
            let path = self.path(node)?;
            let Some(known) = self.nodes.get(node).map(|n| *n.stat()) else { return Err(Errno::STALE) };
            match self.vfs.open(&path, flags | open_flags::NO_FOLLOW) {
                Ok(fd) => {
                    let opened = self.vfs.stat_open(fd);
                    if opened.is_ok_and(|stat| nodes::same(&stat, &known)) {
                        return Ok(fd);
                    }
                    self.close(fd);
                    if let Err(failure) = opened {
                        return Err(self.failed(failure));
                    }
                }
                // Nothing is there, or no file is.
                Err(Failure::Fs(
                    FsError::NotFound | FsError::NotDir | FsError::Loop | FsError::IsDir | FsError::IsSocket,
                )) => {}
                Err(failure) => return Err(self.failed(failure)),
            }
            if self.nodes.lose_name(node) {
                self.detached(node);
            }
        }
    }

    /// The VFS's descriptor of the file at `path`, opened with `flags`:
    /// `ESTALE` if a symbolic link is there, which the kernel does not know.
    fn open_file(&mut self, path: &str, flags: u32) -> Result<u32, Errno> {
        self.vfs.open(path, flags | open_flags::NO_FOLLOW).map_err(|failure| match failure {
            Failure::Fs(FsError::Loop) => Errno::STALE,
            failure => self.failed(failure),
        })
    }

    /// A new handle of the kernel's.
    fn opened(&mut self, open: Open) -> Result<u64, Errno> {
        if self.handles.len() >= MAX_HANDLES {
            return Err(Errno::NFILE);
        }
        let (Open::File { node, .. } | Open::Dir { node, .. }) = &open;
        if !self.nodes.opened(*node) {
            return Err(Errno::STALE);
        }
        let fh = self.next_handle;
        self.next_handle = self.next_handle.wrapping_add(1);
        self.handles.insert(fh, open);
        Ok(fh)
    }

    /// Closes handle `fh`. With the last handle on a node goes what the
    /// mount held of its file.
    fn release(&mut self, fh: u64) {
        let Some(Open::File { node, .. } | Open::Dir { node, .. }) = self.handles.remove(&fh) else { return };
        if !self.nodes.closed(node) {
            return;
        }
        if let Some(descriptor) = self.descriptors.remove(node) {
            self.close(descriptor.fd);
        }
        self.wholes.remove(node);
        self.pieces.remove(&node);
    }

    fn init(&mut self, init: InitIn) -> Result<Answer, Errno> {
        let mut w = Writer::with_capacity(InitOut::SIZE);
        if init.major > wire::MAJOR {
            // A kernel of a later protocol is told this one's, and asks
            // again in it if it can.
            InitOut { major: wire::MAJOR, ..InitOut::default() }.write(&mut w);
            return Ok(Answer::of(w));
        }
        if init.major < wire::MAJOR || init.minor < wire::MINOR_LEAST {
            self.refused = Some((init.major, init.minor));
            return Err(Errno::PROTO);
        }
        let mut wanted = wire::init::ASYNC_READ
            | wire::init::ATOMIC_O_TRUNC
            | wire::init::BIG_WRITES
            | wire::init::DO_READDIRPLUS
            | wire::init::READDIRPLUS_AUTO
            | wire::init::PARALLEL_DIROPS
            | wire::init::MAX_PAGES;
        // What changes behind the kernel's back shows in a file's size and
        // time; where nothing changes there is nothing to look for.
        if !self.options.stable {
            wanted |= wire::init::AUTO_INVAL_DATA;
        }
        let minor = init.minor.min(wire::MINOR);
        self.minor = Some(minor);
        let out = InitOut {
            major: wire::MAJOR,
            minor,
            max_readahead: init.max_readahead.min(wire::MAX_TRANSFER),
            flags: wanted & init.flags,
            max_write: wire::MAX_TRANSFER,
            time_gran: 1,
            max_pages: wire::MAX_PAGES,
        };
        out.write(&mut w);
        Ok(Answer::of(w))
    }

    fn lookup(&mut self, parent: u64, name: &[u8]) -> Result<Answer, Errno> {
        let name = match name_of(name) {
            Ok(name) => name,
            Err(Errno::NAMETOOLONG) => return Err(Errno::NAMETOOLONG),
            // What no file of the VFS's can be called is not there.
            Err(_) => return self.absent(),
        };
        let path = self.child_path(parent, name)?;
        match self.vfs.stat_link(&path) {
            Ok(stat) => Ok(Answer::entry(&self.entry(parent, name, stat)?)),
            Err(Failure::Fs(FsError::NotFound)) => {
                // What the table has under the name is there no more.
                if let Some(gone) = self.nodes.unlink(parent, name) {
                    self.detached(gone);
                }
                self.absent()
            }
            Err(failure) => Err(self.failed(failure)),
        }
    }

    /// The reply to a lookup of a name that is not there: `ENOENT`, or, on
    /// a mount that lets the kernel remember it, an entry without a node.
    fn absent(&self) -> Result<Answer, Errno> {
        if self.options.negative_timeout.is_zero() {
            return Err(Errno::NOENT);
        }
        Ok(Answer::entry(&EntryOut { nodeid: 0, entry_valid: self.options.negative_timeout, ..EntryOut::default() }))
    }

    /// What the VFS says of node `node` now. A name of it that names
    /// another file by now, or none, is its no more, and the next one is
    /// looked at. Of a node without any that is open the mount shows what it
    /// last knew.
    fn getattr(&mut self, node: u64) -> Result<Attr, Errno> {
        loop {
            let Some((known, open)) = self.nodes.get(node).map(|n| (*n.stat(), n.is_open())) else {
                return Err(Errno::STALE);
            };
            let path = match self.path(node) {
                Ok(path) => path,
                Err(_) if open => return Ok(self.attr(node, &known)),
                Err(_) => return Err(Errno::STALE),
            };
            match self.stat(node, &path) {
                Ok(stat) if node == ROOT || nodes::same(&stat, &known) => {
                    self.nodes.set_stat(node, stat);
                    return Ok(self.attr(node, &stat));
                }
                Err(Failure::Fs(FsError::NotFound)) if node == ROOT => return Err(Errno::STALE),
                Ok(_) | Err(Failure::Fs(FsError::NotFound)) => {
                    if self.nodes.lose_name(node) {
                        self.detached(node);
                    }
                }
                Err(failure) => return Err(self.failed(failure)),
            }
        }
    }

    fn setattr(&mut self, node: u64, set: &SetattrIn, now: u64) -> Result<Attr, Errno> {
        let Some(stat) = self.nodes.get(node).map(|n| *n.stat()) else { return Err(Errno::STALE) };
        // The time of access is not kept, and setting it changes nothing.
        let changes = wire::set::MODE
            | wire::set::UID
            | wire::set::GID
            | wire::set::SIZE
            | wire::set::MTIME
            | wire::set::MTIME_NOW;
        if set.valid & changes != 0 {
            self.writable()?;
        }
        // All but the size is set by the file's path: first of all the names
        // that another file has by now go, so that none of it is that one's.
        if set.valid & changes & !wire::set::SIZE != 0 {
            self.getattr(node)?;
        }
        let asked = |what, value| (set.valid & what != 0).then_some(value);
        let changes = Attributes {
            mode: asked(wire::set::MODE, set.mode & 0o7777),
            owner: asked(wire::set::UID, attr::kept_id(set.uid, self.options.uid)),
            group: asked(wire::set::GID, attr::kept_id(set.gid, self.options.gid)),
        };
        if changes != Attributes::default() {
            match self.path(node) {
                Ok(path) => self.vfs.set_attributes(&path, changes).map_err(|f| self.failed(f))?,
                // A file without a name shows them for as long as it is
                // open.
                Err(_) => self.nodes.update(node, |stat| {
                    stat.mode = changes.mode.unwrap_or(stat.mode);
                    stat.owner = changes.owner.unwrap_or(stat.owner);
                    stat.group = changes.group.unwrap_or(stat.group);
                }),
            }
        }
        if set.valid & wire::set::SIZE != 0 {
            if stat.is_dir {
                return Err(Errno::ISDIR);
            }
            self.truncate(node, set.size, now)?;
        }
        // A file without a name has no time anyone could ask for by it, and
        // a symbolic link's own is not the VFS's to set.
        if set.valid & (wire::set::MTIME | wire::set::MTIME_NOW) != 0
            && !stat.symlink
            && let Ok(path) = self.path(node)
        {
            // 0 has the VFS take its own clock.
            let modified = if set.valid & wire::set::MTIME_NOW != 0 {
                0
            } else {
                let utc = set.mtime.0.saturating_mul(1_000_000_000).saturating_add(set.mtime.1 as u64);
                attr::local_of_utc(utc, self.utc_offset)
            };
            self.vfs.set_modified(&path, modified).map_err(|f| self.failed(f))?;
        }
        self.getattr(node)
    }

    /// Makes node `node`'s file `size` bytes long.
    fn truncate(&mut self, node: u64, size: u64, now: u64) -> Result<(), Errno> {
        if self.nodes.get(node).is_some_and(|n| n.is_open()) {
            let fd = self.descriptor(node, true, now)?;
            self.vfs.truncate(fd, size).map_err(|f| self.failed(f))?;
        } else {
            // Nothing has it open, so no descriptor is held for it: one for
            // the moment.
            let fd = self.open_node(node, open_flags::WRITE)?;
            let truncated = self.vfs.truncate(fd, size);
            self.close(fd);
            truncated.map_err(|f| self.failed(f))?;
        }
        self.nodes.update(node, |stat| stat.size = size);
        Ok(())
    }

    fn open(&mut self, node: u64, flags: u32, now: u64) -> Result<Answer, Errno> {
        let Some(stat) = self.nodes.get(node).map(|n| *n.stat()) else { return Err(Errno::STALE) };
        if stat.is_dir {
            return Err(Errno::ISDIR);
        }
        if stat.symlink {
            return Err(Errno::LOOP);
        }
        if stat.socket {
            return Err(Errno::NXIO);
        }
        let write = flags & wire::open::ACCESS_MODE != 0;
        if write {
            self.writable()?;
        }
        let fh = self.opened(Open::File { node, write })?;
        // A file that is read whole needs no descriptor. Any other is
        // opened now, so that what cannot be opened fails here.
        if write || !self.maps() {
            let ready = self.descriptor(node, write, now).and_then(|_| {
                if write && flags & wire::open::TRUNCATE != 0 { self.truncate(node, 0, now) } else { Ok(()) }
            });
            if let Err(errno) = ready {
                self.release(fh);
                return Err(errno);
            }
        }
        let mut w = Writer::with_capacity(wire::OPEN_OUT);
        wire::open_out(&mut w, fh, wire::opened::KEEP_CACHE);
        Ok(Answer { body: w.finish(), undo: Undo { lookups: Vec::new(), handle: Some(fh) }, notify: None })
    }

    fn create(&mut self, parent: u64, name: &[u8], flags: u32, mode: u32, now: u64) -> Result<Answer, Errno> {
        self.writable()?;
        if mode & wire::kind::MASK != wire::kind::REGULAR {
            return Err(Errno::PERM);
        }
        let name = name_of(name)?;
        let path = self.child_path(parent, name)?;
        let mut vfs_flags = open_flags::READ | open_flags::WRITE | open_flags::CREATE;
        if flags & wire::open::EXCLUSIVE != 0 {
            vfs_flags |= open_flags::EXCLUSIVE;
        }
        if flags & wire::open::TRUNCATE != 0 {
            vfs_flags |= open_flags::TRUNCATE;
        }
        self.room()?;
        let usual = Stat::usual_mode(false, false, false);
        let fd = if mode & 0o7777 == usual {
            self.open_file(&path, vfs_flags)?
        } else {
            // Whether a file is new, and to have the mode, the VFS says only
            // of one that must be.
            match self.open_file(&path, vfs_flags | open_flags::EXCLUSIVE) {
                Ok(fd) => {
                    self.give_bits(&path, mode, usual);
                    fd
                }
                Err(Errno::EXIST) if vfs_flags & open_flags::EXCLUSIVE == 0 => {
                    match self.open_file(&path, vfs_flags & !open_flags::CREATE) {
                        // It has just gone.
                        Err(Errno::NOENT) => self.open_file(&path, vfs_flags)?,
                        found => found?,
                    }
                }
                Err(errno) => return Err(errno),
            }
        };
        // The file is there, made or found: its node, a handle on it, and
        // the descriptor as the node's.
        let made = self.created(parent, name, fd);
        let (entry, fh) = match made {
            Ok(made) => made,
            Err(errno) => {
                self.close(fd);
                return Err(errno);
            }
        };
        let node = entry.nodeid;
        if self.descriptors.peek(node).is_some_and(|held| held.write) {
            // It was open already, with a descriptor as good.
            self.close(fd);
            self.descriptors.get(node, now);
        } else if let Some(old) = self.descriptors.insert(node, Descriptor { fd, write: true }, 1, now) {
            self.close(old.fd);
        }
        let mut answer = Answer::entry(&entry);
        let mut w = Writer::with_capacity(wire::OPEN_OUT);
        wire::open_out(&mut w, fh, wire::opened::KEEP_CACHE);
        answer.body.extend_from_slice(&w.finish());
        answer.undo.handle = Some(fh);
        Ok(answer)
    }

    /// The entry of the file CREATE just opened as `fd`, and a handle on its
    /// node. (Its name may be another file's again already.)
    fn created(&mut self, parent: u64, name: &str, fd: u32) -> Result<(EntryOut, u64), Errno> {
        let stat = self.vfs.stat_open(fd).map_err(|f| self.failed(f))?;
        let entry = self.entry(parent, name, stat)?;
        match self.opened(Open::File { node: entry.nodeid, write: true }) {
            Ok(fh) => Ok((entry, fh)),
            Err(errno) => {
                self.nodes.forget(entry.nodeid, 1);
                Err(errno)
            }
        }
    }

    /// Serves READ. A file held whole is answered from the mount's memory;
    /// any other from the VFS, a piece at a time.
    fn read<'s>(&'s mut self, unique: u64, fh: u64, offset: u64, size: u32, now: u64) -> Reply<'s> {
        let node = match self.handles.get(&fh) {
            Some(Open::File { node, .. }) => *node,
            Some(Open::Dir { .. }) => return Reply::failed(unique, Errno::ISDIR),
            None => return Reply::failed(unique, Errno::BADF),
        };
        if !self.whole_ready(node, now) {
            return match self.read_pieces(node, offset, size, now) {
                Ok(bytes) => Reply { unique, error: 0, body: Body::Owned(bytes), undo: Undo::default(), notify: None },
                Err(errno) => Reply::failed(unique, errno),
            };
        }
        let whole: &[u8] = match self.wholes.get(node, now) {
            Some(whole) => whole.as_ref(),
            None => &[],
        };
        let start = usize::try_from(offset).map_or(whole.len(), |at| at.min(whole.len()));
        let end = start.saturating_add(size as usize).min(whole.len());
        let bytes = whole.get(start..end).unwrap_or(&[]);
        Reply { unique, error: 0, body: Body::Borrowed(bytes), undo: Undo::default(), notify: None }
    }

    /// Whether node `node`'s file is held whole, which it is asked for
    /// here if the mount reads files whole and does not hold it yet.
    fn whole_ready(&mut self, node: u64, now: u64) -> bool {
        if !self.maps() {
            return false;
        }
        if self.wholes.contains(node) {
            return true;
        }
        if self.pieces.contains(&node) {
            return false;
        }
        let Some(size) = self.nodes.get(node).map(|n| n.stat().size) else { return false };
        let Ok(path) = self.path(node) else { return false };
        // Others go, the least recently read first, to make room. They are
        // dropped, which unmaps them.
        if !self.wholes.make_room(size).fits {
            self.pieces.insert(node);
            return false;
        }
        match self.vfs.whole(&path) {
            Ok(whole) => {
                let held = whole.as_ref().len() as u64;
                self.wholes.insert(node, whole, held, now);
                true
            }
            Err(failure) => {
                // Read a piece at a time, the file says itself what is
                // wrong with it.
                self.failed(failure);
                self.pieces.insert(node);
                false
            }
        }
    }

    /// Up to `size` bytes of node `node`'s file at `offset`, read from the
    /// VFS in pieces of what one call carries. All of them or an error: to
    /// the kernel, a reply with fewer says that the file ends there.
    fn read_pieces(&mut self, node: u64, offset: u64, size: u32, now: u64) -> Result<Vec<u8>, Errno> {
        let fd = self.descriptor(node, false, now)?;
        let size = size.min(wire::MAX_TRANSFER) as usize;
        // Room for what the file is known to hold from there, which is
        // what will be read unless it changed since.
        let known = self.nodes.get(node).map_or(0, |n| n.stat().size.saturating_sub(offset));
        let mut bytes = Vec::with_capacity(usize::try_from(known).map_or(size, |known| known.min(size)));
        while bytes.len() < size {
            let wanted = (size - bytes.len()).min(MAX_IO as usize);
            let Some(at) = offset.checked_add(bytes.len() as u64) else { break };
            let piece = self.vfs.read(fd, at, wanted as u32).map_err(|f| self.failed(f))?;
            // The VFS gives fewer bytes only where the file ends, and is
            // not taken at its word if it gives more.
            let given = piece.len().min(wanted);
            bytes.extend_from_slice(piece.get(..given).unwrap_or(&[]));
            if given < wanted {
                break;
            }
        }
        Ok(bytes)
    }

    fn write(&mut self, fh: u64, offset: u64, data: &[u8], now: u64) -> Result<Answer, Errno> {
        let node = match self.handles.get(&fh) {
            Some(Open::File { node, .. }) => *node,
            Some(Open::Dir { .. }) => return Err(Errno::ISDIR),
            None => return Err(Errno::BADF),
        };
        self.writable()?;
        let fd = self.descriptor(node, true, now)?;
        let mut written = 0usize;
        for piece in data.chunks(MAX_IO as usize) {
            let Some(at) = offset.checked_add(written as u64) else { break };
            match self.vfs.write(fd, at, piece) {
                Ok(count) => {
                    let count = (count as usize).min(piece.len());
                    written += count;
                    if count < piece.len() {
                        break;
                    }
                }
                Err(failure) if written == 0 => return Err(self.failed(failure)),
                // What was written is reported; the next write meets the
                // error.
                Err(_) => break,
            }
        }
        if written == 0 && !data.is_empty() {
            return Err(Errno::IO);
        }
        let end = offset.saturating_add(written as u64);
        self.nodes.update(node, |stat| stat.size = stat.size.max(end));
        let mut w = Writer::with_capacity(8);
        wire::write_out(&mut w, written as u32);
        // Whether a file is a program the VFS reads off its first bytes,
        // and the usual mode, of one that was given none, goes by that: the
        // kernel is told to ask again.
        let notify = (offset < 4 && written > 0).then_some(node);
        Ok(Answer { body: w.finish(), undo: Undo::default(), notify })
    }

    /// FSYNC, FSYNCDIR and SYNCFS: the VFS brings every change to
    /// persistent storage, as it does for Veda's own programs.
    fn sync(&mut self) -> Result<Answer, Errno> {
        if !self.options.read_only {
            self.vfs.sync().map_err(|f| self.failed(f))?;
        }
        Ok(Answer::default())
    }

    fn opendir(&mut self, node: u64) -> Result<Answer, Errno> {
        let Some(stat) = self.nodes.get(node).map(|n| *n.stat()) else { return Err(Errno::STALE) };
        if !stat.is_dir {
            return Err(Errno::NOTDIR);
        }
        let fh = self.opened(Open::Dir { node, stream: Stream::new() })?;
        // Where nothing changes, the kernel keeps the listing it read.
        let flags = if self.options.stable { wire::opened::CACHE_DIR | wire::opened::KEEP_CACHE } else { 0 };
        let mut w = Writer::with_capacity(wire::OPEN_OUT);
        wire::open_out(&mut w, fh, flags);
        Ok(Answer { body: w.finish(), undo: Undo { lookups: Vec::new(), handle: Some(fh) }, notify: None })
    }

    fn readdir(&mut self, fh: u64, offset: u64, size: u32, plus: bool) -> Result<Answer, Errno> {
        // The listing is taken out of the handle while it is read on.
        let (node, mut stream) = match self.handles.get_mut(&fh) {
            Some(Open::Dir { node, stream }) => (*node, core::mem::take(stream)),
            Some(Open::File { .. }) => return Err(Errno::NOTDIR),
            None => return Err(Errno::BADF),
        };
        let listed = self.list(node, &mut stream, offset, size, plus);
        if let Some(Open::Dir { stream: kept, .. }) = self.handles.get_mut(&fh) {
            *kept = stream;
        }
        listed
    }

    /// Entry number `index` of the VFS's listing of the directory at
    /// `path`, fetching what `stream` lacks; `None` past the last.
    fn listed(&mut self, path: &str, stream: &mut Stream, index: u64) -> Result<Option<proto::fs::DirEntry>, Errno> {
        loop {
            let after = match stream.entry(index) {
                Step::Entry(entry) => return Ok(Some(entry.clone())),
                Step::End => return Ok(None),
                Step::Fetch(after) => after,
            };
            let page = self.vfs.read_dir_page(path, &after).map_err(|f| self.failed(f))?;
            stream.load(&after, page);
        }
    }

    /// The entries of directory `node` from number `offset` on, as many as
    /// fit in `size` bytes: `.`, `..`, then the VFS's. READDIRPLUS gives
    /// each with its node and attributes, which a listing of the VFS's
    /// carries already.
    fn list(&mut self, node: u64, stream: &mut Stream, offset: u64, size: u32, plus: bool) -> Result<Answer, Errno> {
        let Some((directory, parent)) = self.nodes.get(node).map(|n| (*n.stat(), n.parent())) else {
            return Err(Errno::STALE);
        };
        // A directory removed while open lists nothing.
        let path = match self.path(node) {
            Ok(path) => path,
            Err(Errno::STALE) => return Ok(Answer::default()),
            Err(errno) => return Err(errno),
        };
        let above = self.nodes.get(parent).map_or(directory, |n| *n.stat());
        // A listing read from its start is read anew (`rewinddir`).
        if offset == 0 {
            stream.rewind();
        }
        let limit = size.min(wire::MAX_TRANSFER) as usize;
        let mut w = Writer::default();
        let mut lookups = Vec::new();
        let mut at = offset;
        loop {
            let (name, stat, listed) = match at {
                0 => (".".to_string(), directory, false),
                1 => ("..".to_string(), above, false),
                _ => match self.listed(&path, stream, at - dir::FIRST) {
                    Ok(Some(entry)) => {
                        let stat = attr::stat_of_entry(&entry, &directory);
                        (entry.name, stat, true)
                    }
                    Ok(None) => break,
                    Err(errno) if w.is_empty() => return Err(errno),
                    // What was listed is given; the next READDIR meets the
                    // error.
                    Err(_) => break,
                },
            };
            let next = at.saturating_add(1);
            // A name the kernel would refuse the whole listing for.
            if listed && name_of(name.as_bytes()).is_err() {
                at = next;
                continue;
            }
            let needed = if plus { wire::direntplus_size(name.len()) } else { wire::dirent_size(name.len()) };
            if w.len() + needed > limit {
                if w.is_empty() {
                    // Not one entry fits what the kernel reads into.
                    return Err(Errno::INVAL);
                }
                break;
            }
            if plus {
                // No node for `.` and `..`, which the kernel has; nor for
                // devices, which a listing does not tell from files; nor
                // when the table is full. The kernel looks those up.
                let nodeid = if listed && directory.device != device::DEV {
                    match self.nodes.lookup(node, &name, stat) {
                        Ok(found) => {
                            if let Some(old) = found.displaced {
                                self.detached(old);
                            }
                            lookups.push(found.id);
                            found.id
                        }
                        Err(_) => 0,
                    }
                } else {
                    0
                };
                let entry = EntryOut {
                    nodeid,
                    entry_valid: self.options.entry_timeout,
                    attr_valid: self.options.attr_timeout,
                    attr: self.attr(nodeid, &stat),
                };
                entry.write(&mut w);
            }
            let mode = attr::mode(&stat, self.options.read_only);
            wire::dirent(&mut w, stat.inode, next, wire::kind::entry(mode), name.as_bytes());
            at = next;
        }
        Ok(Answer { body: w.finish(), undo: Undo { lookups, handle: None }, notify: None })
    }

    fn mkdir(&mut self, parent: u64, name: &[u8], mode: u32) -> Result<Answer, Errno> {
        self.writable()?;
        let name = name_of(name)?;
        let path = self.child_path(parent, name)?;
        self.vfs.mkdir(&path).map_err(|f| self.failed(f))?;
        self.give_bits(&path, mode, Stat::usual_mode(true, false, false));
        Ok(Answer::entry(&self.made(parent, name, &path)?))
    }

    /// MKNOD: a regular file, which the kernel makes so where it does not
    /// use CREATE. The VFS has no other kind to make.
    fn mknod(&mut self, parent: u64, name: &[u8], mode: u32) -> Result<Answer, Errno> {
        self.writable()?;
        if mode & wire::kind::MASK != wire::kind::REGULAR {
            return Err(Errno::PERM);
        }
        let name = name_of(name)?;
        let path = self.child_path(parent, name)?;
        let fd = self.open_file(&path, open_flags::WRITE | open_flags::CREATE | open_flags::EXCLUSIVE)?;
        self.close(fd);
        self.give_bits(&path, mode, Stat::usual_mode(false, false, false));
        Ok(Answer::entry(&self.made(parent, name, &path)?))
    }

    /// SYMLINK: a link that holds `target` as it is given, which is the
    /// guest's own path (see the crate's documentation).
    fn symlink(&mut self, parent: u64, name: &[u8], target: &[u8]) -> Result<Answer, Errno> {
        self.writable()?;
        let name = name_of(name)?;
        let target = core::str::from_utf8(target).map_err(|_| Errno::ILSEQ)?;
        let path = self.child_path(parent, name)?;
        self.vfs.symlink(target, &path).map_err(|f| self.failed(f))?;
        Ok(Answer::entry(&self.made(parent, name, &path)?))
    }

    /// READLINK: what the link holds.
    fn readlink(&mut self, node: u64) -> Result<Answer, Errno> {
        let path = self.path(node)?;
        let target = self.vfs.read_link(&path).map_err(|f| self.failed(f))?;
        // The kernel has a page for it and the NUL it puts after it.
        if target.len() >= MAX_PATH {
            return Err(Errno::NAMETOOLONG);
        }
        Ok(Answer { body: target.into_bytes(), ..Answer::default() })
    }

    /// LINK: `name` in directory `parent` as another name of node `old`'s
    /// file. `EPERM` for a directory, as on Linux.
    fn link(&mut self, old: u64, parent: u64, name: &[u8]) -> Result<Answer, Errno> {
        self.writable()?;
        let name = name_of(name)?;
        let (from, to) = (self.path(old)?, self.child_path(parent, name)?);
        self.vfs.link(&from, &to).map_err(|failure| match failure {
            Failure::Fs(FsError::IsDir) => Errno::PERM,
            failure => self.failed(failure),
        })?;
        Ok(Answer::entry(&self.made(parent, name, &to)?))
    }

    /// UNLINK, and RMDIR if `directory`. The VFS removes files and empty
    /// directories by one call, so which of them is there is looked at
    /// here: in the table, where the kernel's lookup put it, or else in
    /// the VFS.
    fn remove(&mut self, parent: u64, name: &[u8], directory: bool, now: u64) -> Result<Answer, Errno> {
        self.writable()?;
        let name = name_of(name)?;
        let path = self.child_path(parent, name)?;
        let known = self.nodes.child(parent, name);
        let is_dir = match known.and_then(|id| self.nodes.get(id)) {
            Some(node) => node.stat().is_dir,
            None => self.vfs.stat_link(&path).map_err(|f| self.failed(f))?.is_dir,
        };
        match (directory, is_dir) {
            (false, true) => return Err(Errno::ISDIR),
            (true, false) => return Err(Errno::NOTDIR),
            _ => {}
        }
        if let Some(node) = known {
            self.hold(node, now);
        }
        self.vfs.remove(&path).map_err(|f| self.failed(f))?;
        if let Some(gone) = self.nodes.unlink(parent, name) {
            self.detached(gone);
        }
        Ok(Answer::default())
    }

    /// RENAME, and RENAME2 with its flags: `RENAME_NOREPLACE` is the VFS's
    /// `rename`, none its `replace`. The VFS has nothing for the others.
    fn rename(
        &mut self,
        parent: u64,
        name: &[u8],
        new_parent: u64,
        new_name: &[u8],
        flags: u32,
        now: u64,
    ) -> Result<Answer, Errno> {
        self.writable()?;
        if flags & !wire::rename::NOREPLACE != 0 {
            return Err(Errno::INVAL);
        }
        let (name, new_name) = (name_of(name)?, name_of(new_name)?);
        let (from, to) = (self.child_path(parent, name)?, self.child_path(new_parent, new_name)?);
        let replace = flags & wire::rename::NOREPLACE == 0;
        // What is moved over may be open.
        if replace && let Some(over) = self.nodes.child(new_parent, new_name) {
            self.hold(over, now);
        }
        self.vfs.rename(&from, &to, replace).map_err(|f| self.failed(f))?;
        if let Some(displaced) = self.nodes.rename(parent, name, new_parent, new_name) {
            self.detached(displaced);
        }
        Ok(Answer::default())
    }

    fn statfs(&mut self) -> Result<Answer, Errno> {
        let path = self.path(ROOT)?;
        let space = self.vfs.space(&path).map_err(|f| self.failed(f))?;
        let free = space.total.saturating_sub(space.used) / BLOCK;
        let statfs = Statfs {
            blocks: space.total / BLOCK,
            bfree: free,
            bavail: free,
            // The VFS counts no files, and bounds their number only by
            // their bytes: zero, as file systems without inodes say.
            files: 0,
            ffree: 0,
            bsize: BLOCK as u32,
            namelen: MAX_NAME as u32,
            frsize: BLOCK as u32,
        };
        let mut w = Writer::with_capacity(Statfs::SIZE);
        statfs.write(&mut w);
        Ok(Answer::of(w))
    }

    /// ACCESS, which the kernel does not ask while it checks permissions
    /// itself (`default_permissions`): by the bits the mount shows.
    fn access(&mut self, node: u64, mask: u32) -> Result<Answer, Errno> {
        let path = self.path(node)?;
        let stat = self.stat(node, &path).map_err(|f| self.failed(f))?;
        let mode = attr::mode(&stat, self.options.read_only);
        if mask & wire::access::WRITE != 0 {
            self.writable()?;
            if mode & 0o222 == 0 {
                return Err(Errno::ACCESS);
            }
        }
        if mask & wire::access::EXECUTE != 0 && mode & 0o111 == 0 {
            return Err(Errno::ACCESS);
        }
        Ok(Answer::default())
    }
}

#[cfg(test)]
#[path = "../../../../../verification/unit/guests/linux/files/server/tests.rs"]
pub(crate) mod tests;
