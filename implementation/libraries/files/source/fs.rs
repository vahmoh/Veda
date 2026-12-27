// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A convenient client of the VFS service: whole-file reads (copied,
//! bounded or mapped) and writes, appends, listings, copies, moves and
//! removals of whole trees, and how full a file system is.
//!
//! [`Fs`] wraps `proto::vfs::Client` and flattens its two error layers
//! (IPC and file system) into one [`Error`]. Every call has a deadline (see
//! [`Fs::connect`]): a VFS that stops answering fails calls rather than
//! freezes the program.
//!
//! Walks over trees ([`Fs::copy_with`], [`Fs::move_to_with`],
//! [`Fs::remove_all_with`], [`Fs::measure`]) keep a stack of their own,
//! however deep the tree, list folders a page at a time, and tell a
//! [`Hook`] of every item they do, which can show their progress and stop
//! them. Files are copied by the VFS, which shares their contents between
//! the copies until one changes, so a copy never holds a file in memory.
//!
//! **Symbolic links.** What asks for a file by its path is led by the links
//! in it ([`Fs::stat`], [`Fs::read`], [`Fs::write`], ...), and
//! [`Fs::read_dir`] shows a link as what it leads to. A walk is not led by
//! those it finds: it would leave the tree, or go round in it for ever.
//! Removing, copying, moving and packing a link are about the link itself,
//! which keeps the path it holds, whatever is there.
//!
//! [`Fs::pack_with`] packs files and folders into a new ZIP archive
//! ([`crate::zip`]) and [`Fs::checksums_with`] lists files' SHA-256
//! checksums ([`crate::sums`]): each reads its files a piece at a time,
//! makes a new file and replaces none, and leaves nothing behind when it
//! fails or is stopped.

use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;
use core::ops::{Add, ControlFlow, Deref};

use ipc::{Bytes, IpcError};
use proto::fs::{MAX_IO, open_flags, vfs};
use runtime::object::Vmo;
use runtime::vm::Mapping;

pub use proto::fs::{Attributes, DirEntry, DirPage, FsError, Space, Stat};

use crate::path::{file_name, is_within, join, parent, unique_name};
use crate::sums::{self, Sum};
use crate::zip;

/// How long a call waits for the VFS's answer before it fails with
/// [`Error::Ipc`]. The VFS answers its clients one call at a time, so a
/// call can wait behind another program's whole-file read or write, or a
/// save of the home directory to its disk, which for large ones take
/// seconds under emulation; a VFS silent for this long is stuck.
const TIMEOUT_NS: u64 = 60_000_000_000;
/// What a whole-file read or write adds to its deadline for every MiB it
/// moves: the VFS copies the data once and the kernel commits its pages,
/// at no less than 8 MiB/s even under emulation.
const NS_PER_MIB: u64 = 125_000_000;
const NS_PER_SEC: u64 = 1_000_000_000;
/// The deadline of [`Fs::sync`], which writes all of `/home` to the home
/// disk.
const SYNC_TIMEOUT_NS: u64 = 600_000_000_000;

/// A file system operation failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The VFS refused the operation.
    Fs(FsError),
    /// The VFS stopped answering.
    Ipc,
    /// There is no VFS service.
    Unavailable,
    /// A folder cannot be copied or moved into itself.
    IntoItself,
    /// The item is in the Trash already.
    InTrash,
    /// The item holds the Trash, so it cannot go there.
    HoldsTrash,
    /// Where an item in the Trash was is not known.
    UnknownOrigin,
    /// The file is larger than what was asked for, or than memory holds.
    TooLarge,
    /// A [`Hook`] stopped the walk.
    Cancelled,
    /// An archive cannot hold what it was given.
    Archive(zip::Error),
    /// A file is not below the folder its checksum would be listed in.
    Outside,
    /// More files than one list of checksums holds.
    TooMany,
}

impl Error {
    /// True if the operation failed because the file system is full.
    pub fn is_no_space(&self) -> bool {
        *self == Error::Fs(FsError::NoSpace)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Fs(FsError::NoSpace) => f.write_str("there is not enough free space"),
            Error::Fs(e) => write!(f, "{e}"),
            Error::Ipc => f.write_str("the file system service is not responding"),
            Error::Unavailable => f.write_str("the file system service is unavailable"),
            Error::IntoItself => f.write_str("a folder cannot be copied or moved into itself"),
            Error::InTrash => f.write_str("it is in the Trash already"),
            Error::HoldsTrash => f.write_str("the Trash is inside it"),
            Error::UnknownOrigin => f.write_str("where it was deleted from is not known"),
            Error::TooLarge => f.write_str("the file is too large"),
            Error::Cancelled => f.write_str("it was stopped"),
            Error::Archive(e) => write!(f, "{e}"),
            Error::Outside => f.write_str("it is not in the folder the checksums are written in"),
            Error::TooMany => f.write_str("too many files for one list of checksums"),
        }
    }
}

impl From<FsError> for Error {
    fn from(e: FsError) -> Self {
        Error::Fs(e)
    }
}

impl From<zip::Error> for Error {
    fn from(e: zip::Error) -> Self {
        Error::Archive(e)
    }
}

