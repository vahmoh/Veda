// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The files that can be changed: the root with `/home` and `/tmp`, as the
//! requests of programs ask for them. (`/system` and `/dev` are apart.)
//!
//! They are in one [`Volume`], on the home disk if there is one. A home that
//! can only be read is a second one: `/home` is in it then, and the rest in
//! memory ([`Files::new`]).
//!
//! **Sockets** (`vfs::bind_socket`) are names beside those that the volumes
//! have. No disk keeps them: after the next start they are gone, and until
//! then they take memory, wherever they are, as files kept there do.
//!
//! **Long requests** are made in pieces, and others have their turn in
//! between. What one has done so far is kept with its connection
//! ([`Progress`]). New contents go to a file that has no name yet, which
//! takes its place once it has them all, so nobody sees a part of them.
//!
//! **Files as memory.** Memory that has a file's contents
//! ([`Files::map`]) has them for as long as someone uses it. Who writes
//! into the file changes them. Who gives it others, whole, does not: a file
//! without a name keeps those it had ([`Files::take_kept`]), as when
//! another file takes its name.
//!
//! **Saves.** What changed in `/home` is saved soon ([`Volume::changed`]).
//! What changed elsewhere is worth no save, so the files opened elsewhere
//! are remembered until someone gives them a name in `/home`. One that has
//! more names than that it is changed by may have one there.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::ops::Bound;

use proto::fs::{Attributes, DirEntry, FsError, Stat, device, open_flags};

use crate::access::Leader;
use crate::home::{Attempt, BLOCK, Details, Entry, Kind, ROOT, Stop};
use crate::listing::{self, entry};
use crate::locks::FileId;
use crate::volume::Volume;
use crate::walk::{self, Ground, Node, Place, Walked};
use crate::{DEV, HOME, SYSTEM};

/// The number that a socket has as a file: apart from those of files.
const SOCKETS: u64 = 1 << 63;
/// Bytes read or written in one turn.
pub const PIECE: usize = 1 << 20;
/// Runs of blocks that one turn has two files share, or cuts from one.
const RUNS: usize = 256;
/// Bytes of memory, besides its contents, that a change may take at most.
const CHANGE: u64 = 64 << 10;
/// How often a copy is begun again since the file changed meanwhile.
const TRIES: u32 = 3;

const TOP: Node = Node { volume: 0, object: ROOT };

/// The name that a socket is bound to.
#[derive(Clone, Copy)]
struct Socket {
    id: u64,
    mode: u32,
    owner: u32,
    group: u32,
    /// When its contents changed, as someone says, and when it did.
    modified: i64,
    changed: i64,
    created: i64,
}

/// How far a long request is.
pub enum Progress {
    /// A file that has no name yet has the first bytes of so many: another's,
    /// if it is a copy.
    Writing { source: Option<Node>, unnamed: Node, done: u64, size: u64 },
    /// A file that has no name yet shares the contents of another up to a
    /// block. So many tries came to nothing before.
    Copying { source: Node, unnamed: Node, block: u64, tries: u32 },
    /// The volumes' saves that are waited for.
    Syncing(Vec<(u64, u64)>),
}

/// Where new contents come from: `count` bytes from one on.
pub type Source<'a> = &'a mut dyn FnMut(&mut Files, u64, usize) -> Attempt<Vec<u8>>;

/// The files that can be changed.
pub struct Files {
    volumes: Vec<Volume>,
    /// `/home`, if the first volume does not have it.
    home: Option<Node>,
    /// Sockets, by their directories and names.
    sockets: BTreeMap<Node, BTreeMap<String, Socket>>,
    /// Those whose names are gone.
    unlinked: Vec<u64>,
    /// Open files that have no name in `/home`.
    elsewhere: BTreeSet<Node>,
    /// The files whose contents memory has, and how often.
    mapped: BTreeMap<Node, usize>,
    /// Those of them that were given other contents, and the files that
    /// keep what they had, held until someone takes them.
    kept: Vec<(Node, Node)>,
    /// Whose request is made, and when, on a clock that never goes back.
    request: u64,
    now: u64,
    /// The time, in nanoseconds of UTC since 1970, and how far local time is
    /// ahead of it.
    clock: fn() -> i64,
    ahead: i64,
    /// Bytes of memory that files may still take.
    memory: fn() -> u64,
}

/// Whether whoever asks may go through a place, once links led there that this
/// one may have made.
pub type MayPass<'a> = &'a dyn Fn(&[&str], &Leader) -> Result<(), FsError>;

/// What a walk goes through.
struct Territory<'a> {
    files: &'a mut Files,
    may_pass: MayPass<'a>,
}

