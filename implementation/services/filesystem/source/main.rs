// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `filesystem` — the Veda file system service.
//!
//! Namespace:
//! * `/system` — the read-only system image (the initrd),
//! * `/dev` — the devices (`null`, `zero`, `full`, `random`, `urandom`;
//!   see [`dev`]),
//! * `/dev/shm` — the shared memory objects (`filesystem::shared_memory`,
//!   [`shm`]), and
//! * everything else — the files that can be changed: everyone's in
//!   `/home`, and `/tmp`, which every start empties.
//!
//! The file systems themselves and the rules of who may reach what are its
//! library's (`library.rs`), where the host tests them; this program serves
//! them.
//!
//! **Files** are on the home disk if there is one ([`start`], [`disk`]), read
//! as they are asked for and saved shortly after every change, and else in
//! memory. A new home starts with the sample files of the system image.
//!
//! **Requests that wait.** The service is one thread and waits for nothing
//! but its next event. A request that needs something from the disk stops
//! where it is, and is made again, whole, once that is there ([`Run`]): a
//! request says what it comes to only when it has all it needs. Others are
//! served meanwhile, in any order, but never two of one connection. Long
//! ones go on a piece at a time.
//!
//! Files are open in one of two ways. Each client connection has its own
//! table of descriptors (`vfs::open`), read and written at explicit
//! offsets. And `vfs::open_file` gives a file a connection of its own (the
//! `file` protocol): an open file description in the POSIX sense, with an
//! offset shared by every connection duplicated from it, which can be
//! passed to other processes. As in POSIX, a file removed while open stays
//! readable and writable through what has it open, and goes away with the
//! last of them; one moved while open is wherever it is now.
//!
//! **Files as memory.** A program that maps a file without writing it is
//! given memory whose pages are read as it first touches them, and which
//! shows what is written into the file ([`mapped`]). The system image's
//! files are in memory already.
//!
//! **Shared memory objects.** A file of `/dev/shm` is memory of its own (a
//! VMO), which its file connections read and write, and hand out to map
//! (`file::memory`): every process that maps it shares it, as POSIX
//! programs share memory with `shm_open` and semaphores with `sem_open`.
//! An object may have several names (`vfs::link`), and lives while it has
//! one or is open; it is never on the home disk.
//!
//! **Unix domain sockets.** A POSIX program's socket bound to a path is a
//! name there, which `stat` shows and `remove` takes away; the VFS keeps
//! what it needs to hand the socket what comes for it, connections and
//! datagrams (see [`sockets`]). Sockets are not on the home disk: they are
//! no more once the system restarts.
//!
//! **Private directories.** `/home/.private/<service>` belongs to the
//! system service of that name (as the registry identifies the client):
//! only it can see and change what is inside, and `.private` does not
//! appear in listings of `/home` for anyone else. Services keep secrets and
//! personal data there (the agent its keys for the language model
//! services and what it remembers about the user), on the home disk like
//! everything in `/home`. A renamed service's directory follows the service:
//! it moves from the old name to the new as the file system starts
//! (`filesystem::renamed`). A connection can give that access up
//! (`vfs::renounce_private`). `/tmp/.private/<service>` is the same
//! service's in the same way, for what it does not keep. The root, `/home`,
//! `/tmp`, `/home/.private` and `/tmp/.private` cannot be removed, moved or
//! replaced, nor can a home but by the accounts service (see
//! `filesystem::access`).
//!
//! **Homes.** Each account's home, `/home/<name>`, is its own: a program
//! that runs as an account reaches that home of `/home` and the installed
//! packages, and nothing else there (see `filesystem::access`). The first
//! account's, `/home/user`, is the one a new home starts with.
//!
//! **Symbolic links** lead no one where they could not go without them, nor
//! a system service where whoever may have made the link could not
//! (`filesystem::walk`).
//!
//! **Confined connections.** A connection can give up, for good, all but a
//! few places of the namespace (`vfs::confine`, `filesystem::view`):
//! it then reaches what is inside them, each to read or to change too, and
//! the directories on the way to them, whose listings show it what leads on
//! to a place; nothing else is there for it. A program that handles what it
//! cannot trust (the browser's page processes) confines its connection
//! before it does, and no longer reaches the VFS's registry name, so that
//! it opens no other. Its `sync` returns at once, what it changed being
//! saved as anything is. The VFS logs the first few paths each such
//! connection was refused where there is something.
//!
//! **Loans.** A connection that is not confined can lend a confined one a
//! place to read (`vfs::lend`, `vfs::borrow`, `filesystem::loans`):
//! the browser lends its network process the folder of a page the user
//! opens. The loan is a secret of random bytes, which the lender hands on
//! over a channel of its own and which is taken once, for the place it was
//! made for; the confined connection's view gains that place, to read, and
//! nothing else, until the lender takes the loan back with its secret
//! (`vfs::take_back`), or closes: the place leaves the view, and nothing
//! else does. A confined connection lends nothing, and no connection lends
//! the user's home folder whole, nor what holds it. The VFS logs each
//! place so lent, and so taken back.
//!
//! **Locks.** The VFS arbitrates advisory locks between processes, as
//! Linux does (`file::lock`, `filesystem::locks`): `flock`'s, held by
//! open file descriptions, and locks on bytes, held by processes (POSIX's
//! record locks) or by open file descriptions (OFD locks). An open file's
//! go as its last connection closes; a process owns its locks by a secret
//! drawn for the connection that speaks for it (`vfs::lock_owner`), and
//! they go as that connection closes, as the process ends; all of a file's
//! go when nothing has it open. A request that waits for a lock has a
//! channel of its own, on which the VFS says when it is granted, and which
//! counts as a connection of its program.
//!
//! **The password of encrypted files.** If the home is encrypted, the loader
//! asks for a password as the computer starts, and the key to the files
//! comes here ([`key`]) and goes nowhere else. So the VFS itself changes
//! that password (`vfs::change_password`, [`relock`]), for an administrator
//! who gives the current one in Settings.
//!
//! **Limits.** No path is longer than `proto::fs::MAX_PATH`. A program
//! holds a bounded number of connections, its children's among them, of
//! which the duplicates of its open files take three quarters at most, and
//! all of them together stay few enough for the VFS to go through each
//! time it waits (`filesystem::access`). Files in memory grow only while
//! some is left for the rest of the system.