pub type Result<T> = core::result::Result<T, Error>;

/// Flattens an IPC result carrying a file system result.
fn flat<T>(r: core::result::Result<core::result::Result<T, FsError>, IpcError>) -> Result<T> {
    match r {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(Error::Fs(e)),
        // A request too large to send (a path longer than a message), or
        // one the VFS could not take, is one it would not do.
        Err(IpcError::TooLarge | IpcError::Refused(_)) => Err(Error::Fs(FsError::Invalid)),
        Err(_) => Err(Error::Ipc),
    }
}

/// The deadline of a call that moves `bytes` bytes.
fn transfer_timeout(bytes: u64) -> u64 {
    TIMEOUT_NS.saturating_add((bytes >> 20).saturating_mul(NS_PER_MIB))
}

/// How far a walk over a tree has got: what it has copied, moved, removed
/// or counted so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    /// Files and folders.
    pub items: u64,
    /// Bytes of the files.
    pub bytes: u64,
}

impl Add for Progress {
    type Output = Progress;

    fn add(self, other: Progress) -> Progress {
        Progress { items: self.items.saturating_add(other.items), bytes: self.bytes.saturating_add(other.bytes) }
    }
}

/// What a walk tells of every item it has done: the item's path, and the
/// progress with the item counted. `ControlFlow::Break` stops the walk,
/// which then fails with [`Error::Cancelled`]; what it did so far stays
/// done (a copy stopped halfway leaves what it copied).
pub type Hook<'a> = &'a mut dyn FnMut(&str, Progress) -> ControlFlow<()>;

/// A hook that lets a walk go on to the end.
fn to_the_end(_: &str, _: Progress) -> ControlFlow<()> {
    ControlFlow::Continue(())
}

/// Counts an item done and tells the hook.
fn done(
    hook: &mut dyn FnMut(&str, Progress) -> ControlFlow<()>,
    path: &str,
    p: &mut Progress,
    bytes: u64,
) -> Result<()> {
    *p = *p + Progress { items: 1, bytes };
    match hook(path, *p) {
        ControlFlow::Continue(()) => Ok(()),
        ControlFlow::Break(()) => Err(Error::Cancelled),
    }
}

/// A whole file mapped into memory, read-only ([`Fs::map`]).
pub struct MappedFile {
    mapping: Mapping,
    len: usize,
}

impl MappedFile {
    /// Maps the first `len` bytes of `vmo`, which the VFS made for this
    /// read alone.
    fn new(vmo: Vmo, len: u64) -> Result<MappedFile> {
        let len = usize::try_from(len).map_err(|_| Error::TooLarge)?;
        if vmo.size().map_err(|_| Error::Fs(FsError::Io))? < len {
            return Err(Error::Fs(FsError::Io));
        }
        let mapping = Mapping::new(vmo, len.max(1), abi::map_flags::READ).map_err(|_| Error::TooLarge)?;
        Ok(MappedFile { mapping, len })
    }

    /// The file's bytes.
    pub fn bytes(&self) -> &[u8] {
        // SAFETY: the mapping is read-only, of a VMO the VFS made for this
        // one read and handed over with no other handle to it, so nothing
        // changes its bytes; it lives as long as `self`, and is at least
        // `len` bytes long (`MappedFile::new` checks the VMO's size).
        unsafe { &self.mapping.as_slice()[..self.len] }
    }

    /// The file's length in bytes.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether the file is empty.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl Deref for MappedFile {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.bytes()
    }
}

/// A connection to the VFS. Every call fails with [`Error::Unavailable`] if
/// the service could not be reached.
pub struct Fs {
    client: Option<vfs::Client>,
}

impl Fs {
    /// Connects to the VFS service, and waits for it if the system is just
    /// starting: that takes minutes when it moves a large home that an older
    /// Veda made, and a service that did not wait would take what it keeps
    /// there for missing. From then on a call fails with [`Error::Ipc`] when
    /// the VFS has not answered it within a minute, plus, for whole-file
    /// reads and writes, time for their size.
    pub fn connect() -> Fs {
        let client = proto::connect(vfs::NAME).ok().map(vfs::Client::new);
        if let Some(c) = &client {
            // Any answer will do: this is the question that takes least.
            let _ = c.trouble();
            c.set_timeout(TIMEOUT_NS);
        }
        Fs { client }
    }

    /// A connection to nothing: every call fails with
    /// [`Error::Unavailable`].
    pub fn unavailable() -> Fs {
        Fs { client: None }
    }

    /// The underlying protocol client, if connected.
    pub fn client(&self) -> Option<&vfs::Client> {
        self.client.as_ref()
    }

    fn c(&self) -> Result<&vfs::Client> {
        self.client.as_ref().ok_or(Error::Unavailable)
    }

    /// Makes a call that may take `ns` nanoseconds rather than the usual
    /// deadline.
    fn call_within<T>(
        &self,
        ns: u64,
        call: impl FnOnce(&vfs::Client) -> core::result::Result<core::result::Result<T, FsError>, IpcError>,
    ) -> Result<T> {
        let c = self.c()?;
        c.set_timeout(ns);
        let r = call(c);
        c.set_timeout(TIMEOUT_NS);
        flat(r)
    }