impl Ground for Territory<'_> {
    fn root(&self) -> Node {
        TOP
    }

    fn lookup(&mut self, directory: Node, name: &str) -> Attempt<(Node, Kind)> {
        if let Some(home) = self.files.home
            && (directory, name) == (TOP, HOME)
        {
            return Ok((home, Kind::Directory));
        }
        let found = self.files.volumes[directory.volume].attempt(|operation| operation.lookup(directory.object, name));
        found.map(|(object, kind)| (Node { object, ..directory }, kind))
    }

    fn target(&mut self, link: Node) -> Attempt<String> {
        self.files.volumes[link.volume].attempt(|operation| operation.target(link.object))
    }

    fn socket(&self, directory: Node, name: &str) -> Option<u64> {
        self.files.sockets.get(&directory)?.get(name).map(|socket| socket.id)
    }

    fn is_elsewhere(&self, path: &[&str]) -> bool {
        matches!(path.first(), Some(&(SYSTEM | DEV)))
    }

    fn may_pass(&self, path: &[&str], leader: &Leader) -> Result<(), FsError> {
        (self.may_pass)(path, leader)
    }
}

impl Files {
    /// The files of a volume. If the home of that is not the one to use, it
    /// is directory `home` of a second volume. `clock` tells the time, in
    /// nanoseconds of UTC since 1970, and `memory` the bytes of memory that
    /// files kept there may still take.
    pub fn new(volume: Volume, home: Option<(Volume, u64)>, clock: fn() -> i64, memory: fn() -> u64) -> Files {
        let mut volumes = Vec::from([volume]);
        let home = home.map(|(volume, object)| {
            volumes.push(volume);
            Node { volume: 1, object }
        });
        Files {
            volumes,
            home,
            sockets: BTreeMap::new(),
            unlinked: Vec::new(),
            elsewhere: BTreeSet::new(),
            mapped: BTreeMap::new(),
            kept: Vec::new(),
            request: 0,
            now: 0,
            clock,
            ahead: 0,
            memory,
        }
    }

    /// The volumes, for the disk and what goes on beside the requests.
    pub fn volumes(&mut self) -> &mut [Volume] {
        &mut self.volumes
    }

    /// The volume that has `/home`.
    pub fn home(&self) -> &Volume {
        &self.volumes[self.home.map_or(0, |home| home.volume)]
    }

    pub fn home_mut(&mut self) -> &mut Volume {
        &mut self.volumes[self.home.map_or(0, |home| home.volume)]
    }

    /// The sockets whose names are gone since this was last asked.
    pub fn take_unlinked(&mut self) -> Vec<u64> {
        core::mem::take(&mut self.unlinked)
    }

    // Requests.

    /// What follows is the request `id`, from its first attempt on, at
    /// `now`. Local time is `ahead` of UTC by so many nanoseconds.
    pub fn begin(&mut self, id: u64, now: u64, ahead: i64) {
        (self.request, self.now, self.ahead) = (id, now, ahead);
        self.volumes.iter_mut().for_each(|volume| volume.begin(id));
    }

    /// The request `id` was answered, or given up.
    pub fn end(&mut self, id: u64) {
        self.volumes.iter_mut().for_each(|volume| volume.end(id));
    }

    /// Lets go of what a request has made that was given up.
    pub fn abandon(&mut self, progress: Option<Progress>) {
        if let Some(Progress::Writing { unnamed, .. } | Progress::Copying { unnamed, .. }) = progress {
            self.release(unnamed);
        }
    }

    /// Has the request go on once others had their turn. What it did so far
    /// is not made again.
    pub fn go_on_later<T>(&mut self) -> Attempt<T> {
        let volume = &mut self.volumes[0];
        volume.end(self.request);
        volume.begin(self.request);
        volume.yield_turn();
        Err(Stop::Wait)
    }

    /// Goes where a path leads. From the first link on, `may_pass` is asked
    /// of every place on the way.
    pub fn walk(&mut self, path: &[&str], follows: bool, may_pass: MayPass) -> Attempt<Walked> {
        walk::walk(&mut Territory { files: self, may_pass }, path, follows)
    }

    /// Something in `/home` changed, if `is_home`.
    fn changed(&mut self, volume: usize, is_home: bool) {
        if is_home {
            let now = self.now;
            self.volumes[volume].changed(now);
        }
    }

    /// Whether something may change now, and take so many bytes. A disk is
    /// asked before the first of long contents alone: the rest of them, and
    /// short ones, find out as they are written.
    fn has_room(&mut self, volume: usize, bytes: u64, is_first: bool) -> Attempt<()> {
        let volume = &mut self.volumes[volume];
        volume.may_change()?;
        if !volume.is_kept() && bytes.saturating_add(CHANGE) > (self.memory)() {
            return Err(FsError::NoSpace.into());
        }
        let blocks = bytes.div_ceil(BLOCK as u64);
        if is_first { volume.attempt(|operation| operation.has_room(blocks)) } else { Ok(()) }
    }