#![no_std]
#![no_main]

extern crate alloc;

mod dev;
mod disk;
mod key;
mod mapped;
mod open;
mod relock;
mod reserve;
mod session;
mod shm;
mod sockets;
mod start;

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use abi::signals;
use ipc::{Encoder, IpcError, WaitSet};
use proto::fs::{FsError, MAX_IO, Stat, Trouble, device, file, lock_event, open_flags, vfs};
use runtime::object::{Channel, Handle, Message, Vmo};
use runtime::println;

use filesystem::access::Connections;
use filesystem::files::{Files, PIECE, Progress};
use filesystem::home::{Attempt, Stop};
use filesystem::image::{self, Image};
use filesystem::loans::{Loans, TakenBack};
use filesystem::locks::{FileId, Locks, Owner, Owners};
use filesystem::shared_memory::{self, Shm};
use filesystem::volume::{Notice, Volume};
use filesystem::walk::{Node, Walked};
use filesystem::{DEV, SYSTEM};

use dev::Dev;
use disk::Tasks;
use mapped::Mapped;
use open::Opened;
use relock::Change;
use session::{Client, Reading};
use sockets::Sockets;

runtime::entry!(main);

/// Memory that files leave free for the rest of the system.
const MEMORY_RESERVE: u64 = 64 << 20;
/// Requests of one connection made before others have their turn.
const REQUESTS: usize = 64;
/// Long requests that read whole pieces at the same time; if there are more,
/// the pieces are smaller.
const READERS: usize = 32;
/// The size that the pieces are multiples of.
const SMALLEST_PIECE: usize = 64 << 10;

/// The system image (the initrd) in memory, which the files of `/system`
/// are bytes of: slices of its VMO give them out as they are.
struct SystemImage {
    vmo: Vmo,
    /// Its mapping here.
    bytes: &'static [u8],
    files: Image,
}

impl SystemImage {
    /// A VMO of `data`'s pages, if `data` is the image's from a page
    /// boundary (as its files are): read-only, as the image is, and shared
    /// with everyone else who reads them; programs run from these pages.
    fn pages_of(&self, data: &[u8]) -> Option<Vmo> {
        let offset = (data.as_ptr() as usize).checked_sub(self.bytes.as_ptr() as usize)?;
        let inside = offset.checked_add(data.len()).is_some_and(|end| end <= self.bytes.len());
        if data.is_empty() || !inside || !offset.is_multiple_of(abi::PAGE_SIZE) {
            return None;
        }
        self.vmo.slice(offset, data.len()).ok()
    }
}

