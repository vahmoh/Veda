// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What programs ask of the file systems by path (`vfs`).
//!
//! A request that has to wait is made again from its beginning
//! ([`Session::answer`]). So it first finds out all that it needs, and what
//! it changes, it changes last and at once.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use ipc::Bytes;
use proto::fs::{
    Attributes, DirEntry, DirPage, FsError, LOAN_SIZE, LOCK_OWNER_SIZE, MAX_DATAGRAM, MAX_IO, MAX_PLACES,
    MAX_SOCKET_NAME, PasswordError, Place as Allowed, SocketAddress, SocketDatagram, SocketPeer, Space, Stat, Trouble,
    open_flags, socket_kind, vfs,
};
use proto::init::ClientIdentity;
use proto::password::Password;
use runtime::object::{Channel, Handle, Vmo};
use runtime::println;

use filesystem::access::{self, Leader, PACKAGES, PRIVATE};
use filesystem::files::PIECE;
use filesystem::home::{Attempt, Kind, Stop};
use filesystem::loans::TakenBack;
use filesystem::view::{Reach, View};
use filesystem::walk::{Node, Place, Walked};
use filesystem::{DEV, HOME, SYSTEM, TMP, listing, paths, shared_memory};

use crate::dev::{self, Dev};
use crate::open::{Description, Opened};
use crate::relock::Change;
use crate::{Connection, Fs, Mount, Run, Target, memory_left, shm};

/// Files that a connection may have open by descriptor.
const MAX_FILES: usize = 256;
/// Entries of a directory that are looked at at once.
const ENTRIES: usize = 256;
/// A long file that changes while it is read is read again so often.
const TRIES: u32 = 3;
/// Refused paths of one confined connection that the log shows.
const LOGGED_REFUSALS: u32 = 8;
/// The most that a file of shared memory is made with.
const MAX_SHARED: u64 = 1 << 30;
/// The file systems listed in the root besides what it has, in the order of
/// their names.
const MOUNTS: [&str; 2] = [DEV, SYSTEM];

/// Who has a connection.
pub struct Client {
    pub who: ClientIdentity,
    /// What it has open by descriptor, and with which `open_flags`.
    pub files: BTreeMap<u32, (Target, u32)>,
    /// It gave up access to private directories (`vfs::renounce_private`).
    has_renounced: bool,
    /// What it reaches, if it is confined (`vfs::confine`).
    pub view: Option<View>,
    /// How often that refused it something, of which the log shows the first
    /// few.
    refusals: u32,
}

impl Client {
    pub fn new(who: ClientIdentity) -> Client {
        Client { who, files: BTreeMap::new(), has_renounced: false, view: None, refusals: 0 }
    }

    /// How its view reaches a path: wholly, if it is not confined.
    fn reach(&self, names: &[&str]) -> Reach {
        self.view.as_ref().map_or(Reach::Write, |view| view.reach(names))
    }

    /// It, as far as homes and private directories go, once links led it
    /// that `leader` may have made.
    fn access<'a>(&'a self, leader: Option<&'a Leader>) -> access::Client<'a> {
        let client = access::Client::new(self.who.service, &self.who.name, &self.who.home);
        let client = if self.has_renounced { client.renounced() } else { client };
        leader.map_or(client, |leader| client.led_by(leader))
    }

    /// Whether it may change what is at a path that it reaches.
    fn may_change(&self, names: &[&str], leader: Option<&Leader>) -> bool {
        // The installed packages are the package manager's to change.
        let is_kept_from = Mount::of(names).is_none() && !self.access(leader).may_change(names);
        self.reach(names) == Reach::Write && !is_kept_from
    }
}

/// A long file on its way into memory of its own, for whoever reads it
/// whole.
pub struct Reading {
    pub node: Node,
    memory: Vmo,
    done: u64,
    /// Its size, and when it changed, as this began.
    state: (u64, u64),
    tries: u32,
}

/// One request of a connection.
pub struct Session<'a> {
    pub fs: &'a mut Fs,
    pub run: &'a mut Run,
    /// The connection's number, which its loans are known by.
    pub id: u64,
    pub client: &'a mut Client,
    pub new_files: &'a mut Vec<Connection<Opened>>,
    /// The places its requests took back from other connections' views,
    /// which the service takes out of them (`vfs::take_back`).
    pub taken_back: &'a mut Vec<TakenBack>,
}

/// What an attempt found, if it was there.
fn found<T>(done: Attempt<T>) -> Attempt<Option<T>> {
    match done {
        Ok(found) => Ok(Some(found)),
        Err(Stop::Failed(_)) => Ok(None),
        Err(Stop::Wait) => Err(Stop::Wait),
    }
}

/// What a request needs of a file that it opens.
fn need_to_open(flags: u32) -> Reach {
    let changes = open_flags::WRITE | open_flags::CREATE | open_flags::TRUNCATE;
    if flags & changes != 0 { Reach::Write } else { Reach::Read }
}

/// Whether what is opened may be where a link of that name leads.
fn follows(flags: u32) -> bool {
    let is_new = flags & open_flags::CREATE != 0 && flags & open_flags::EXCLUSIVE != 0;
    flags & open_flags::NO_FOLLOW == 0 && !is_new
}