    /// Local time, as programs are told times: 0 is one that is not known.
    fn local(&self, time: i64) -> u64 {
        u64::try_from(time.saturating_add(self.ahead)).unwrap_or(0)
    }

    /// The time that a program says, and now for 0.
    fn time(&self, local: u64) -> i64 {
        if local == 0 { (self.clock)() } else { i64::try_from(local).unwrap_or(i64::MAX).saturating_sub(self.ahead) }
    }

    // What is there.

    fn device(node: Node) -> u64 {
        if node.volume == 0 { device::RAM } else { device::HOME }
    }

    /// The numbers that tell a file from every other (`Stat::device` and
    /// `Stat::inode`).
    pub fn id(node: Node) -> FileId {
        (Files::device(node), node.object)
    }

    fn sockets_in(&self, directory: Node) -> u64 {
        self.sockets.get(&directory).map_or(0, |sockets| sockets.len() as u64)
    }

    fn stat_of(&self, node: Node, details: &Details) -> Stat {
        let is_dir = details.kind == Kind::Directory;
        let is_link = details.kind == Kind::Link;
        let read_only = self.volumes[node.volume].is_read_only();
        // Nobody may write what cannot be written. (A link has no
        // permissions of its own.)
        let kept_from = if read_only && !is_link { 0o222 } else { 0 };
        Stat {
            size: details.size + if is_dir { self.sockets_in(node) } else { 0 },
            is_dir,
            read_only,
            modified: self.local(details.modified),
            inode: node.object,
            device: Files::device(node),
            executable: details.is_executable(),
            char_device: false,
            socket: false,
            symlink: is_link,
            mode: u32::from(details.permissions()) & !kept_from,
            links: details.links,
            owner: details.owner,
            group: details.group,
            changed: self.local(details.changed),
            created: self.local(details.created),
        }
    }

    fn stat_of_socket(&self, directory: Node, socket: &Socket) -> Stat {
        Stat {
            modified: self.local(socket.modified),
            inode: SOCKETS | socket.id,
            device: Files::device(directory),
            socket: true,
            mode: socket.mode,
            links: 1,
            owner: socket.owner,
            group: socket.group,
            changed: self.local(socket.changed),
            created: self.local(socket.created),
            ..Stat::default()
        }
    }

    /// What is known of an open file.
    pub fn stat(&mut self, node: Node) -> Attempt<Stat> {
        let details = self.volumes[node.volume].attempt(|operation| operation.details(node.object))?;
        Ok(self.stat_of(node, &details))
    }

    /// What is known of what a path leads to.
    pub fn stat_at(&mut self, at: &Walked) -> Attempt<Stat> {
        match at.place {
            Place::Object { node, .. } => self.stat(node),
            Place::Socket { directory, .. } => {
                let socket = at.path.last().and_then(|name| self.sockets.get(&directory)?.get(name));
                Ok(self.stat_of_socket(directory, socket.ok_or(FsError::NotFound)?))
            }
            Place::Free { .. } | Place::Elsewhere => Err(FsError::NotFound.into()),
        }
    }

    /// Up to about `most` entries of a directory after a name, in the order
    /// of their names, and whether these are the last.
    pub fn list(&mut self, directory: Node, after: &str, most: usize) -> Attempt<(Vec<DirEntry>, bool)> {
        let found =
            self.volumes[directory.volume].attempt(|operation| operation.list(directory.object, after, most))?;
        let are_last = found.len() < most;
        let until = found.last().filter(|_| !are_last).map(|entry| entry.name.clone());
        let range = (Bound::Excluded(after), until.as_deref().map_or(Bound::Unbounded, Bound::Included));
        let sockets = self.sockets.get(&directory).filter(|_| until.as_deref().is_none_or(|until| until > after));
        let sockets = sockets.into_iter().flat_map(|sockets| sockets.range::<str, _>(range));
        let sockets = sockets.map(|(name, socket)| entry(name, &self.stat_of_socket(directory, socket)));
        let found = found.into_iter().map(|found| self.entry(directory.volume, &found));
        let mut entries: Vec<DirEntry> = listing::merge(found, sockets).collect();
        if let Some(home) = self.home.filter(|_| directory == TOP)
            && let Some(shown) = entries.iter_mut().find(|entry| entry.name == HOME)
        {
            *shown = entry(HOME, &self.stat(home)?);
        }
        Ok((entries, are_last))
    }