/// The file systems besides the one whose files can be changed, and a path
/// inside them.
enum Mount<'a> {
    System(&'a [&'a str]),
    Dev(&'a [&'a str]),
    /// `/dev/shm`, the shared memory objects.
    Memory(&'a [&'a str]),
}

impl<'a> Mount<'a> {
    /// The one that a path is in; `None` for the files that can be changed.
    fn of(names: &'a [&'a str]) -> Option<Mount<'a>> {
        match names {
            [SYSTEM, inside @ ..] => Some(Mount::System(inside)),
            [DEV, dev::SHM, inside @ ..] => Some(Mount::Memory(inside)),
            [DEV, inside @ ..] => Some(Mount::Dev(inside)),
            _ => None,
        }
    }
}

/// What is open.
#[derive(Clone, Copy)]
enum Target {
    System(image::Id),
    File(Node),
    Dev(Dev),
    /// A shared memory object.
    Memory(shared_memory::Id),
}

impl Target {
    /// The file, as its locks know it.
    fn id(self) -> FileId {
        match self {
            Target::System(id) => (device::SYSTEM, id),
            Target::File(node) => Files::id(node),
            Target::Dev(dev) => (device::DEV, Dev::stat(Some(dev)).inode),
            Target::Memory(id) => (device::SHM, id),
        }
    }
}

/// A request that waits for a lock: the VFS's end of its channel, and the
/// program it counts as a connection of.
struct LockWait {
    channel: Channel,
    program: u64,
}

/// A request being made: again and again, from its beginning, while it has
/// to wait for something.
#[derive(Default)]
struct Run {
    /// It has to be made again: what it answered means nothing.
    is_waiting: bool,
    /// The handles that came with it, to be given to it again.
    handles: Vec<Handle>,
    /// What a long one has done so far: of a change, and of a file that is
    /// read whole.
    progress: Option<Progress>,
    reading: Option<Reading>,
}

impl Run {
    /// The answer to the request, or any at all if it has to wait.
    fn answer<T>(&mut self, done: Attempt<T>) -> Result<T, FsError> {
        done.map_err(|stop| match stop {
            Stop::Failed(error) => error,
            Stop::Wait => {
                self.is_waiting = true;
                FsError::Busy
            }
        })
    }

    /// It was answered, or is given up: lets go of what it had. (It has
    /// nothing any more if it was done.)
    fn end(self, id: u64, fs: &mut Fs) {
        fs.files.abandon(self.progress);
        if let Some(reading) = self.reading {
            fs.release(Target::File(reading.node));
        }
        fs.files.end(id);
    }
}

/// What every request may use.
struct Fs {
    image: SystemImage,
    files: Files,
    /// What is in `/home` is there after the next start too.
    is_home_kept: bool,
    /// What was wrong with it as the service started.
    trouble: Option<Trouble>,
    /// The change of the password that it is encrypted with, while one is
    /// under way.
    change: Option<Change>,
    connections: Connections,
    /// The Unix domain sockets bound to paths.
    sockets: Sockets,
    /// `/dev/shm`'s shared memory objects.
    shm: Shm<shm::Memory>,
    /// The loans made (`vfs::lend`): those not taken yet, and those whose
    /// place is in a view, which their lenders may take back.
    loans: Loans,
    /// The locks on files, and the requests waiting for one.
    locks: Locks,
    /// The processes that own locks (`vfs::lock_owner`).
    owners: Owners,
    /// The channels of the requests waiting for a lock, by their waiters'
    /// numbers.
    lock_waits: BTreeMap<u64, LockWait>,
    /// The number of the next open file description.
    next_open: u64,
    /// How often each file of the system image is open.
    system_open: BTreeMap<image::Id, u32>,
    /// Files that are mapped.
    mapped: Mapped,
    /// Requests that waited for another, which is done now.
    woken: Vec<u64>,
    /// How many wait.
    waiting: usize,
}

/// Bytes of memory that files may still take.
fn memory_left() -> u64 {
    runtime::object::system_info().map_or(0, |info| info.free_memory).saturating_sub(MEMORY_RESERVE)
}