    /// What is known of the file or folder that `path` leads to.
    pub fn stat(&self, path: &str) -> Result<Stat> {
        flat(self.c()?.stat(path.into()))
    }

    /// As [`Fs::stat`], but of a symbolic link at `path` itself.
    pub fn stat_link(&self, path: &str) -> Result<Stat> {
        flat(self.c()?.stat_link(path.into()))
    }

    /// Which file `path` leads to, and how it is now ([`Stamp`]); none if
    /// there is none.
    pub fn stamp(&self, path: &str) -> Option<Stamp> {
        self.stat(path).ok().map(|stat| Stamp::of(&stat))
    }

    /// What [`Fs::read_dir`] shows of the item at `path`: what a symbolic
    /// link leads to, or the link itself if that is nothing.
    pub fn stat_shown(&self, path: &str) -> Result<Stat> {
        self.stat(path).or_else(|_| self.stat_link(path))
    }

    /// Whether `path` leads to anything.
    pub fn exists(&self, path: &str) -> bool {
        self.stat(path).is_ok()
    }

    /// Whether there is an item at `path`, if only a symbolic link that
    /// leads nowhere: its name is taken.
    pub fn has_item(&self, path: &str) -> bool {
        self.stat_link(path).is_ok()
    }

    pub fn is_dir(&self, path: &str) -> bool {
        self.stat(path).is_ok_and(|s| s.is_dir)
    }

    /// The entries of a directory (folders first, then by name, case
    /// aside), however many: the VFS lists them a page at a time. A
    /// symbolic link is shown as what it leads to, and one that leads
    /// nowhere as a file; each still says that it is one.
    pub fn read_dir(&self, path: &str) -> Result<Vec<DirEntry>> {
        flat(self.c()?.read_dir_followed(path.into())).map(sorted)
    }

    /// As [`Fs::read_dir`], but with the symbolic links themselves: for
    /// going through all that is in a folder, and for lists that tell links
    /// from files.
    pub fn read_dir_links(&self, path: &str) -> Result<Vec<DirEntry>> {
        flat(self.c()?.read_dir(path.into())).map(sorted)
    }

    /// A page of a directory's entries: at most `max` (0: as many as a page
    /// holds) of those whose names come after `after` in the order of their
    /// bytes (from the first for `""`), symbolic links themselves among
    /// them. For showing a large folder as it comes; the next page is the
    /// one after the last name of this one.
    pub fn read_dir_page(&self, path: &str, after: &str, max: u32) -> Result<DirPage> {
        flat(self.c()?.read_dir_page(path.into(), after.into(), max))
    }

    /// How full the file system holding `path` is.
    pub fn space(&self, path: &str) -> Result<Space> {
        flat(self.c()?.space(path.into()))
    }

    pub fn mkdir(&self, path: &str) -> Result<()> {
        flat(self.c()?.mkdir(path.into()))
    }

    /// Creates `path` and every missing parent. A folder another program
    /// makes meanwhile is as good as one made here.
    pub fn mkdir_all(&self, path: &str) -> Result<()> {
        make_tree(self, path)
    }

    /// Makes a symbolic link at `path`, where nothing is yet, that leads to
    /// `target`: a path that need not be there, absolute or from the link's
    /// own folder.
    pub fn symlink(&self, target: &str, path: &str) -> Result<()> {
        flat(self.c()?.symlink(target.into(), path.into()))
    }

    /// The path that the symbolic link at `path` holds: `Invalid` if there
    /// is something else.
    pub fn read_link(&self, path: &str) -> Result<String> {
        flat(self.c()?.read_link(path.into()))
    }

    /// Gives the file at `from` (a symbolic link itself) the name `to` as
    /// well, in the same file system: it is there until its last name is
    /// removed.
    pub fn link(&self, from: &str, to: &str) -> Result<()> {
        flat(self.c()?.link(from.into(), to.into()))
    }

    /// Changes the permission bits, the owner and the group of what `path`
    /// leads to, or of a symbolic link there itself without `follow`.
    pub fn set_attributes(&self, path: &str, follow: bool, changes: Attributes) -> Result<()> {
        flat(self.c()?.set_attributes(path.into(), follow, changes))
    }

    /// Removes a file, a symbolic link or an empty directory.
    pub fn remove(&self, path: &str) -> Result<()> {
        flat(self.c()?.remove(path.into()))
    }

    /// Removes a file, or a directory with everything in it. Links are
    /// removed, and never what they lead to.
    pub fn remove_all(&self, path: &str) -> Result<()> {
        self.remove_all_with(path, &mut to_the_end).map(|_| ())
    }

    /// Removes a file, or a directory with everything in it (each folder's
    /// contents before it), telling `hook` of everything removed.
    pub fn remove_all_with(&self, path: &str, hook: Hook) -> Result<Progress> {
        remove_tree(self, path, hook)
    }

    /// Counts the items and bytes of a file, or of a folder with everything
    /// in it, telling `hook` of each (for knowing how far a copy or removal
    /// of it has to go).
    pub fn measure(&self, path: &str, hook: Hook) -> Result<Progress> {
        measure_tree(self, path, hook)
    }