    fn entry(&self, volume: usize, found: &Entry) -> DirEntry {
        let node = Node { volume, object: found.object };
        let unknown = Stat {
            is_dir: found.kind == Kind::Directory,
            symlink: found.kind == Kind::Link,
            inode: found.object,
            ..Stat::default()
        };
        entry(&found.name, &found.details.as_ref().map_or(unknown, |details| self.stat_of(node, details)))
    }

    /// The path that a symbolic link holds.
    pub fn target(&mut self, at: &Walked) -> Attempt<String> {
        match at.place {
            Place::Object { node, kind: Kind::Link, .. } => {
                self.volumes[node.volume].attempt(|operation| operation.target(node.object))
            }
            Place::Free { .. } => Err(FsError::NotFound.into()),
            _ => Err(FsError::Invalid.into()),
        }
    }

    /// Bytes that the volume which has a place can hold, and how many are in
    /// use.
    pub fn space(&self, at: &Walked) -> (u64, u64) {
        let volume = match at.place {
            Place::Object { node, .. } => node.volume,
            Place::Socket { directory, .. } | Place::Free { directory } => directory.volume,
            Place::Elsewhere => 0,
        };
        let volume = &self.volumes[volume];
        // What was let go and is free after the next saves counts as free.
        let free = volume.home().free() + volume.home().held();
        let used = volume.home().blocks().saturating_sub(free);
        let block = BLOCK as u64;
        if volume.is_kept() || volume.is_read_only() {
            return (volume.home().blocks() * block, used * block);
        }
        (used * block + (self.memory)().min(free * block), used * block)
    }

    // Open files.

    /// Finds or makes the file to open by these `open_flags`, empties it if
    /// they say so, and [holds](Self::hold) it.
    pub fn open(&mut self, at: &Walked, flags: u32) -> Attempt<(Node, Stat)> {
        let has = |flag: u32| flags & flag != 0;
        let directory = match at.place {
            Place::Free { directory } if has(open_flags::CREATE) => Some(directory),
            Place::Free { .. } => return Err(FsError::NotFound.into()),
            _ if has(open_flags::CREATE) && has(open_flags::EXCLUSIVE) => return Err(FsError::Exists.into()),
            Place::Object { kind: Kind::Directory, .. } => return Err(FsError::IsDir.into()),
            Place::Object { kind: Kind::Link, .. } => return Err(FsError::Loop.into()),
            Place::Object { .. } => None,
            Place::Socket { .. } => return Err(FsError::IsSocket.into()),
            Place::Elsewhere => return Err(FsError::Invalid.into()),
        };
        let (node, details) = match (directory, at.place) {
            (Some(directory), _) => {
                let (name, volume) = (last(at)?, directory.volume);
                self.has_room(volume, 0, false)?;
                let made = self.volumes[volume].attempt(|operation| {
                    let object = operation.create(directory.object, name, Kind::File)?;
                    Ok((object, operation.details(object)?))
                })?;
                self.changed(volume, at.is_in_home());
                (Node { volume, object: made.0 }, made.1)
            }
            (None, Place::Object { node, .. }) => {
                let empties = has(open_flags::TRUNCATE);
                if empties {
                    self.volumes[node.volume].may_change()?;
                } else if has(open_flags::WRITE) && self.volumes[node.volume].is_read_only() {
                    return Err(FsError::ReadOnly.into());
                }
                let details = self.volumes[node.volume].attempt(|operation| {
                    if empties {
                        operation.resize(node.object, 0, 0)?;
                    }
                    operation.details(node.object)
                })?;
                self.changed(node.volume, empties && (at.is_in_home() || details.links > 1));
                (node, details)
            }
            _ => return Err(FsError::Invalid.into()),
        };
        self.hold(node);
        if !at.is_in_home() && details.links == 1 {
            self.elsewhere.insert(node);
        }
        Ok((node, self.stat_of(node, &details)))
    }

    /// Something has a file open: it stays, though no name leads to it.
    pub fn hold(&mut self, node: Node) {
        self.volumes[node.volume].hold(node.object);
    }

    /// Something that had it open closed it: whether that was the last.
    pub fn release(&mut self, node: Node) -> bool {
        let was_last = self.volumes[node.volume].release(node.object);
        if was_last {
            self.elsewhere.remove(&node);
        }
        was_last
    }

    /// Memory has a file's contents: it is as open as the file is, and the
    /// contents stay ([`take_kept`](Self::take_kept)).
    pub fn map(&mut self, node: Node) {
        self.hold(node);
        *self.mapped.entry(node).or_default() += 1;
    }

    /// Memory that had them is no more: whether nothing has the file open.
    pub fn unmap(&mut self, node: Node) -> bool {
        if let Some(count) = self.mapped.get_mut(&node) {
            *count -= 1;
            if *count == 0 {
                self.mapped.remove(&node);
            }
        }
        self.release(node)
    }