impl Fs {
    /// Fails with `NoSpace`, as a full disk would, if so much memory cannot
    /// be spared.
    fn memory_for(&self, bytes: u64) -> Result<(), FsError> {
        if bytes > 0 && bytes > memory_left() { Err(FsError::NoSpace) } else { Ok(()) }
    }

    /// What a person should know of everyone's files now.
    fn trouble(&mut self) -> Option<Trouble> {
        let volumes = &*self.files.volumes();
        if volumes.iter().any(Volume::is_failing) {
            Some(Trouble::NotSaved)
        } else if volumes.iter().any(Volume::is_read_only) {
            Some(Trouble::ReadOnly)
        } else {
            self.trouble
        }
    }

    /// Memory for so many bytes, a page at least.
    fn new_memory(&self, bytes: u64) -> Result<Vmo, FsError> {
        self.memory_for(bytes)?;
        Vmo::create((bytes as usize).max(1)).map_err(|_| FsError::NoSpace)
    }

    /// Bytes that a long request reads at once.
    fn piece(&self) -> usize {
        let piece = READERS * PIECE / (self.waiting + 1);
        (piece / SMALLEST_PIECE * SMALLEST_PIECE).clamp(SMALLEST_PIECE, PIECE)
    }

    /// What is known of what a path led to. (In another file system than that
    /// of the files that can be changed, it never waits.)
    fn stat_at(&mut self, at: &Walked) -> Attempt<Stat> {
        Ok(match Mount::of(&at.names()) {
            Some(Mount::System(inside)) => self.image.files.stat(self.image.files.find(inside)?)?,
            Some(Mount::Dev(inside)) => Dev::stat(Dev::find(inside)?),
            Some(Mount::Memory(inside)) => self.shm.stat(self.shm.find(inside)?)?,
            None => self.files.stat_at(at)?,
        })
    }

    /// The same of what is at a path, whoever asks. No link there is
    /// followed.
    fn look(&mut self, names: &[&str]) -> Attempt<Stat> {
        let at = match Mount::of(names) {
            Some(_) => Walked::elsewhere(names),
            None => self.files.walk(names, false, &|_, _| Ok(()))?,
        };
        self.stat_at(&at)
    }

    /// Whether something is at a path.
    fn is_there(&mut self, names: &[&str]) -> Attempt<bool> {
        match self.look(names) {
            Ok(_) => Ok(true),
            Err(Stop::Failed(_)) => Ok(false),
            Err(Stop::Wait) => Err(Stop::Wait),
        }
    }

    // What is open.

    /// Finds or makes what is to be opened by these `open_flags`, for who is
    /// to [release](Fs::release) it.
    fn open(&mut self, at: &Walked, flags: u32) -> Attempt<(Target, Stat)> {
        let changes = open_flags::WRITE | open_flags::CREATE | open_flags::TRUNCATE;
        Ok(match Mount::of(&at.names()) {
            Some(Mount::System(_)) if flags & changes != 0 => return Err(FsError::ReadOnly.into()),
            Some(Mount::System(inside)) => {
                let id = self.image.files.find(inside)?;
                self.image.files.contents(id)?;
                *self.system_open.entry(id).or_default() += 1;
                (Target::System(id), self.image.files.stat(id)?)
            }
            Some(Mount::Dev(inside)) => {
                let dev = Dev::find(inside)?.ok_or(FsError::IsDir)?;
                (Target::Dev(dev), Dev::stat(Some(dev)))
            }
            Some(Mount::Memory(inside)) => {
                let id = self.shm.open(inside, flags, shm::Memory::new)?;
                let stat = self.shm.stat(Some(id))?;
                self.shm.hold(id);
                (Target::Memory(id), stat)
            }
            None => {
                let (node, stat) = self.files.open(at, flags)?;
                if flags & open_flags::TRUNCATE != 0 {
                    self.show_end(node, 0);
                }
                (Target::File(node), stat)
            }
        })
    }

    /// Something that had a file open closed it. With the last, its locks
    /// go.
    fn release(&mut self, target: Target) {
        let was_last = match target {
            Target::System(id) => match self.system_open.get_mut(&id) {
                Some(count) if *count > 1 => {
                    *count -= 1;
                    false
                }
                _ => self.system_open.remove(&id).is_some(),
            },
            Target::File(node) => self.files.release(node),
            Target::Memory(id) => {
                self.shm.release(id);
                false
            }
            Target::Dev(_) => false,
        };
        if was_last {
            self.locks.forget(target.id());
        }
    }