fn random<const N: usize>() -> Result<[u8; N], FsError> {
    let mut bytes = [0; N];
    runtime::object::try_random_bytes(&mut bytes).map_err(|_| FsError::Io)?;
    Ok(bytes)
}

impl Session<'_> {
    /// Attempts a request: what it answers, or that it has to wait.
    fn answer<T>(&mut self, work: impl FnOnce(&mut Self) -> Attempt<T>) -> Result<T, FsError> {
        let done = work(self);
        self.run.answer(done)
    }

    /// `error`, for what the connection's view refused it at `what`, for this
    /// reason: the log shows the first few.
    fn refuse(&mut self, what: &str, why: &str, error: FsError) -> FsError {
        self.client.refusals += 1;
        if self.client.refusals <= LOGGED_REFUSALS {
            let who = &self.client.who;
            println!("{} (process {}), confined, was refused {}: {}", who.name, who.koid, what, why);
        }
        error
    }

    /// The same of a path. What is not there at all is no refusal worth a
    /// line: a program looks for files that may be there.
    fn refuse_path(&mut self, path: &str, names: &[&str], why: &str, error: FsError) -> Attempt<FsError> {
        // (Nor is it looked for once the log shows no more.)
        if self.client.refusals < LOGGED_REFUSALS && self.fs.is_there(names)? {
            return Ok(self.refuse(path, why, error));
        }
        Ok(error)
    }

    /// Refuses a confined connection what no view reaches: abstract names of
    /// sockets.
    fn refuse_if_confined(&mut self, what: &str) -> Result<(), FsError> {
        if self.client.view.is_some() { Err(self.refuse(what, "it is confined", FsError::Denied)) } else { Ok(()) }
    }

    /// Refuses a path that the client does not reach as it `need`s to: where
    /// its view reaches nothing, nothing is there. Private directories, and
    /// others' homes, are denied.
    fn check(&mut self, path: &str, names: &[&str], need: Reach, leader: Option<&Leader>) -> Attempt<()> {
        let reach = self.client.reach(names);
        if reach < need {
            let (why, error) = match reach {
                Reach::None => ("not there for it", FsError::NotFound),
                _ => ("it may only read it", FsError::Denied),
            };
            return Err(self.refuse_path(path, names, why, error)?.into());
        }
        if Mount::of(names).is_none() {
            let access = self.client.access(leader);
            if !access.may_reach(names) || need == Reach::Write && !access.may_change(names) {
                return Err(FsError::Denied.into());
            }
        }
        Ok(())
    }

    /// Goes where a path leads, as far as the client may: to look, to read
    /// or to change. That is asked of the path that it gave, of every place
    /// on the way once a link led on, and of where it ends.
    fn go(&mut self, path: &str, need: Reach, follows: bool) -> Attempt<Walked> {
        let names = paths::components(path)?;
        self.check(path, &names, need, None)?;
        if Mount::of(&names).is_some() {
            return Ok(Walked::elsewhere(&names));
        }
        let client = &*self.client;
        let may_pass = |names: &[&str], leader: &Leader| {
            if client.reach(names) == Reach::None {
                return Err(FsError::NotFound);
            }
            let may_reach = Mount::of(names).is_some() || client.access(Some(leader)).may_reach(names);
            if may_reach { Ok(()) } else { Err(FsError::Denied) }
        };
        let at = self.fs.files.walk(&names, follows, &may_pass)?;
        if at.leader.is_some() {
            self.check(path, &at.names(), need, at.leader.as_ref())?;
        }
        Ok(at)
    }

    /// Whether the client may change what is where this path led.
    fn may_change(&self, path: &str, at: &Walked) -> bool {
        let is_given = paths::components(path).is_ok_and(|names| self.client.reach(&names) == Reach::Write);
        is_given && self.client.may_change(&at.names(), at.leader.as_ref())
    }

    /// Whether something stays where it is for the client.
    fn keeps(&self, at: &Walked) -> bool {
        Mount::of(&at.names()).is_none() && self.client.access(at.leader.as_ref()).keeps(&at.names())
    }

    /// Where links at a path lead, if there are any and the client may follow
    /// them.
    fn led(&mut self, path: &str) -> Attempt<Option<Walked>> {
        let at = found(self.go(path, Reach::Through, true))?;
        Ok(at.filter(|at| at.leader.is_some()))
    }

    // What the client sees.

    /// How many entries a listing of a directory shows the client, which has
    /// `size`: the root has the other file systems too, private directories
    /// and others' homes are hidden, and on the way to the places of a view
    /// only what leads on is there.
    fn size_seen(&mut self, names: &[&str], size: u64, leader: Option<&Leader>) -> Attempt<u64> {
        let is_there = |fs: &mut Fs, name: &str| Ok::<_, Stop>(u64::from(fs.is_there(&[names, &[name]].concat())?));
        let client = &*self.client;
        if client.reach(names) == Reach::Through
            && let Some(view) = &client.view
        {
            return view.leading_on(names).into_iter().map(|name| is_there(self.fs, name)).sum();
        }
        let access = client.access(leader);
        Ok(match (names, access.home) {
            ([], _) => size + MOUNTS.len() as u64,
            ([HOME], Some(home)) => {
                let own = if home.is_empty() { 0 } else { is_there(self.fs, home)? };
                own + is_there(self.fs, PACKAGES)?
            }
            ([HOME | TMP], _) if !access.service => size.saturating_sub(is_there(self.fs, PRIVATE)?),
            ([HOME | TMP, PRIVATE], _) if access.service => is_there(self.fs, access.name)?,
            _ => size,
        })
    }

    /// Some of the entries that a directory has after a name, and whether
    /// that is the rest of them.
    fn entries(&mut self, at: &Walked, after: &str, most: usize) -> Attempt<(Vec<DirEntry>, bool)> {
        let names = at.names();
        if self.client.reach(&names) == Reach::Through {
            if !self.fs.stat_at(at)?.is_dir {
                return Err(FsError::NotDir.into());
            }
            let leading = self.client.view.iter().flat_map(|view| view.leading_on(&names));
            let mut entries = Vec::new();
            for name in leading.filter(|name| *name > after) {
                let stat = found(self.fs.look(&[&names[..], &[name]].concat()))?;
                entries.extend(stat.map(|stat| listing::entry(name, &stat)));
            }
            return Ok((entries, true));
        }
        let entries: Vec<DirEntry> = match Mount::of(&names) {
            Some(Mount::System(inside)) => {
                let files = &self.fs.image.files;
                files.entries_after(files.find(inside)?, after)?.take(most).collect()
            }
            Some(Mount::Dev(inside)) => {
                if Dev::find(inside)?.is_some() {
                    return Err(FsError::NotDir.into());
                }
                let shared = listing::entry(dev::SHM, &self.fs.shm.stat(None)?);
                let entries = listing::merge(Dev::list().into_iter(), core::iter::once(shared));
                return Ok((entries.filter(|entry| *entry.name > *after).collect(), true));
            }
            Some(Mount::Memory(inside)) => {
                if self.fs.shm.find(inside)?.is_some() {
                    return Err(FsError::NotDir.into());
                }
                self.fs.shm.entries_after(after).take(most).collect()
            }
            None => {
                let directory = match at.place {
                    Place::Object { node, kind: Kind::Directory, .. } => node,
                    Place::Free { .. } => return Err(FsError::NotFound.into()),
                    _ => return Err(FsError::NotDir.into()),
                };
                let (entries, are_last) = self.fs.files.list(directory, after, most)?;
                if !names.is_empty() {
                    return Ok((entries, are_last));
                }
                let until = entries.last().filter(|_| !are_last).map(|last| last.name.clone());
                let mut mounts = Vec::new();
                for name in MOUNTS {
                    if name > after && until.as_deref().is_none_or(|until| name <= until) {
                        mounts.push(listing::entry(name, &self.fs.look(&[name])?));
                    }
                }
                return Ok((listing::merge(entries.into_iter(), mounts.into_iter()).collect(), are_last));
            }
        };
        let are_last = entries.len() < most;
        Ok((entries, are_last))
    }

    /// An entry of a directory as the client sees it, if it does.
    fn seen(&mut self, at: &Walked, mut entry: DirEntry) -> Attempt<Option<DirEntry>> {
        let (directory, leader) = (at.names(), at.leader.as_ref());
        let path = [&directory[..], &[entry.name.as_str()]].concat();
        let is_hidden =
            Mount::of(&directory).is_none() && !self.client.access(leader).sees(&directory, path[directory.len()]);
        if is_hidden || self.client.reach(&path) == Reach::None {
            return Ok(None);
        }
        let may_change = entry.symlink || self.client.may_change(&path, leader);
        let size = if entry.is_dir { self.size_seen(&path, entry.size, leader)? } else { entry.size };
        entry.size = size;
        entry.mode &= if may_change { !0 } else { !0o222 };
        Ok(Some(entry))
    }

    fn stat_path(&mut self, path: &str, follows: bool) -> Attempt<Stat> {
        let at = self.go(path, Reach::Through, follows)?;
        let mut stat = self.fs.stat_at(&at)?;
        if stat.is_dir {
            stat.size = self.size_seen(&at.names(), stat.size, at.leader.as_ref())?;
        }
        // It is told what it may do. (A link has no permissions of its own.)
        if !stat.symlink && !self.may_change(path, &at) {
            stat.read_only = true;
            stat.mode &= !0o222;
        }
        Ok(stat)
    }

    // Changes.

    fn move_path(&mut self, from: &str, to: &str, replaces: bool) -> Attempt<()> {
        let from = self.go(from, Reach::Write, false)?;
        let to = self.go(to, Reach::Write, false)?;
        match (Mount::of(&from.names()), Mount::of(&to.names())) {
            (Some(Mount::Memory(from)), Some(Mount::Memory(to))) => Ok(self.fs.shm.rename(from, to, replaces)?),
            (None, None) if self.keeps(&from) || replaces && self.keeps(&to) => Err(FsError::Denied.into()),
            (None, None) => self.fs.files.rename(&from, &to, replaces),
            (Some(Mount::System(_)), Some(Mount::System(_))) | (Some(Mount::Dev(_)), Some(Mount::Dev(_))) => {
                Err(FsError::ReadOnly.into())
            }
            _ => Err(FsError::CrossDevice.into()),
        }
    }

    /// Why nothing can be made at a place in another file system.
    fn cannot_make(&mut self, at: &Walked) -> FsError {
        if self.fs.stat_at(at).is_ok() { FsError::Exists } else { FsError::ReadOnly }
    }

    /// The socket at `to`: at its path (`Refused` for something else there,
    /// as Linux has it), or with its abstract name, of the type `kind`
    /// (`Refused` for none).
    fn socket_at(&mut self, to: &SocketAddress, kind: u32) -> Attempt<u64> {
        if to.is_abstract() {
            self.refuse_if_confined("an abstract socket name")?;
            return Ok(self.fs.sockets.find_abstract(kind, &to.abstract_name.0)?);
        }
        // Reaching a socket to connect or send is changing it, as for
        // OpenBSD's `unveil`.
        let at = self.go(&to.path, Reach::Write, true)?;
        match at.place {
            Place::Socket { id, .. } => Ok(id),
            Place::Object { .. } => Err(FsError::Refused.into()),
            Place::Free { .. } => Err(FsError::NotFound.into()),
            Place::Elsewhere => self.fs.stat_at(&at).and(Err(FsError::Refused.into())),
        }
    }

    // Whole files.

    /// Copies a shared memory object into memory of its own.
    fn copy_of_memory(&self, id: shared_memory::Id) -> Result<(Vmo, u64), FsError> {
        let size = self.fs.shm.size(id)?;
        let copy = self.fs.new_memory(size)?;
        let mut at = 0;
        while at < size {
            let piece = self.fs.shm.read(id, at, MAX_IO as usize)?;
            if piece.is_empty() {
                break;
            }
            copy.write(at as usize, &piece).map_err(|_| FsError::NoSpace)?;
            at += piece.len() as u64;
        }
        Ok((copy, size))
    }

    /// Goes on reading a long file.
    fn read_on(&mut self) -> Attempt<(Vmo, u64)> {
        let piece = self.fs.piece() as u64;
        let Some(reading) = &mut self.run.reading else { return Err(FsError::Io.into()) };
        let stat = self.fs.files.stat(reading.node)?;
        if (stat.size, stat.changed) != reading.state && reading.tries < TRIES {
            // It changed meanwhile: all of it again.
            let memory = self.fs.new_memory(stat.size)?;
            let state = (stat.size, stat.changed);
            *reading = Reading { memory, done: 0, state, tries: reading.tries + 1, ..*reading };
        }
        let (at, size) = (reading.done, reading.state.0);
        if at < size {
            let bytes = self.fs.files.read(reading.node, at, (size - at).min(piece) as usize)?;
            reading.memory.write(at as usize, &bytes).map_err(|_| FsError::NoSpace)?;
            // (If it has become shorter, the rest is zeros.)
            reading.done = if bytes.is_empty() { size } else { at + bytes.len() as u64 };
        }
        if reading.done < size {
            return self.fs.files.go_on_later();
        }
        let Some(reading) = self.run.reading.take() else { return Err(FsError::Io.into()) };
        self.fs.release(Target::File(reading.node));
        Ok((reading.memory, size))
    }

    /// Writes new contents into a shared memory object, which is made if it
    /// is not there.
    fn write_memory(&mut self, inside: &[&str], data: &Vmo, len: u64) -> Result<(), FsError> {
        if len > MAX_SHARED {
            return Err(FsError::NoSpace);
        }
        self.fs.memory_for(len)?;
        let flags = open_flags::WRITE | open_flags::CREATE | open_flags::TRUNCATE;
        let id = self.fs.shm.open(inside, flags, shm::Memory::new)?;
        let mut piece = alloc::vec![0; len.min(MAX_IO.into()) as usize];
        let mut at = 0;
        while at < len {
            let count = (len - at).min(piece.len() as u64) as usize;
            data.read(at as usize, &mut piece[..count]).map_err(|_| FsError::Invalid)?;
            self.fs.shm.write(id, at, false, &piece[..count])?;
            at += count as u64;
        }
        Ok(())
    }
}