    /// The files that were given other contents while memory had theirs,
    /// each with the one that has them now. The caller has the latter's hold.
    pub fn take_kept(&mut self) -> Vec<(Node, Node)> {
        core::mem::take(&mut self.kept)
    }

    /// Up to `count` bytes of a file from `offset` on.
    pub fn read(&mut self, node: Node, offset: u64, count: usize) -> Attempt<Vec<u8>> {
        self.volumes[node.volume].attempt(|operation| operation.read(node.object, offset, count))
    }

    /// Writes into an open file at `offset`, or at its end if `appends`:
    /// where the bytes went.
    pub fn write(&mut self, node: Node, offset: u64, appends: bool, bytes: &[u8]) -> Attempt<u64> {
        self.has_room(node.volume, bytes.len() as u64, false)?;
        let at = self.volumes[node.volume].attempt(|operation| {
            let at = if appends { operation.details(node.object)?.size } else { offset };
            operation.write(node.object, at, bytes).map(|()| at)
        })?;
        self.changed(node.volume, !self.elsewhere.contains(&node));
        Ok(at)
    }

    /// Makes an open file so long. A large one is cut in turns, from its
    /// end: returns how long it is now, and until that is `size`, it is to
    /// be [asked for again](Self::go_on_later).
    pub fn resize(&mut self, node: Node, size: u64) -> Attempt<u64> {
        self.has_room(node.volume, 0, false)?;
        let now = self.volumes[node.volume].attempt(|operation| {
            operation.resize(node.object, size, RUNS)?;
            Ok(operation.details(node.object)?.size)
        })?;
        self.changed(node.volume, !self.elsewhere.contains(&node));
        Ok(now)
    }

    /// Says when an open file changed: now, for 0.
    pub fn set_modified(&mut self, node: Node, local: u64) -> Attempt<()> {
        let is_home = !self.elsewhere.contains(&node);
        self.set_time(node, local, is_home)
    }

    fn set_time(&mut self, node: Node, local: u64, is_home: bool) -> Attempt<()> {
        let time = self.time(local);
        self.has_room(node.volume, 0, false)?;
        let links = self.volumes[node.volume].attempt(|operation| {
            operation.set_modified(node.object, time)?;
            Ok(operation.details(node.object)?.links)
        })?;
        self.changed(node.volume, is_home || links > 1);
        Ok(())
    }

    /// The same of what a path leads to.
    pub fn set_modified_at(&mut self, at: &Walked, local: u64) -> Attempt<()> {
        if let Place::Object { node, .. } = at.place {
            return self.set_time(node, local, at.is_in_home());
        }
        let (time, now) = (self.time(local), (self.clock)());
        let socket = self.socket_mut(at)?;
        (socket.modified, socket.changed) = (time, now);
        Ok(())
    }

    /// Changes the permission bits, the owner and the group of an open file.
    pub fn set_attributes(&mut self, node: Node, changes: Attributes) -> Attempt<()> {
        let is_home = !self.elsewhere.contains(&node);
        self.set_those(node, changes, is_home)
    }

    fn set_those(&mut self, node: Node, changes: Attributes, is_home: bool) -> Attempt<()> {
        let mode = changes.mode.map(|mode| (mode & 0o7777) as u16);
        self.has_room(node.volume, 0, false)?;
        let links = self.volumes[node.volume].attempt(|operation| {
            operation.set_attributes(node.object, mode, changes.owner, changes.group)?;
            Ok(operation.details(node.object)?.links)
        })?;
        self.changed(node.volume, is_home || links > 1);
        Ok(())
    }

    /// The same of what a path leads to.
    pub fn set_attributes_at(&mut self, at: &Walked, changes: Attributes) -> Attempt<()> {
        if let Place::Object { node, .. } = at.place {
            return self.set_those(node, changes, at.is_in_home());
        }
        let now = (self.clock)();
        let socket = self.socket_mut(at)?;
        socket.mode = changes.mode.map_or(socket.mode, |mode| mode & 0o7777);
        socket.owner = changes.owner.unwrap_or(socket.owner);
        socket.group = changes.group.unwrap_or(socket.group);
        socket.changed = now;
        Ok(())
    }

    fn socket_mut(&mut self, at: &Walked) -> Result<&mut Socket, FsError> {
        let Place::Socket { directory, .. } = at.place else { return Err(FsError::NotFound) };
        let socket = at.path.last().and_then(|name| self.sockets.get_mut(&directory)?.get_mut(name));
        socket.ok_or(FsError::NotFound)
    }

    // Names.