    fn stat(&mut self, target: Target) -> Attempt<Stat> {
        match target {
            Target::System(id) => Ok(self.image.files.stat(id)?),
            Target::File(node) => self.files.stat(node),
            Target::Dev(dev) => Ok(Dev::stat(Some(dev))),
            Target::Memory(id) => Ok(self.shm.stat(Some(id))?),
        }
    }

    /// Reads up to `len` bytes at `offset`.
    fn read(&mut self, target: Target, offset: u64, len: u32) -> Attempt<Vec<u8>> {
        let len = len.min(MAX_IO) as usize;
        match target {
            Target::System(id) => {
                let bytes = self.image.files.contents(id)?;
                let start = offset.min(bytes.len() as u64) as usize;
                Ok(bytes[start..(start + len).min(bytes.len())].to_vec())
            }
            Target::File(node) => self.files.read(node, offset, len),
            Target::Dev(dev) => Ok(dev.read(len)?),
            Target::Memory(id) => Ok(self.shm.read(id, offset, len)?),
        }
    }

    /// Writes at `offset`, or at the end if it `appends`: where that was.
    fn write(&mut self, target: Target, offset: u64, appends: bool, data: &[u8]) -> Attempt<u64> {
        match target {
            Target::System(_) => Err(FsError::ReadOnly.into()),
            Target::File(node) => {
                let at = self.files.write(node, offset, appends, data)?;
                self.show_written(node, at, data);
                Ok(at)
            }
            Target::Dev(dev) => Ok(dev.write(data.len()).map(|_| offset)?),
            Target::Memory(id) => {
                let size = self.shm.size(id)?;
                let end = if appends { size } else { offset }.saturating_add(data.len() as u64);
                self.memory_for(end.saturating_sub(size))?;
                Ok(self.shm.write(id, offset, appends, data)?)
            }
        }
    }

    /// Makes a file so long.
    fn resize(&mut self, target: Target, size: u64) -> Attempt<()> {
        match target {
            Target::System(_) => Err(FsError::ReadOnly.into()),
            Target::File(node) => {
                let now = self.files.resize(node, size)?;
                self.show_end(node, now);
                if now == size { Ok(()) } else { self.files.go_on_later() }
            }
            Target::Dev(_) => Ok(()),
            Target::Memory(id) => {
                self.memory_for(size.saturating_sub(self.shm.size(id)?))?;
                Ok(self.shm.truncate(id, size)?)
            }
        }
    }

    // Requests that wait for a lock.

    /// Gives waiter `waiter`, a request that waits for a lock, a channel,
    /// counted as a connection of `program`: the client's end, on which the
    /// VFS says what became of the request ([`Fs::tell_lock_waits`]). If it
    /// cannot, the request waits no more.
    fn lock_wait(&mut self, waiter: u64, program: u64) -> Result<Channel, FsError> {
        let made = self.connections.admit(program).and_then(|()| {
            Channel::create().map_err(|_| {
                self.connections.release(program);
                FsError::NoSpace
            })
        });
        match made {
            Ok((ours, theirs)) => {
                self.lock_waits.insert(waiter, LockWait { channel: ours, program });
                Ok(theirs)
            }
            Err(error) => {
                self.locks.cancel(waiter);
                Err(error)
            }
        }
    }

    /// The request of waiter `waiter` waits no more: its channel closes.
    fn end_lock_wait(&mut self, waiter: u64) {
        if let Some(wait) = self.lock_waits.remove(&waiter) {
            self.connections.release(wait.program);
        }
    }

    /// Says on their channels what became of the requests that waited for
    /// locks (`lock_event::DONE`): each was granted, or never will be.
    fn tell_lock_waits(&mut self) {
        for notice in self.locks.notices() {
            if let Some(wait) = self.lock_waits.get(&notice.waiter) {
                // A client that gave up meanwhile is no longer there to tell.
                let _ = ipc::send_event(&wait.channel, lock_event::DONE, notice.result);
            }
            self.end_lock_wait(notice.waiter);
        }
    }
}

/// A connection, and the request of it that waits.
struct Connection<T> {
    channel: Channel,
    waiting: Option<(Message, Run)>,
    of: T,
}

impl<T> Connection<T> {
    fn new(channel: Channel, of: T) -> Connection<T> {
        Connection { channel, waiting: None, of }
    }