    /// Renames or moves within one file system.
    pub fn rename(&self, from: &str, to: &str) -> Result<()> {
        flat(self.c()?.rename(from.into(), to.into()))
    }

    /// Moves `from` to `to` within one file system in one step, replacing
    /// what is there: a file, or an empty folder when `from` is a folder.
    /// If it fails, both are as they were.
    pub fn replace(&self, from: &str, to: &str) -> Result<()> {
        if to != from && is_within(to, from) {
            return Err(Error::IntoItself);
        }
        flat(self.c()?.replace(from.into(), to.into()))
    }

    /// Reads a whole file (`TooLarge` if memory cannot hold it).
    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        self.read_limited(path, usize::MAX)
    }

    /// Reads a whole file of at most `max` bytes: `TooLarge`, and nothing
    /// read, for a larger one.
    pub fn read_limited(&self, path: &str, max: usize) -> Result<Vec<u8>> {
        let size = self.stat(path)?.size;
        if size > max as u64 {
            return Err(Error::TooLarge);
        }
        let (vmo, len) = self.call_within(transfer_timeout(size), |c| c.read_file(path.into()))?;
        // It may have grown since.
        if len > max as u64 {
            return Err(Error::TooLarge);
        }
        let len = usize::try_from(len).map_err(|_| Error::TooLarge)?;
        let mut buf = Vec::new();
        buf.try_reserve_exact(len).map_err(|_| Error::TooLarge)?;
        buf.resize(len, 0);
        if len > 0 {
            vmo.read(0, &mut buf).map_err(|_| Error::Fs(FsError::Io))?;
        }
        Ok(buf)
    }

    /// The first `max` bytes of a file (at most `MAX_IO`; all of a shorter
    /// one), and its size: for a look at a file of any size. `Invalid` for
    /// a device, as for one read whole: it may have no end.
    pub fn read_start(&self, path: &str, max: u32) -> Result<(Vec<u8>, u64)> {
        let size = self.stat(path)?.size;
        let c = self.c()?;
        let fd = flat(c.open(path.into(), open_flags::READ))?;
        let start = flat(c.read(fd, 0, max.min(MAX_IO)));
        let _ = c.close(fd);
        Ok((start?.0, size))
    }

    /// Maps a whole file into memory, read-only, rather than copying it out
    /// of the VFS's answer: for large files read once (images, sounds,
    /// programs).
    pub fn map(&self, path: &str) -> Result<MappedFile> {
        let size = self.stat(path)?.size;
        let (vmo, len) = self.call_within(transfer_timeout(size), |c| c.read_file(path.into()))?;
        MappedFile::new(vmo, len)
    }

    /// Replaces (or creates) a file with `data`.
    pub fn write(&self, path: &str, data: &[u8]) -> Result<()> {
        let vmo = Vmo::create(data.len().max(1)).map_err(|_| Error::Fs(FsError::NoSpace))?;
        if !data.is_empty() {
            vmo.write(0, data).map_err(|_| Error::Fs(FsError::Io))?;
        }
        let len = data.len() as u64;
        self.call_within(transfer_timeout(len), |c| c.write_file(path.into(), vmo, len))
    }

    /// Appends `data` to a file, creating it if needed.
    pub fn append(&self, path: &str, data: &[u8]) -> Result<()> {
        let c = self.c()?;
        let fd = flat(c.open(path.into(), open_flags::WRITE | open_flags::CREATE | open_flags::APPEND))?;
        let mut result = Ok(());
        for chunk in data.chunks(MAX_IO as usize) {
            if let Err(e) = flat(c.write(fd, 0, Bytes(chunk.to_vec()))) {
                result = Err(e);
                break;
            }
        }
        let _ = c.close(fd);
        result
    }

    /// Creates a file with `data`, failing with `Exists` if there is one
    /// already: of two programs creating it at once, one fails.
    pub fn create_new(&self, path: &str, data: &[u8]) -> Result<()> {
        let c = self.c()?;
        let fd = flat(c.open(path.into(), open_flags::WRITE | open_flags::CREATE | open_flags::EXCLUSIVE))?;
        let mut result = Ok(());
        let mut offset = 0;
        for chunk in data.chunks(MAX_IO as usize) {
            if let Err(e) = flat(c.write(fd, offset, Bytes(chunk.to_vec()))) {
                result = Err(e);
                break;
            }
            offset += chunk.len() as u64;
        }
        let _ = c.close(fd);
        result
    }

    /// Creates an empty file, or updates the modification time of an
    /// existing one.
    pub fn touch(&self, path: &str) -> Result<()> {
        let c = self.c()?;
        let fd = flat(c.open(path.into(), open_flags::WRITE | open_flags::CREATE))?;
        let r = flat(c.write(fd, 0, Bytes(Vec::new()))).map(|_| ());
        let _ = c.close(fd);
        r
    }

    /// Writes all changes to persistent storage now.
    pub fn sync(&self) -> Result<()> {
        self.call_within(SYNC_TIMEOUT_NS, |c| c.sync())
    }

    /// Copies the file `from` to `to`, which must not exist yet, in one
    /// step. The VFS shares the contents between the two until either
    /// changes, so this takes neither time nor memory, however large the
    /// file.
    pub fn copy_file(&self, from: &str, to: &str) -> Result<()> {
        flat(self.c()?.copy_file(from.into(), to.into()))
    }

    /// Copies a file, or a directory with everything in it, to `to`, which
    /// must not exist yet.
    pub fn copy(&self, from: &str, to: &str) -> Result<()> {
        self.copy_with(from, to, &mut to_the_end).map(|_| ())
    }

    /// Copies a file, or a directory with everything in it, to `to`, which
    /// must not exist yet, telling `hook` of everything copied (each
    /// folder before its contents). A symbolic link is copied as one, with
    /// the path it holds. The copies keep their permission bits, and belong
    /// to whoever makes them.
    pub fn copy_with(&self, from: &str, to: &str, hook: Hook) -> Result<Progress> {
        copy_tree(self, from, to, hook)
    }

    /// Moves `from` to `to`: a rename within one file system, a copy and a
    /// removal across file systems.
    pub fn move_to(&self, from: &str, to: &str) -> Result<()> {
        self.move_to_with(from, to, &mut to_the_end).map(|_| ())
    }

    /// Moves `from` to `to` as [`Fs::move_to`] does, telling `hook` of
    /// what it moved: the item, in one step, or across file systems
    /// everything copied (the original is removed once all is copied).
    pub fn move_to_with(&self, from: &str, to: &str, hook: Hook) -> Result<Progress> {
        move_tree(self, from, to, hook)
    }

    /// Packs `items` (files, and folders with all that is in them) into a
    /// new ZIP archive at `archive`, each under its own name, with its
    /// permission bits, and symbolic links as links: `Exists` if something
    /// is there already, [`Error::Archive`] for two items of one name or
    /// more than an archive holds. An archive that could not be finished, or
    /// was stopped, is removed again.
    pub fn pack_with(&self, items: &[String], archive: &str, hook: Hook) -> Result<Progress> {
        let mut file = NewFile::create(self.c()?, archive)?;
        let result = pack_tree(self, items, archive, &mut |bytes| file.write(bytes), hook);
        file.close();
        if result.is_err() {
            let _ = self.remove(archive);
        }
        result
    }

    /// Writes the SHA-256 checksums of `items` (files, and every file in
    /// the folders among them) to a new list at `list`, as `sha256sum`
    /// writes them, each file under its path from the list's folder. A
    /// symbolic link to a file counts as the file; one in a folder that
    /// leads to a folder, or nowhere, is left out. Fails with `Exists` if
    /// something is there already, [`Error::Outside`] for an item that is
    /// not below that folder. Returns the list's text too.
    pub fn checksums_with(&self, items: &[String], list: &str, hook: Hook) -> Result<(String, Progress)> {
        let (text, progress) = sum_tree(self, items, list, hook)?;
        self.create_new(list, text.as_bytes())?;
        Ok((text, progress))
    }

    /// A name for a new item in `dir` based on `base` that is not in use:
    /// `base`, else `stem (2).ext`, `stem (3).ext`, ...
    pub fn unique_name(&self, dir: &str, base: &str) -> String {
        unique_name(base, |name| self.has_item(&join(dir, name)))
    }

    /// Gives up, for good, this connection's access to the system services'
    /// private directories (`/home/.private`): from now on the VFS treats
    /// it as an application's. For a service that acts on the user's files
    /// for others (the agent), so that nothing it is led to (a Trash item's
    /// info is a file anyone can write) reaches its own private data.
    pub fn renounce_private(&self) -> Result<()> {
        flat(self.c()?.renounce_private())
    }
}