    /// Makes an empty directory.
    pub fn make_directory(&mut self, at: &Walked) -> Attempt<()> {
        let (directory, name) = vacant(at)?;
        self.has_room(directory.volume, 0, false)?;
        self.volumes[directory.volume]
            .attempt(|operation| operation.create(directory.object, name, Kind::Directory).map(|_| ()))?;
        self.changed(directory.volume, at.is_in_home());
        Ok(())
    }

    /// Makes a symbolic link to `target`, whatever is there.
    pub fn make_link(&mut self, at: &Walked, target: &str) -> Attempt<()> {
        let (directory, name) = vacant(at)?;
        self.has_room(directory.volume, 0, false)?;
        self.volumes[directory.volume]
            .attempt(|operation| operation.create_link(directory.object, name, target).map(|_| ()))?;
        self.changed(directory.volume, at.is_in_home());
        Ok(())
    }

    /// Gives a socket its name.
    pub fn bind(&mut self, at: &Walked, id: u64) -> Attempt<()> {
        let (directory, name) = vacant(at)?;
        if self.volumes[directory.volume].is_read_only() {
            return Err(FsError::ReadOnly.into());
        }
        if CHANGE > (self.memory)() {
            return Err(FsError::NoSpace.into());
        }
        let now = (self.clock)();
        let socket = Socket { id, mode: 0o755, owner: 1000, group: 1000, modified: now, changed: now, created: now };
        self.sockets.entry(directory).or_default().insert(name.to_string(), socket);
        Ok(())
    }

    /// Takes a socket's name away: the socket.
    fn unbind(&mut self, directory: Node, name: &str) -> Option<Socket> {
        let sockets = self.sockets.get_mut(&directory)?;
        let socket = sockets.remove(name);
        if sockets.is_empty() {
            self.sockets.remove(&directory);
        }
        socket
    }

    fn is_open(&self, node: Node) -> bool {
        self.volumes[node.volume].is_held(node.object)
    }

    /// Takes a name away, and with the last what it led to: a file, a link,
    /// a socket or an empty directory.
    pub fn remove(&mut self, at: &Walked) -> Attempt<()> {
        let (directory, name) = at.name().ok_or(FsError::Denied)?;
        match at.place {
            Place::Object { node, .. } => {
                if self.sockets_in(node) > 0 {
                    return Err(FsError::NotEmpty.into());
                }
                let is_open = self.is_open(node);
                self.volumes[directory.volume].may_change()?;
                self.volumes[directory.volume]
                    .attempt(|operation| operation.unlink(directory.object, name, is_open))?;
                self.changed(directory.volume, at.is_in_home());
            }
            Place::Socket { .. } => {
                let socket = self.unbind(directory, name);
                self.unlinked.extend(socket.map(|socket| socket.id));
            }
            Place::Free { .. } | Place::Elsewhere => return Err(FsError::NotFound.into()),
        }
        Ok(())
    }

    /// Gives a file or a symbolic link one name more.
    pub fn link(&mut self, from: &Walked, to: &Walked) -> Attempt<()> {
        let node = match from.place {
            Place::Object { kind: Kind::Directory, .. } => return Err(FsError::IsDir.into()),
            Place::Object { node, .. } => node,
            Place::Free { .. } => return Err(FsError::NotFound.into()),
            // A socket has one name alone.
            Place::Socket { .. } => return Err(FsError::Denied.into()),
            Place::Elsewhere => return Err(FsError::CrossDevice.into()),
        };
        let (directory, name) = vacant(to)?;
        if node.volume != directory.volume {
            return Err(FsError::CrossDevice.into());
        }
        self.has_room(directory.volume, 0, false)?;
        self.volumes[directory.volume].attempt(|operation| operation.link(node.object, directory.object, name))?;
        if to.is_in_home() {
            self.elsewhere.remove(&node);
        }
        self.changed(directory.volume, to.is_in_home());
        Ok(())
    }