    /// What there is to wait for.
    fn signals(&self) -> u32 {
        // What comes after a request that waits is read after it.
        if self.waiting.is_some() { signals::PEER_CLOSED } else { signals::READABLE | signals::PEER_CLOSED }
    }

    /// Makes the request that waits, or the next that came: whether another
    /// may follow at once.
    fn serve(
        &mut self,
        id: u64,
        fs: &mut Fs,
        now: Now,
        dispatch: impl FnOnce(&mut T, &mut Fs, &mut Run, &mut Message) -> Result<Encoder, IpcError>,
    ) -> bool {
        let (mut message, mut run) = match self.waiting.take() {
            Some(waiting) => {
                fs.waiting -= 1;
                waiting
            }
            None => match self.channel.read() {
                Ok(message) => (message, Run::default()),
                Err(_) => return false,
            },
        };
        fs.files.begin(id, now.at, now.ahead);
        let answer = dispatch(&mut self.of, fs, &mut run, &mut message);
        if core::mem::take(&mut run.is_waiting) {
            message.handles = core::mem::take(&mut run.handles);
            self.waiting = Some((message, run));
            fs.waiting += 1;
            return false;
        }
        run.end(id, fs);
        match answer {
            // A client that is gone hears nothing.
            Ok(answer) => _ = answer.send(&self.channel),
            Err(error) => println!("bad request: {}", error),
        }
        true
    }

    /// The connection closed: the request that waits is given up.
    fn close(&mut self, id: u64, fs: &mut Fs) {
        if let Some((_, run)) = self.waiting.take() {
            fs.waiting -= 1;
            run.end(id, fs);
        }
    }
}

/// The time, for the requests of one turn.
#[derive(Clone, Copy)]
struct Now {
    /// On a clock that never goes back.
    at: u64,
    /// How far local time is ahead of UTC.
    ahead: i64,
}

/// The keys of what the service waits for, and the numbers of requests: a
/// client's is its number alone, the listener's 0.
const OPENED: u64 = 1 << 62;
const LOCK_WAIT: u64 = 1 << 61;
const MAPPED: u64 = 1 << 60;
const PAGER: u64 = 1 << 59;
const DISK: u64 = PAGER + 1;
const PASSWORD: u64 = DISK + 1;

struct Service {
    fs: Fs,
    /// The home disk, and what it is doing.
    disk: Option<Tasks>,
    clients: BTreeMap<u64, Connection<Client>>,
    opened: BTreeMap<u64, Connection<Opened>>,
    /// The number of the next connection.
    next: u64,
    /// Connections to files that were opened or duplicated since the last
    /// request.
    new_files: Vec<Connection<Opened>>,
    /// Places that were taken back from other connections' views, which
    /// have not left them yet (`vfs::take_back`).
    taken_back: Vec<TakenBack>,
}

impl Service {
    /// Takes in those who connected.
    fn accept(&mut self, listener: &Channel) {
        for (channel, who) in proto::accept_waiting(listener) {
            // Refused: the channel closes, and the client's calls fail.
            if let Err(error) = self.fs.connections.admit(who.koid) {
                println!("refusing a connection of {} ({}): {}", who.name, who.koid, error);
                continue;
            }
            self.clients.insert(self.next, Connection::new(channel, Client::new(who)));
            self.next += 1;
        }
    }

    /// Serves the connection of this number, as far as it is there and has
    /// its turn.
    fn serve(&mut self, id: u64, now: Now) {
        for _ in 0..REQUESTS {
            let goes_on = if id & OPENED != 0 { self.serve_file(id, now) } else { self.serve_client(id, now) };
            self.settle();
            if !goes_on {
                return;
            }
        }
    }

    fn serve_client(&mut self, id: u64, now: Now) -> bool {
        let Service { fs, clients, new_files, taken_back, .. } = self;
        let Some(connection) = clients.get_mut(&id) else { return false };
        connection.serve(id, fs, now, |client, fs, run, message| {
            vfs::dispatch_from(&mut session::Session { fs, run, id, client, new_files, taken_back }, message)
        })
    }