impl vfs::Server for Session<'_> {
    fn open(&mut self, path: String, flags: u32) -> Result<u32, FsError> {
        self.answer(|me| {
            let at = me.go(&path, need_to_open(flags), follows(flags))?;
            // Devices and shared memory objects open as files of their own
            // (`open_file`).
            if matches!(Mount::of(&at.names()), Some(Mount::Dev(_) | Mount::Memory(_))) {
                return Err(FsError::Invalid.into());
            }
            if me.client.files.len() >= MAX_FILES {
                return Err(FsError::TooMany.into());
            }
            let (target, _) = me.fs.open(&at, flags)?;
            let number = (1..).find(|number| !me.client.files.contains_key(number)).unwrap_or(0);
            me.client.files.insert(number, (target, flags));
            Ok(number)
        })
    }

    fn close(&mut self, fd: u32) -> Result<(), FsError> {
        let (target, _) = self.client.files.remove(&fd).ok_or(FsError::BadFd)?;
        self.fs.release(target);
        Ok(())
    }

    fn read(&mut self, fd: u32, offset: u64, len: u32) -> Result<Bytes, FsError> {
        let &(target, _) = self.client.files.get(&fd).ok_or(FsError::BadFd)?;
        self.answer(|me| me.fs.read(target, offset, len).map(Bytes))
    }

    fn write(&mut self, fd: u32, offset: u64, data: Bytes) -> Result<u32, FsError> {
        let &(target, flags) = self.client.files.get(&fd).ok_or(FsError::BadFd)?;
        if flags & open_flags::WRITE == 0 {
            return Err(FsError::BadFd);
        }
        let appends = flags & open_flags::APPEND != 0;
        self.answer(|me| me.fs.write(target, offset, appends, &data.0).map(|_| data.0.len() as u32))
    }

    fn stat(&mut self, path: String) -> Result<Stat, FsError> {
        self.answer(|me| me.stat_path(&path, true))
    }

    fn read_dir_page(&mut self, path: String, after: String, max: u32) -> Result<DirPage, FsError> {
        self.answer(|me| {
            let at = me.go(&path, Reach::Through, true)?;
            let most = if max == 0 { ENTRIES } else { ENTRIES.min(max as usize) };
            let mut after = after;
            loop {
                let (entries, are_last) = me.entries(&at, &after, most)?;
                let last = entries.last().map(|last| last.name.clone());
                let mut seen = Vec::new();
                for entry in entries {
                    seen.extend(me.seen(&at, entry)?);
                }
                match last {
                    // There may be something for the client further on.
                    Some(last) if seen.is_empty() && !are_last => after = last,
                    _ => {
                        let mut page = listing::page(seen.into_iter(), max);
                        page.more |= !are_last;
                        return Ok(page);
                    }
                }
            }
        })
    }

    fn mkdir(&mut self, path: String) -> Result<(), FsError> {
        self.answer(|me| {
            let at = me.go(&path, Reach::Write, false)?;
            if at.place == Place::Elsewhere {
                return Err(me.cannot_make(&at).into());
            }
            me.fs.files.make_directory(&at)
        })
    }

    fn remove(&mut self, path: String) -> Result<(), FsError> {
        self.answer(|me| {
            let at = me.go(&path, Reach::Write, false)?;
            match Mount::of(&at.names()) {
                Some(Mount::Memory(inside)) => Ok(me.fs.shm.unlink(inside)?),
                Some(_) => Err(FsError::ReadOnly.into()),
                None if me.keeps(&at) => Err(FsError::Denied.into()),
                None => me.fs.files.remove(&at),
            }
        })
    }

    fn rename(&mut self, from: String, to: String) -> Result<(), FsError> {
        self.answer(|me| me.move_path(&from, &to, false))
    }

    fn read_file(&mut self, path: String) -> Result<(Vmo, u64), FsError> {
        self.answer(|me| {
            if me.run.reading.is_some() {
                return me.read_on();
            }
            let at = me.go(&path, Reach::Read, true)?;
            match Mount::of(&at.names()) {
                // The system image's bytes go as they are, its pages; others
                // in a copy of their own.
                Some(Mount::System(inside)) => {
                    let files = &me.fs.image.files;
                    let bytes = files.contents(files.find(inside)?)?;
                    if let Some(memory) = me.fs.image.pages_of(bytes) {
                        return Ok((memory, bytes.len() as u64));
                    }
                    let copy = me.fs.new_memory(bytes.len() as u64)?;
                    copy.write(0, bytes).map_err(|_| FsError::NoSpace)?;
                    return Ok((copy, bytes.len() as u64));
                }
                Some(Mount::Memory(inside)) => {
                    let id = me.fs.shm.find(inside)?.ok_or(FsError::IsDir)?;
                    return Ok(me.copy_of_memory(id)?);
                }
                Some(Mount::Dev(_)) => return Err(FsError::Invalid.into()),
                None => {}
            }
            let node = match at.place {
                Place::Object { node, kind: Kind::File, .. } => node,
                Place::Object { .. } => return Err(FsError::IsDir.into()),
                Place::Socket { .. } => return Err(FsError::IsSocket.into()),
                Place::Free { .. } | Place::Elsewhere => return Err(FsError::NotFound.into()),
            };
            let stat = me.fs.files.stat(node)?;
            if stat.size <= PIECE as u64 {
                let bytes = me.fs.files.read(node, 0, PIECE)?;
                let copy = me.fs.new_memory(bytes.len() as u64)?;
                copy.write(0, &bytes).map_err(|_| FsError::NoSpace)?;
                return Ok((copy, bytes.len() as u64));
            }
            let memory = me.fs.new_memory(stat.size)?;
            me.fs.files.hold(node);
            me.run.reading = Some(Reading { node, memory, done: 0, state: (stat.size, stat.changed), tries: 0 });
            me.read_on()
        })
    }

    fn write_file(&mut self, path: String, data: Vmo, len: u64) -> Result<(), FsError> {
        let done = self.answer(|me| {
            let at = me.go(&path, Reach::Write, true)?;
            if data.size().map_or(0, |size| size as u64) < len {
                return Err(FsError::Invalid.into());
            }
            match Mount::of(&at.names()) {
                Some(Mount::Memory(inside)) => return Ok(me.write_memory(inside, &data, len)?),
                Some(_) => return Err(FsError::ReadOnly.into()),
                None => {}
            }
            let mut source = |_: &mut _, at, count| {
                let mut bytes = alloc::vec![0; count];
                data.read(at as usize, &mut bytes).map_err(|_| FsError::Invalid)?;
                Ok(bytes)
            };
            me.fs.files.write_whole(&at, len, &mut source, &mut me.run.progress)?;
            me.fs.keep_replaced();
            Ok(())
        });
        if self.run.is_waiting {
            self.run.handles.push(data.0);
        }
        done
    }

    fn truncate(&mut self, fd: u32, len: u64) -> Result<(), FsError> {
        let &(target, flags) = self.client.files.get(&fd).ok_or(FsError::BadFd)?;
        if flags & open_flags::WRITE == 0 {
            return Err(FsError::BadFd);
        }
        self.answer(|me| me.fs.resize(target, len))
    }

    /// A confined connection's returns at once: what it changes is saved as
    /// anything is, and it cannot have the disk write when it likes. The
    /// databases it commits with `fsync` (the browser's network process's)
    /// go on, as a save holds every write up to a moment, in order: a crash
    /// leaves them as one at that moment would.
    fn sync(&mut self) -> Result<(), FsError> {
        if self.client.view.is_some() {
            return Ok(());
        }
        self.answer(|me| me.fs.files.sync(&mut me.run.progress))
    }

    fn space(&mut self, path: String) -> Result<Space, FsError> {
        self.answer(|me| {
            let at = me.go(&path, Reach::Through, true)?;
            me.fs.stat_at(&at)?;
            Ok(match Mount::of(&at.names()) {
                Some(Mount::Dev(_)) => Space { total: 0, used: 0, persistent: false },
                Some(Mount::Memory(_)) => {
                    let used = me.fs.shm.bytes();
                    Space { total: used + memory_left(), used, persistent: false }
                }
                Some(Mount::System(_)) => {
                    let bytes = me.fs.image.files.bytes();
                    Space { total: bytes, used: bytes, persistent: true }
                }
                None => {
                    let (total, used) = me.fs.files.space(&at);
                    Space { total, used, persistent: at.is_in_home() && me.fs.is_home_kept }
                }
            })
        })
    }

    fn open_file(&mut self, path: String, flags: u32) -> Result<(Channel, Stat), FsError> {
        let owner = self.client.who.koid;
        self.fs.connections.admit(owner)?;
        let opened = self.answer(|me| {
            let at = me.go(&path, need_to_open(flags), follows(flags))?;
            // What the client may change by the file's path, it may change
            // through the file once open (its time, `file::set_modified`).
            let may_touch = me.may_change(&path, &at);
            let (ours, theirs) = Channel::create().map_err(|_| FsError::NoSpace)?;
            let (target, stat) = me.fs.open(&at, flags)?;
            me.fs.next_open += 1;
            let file = Opened::new(Description::new(me.fs.next_open, target, flags, owner, may_touch));
            me.new_files.push(Connection::new(ours, file));
            Ok((theirs, stat))
        });
        if opened.is_err() {
            self.fs.connections.release(owner);
        }
        opened
    }

    fn replace(&mut self, from: String, to: String) -> Result<(), FsError> {
        self.answer(|me| me.move_path(&from, &to, true))
    }

    fn set_modified(&mut self, path: String, modified: u64) -> Result<(), FsError> {
        self.answer(|me| {
            let at = me.go(&path, Reach::Write, true)?;
            match Mount::of(&at.names()) {
                Some(Mount::Memory(inside)) => {
                    let id = me.fs.shm.find(inside)?.ok_or(FsError::ReadOnly)?;
                    Ok(me.fs.shm.set_modified(id, modified)?)
                }
                Some(_) => Err(FsError::ReadOnly.into()),
                None => me.fs.files.set_modified_at(&at, modified),
            }
        })
    }

    fn copy_file(&mut self, from: String, to: String) -> Result<(), FsError> {
        self.answer(|me| {
            let from = me.go(&from, Reach::Read, true)?;
            let to = me.go(&to, Reach::Write, true)?;
            // What is in a shared memory object is no file's to share.
            let bytes = match Mount::of(&from.names()) {
                Some(Mount::Dev(_) | Mount::Memory(_)) => return Err(FsError::Invalid.into()),
                Some(Mount::System(inside)) => Some(me.fs.image.files.contents(me.fs.image.files.find(inside)?)?),
                None => None,
            };
            match Mount::of(&to.names()) {
                Some(Mount::Memory(_)) => return Err(FsError::Invalid.into()),
                Some(_) => return Err(me.cannot_make(&to).into()),
                None if !matches!(to.place, Place::Free { .. }) => return Err(FsError::Exists.into()),
                None => {}
            }
            let Some(bytes) = bytes else { return me.fs.files.copy(&from, &to, &mut me.run.progress) };
            let mut source = |_: &mut _, at: u64, count: usize| Ok(bytes[at as usize..][..count].to_vec());
            me.fs.files.write_whole(&to, bytes.len() as u64, &mut source, &mut me.run.progress)
        })
    }

    fn renounce_private(&mut self) -> Result<(), FsError> {
        self.client.has_renounced = true;
        Ok(())
    }

    fn confine(&mut self, view: Vec<Allowed>) -> Result<(), FsError> {
        self.answer(|me| {
            // The places it borrowed stay, and count.
            let borrowed = me.client.view.as_ref().map_or(0, View::borrowed);
            if view.len() + borrowed > MAX_PLACES || view.iter().any(|place| !place.path.starts_with('/')) {
                return Err(FsError::Invalid.into());
            }
            let (mut places, mut led) = (Vec::new(), Vec::new());
            for place in &view {
                places.push((paths::components(&place.path)?, place.write));
                led.extend(me.led(&place.path)?.map(|at| (at, place.write)));
            }
            let mut view = View::new(places);
            led.iter().for_each(|(at, may_change)| view.lead(&at.names(), *may_change));
            let Some(old) = &mut me.client.view else {
                me.client.view = Some(view);
                return Ok(());
            };
            // Again, only narrower than its own places: what it borrowed
            // stays its lender's to take back.
            if old.confine(view) { Ok(()) } else { Err(FsError::Denied.into()) }
        })
    }

    fn lend(&mut self, path: String) -> Result<Bytes, FsError> {
        if !path.starts_with('/') {
            return Err(FsError::Invalid);
        }
        // A confined connection lends nothing: a sandboxed program hands on
        // no part of its sandbox.
        if self.client.view.is_some() {
            return Err(self.refuse(&path, "it may not lend", FsError::Denied));
        }
        self.answer(|me| {
            // Nor is a home lent whole, or what holds it.
            let names = paths::components(&path)?;
            if access::unlendable(&names) {
                return Err(FsError::Denied.into());
            }
            let at = me.go(&path, Reach::Read, true)?;
            let led = at.leader.is_some().then(|| at.names());
            if led.as_deref().is_some_and(access::unlendable) {
                return Err(FsError::Denied.into());
            }
            me.fs.stat_at(&at)?;
            let secret = random::<LOAN_SIZE>()?;
            me.fs.loans.lend(me.id, (&names, led.as_deref()), secret, runtime::time::now_ns())?;
            Ok(Bytes(secret.to_vec()))
        })
    }

    fn borrow(&mut self, path: String, loan: Bytes) -> Result<(), FsError> {
        if !path.starts_with('/') || loan.0.len() != LOAN_SIZE {
            return Err(FsError::Invalid);
        }
        let names = paths::components(&path)?;
        // A full view takes no more places, and leaves the loan untaken.
        let view = self.client.view.as_ref();
        if view.is_some_and(|view| view.len() >= MAX_PLACES && view.would_borrow(&names)) {
            return Err(FsError::TooMany);
        }
        let Some(taken) = self.fs.loans.take(&loan.0, &names, runtime::time::now_ns()) else {
            return self.answer(|me| {
                if me.client.view.is_none() {
                    return Err(FsError::Denied.into());
                }
                Err(me.refuse_path(&path, &names, "no such loan", FsError::Denied)?.into())
            });
        };
        // Its lender may take back the place it adds; one the connection
        // reaches anyway is only taken.
        if let Some(view) = &mut self.client.view
            && view.borrow(&names, taken.led().as_deref(), taken.id())
        {
            self.fs.loans.hold(taken, self.id);
            let who = &self.client.who;
            println!("{} (process {}), confined, was lent {} to read", who.name, who.koid, path);
        }
        Ok(())
    }

    fn take_back(&mut self, loan: Bytes) -> Result<(), FsError> {
        if loan.0.len() != LOAN_SIZE {
            return Err(FsError::Invalid);
        }
        // The service takes the place out of its borrower's view before it
        // reads another request.
        self.taken_back.extend(self.fs.loans.take_back(self.id, &loan.0));
        Ok(())
    }

    fn link(&mut self, from: String, to: String) -> Result<(), FsError> {
        self.answer(|me| {
            // Whoever has another name of a file may change it by that.
            let from = me.go(&from, Reach::Write, false)?;
            let to = me.go(&to, Reach::Write, false)?;
            match (Mount::of(&from.names()), Mount::of(&to.names())) {
                (Some(Mount::Memory(from)), Some(Mount::Memory(to))) => Ok(me.fs.shm.link(from, to)?),
                (None, None) => me.fs.files.link(&from, &to),
                (Some(Mount::System(_)), Some(Mount::System(_))) | (Some(Mount::Dev(_)), Some(Mount::Dev(_))) => {
                    Err(me.cannot_make(&to).into())
                }
                _ => Err(FsError::CrossDevice.into()),
            }
        })
    }

    fn symlink(&mut self, target: String, path: String) -> Result<(), FsError> {
        self.answer(|me| {
            let at = me.go(&path, Reach::Write, false)?;
            if at.place == Place::Elsewhere {
                return Err(me.cannot_make(&at).into());
            }
            me.fs.files.make_link(&at, &target)
        })
    }

    fn read_link(&mut self, path: String) -> Result<String, FsError> {
        self.answer(|me| {
            let at = me.go(&path, Reach::Through, false)?;
            if at.place == Place::Elsewhere {
                return me.fs.stat_at(&at).and(Err(FsError::Invalid.into()));
            }
            me.fs.files.target(&at)
        })
    }

    fn stat_link(&mut self, path: String) -> Result<Stat, FsError> {
        self.answer(|me| me.stat_path(&path, false))
    }

    fn stat_open(&mut self, fd: u32) -> Result<Stat, FsError> {
        let &(target, _) = self.client.files.get(&fd).ok_or(FsError::BadFd)?;
        self.answer(|me| me.fs.stat(target))
    }

    fn set_attributes(&mut self, path: String, follow: bool, changes: Attributes) -> Result<(), FsError> {
        self.answer(|me| {
            let at = me.go(&path, Reach::Write, follow)?;
            match Mount::of(&at.names()) {
                Some(Mount::System(_)) => Err(FsError::ReadOnly.into()),
                // They have none that could change.
                Some(_) => me.fs.stat_at(&at).map(|_| ()),
                None => me.fs.files.set_attributes_at(&at, changes),
            }
        })
    }

    fn trouble(&mut self) -> Option<Trouble> {
        self.fs.trouble()
    }

    fn may_change_password(&mut self) -> bool {
        access::may_change_password(&self.client.who) && self.fs.files.home().home().lock().is_some()
    }

    fn change_password(&mut self, current: Password, new: Password) -> Result<Channel, PasswordError> {
        // The memory that others send is not looked at.
        if !access::may_change_password(&self.client.who) {
            return Err(PasswordError::Denied);
        }
        // Whatever comes of it, they are wiped where they came.
        let (current, new) = (current.take(), new.take());
        if self.fs.change.is_some() {
            return Err(PasswordError::Busy);
        }
        let current = current.ok_or(PasswordError::WrongPassword)?;
        let new = new.ok_or(PasswordError::Unfit)?;
        let (change, theirs) = Change::begin(self.fs.files.home(), self.client.who.uid, current, new)?;
        self.fs.change = Some(change);
        Ok(theirs)
    }

    fn bind_socket(
        &mut self,
        at: SocketAddress,
        kind: u32,
        name: Bytes,
        koid: u64,
        inbox: Channel,
    ) -> Result<u64, FsError> {
        if !matches!(kind, socket_kind::STREAM | socket_kind::DATAGRAM | socket_kind::SEQPACKET)
            || name.0.is_empty()
            || name.0.len() > MAX_SOCKET_NAME
            || at.abstract_name.0.len() >= MAX_SOCKET_NAME
        {
            return Err(FsError::Invalid);
        }
        let owner = self.client.who.koid;
        if at.is_abstract() {
            self.refuse_if_confined("an abstract socket name")?;
            return self.fs.sockets.bind_abstract(owner, koid, kind, at.abstract_name.0, name.0, inbox);
        }
        let named = self.answer(|me| {
            let at = me.go(&at.path, Reach::Write, false)?;
            if at.place == Place::Elsewhere {
                return Err(me.cannot_make(&at).into());
            }
            let id = me.fs.sockets.reserve(owner)?;
            me.fs.files.bind(&at, id)
        });
        if self.run.is_waiting {
            self.run.handles.push(inbox.0);
            return Err(FsError::Busy);
        }
        named.map(|()| self.fs.sockets.bind(owner, koid, kind, name.0, inbox))
    }

    fn listen_socket(&mut self, id: u64) -> Result<(), FsError> {
        self.fs.sockets.listen(id, self.client.who.koid)
    }

    fn connect_socket(
        &mut self,
        to: SocketAddress,
        kind: u32,
        from: u64,
        koid: u64,
        ends: Vec<Handle>,
    ) -> Result<SocketPeer, FsError> {
        let socket = self.answer(|me| me.socket_at(&to, kind));
        if self.run.is_waiting {
            self.run.handles = ends;
            return Err(FsError::Busy);
        }
        let me = self.fs.sockets.peer(from, self.client.who.koid, koid);
        self.fs.sockets.connect(socket?, kind, me, ends)
    }

    fn send_to_socket(
        &mut self,
        to: SocketAddress,
        from: u64,
        koid: u64,
        data: Bytes,
        rights: Bytes,
        handles: Vec<Handle>,
    ) -> Result<(), FsError> {
        if data.0.len() > MAX_DATAGRAM {
            return Err(FsError::Invalid);
        }
        let socket = self.answer(|me| me.socket_at(&to, socket_kind::DATAGRAM));
        if self.run.is_waiting {
            self.run.handles = handles;
            return Err(FsError::Busy);
        }
        let from = self.fs.sockets.peer(from, self.client.who.koid, koid);
        self.fs.sockets.send(socket?, SocketDatagram { from, data, rights, handles })
    }

    fn lock_owner(&mut self, koid: u64) -> Result<Bytes, FsError> {
        if let Some(secret) = self.fs.owners.secret(self.id) {
            return Ok(Bytes(secret.to_vec()));
        }
        let secret = random::<LOCK_OWNER_SIZE>()?;
        self.fs.owners.add(self.id, koid, secret);
        Ok(Bytes(secret.to_vec()))
    }
}