    /// Moves what is at one place to another. What is there already goes, if
    /// `replaces`: a file, a link or a socket for one of these, an empty
    /// directory for a directory.
    pub fn rename(&mut self, from: &Walked, to: &Walked, replaces: bool) -> Attempt<()> {
        let ((old, name), (new, new_name)) = match (from.name(), to.name()) {
            (Some(from), Some(to)) => (from, to),
            _ => return Err(FsError::Denied.into()),
        };
        let kind = match from.place {
            Place::Object { kind, .. } => Some(kind),
            Place::Socket { .. } => None,
            Place::Free { .. } | Place::Elsewhere => return Err(FsError::NotFound.into()),
        };
        if old.volume != new.volume {
            return Err(FsError::CrossDevice.into());
        }
        if (old, name) == (new, new_name) {
            return Ok(());
        }
        let is_directory = kind == Some(Kind::Directory);
        let volume = &mut self.volumes[old.volume];
        volume.may_change()?;
        match (kind, to.place) {
            (Some(_), Place::Object { node, kind: there, .. }) => {
                if replaces && is_directory && there == Kind::Directory && self.sockets_in(node) > 0 {
                    return Err(FsError::NotEmpty.into());
                }
                let is_open = self.is_open(node);
                self.volumes[old.volume].attempt(|operation| {
                    operation.rename((old.object, name), (new.object, new_name), replaces, is_open)
                })?;
            }
            (_, Place::Socket { .. }) if !replaces => return Err(FsError::Exists.into()),
            (Some(Kind::Directory), Place::Socket { .. }) => return Err(FsError::NotDir.into()),
            (Some(_), place) => {
                volume
                    .attempt(|operation| operation.rename((old.object, name), (new.object, new_name), false, false))?;
                if let Place::Socket { id, .. } = place {
                    self.unbind(new, new_name);
                    self.unlinked.push(id);
                }
            }
            (None, there) => {
                match there {
                    Place::Object { .. } if !replaces => return Err(FsError::Exists.into()),
                    Place::Object { kind: Kind::Directory, .. } => return Err(FsError::IsDir.into()),
                    Place::Object { .. } => self.remove(to)?,
                    Place::Socket { id, .. } => self.unlinked.push(id),
                    Place::Free { .. } | Place::Elsewhere => {}
                }
                let Some(socket) = self.unbind(old, name) else { return Err(FsError::NotFound.into()) };
                self.sockets.entry(new).or_default().insert(new_name.to_string(), socket);
                return Ok(());
            }
        }
        if to.is_in_home() {
            match from.place {
                // Any of them may have been in it.
                Place::Object { kind: Kind::Directory, .. } => self.elsewhere.clear(),
                Place::Object { node, .. } => _ = self.elsewhere.remove(&node),
                _ => {}
            }
        }
        self.changed(old.volume, from.is_in_home() || to.is_in_home());
        Ok(())
    }

    // Whole files.

    /// The file at a place that is to have other contents, if there is one.
    fn to_replace(at: &Walked) -> Result<Option<Node>, FsError> {
        match at.place {
            Place::Object { node, kind: Kind::File, .. } => Ok(Some(node)),
            Place::Object { kind: Kind::Link, .. } => Err(FsError::Loop),
            Place::Object { .. } => Err(FsError::IsDir),
            Place::Free { .. } => Ok(None),
            Place::Socket { .. } => Err(FsError::IsSocket),
            Place::Elsewhere => Err(FsError::Invalid),
        }
    }

    /// Makes a file that has no name yet, and holds it.
    fn make_unnamed(&mut self, volume: usize) -> Attempt<Node> {
        let object = self.volumes[volume].attempt(|operation| operation.create_unnamed())?;
        let unnamed = Node { volume, object };
        self.hold(unnamed);
        Ok(unnamed)
    }

    /// Gives a file these `size` bytes, or makes one that has them.
    pub fn write_whole(
        &mut self,
        at: &Walked,
        size: u64,
        source: Source,
        progress: &mut Option<Progress>,
    ) -> Attempt<()> {
        let there = Files::to_replace(at)?;
        let (directory, name) = at.name().ok_or(FsError::IsDir)?;
        let volume = directory.volume;
        let is_begun = matches!(progress, Some(Progress::Writing { .. }));
        self.has_room(volume, if is_begun { size.min(PIECE as u64) } else { size }, !is_begun)?;
        let is_mapped = there.is_some_and(|node| self.mapped.contains_key(&node));
        if size <= PIECE as u64 && !is_begun && !is_mapped {
            let bytes = source(self, 0, size as usize)?;
            let links = self.volumes[volume].attempt(|operation| match there {
                Some(node) => {
                    operation.replace(node.object, &bytes)?;
                    Ok(operation.details(node.object)?.links)
                }
                None => {
                    let object = operation.create(directory.object, name, Kind::File)?;
                    operation.write(object, 0, &bytes).map(|()| 1)
                }
            })?;
            self.changed(volume, at.is_in_home() || links > 1);
            return Ok(());
        }
        if !is_begun {
            let unnamed = self.make_unnamed(volume)?;
            self.abandon(progress.replace(Progress::Writing { source: None, unnamed, done: 0, size }));
        }
        let Some(Progress::Writing { unnamed, done, .. }) = progress else { return Err(FsError::Io.into()) };
        let unnamed = *unnamed;
        if *done < size {
            let bytes = source(self, *done, (size - *done).min(PIECE as u64) as usize)?;
            self.volumes[volume].attempt(|operation| operation.write(unnamed.object, *done, &bytes))?;
            *done += bytes.len() as u64;
            // (A source that has no more would never end.)
            return if bytes.is_empty() { Err(FsError::Io.into()) } else { self.go_on_later() };
        }
        let links = self.volumes[volume].attempt(|operation| match there {
            Some(node) => {
                if is_mapped {
                    operation.exchange(node.object, unnamed.object)?;
                } else {
                    operation.replace_with(node.object, unnamed.object)?;
                }
                Ok(operation.details(node.object)?.links)
            }
            None => operation.name(unnamed.object, directory.object, name).map(|()| 1),
        })?;
        if is_mapped && let Some(node) = there {
            self.hold(unnamed);
            self.kept.push((node, unnamed));
        }
        self.abandon(progress.take());
        self.changed(volume, at.is_in_home() || links > 1);
        Ok(())
    }