    fn serve_file(&mut self, id: u64, now: Now) -> bool {
        let Service { fs, opened, new_files, .. } = self;
        let Some(connection) = opened.get_mut(&id) else { return false };
        let goes_on = connection.serve(id, fs, now, |file, fs, run, message| {
            file::dispatch_from(&mut open::Session { fs, run, id, file, new_files }, message)
        });
        if connection.waiting.is_none() {
            connection.of.end_of_request(id, &mut fs.woken);
        }
        goes_on
    }

    /// Whether a request of the connection of this number waits.
    fn is_waiting(&self, id: u64) -> bool {
        let of_file = self.opened.get(&id).is_some_and(|connection| connection.waiting.is_some());
        of_file || self.clients.get(&id).is_some_and(|connection| connection.waiting.is_some())
    }

    /// What a request meant for others than who made it.
    fn settle(&mut self) {
        for id in self.fs.files.take_unlinked() {
            self.fs.sockets.unlinked(id);
        }
        // Requests waiting for locks hear what became of them.
        self.fs.tell_lock_waits();
        // The places taken back leave their borrowers' views before anyone's
        // next request.
        for back in self.taken_back.drain(..) {
            if let Some(Connection { of: client, .. }) = self.clients.get_mut(&back.borrower)
                && client.view.as_mut().is_some_and(|view| view.take_back(back.id))
            {
                println!("{} (process {}), confined, had {} taken back", client.who.name, client.who.koid, back.path);
            }
        }
        for connection in self.new_files.drain(..) {
            self.opened.insert(OPENED | self.next, connection);
            self.next += 1;
        }
    }

    /// The connection of this number closed.
    fn close(&mut self, id: u64) {
        let fs = &mut self.fs;
        if let Some(mut connection) = self.opened.remove(&id) {
            connection.close(id, fs);
            connection.of.end_of_request(id, &mut fs.woken);
            connection.of.close(fs);
        } else if let Some(mut connection) = self.clients.remove(&id) {
            connection.close(id, fs);
            let client = connection.of;
            fs.connections.release(client.who.koid);
            self.taken_back.extend(fs.loans.forget(id));
            // The locks of the process it spoke for go with it, as they go
            // as a process ends.
            fs.locks.release(Owner::Process(id));
            fs.owners.remove(id);
            for (target, _) in client.files.into_values() {
                fs.release(target);
            }
        }
        self.settle();
    }

    /// Something happened to what has this key.
    fn hear(&mut self, key: u64, observed: u32, now: Now) {
        match key {
            DISK => {
                if let Some(disk) = &mut self.disk {
                    disk.hear(&mut self.fs.files.volumes()[disk.volume], now.at);
                }
            }
            PAGER => self.fs.hear_pager(),
            // The new lock is made: the change goes on with the rest.
            PASSWORD => {}
            _ if key & LOCK_WAIT != 0 => {
                // The client gave up a request that waits for a lock, or
                // ended.
                if observed & signals::PEER_CLOSED != 0 {
                    self.fs.locks.cancel(key & !LOCK_WAIT);
                    self.fs.end_lock_wait(key & !LOCK_WAIT);
                    self.settle();
                }
            }
            // Whoever closes while a request waits asks for nothing more.
            _ if observed & signals::READABLE != 0 && !self.is_waiting(key) => self.serve(key, now),
            _ => self.close(key),
        }
    }

    /// Goes on with what waited and can go on, and with what no request
    /// asked for: whether there is more to do at once.
    fn go_on(&mut self, now: Now) -> bool {
        let mut has_more = false;
        let mut ready = core::mem::take(&mut self.fs.woken);
        for volume in self.fs.files.volumes() {
            has_more |= volume.work(now.at);
            ready.extend(core::iter::from_fn(|| volume.ready()));
        }
        has_more |= !ready.is_empty();
        for id in ready {
            if id & (OPENED | MAPPED) == MAPPED {
                self.fs.read_pages(id, now);
            } else {
                self.serve(id, now);
            }
        }
        self.fs.files.volumes().iter_mut().flat_map(|volume| volume.take_notices()).for_each(say);
        if let Some(disk) = &mut self.disk {
            has_more |= disk.give(&mut self.fs.files.volumes()[disk.volume], now.at);
        }
        if let Some(change) = self.fs.change.take() {
            let was_making = change.thread().is_some();
            self.fs.change = change.go_on(self.fs.files.home_mut());
            // The home has the new lock now, and nothing that waits for it to
            // be saved would have the volume begin that.
            has_more |= was_making && self.fs.change.is_some();
        }
        has_more
    }