/// Which file a path led to, and how it was then. A program that writes a
/// file it read a while ago keeps the file's stamp from when it read it, and
/// from each time it wrote it, and asks before it writes if there is another
/// by then ([`Stamp::is_another`]): what another program wrote meanwhile would
/// be lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    device: u64,
    inode: u64,
    size: u64,
    modified: u64,
}

impl Stamp {
    /// The stamp of the file that `stat` tells of.
    pub fn of(stat: &Stat) -> Stamp {
        Stamp { device: stat.device, inode: stat.inode, size: stat.size, modified: stat.modified }
    }

    /// Whether there is a file `now` that is not the one `known`, as it was
    /// then, but another one, a changed one, or one where there was none. A
    /// file that is gone has nothing to lose.
    pub fn is_another(now: Option<Stamp>, known: Option<Stamp>) -> bool {
        now.is_some() && now != known
    }
}

/// A folder's entries as people see them: folders first, then by name, case
/// aside.
fn sorted(mut entries: Vec<DirEntry>) -> Vec<DirEntry> {
    entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
    entries
}

/// The calls the walks over trees, and [`make_tree`], make: a VFS
/// connection's, which tests fake. Links are followed as [`Fs`]'s calls of
/// the same names say.
trait Calls {
    fn stat(&self, path: &str) -> Result<Stat>;
    fn stat_link(&self, path: &str) -> Result<Stat>;
    /// The page of folder `dir`'s entries after the name `after`, links
    /// themselves among them.
    fn page(&self, dir: &str, after: &str) -> Result<DirPage>;
    fn mkdir(&self, path: &str) -> Result<()>;
    /// Gives the folder at `path` the permission bits `mode`.
    fn set_mode(&self, path: &str, mode: u32) -> Result<()>;
    fn copy_file(&self, from: &str, to: &str) -> Result<()>;
    fn symlink(&self, target: &str, path: &str) -> Result<()>;
    fn read_link(&self, path: &str) -> Result<String>;
    fn rename(&self, from: &str, to: &str) -> Result<()>;
    fn remove(&self, path: &str) -> Result<()>;
    /// Gives `take` the contents of the file at `path`, a piece at a
    /// time, in order.
    fn feed(&self, path: &str, take: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()>;
}

/// A new file, written a piece at a time ([`Fs::pack_with`]).
struct NewFile<'a> {
    c: &'a vfs::Client,
    fd: u32,
    at: u64,
}