    /// Makes a file that has the contents of another. They share them until
    /// either changes, so it takes little time and no room.
    pub fn copy(&mut self, from: &Walked, to: &Walked, progress: &mut Option<Progress>) -> Attempt<()> {
        // It stays the one that was there first, whatever has its name since.
        let source = match progress {
            Some(Progress::Copying { source, .. } | Progress::Writing { source: Some(source), .. }) => *source,
            _ => Files::to_replace(from)?.ok_or(FsError::NotFound)?,
        };
        let (directory, name) = vacant(to)?;
        let volume = directory.volume;
        let (begun, tries) = match progress {
            Some(Progress::Copying { unnamed, block, tries, .. }) => (Some((*unnamed, *block)), *tries),
            _ => (None, 0),
        };
        // Those of another volume are written, and so are those that change
        // all the time.
        let is_written = matches!(progress, Some(Progress::Writing { .. }));
        if source.volume != volume || is_written || tries > TRIES {
            let size = match progress {
                Some(Progress::Writing { size, .. }) => *size,
                _ => self.volumes[source.volume].attempt(|operation| operation.details(source.object))?.size,
            };
            // It may have become shorter since: what is missing is zeros.
            let mut read = |files: &mut Files, at, count| {
                let mut bytes = files.read(source, at, count)?;
                bytes.resize(count, 0);
                Ok(bytes)
            };
            let done = self.write_whole(to, size, &mut read, progress);
            if let Some(Progress::Writing { source: its, .. }) = progress {
                *its = Some(source);
            }
            return done;
        }
        self.has_room(volume, 0, false)?;
        let shared = self.volumes[volume].attempt(|operation| {
            let (unnamed, block) = match begun {
                Some((unnamed, block)) => (unnamed.object, block),
                None => (operation.create_unnamed()?, 0),
            };
            let next = operation.share(source.object, unnamed, block, RUNS)?;
            if next.is_none() {
                operation.name(unnamed, directory.object, name)?;
            }
            Ok((unnamed, next))
        });
        match shared {
            Ok((_, None)) => {
                self.abandon(progress.take());
                self.changed(volume, to.is_in_home());
                Ok(())
            }
            Ok((object, Some(next))) => {
                let unnamed = Node { volume, object };
                if begun.is_none() {
                    self.hold(unnamed);
                }
                *progress = Some(Progress::Copying { source, unnamed, block: next, tries });
                self.go_on_later()
            }
            // It changed meanwhile: all of it again.
            Err(Stop::Failed(FsError::Busy)) if begun.is_some() => {
                let unnamed = self.make_unnamed(volume)?;
                self.abandon(progress.replace(Progress::Copying { source, unnamed, block: 0, tries: tries + 1 }));
                self.go_on_later()
            }
            Err(stop) => Err(stop),
        }
    }

    /// Waits until everything that changed in `/home` so far is saved.
    pub fn sync(&mut self, progress: &mut Option<Progress>) -> Attempt<()> {
        if !matches!(progress, Some(Progress::Syncing(_))) {
            *progress = Some(Progress::Syncing(self.volumes.iter_mut().map(Volume::ask_save).collect()));
        }
        let Some(Progress::Syncing(saves)) = progress else { return Ok(()) };
        self.volumes.iter_mut().zip(saves).try_for_each(|(volume, save)| volume.is_saved(*save))
    }
}

/// The last name on the way.
fn last(at: &Walked) -> Result<&str, FsError> {
    at.path.last().map(String::as_str).ok_or(FsError::IsDir)
}

/// The directory and the name of a place where nothing is.
fn vacant(at: &Walked) -> Result<(Node, &str), FsError> {
    match at.place {
        Place::Free { directory } => Ok((directory, last(at)?)),
        Place::Elsewhere => Err(FsError::Invalid),
        _ => Err(FsError::Exists),
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/filesystem/files/tests.rs"]
mod tests;