    /// When something is due, if nothing else happens.
    fn deadline(&mut self) -> u64 {
        let volumes = self.fs.files.volumes().iter().map(|volume| volume.deadline());
        volumes.chain(self.disk.iter().map(Tasks::deadline)).min().unwrap_or(abi::DEADLINE_INFINITE)
    }

    fn run(&mut self, listener: &Channel) -> ! {
        // Kept from one wait to the next: its handles stay registered with
        // the kernel, so that a wait costs what is ready, however many files
        // are open.
        let mut wait = WaitSet::new();
        let mut has_more = false;
        let ahead = start::ahead_of_utc();
        loop {
            wait.clear();
            wait.add(listener.raw(), signals::READABLE, 0);
            for (&id, connection) in &self.clients {
                wait.add(connection.channel.raw(), connection.signals(), id);
            }
            for (&id, connection) in &self.opened {
                wait.add(connection.channel.raw(), connection.signals(), id);
            }
            for (&waiter, lock) in &self.fs.lock_waits {
                wait.add(lock.channel.raw(), signals::PEER_CLOSED, LOCK_WAIT | waiter);
            }
            if let Some(channel) = self.disk.as_ref().and_then(Tasks::channel) {
                wait.add(channel.raw(), signals::READABLE | signals::PEER_CLOSED, DISK);
            }
            if let Some(pager) = self.fs.mapped.pager() {
                wait.add(pager.raw(), signals::READABLE, PAGER);
            }
            if let Some(thread) = self.fs.change.as_ref().and_then(Change::thread) {
                wait.add(thread.raw(), signals::TERMINATED, PASSWORD);
            }
            let deadline = if has_more { 0 } else { self.deadline() };
            let ready = wait.wait(deadline).unwrap_or_default();
            let now = Now { at: runtime::time::now_ns(), ahead };
            for (key, observed) in ready {
                if key == 0 {
                    self.accept(listener);
                } else {
                    self.hear(key, observed, now);
                }
            }
            has_more = self.go_on(now);
        }
    }
}

/// Says what goes on on the home disk.
fn say(notice: Notice) {
    match notice {
        Notice::NotSaved(error) => println!("cannot save the home directory: {}; it is tried again", error),
        Notice::Saved => println!("the home directory is saved again"),
        Notice::Wrong => println!("something in the home directory breaks its rules: it can only be read from now on"),
        Notice::NotCleared(error) => println!("cannot clear what was removed: {}; its room is lost for now", error),
    }
}

fn main() -> i32 {
    let Some(initrd) = runtime::env::take_handle(abi::startup::role::INITRD).map(Vmo::from_handle) else {
        println!("no initrd handle");
        return 1;
    };
    let size = initrd.size().unwrap_or(0);
    let Ok(addr) = initrd.map(0, size, abi::map_flags::READ) else {
        println!("cannot map the initrd");
        return 1;
    };
    // SAFETY: the mapping is read-only and lives as long as the process.
    let bytes: &'static [u8] = unsafe { core::slice::from_raw_parts(addr as *const u8, size) };
    let Ok(archive) = initrd::Archive::open(bytes) else {
        println!("the initrd is corrupt");
        return 1;
    };
    let files = || archive.files().map(|file| (file.path, file.data));
    let started = start::start(files());
    let fs = Fs {
        image: SystemImage { vmo: initrd, bytes, files: Image::new(files()) },
        files: started.files,
        is_home_kept: started.is_home_kept,
        trouble: started.trouble,
        change: None,
        connections: Connections::new(),
        sockets: Sockets::new(),
        shm: Shm::new(runtime::time::unix_time_ns),
        loans: Loans::new(),
        locks: Locks::new(),
        owners: Owners::new(),
        lock_waits: BTreeMap::new(),
        next_open: 0,
        system_open: BTreeMap::new(),
        mapped: Mapped::new(),
        woken: Vec::new(),
        waiting: 0,
    };
    let Ok(listener) = proto::register(vfs::NAME) else {
        println!("cannot register the vfs service");
        return 1;
    };
    println!("serving /system ({} files), /dev, /dev/shm and /home", archive.len());
    let (clients, opened) = (BTreeMap::new(), BTreeMap::new());
    let (new_files, taken_back) = (Vec::new(), Vec::new());
    Service { fs, disk: started.disk, clients, opened, next: 1, new_files, taken_back }.run(&listener)
}