impl<'a> NewFile<'a> {
    /// Makes the file at `path`: `Exists` if something is there.
    fn create(c: &'a vfs::Client, path: &str) -> Result<NewFile<'a>> {
        let fd = flat(c.open(path.into(), open_flags::WRITE | open_flags::CREATE | open_flags::EXCLUSIVE))?;
        Ok(NewFile { c, fd, at: 0 })
    }

    /// Adds `bytes` to its end.
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        for chunk in bytes.chunks(MAX_IO as usize) {
            let mut rest = chunk;
            while !rest.is_empty() {
                let wrote = flat(self.c.write(self.fd, self.at, Bytes(rest.to_vec())))? as usize;
                // A write that takes nothing would never end.
                if wrote == 0 || wrote > rest.len() {
                    return Err(Error::Fs(FsError::Io));
                }
                self.at += wrote as u64;
                rest = &rest[wrote..];
            }
        }
        Ok(())
    }

    fn close(self) {
        let _ = self.c.close(self.fd);
    }
}

impl Calls for Fs {
    fn stat(&self, path: &str) -> Result<Stat> {
        Fs::stat(self, path)
    }

    fn stat_link(&self, path: &str) -> Result<Stat> {
        Fs::stat_link(self, path)
    }

    fn page(&self, dir: &str, after: &str) -> Result<DirPage> {
        self.read_dir_page(dir, after, 0)
    }

    fn mkdir(&self, path: &str) -> Result<()> {
        Fs::mkdir(self, path)
    }

    fn set_mode(&self, path: &str, mode: u32) -> Result<()> {
        self.set_attributes(path, false, Attributes { mode: Some(mode), ..Attributes::default() })
    }

    fn copy_file(&self, from: &str, to: &str) -> Result<()> {
        Fs::copy_file(self, from, to)
    }

    fn symlink(&self, target: &str, path: &str) -> Result<()> {
        Fs::symlink(self, target, path)
    }

    fn read_link(&self, path: &str) -> Result<String> {
        Fs::read_link(self, path)
    }

    fn rename(&self, from: &str, to: &str) -> Result<()> {
        Fs::rename(self, from, to)
    }

    fn remove(&self, path: &str) -> Result<()> {
        Fs::remove(self, path)
    }

    fn feed(&self, path: &str, take: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> {
        let c = self.c()?;
        let fd = flat(c.open(path.into(), open_flags::READ))?;
        let mut at = 0u64;
        let result = loop {
            match flat(c.read(fd, at, MAX_IO)) {
                Ok(piece) if piece.0.is_empty() => break Ok(()),
                Ok(piece) => {
                    at += piece.0.len() as u64;
                    if let Err(e) = take(&piece.0) {
                        break Err(e);
                    }
                }
                Err(e) => break Err(e),
            }
        };
        let _ = c.close(fd);
        result
    }
}

/// Calls `f` with every entry of folder `dir`, a page at a time, in the
/// order of their names' bytes.
fn for_each_entry(c: &impl Calls, dir: &str, mut f: impl FnMut(DirEntry) -> Result<()>) -> Result<()> {
    let mut after = String::new();
    loop {
        let page = c.page(dir, &after)?;
        let Some(last) = page.entries.last().filter(|last| last.name > after) else { return Ok(()) };
        after.clone_from(&last.name);
        for e in page.entries {
            f(e)?;
        }
        if !page.more {
            return Ok(());
        }
    }
}

/// [`Fs::mkdir_all`].
fn make_tree(c: &impl Calls, path: &str) -> Result<()> {
    let mut cur = String::new();
    for comp in path.split('/').filter(|c| !c.is_empty()) {
        cur.push('/');
        cur.push_str(comp);
        match c.stat(&cur) {
            Ok(s) if s.is_dir => {}
            Ok(_) => return Err(Error::Fs(FsError::NotDir)),
            Err(Error::Fs(FsError::NotFound)) => match c.mkdir(&cur) {
                // Another program made it after the look.
                Err(Error::Fs(FsError::Exists)) if c.stat(&cur).is_ok_and(|s| s.is_dir) => {}
                r => r?,
            },
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// [`Fs::remove_all_with`].
fn remove_tree(c: &impl Calls, path: &str, hook: Hook) -> Result<Progress> {
    let mut progress = Progress::default();
    let st = c.stat_link(path)?;
    if !st.is_dir {
        c.remove(path)?;
        done(hook, path, &mut progress, st.size)?;
        return Ok(progress);
    }
    // The folders being emptied, innermost last: each with the name its
    // listing goes on after, and whether it is all listed.
    let mut open = vec![(path.to_string(), String::new(), false)];
    while let Some(top) = open.len().checked_sub(1) {
        if open[top].2 {
            let (dir, ..) = open.swap_remove(top);
            c.remove(&dir)?;
            done(hook, &dir, &mut progress, 0)?;
            continue;
        }
        let page = c.page(&open[top].0, &open[top].1)?;
        let (dir, after, listed) = &mut open[top];
        match page.entries.last() {
            Some(last) if last.name > *after => {
                after.clone_from(&last.name);
                *listed = !page.more;
            }
            _ => *listed = true,
        }
        let dir = dir.clone();
        for e in page.entries {
            let p = join(&dir, &e.name);
            if e.is_dir {
                open.push((p, String::new(), false));
            } else {
                c.remove(&p)?;
                done(hook, &p, &mut progress, e.size)?;
            }
        }
    }
    Ok(progress)
}

/// Whether the permission bits `st` tells of were given to the file, and do
/// not only say that nobody writes to its file system: a copy of a file of
/// the system image is the user's to change, and has the usual ones.
fn bits_are_its_own(st: &Stat) -> bool {
    !st.read_only
}

/// [`Fs::copy_with`].
fn copy_tree(c: &impl Calls, from: &str, to: &str, hook: Hook) -> Result<Progress> {
    if is_within(to, from) {
        return Err(Error::IntoItself);
    }
    let st = c.stat_link(from)?;
    let copy = |from: &str, to: &str, is_link: bool| {
        if is_link { c.symlink(&c.read_link(from)?, to) } else { c.copy_file(from, to) }
    };
    let folder = |to: &str, mode: u32| {
        c.mkdir(to)?;
        let is_usual = mode == Stat::usual_mode(true, false, false);
        if is_usual || !bits_are_its_own(&st) { Ok(()) } else { c.set_mode(to, mode) }
    };
    let mut progress = Progress::default();
    if !st.is_dir {
        // (Where a link leads nowhere, a file would be made there.)
        if c.stat_link(to).is_ok() {
            return Err(Error::Fs(FsError::Exists));
        }
        copy(from, to, st.symlink)?;
        done(hook, to, &mut progress, st.size)?;
        return Ok(progress);
    }
    folder(to, st.mode)?;
    done(hook, to, &mut progress, 0)?;
    // A link on the way to `to` can lead into what is copied. The copy is
    // then found in it, and would go on copying itself.
    let made = c.stat_link(to)?;
    // Folders made whose contents are still to be copied: from where, to
    // where.
    let mut todo = vec![(from.to_string(), to.to_string())];
    while let Some((src, dst)) = todo.pop() {
        for_each_entry(c, &src, |e| {
            let (s, d) = (join(&src, &e.name), join(&dst, &e.name));
            if e.is_dir {
                if (e.inode, st.device) == (made.inode, made.device) {
                    return Err(Error::IntoItself);
                }
                folder(&d, e.mode)?;
                done(hook, &d, &mut progress, 0)?;
                todo.push((s, d));
            } else {
                copy(&s, &d, e.symlink)?;
                done(hook, &d, &mut progress, e.size)?;
            }
            Ok(())
        })?;
    }
    Ok(progress)
}

/// [`Fs::move_to_with`].
fn move_tree(c: &impl Calls, from: &str, to: &str, hook: Hook) -> Result<Progress> {
    if is_within(to, from) {
        return Err(Error::IntoItself);
    }
    match c.rename(from, to) {
        Ok(()) => {
            let mut progress = Progress::default();
            done(hook, to, &mut progress, 0)?;
            Ok(progress)
        }
        Err(Error::Fs(FsError::CrossDevice)) => {
            let progress = copy_tree(c, from, to, hook)?;
            remove_tree(c, from, &mut to_the_end)?;
            Ok(progress)
        }
        Err(e) => Err(e),
    }
}

/// [`Fs::measure`].
fn measure_tree(c: &impl Calls, path: &str, hook: Hook) -> Result<Progress> {
    let st = c.stat_link(path)?;
    let mut progress = Progress::default();
    done(hook, path, &mut progress, if st.is_dir { 0 } else { st.size })?;
    let mut todo = if st.is_dir { vec![path.to_string()] } else { Vec::new() };
    while let Some(dir) = todo.pop() {
        for_each_entry(c, &dir, |e| {
            let p = join(&dir, &e.name);
            done(hook, &p, &mut progress, if e.is_dir { 0 } else { e.size })?;
            if e.is_dir {
                todo.push(p);
            }
            Ok(())
        })?;
    }
    Ok(progress)
}

/// How much of an archive is gathered before it is written out.
const ARCHIVE_PIECE: usize = 256 * 1024;

/// An item to pack, as a look at it or the listing of its folder tells of
/// it.
struct Item<'a> {
    path: &'a str,
    /// Its name in the archive.
    name: &'a str,
    /// Its permission bits.
    mode: u32,
    /// When it last changed, in seconds.
    modified: u64,
}

/// [`Fs::pack_with`]: the archive's bytes go to `out`, in order. The file at
/// `archive` itself is left out, by whichever path it is come to: one made
/// in a folder that is being packed would hold itself, and grow for ever.
fn pack_tree(
    c: &impl Calls,
    items: &[String],
    archive: &str,
    out: &mut dyn FnMut(&[u8]) -> Result<()>,
    hook: Hook,
) -> Result<Progress> {
    let mut writer = zip::Writer::new();
    let mut made = Vec::new();
    let mut progress = Progress::default();
    let own = c.stat_link(archive).ok();
    let is_own = |device: u64, inode: u64| own.is_some_and(|own| (own.device, own.inode) == (device, inode));
    // One file: its contents through the writer, written out as they
    // gather. Or a link.
    let mut file = |writer: &mut zip::Writer, made: &mut Vec<u8>, item: Item, is_link: bool| {
        if is_link {
            return Ok(writer.link(item.name, &c.read_link(item.path)?, item.modified, made)?);
        }
        writer.begin(item.name, item.mode, item.modified, made)?;
        c.feed(item.path, &mut |piece| {
            writer.write(piece, made)?;
            if made.len() >= ARCHIVE_PIECE {
                out(made)?;
                made.clear();
            }
            Ok(())
        })?;
        writer.end(made)?;
        Ok::<(), Error>(())
    };
    for item in items {
        let st = c.stat_link(item)?;
        if is_own(st.device, st.inode) {
            continue;
        }
        let bits = |mode: u32, is_dir: bool, executable: bool| {
            if bits_are_its_own(&st) { mode } else { Stat::usual_mode(is_dir, executable, false) }
        };
        let name = file_name(item);
        let (mode, modified) = (bits(st.mode, st.is_dir, st.executable), st.modified / NS_PER_SEC);
        if !st.is_dir {
            file(&mut writer, &mut made, Item { path: item, name, mode, modified }, st.symlink)?;
            done(hook, item, &mut progress, st.size)?;
            continue;
        }
        writer.folder(name, mode, modified, &mut made)?;
        done(hook, item, &mut progress, 0)?;
        // Folders in the archive whose contents are still to be packed:
        // where they are, and what they are called in it.
        let mut todo = vec![(item.clone(), name.to_string())];
        while let Some((dir, within)) = todo.pop() {
            for_each_entry(c, &dir, |e| {
                if is_own(st.device, e.inode) {
                    return Ok(());
                }
                let (path, name) = (join(&dir, &e.name), alloc::format!("{within}/{}", e.name));
                let (mode, modified) = (bits(e.mode, e.is_dir, e.executable), e.modified / NS_PER_SEC);
                if e.is_dir {
                    writer.folder(&name, mode, modified, &mut made)?;
                    done(hook, &path, &mut progress, 0)?;
                    todo.push((path, name));
                } else {
                    file(&mut writer, &mut made, Item { path: &path, name: &name, mode, modified }, e.symlink)?;
                    done(hook, &path, &mut progress, e.size)?;
                }
                Ok(())
            })?;
        }
    }
    writer.finish(&mut made)?;
    out(&made)?;
    Ok(progress)
}

/// [`Fs::checksums_with`]: the list's text, for the list at `list`.
fn sum_tree(c: &impl Calls, items: &[String], list: &str, hook: Hook) -> Result<(String, Progress)> {
    let folder = parent(list);
    let mut text = String::new();
    let mut progress = Progress::default();
    let mut file = |path: &str, size: u64, progress: &mut Progress| {
        // The file's name as whoever checks the list will have it: below
        // the list's folder (the list itself is not one of its files).
        let name = match path.strip_prefix(folder) {
            Some(rest) if is_within(path, folder) && path != folder => rest.trim_start_matches('/'),
            _ => return Err(Error::Outside),
        };
        if path == list {
            return Ok(());
        }
        if progress.items >= sums::MAX_FILES as u64 {
            return Err(Error::TooMany);
        }
        let mut sum = Sum::new();
        c.feed(path, &mut |piece| {
            sum.update(piece);
            Ok(())
        })?;
        text.push_str(&sums::line(&sum.finish(), name));
        done(hook, path, progress, size)
    };
    for item in items {
        let st = c.stat(item)?;
        if !st.is_dir {
            file(item, st.size, &mut progress)?;
            continue;
        }
        let mut todo = vec![item.clone()];
        while let Some(dir) = todo.pop() {
            for_each_entry(c, &dir, |e| {
                let path = join(&dir, &e.name);
                if e.is_dir {
                    todo.push(path);
                    return Ok(());
                }
                if !e.symlink {
                    return file(&path, e.size, &mut progress);
                }
                match c.stat(&path) {
                    // What a device gives has no end.
                    Ok(to) if !(to.is_dir || to.char_device || to.socket) => file(&path, to.size, &mut progress),
                    _ => Ok(()),
                }
            })?;
        }
    }
    Ok((text, progress))
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/files/fs/tests.rs"]
mod tests;
