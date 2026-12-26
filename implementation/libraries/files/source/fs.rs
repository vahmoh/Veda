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
mod tests {
    use super::*;
    use crate::path::{file_name, parent};
    use alloc::collections::BTreeMap;
    use alloc::string::ToString;
    use core::cell::{Cell, RefCell};
    use core::ops::Bound;

    /// Entries in a page of the fake's listings: few, so that walks page.
    const PAGE: usize = 3;

    /// When everything in the fake last changed: 2026-12-21 13:45:10, and a
    /// part of a second.
    const WHEN: u64 = 1_797_860_710_123_456_789;

    /// What the fake has at a path.
    #[derive(Debug, Clone)]
    struct Node {
        /// A file's size (a link's, of the path it holds); none for a folder.
        size: Option<u64>,
        /// The path a symbolic link holds.
        target: Option<String>,
        mode: u32,
        inode: u64,
    }

    impl Node {
        fn stat(&self, path: &str) -> Stat {
            Stat {
                is_dir: self.size.is_none(),
                size: self.size.unwrap_or(0),
                symlink: self.target.is_some(),
                mode: self.mode,
                inode: self.inode,
                modified: WHEN,
                read_only: is_within(path, "/system"),
                char_device: is_within(path, "/dev") && self.size.is_some(),
                device: if is_within(path, "/other") { 2 } else { 1 },
                ..Default::default()
            }
        }
    }

    /// A file system in memory, by folder and name. The root is always
    /// there. `/system` is read-only, `/dev` holds devices, and `/other` is
    /// another file system.
    #[derive(Default)]
    struct Fake {
        nodes: RefCell<BTreeMap<(String, String), Node>>,
        /// What another program is about to make ([`Fake::made_meanwhile`]).
        rival: RefCell<Option<(String, Option<u64>)>>,
        has_links: Cell<bool>,
        made: Cell<u64>,
    }

    fn key(path: &str) -> (String, String) {
        (parent(path).to_string(), file_name(path).to_string())
    }

    impl Fake {
        fn node(&self, path: &str) -> Option<Node> {
            if path == "/" {
                return Some(Node { size: None, target: None, mode: 0o755, inode: 0 });
            }
            self.nodes.borrow().get(&key(path)).cloned()
        }

        fn get(&self, path: &str) -> Option<Option<u64>> {
            self.node(path).map(|node| node.size)
        }

        fn put(&self, path: &str, size: Option<u64>, target: Option<&str>) -> Result<()> {
            // Bounded, as in the VFS: what goes round for ever fails.
            if path.len() > 8192 {
                return Err(Error::Fs(FsError::Invalid));
            }
            self.made.set(self.made.get() + 1);
            let mode = Stat::usual_mode(size.is_none(), false, is_within(path, "/system"));
            let node = Node { size, target: target.map(String::from), mode, inode: self.made.get() };
            self.nodes.borrow_mut().insert(key(path), node);
            Ok(())
        }

        fn add(&self, path: &str, size: Option<u64>) -> Result<()> {
            self.put(path, size, None)
        }

        fn add_link(&self, path: &str, target: &str) {
            self.has_links.set(true);
            self.put(path, Some(target.len() as u64), Some(target)).unwrap();
        }

        /// Has another program make `path` (a folder, or a file of the
        /// size) just before the next `mkdir` of it: after a look for it.
        fn made_meanwhile(&self, path: &str, size: Option<u64>) {
            *self.rival.borrow_mut() = Some((path.to_string(), size));
        }

        /// Every path below `dir`, with what it is: its size, its
        /// permission bits, and the path it holds.
        fn below(&self, dir: &str) -> Vec<(String, Option<u64>, u32, Option<String>)> {
            let mut out: Vec<_> = self
                .nodes
                .borrow()
                .iter()
                .map(|((p, n), node)| (join(p, n), node.clone()))
                .filter(|(path, _)| is_within(path, dir) && path != dir)
                .map(|(path, node)| (path[dir.len()..].to_string(), node.size, node.mode, node.target))
                .collect();
            out.sort();
            out
        }

        /// Where `path` is, without links; one that its last name has is
        /// followed if `follow`.
        fn real(&self, path: &str, follow: bool) -> Result<String> {
            if !self.has_links.get() {
                return Ok(path.to_string());
            }
            let names = |path: &str| path.split('/').rev().map(String::from).collect::<Vec<_>>();
            let (mut to_go, mut at, mut links) = (names(path), "/".to_string(), 0);
            while let Some(name) = to_go.pop() {
                match &name[..] {
                    "" | "." => {}
                    ".." => at = parent(&at).to_string(),
                    name => match self.node(&join(&at, name)).and_then(|node| node.target) {
                        Some(target) if follow || !to_go.is_empty() => {
                            links += 1;
                            if links > 40 {
                                return Err(Error::Fs(FsError::Loop));
                            }
                            if target.starts_with('/') {
                                at = "/".to_string();
                            }
                            to_go.extend(names(&target));
                        }
                        _ => at = join(&at, name),
                    },
                }
            }
            Ok(at)
        }

        /// The node `path` leads to, and where it is.
        fn find(&self, path: &str, follow: bool) -> Result<(String, Node)> {
            let at = self.real(path, follow)?;
            let node = self.node(&at).ok_or(Error::Fs(FsError::NotFound))?;
            Ok((at, node))
        }

        /// Where something new at `path` goes.
        fn free(&self, path: &str) -> Result<String> {
            let at = self.real(path, false)?;
            match (self.get(&at), self.get(parent(&at))) {
                (Some(_), _) => Err(Error::Fs(FsError::Exists)),
                (None, Some(None)) => Ok(at),
                _ => Err(Error::Fs(FsError::NotFound)),
            }
        }
    }

    impl Calls for Fake {
        fn stat(&self, path: &str) -> Result<Stat> {
            self.find(path, true).map(|(at, node)| node.stat(&at))
        }

        fn stat_link(&self, path: &str) -> Result<Stat> {
            self.find(path, false).map(|(at, node)| node.stat(&at))
        }

        fn page(&self, dir: &str, after: &str) -> Result<DirPage> {
            let (dir, node) = self.find(dir, true)?;
            if node.size.is_some() {
                return Err(Error::Fs(FsError::NotDir));
            }
            let nodes = self.nodes.borrow();
            let start = (dir.clone(), after.to_string());
            let mut rest = nodes.range((Bound::Excluded(start), Bound::Unbounded)).take_while(|((p, _), _)| *p == dir);
            let entries = rest
                .by_ref()
                .take(PAGE)
                .map(|((_, name), node)| {
                    let stat = node.stat("");
                    DirEntry {
                        name: name.clone(),
                        is_dir: stat.is_dir,
                        size: stat.size,
                        modified: stat.modified,
                        inode: stat.inode,
                        symlink: stat.symlink,
                        mode: stat.mode,
                        ..Default::default()
                    }
                })
                .collect();
            Ok(DirPage { entries, more: rest.next().is_some() })
        }

        fn mkdir(&self, path: &str) -> Result<()> {
            let rival = self.rival.borrow_mut().take_if(|(made, _)| made == path);
            if let Some((made, size)) = rival {
                self.add(&made, size)?;
            }
            self.add(&self.free(path)?, None)
        }

        fn set_mode(&self, path: &str, mode: u32) -> Result<()> {
            let (at, _) = self.find(path, false)?;
            self.nodes.borrow_mut().get_mut(&key(&at)).unwrap().mode = mode;
            Ok(())
        }

        fn copy_file(&self, from: &str, to: &str) -> Result<()> {
            let (_, node) = self.find(from, true)?;
            match node.size {
                Some(size) => self.add(&self.free(&self.real(to, true)?)?, Some(size)),
                None => Err(Error::Fs(FsError::IsDir)),
            }
        }

        fn symlink(&self, target: &str, path: &str) -> Result<()> {
            self.add_link(&self.free(path)?, target);
            Ok(())
        }

        fn read_link(&self, path: &str) -> Result<String> {
            self.find(path, false)?.1.target.ok_or(Error::Fs(FsError::Invalid))
        }

        fn rename(&self, from: &str, to: &str) -> Result<()> {
            let ((from, node), to) = (self.find(from, false)?, self.free(to)?);
            if node.stat(&from).device != node.stat(&to).device {
                return Err(Error::Fs(FsError::CrossDevice));
            }
            assert!(self.below(&from).is_empty(), "the fake renames single files");
            self.nodes.borrow_mut().remove(&key(&from));
            self.nodes.borrow_mut().insert(key(&to), node);
            Ok(())
        }

        fn remove(&self, path: &str) -> Result<()> {
            let (at, node) = self.find(path, false)?;
            if node.size.is_none() && !self.page(&at, "")?.entries.is_empty() {
                return Err(Error::Fs(FsError::NotEmpty));
            }
            self.nodes.borrow_mut().remove(&key(&at));
            Ok(())
        }

        fn feed(&self, path: &str, take: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> {
            let (at, node) = self.find(path, true)?;
            assert!(!node.stat(&at).char_device, "a device has no end");
            match node.size {
                Some(size) => contents(&at, size).chunks(3).try_for_each(take),
                None => Err(Error::Fs(FsError::IsDir)),
            }
        }
    }

    /// What the fake's file at `path` holds: its path, over and over.
    fn contents(path: &str, size: u64) -> Vec<u8> {
        path.bytes().cycle().take(size as usize).collect()
    }

    /// The names in an archive, in its central directory's order, each
    /// with what it unpacks to, and its type and permission bits.
    fn unpacked(archive: &[u8]) -> Vec<(String, Vec<u8>, usize)> {
        let u16_at = |at: usize| u16::from_le_bytes([archive[at], archive[at + 1]]) as usize;
        let u32_at = |at: usize| u32::from_le_bytes(archive[at..at + 4].try_into().unwrap()) as usize;
        let end = archive.len() - 22;
        let mut at = u32_at(end + 16);
        let mut entries = Vec::new();
        for _ in 0..u16_at(end + 10) {
            let (packed, name_len, local) = (u32_at(at + 20), u16_at(at + 28), u32_at(at + 42));
            let name = String::from_utf8(archive[at + 46..at + 46 + name_len].to_vec()).unwrap();
            let data = &archive[local + 30 + name_len..local + 30 + name_len + packed];
            let is_deflated = u16_at(at + 10) != 0;
            let contents =
                if is_deflated { miniz_oxide::inflate::decompress_to_vec(data).unwrap() } else { data.to_vec() };
            // 13:45:10 on 21 December 2026.
            let when = (13 << 11 | 45 << 5 | 5, (2026 - 1980) << 9 | 12 << 5 | 21);
            assert_eq!((u16_at(at + 12), u16_at(at + 14)), when, "{name}");
            entries.push((name, contents, u16_at(at + 40)));
            at += 46 + name_len;
        }
        assert_eq!(at, end);
        entries
    }

    /// Packs `items` of `fs` into `/out.zip`; the archive's bytes.
    fn pack(fs: &Fake, items: &[&str], hook: Hook) -> Result<(Vec<u8>, Progress)> {
        pack_to(fs, items, "/out.zip", hook)
    }

    /// Packs `items` of `fs` into `archive`; the archive's bytes.
    fn pack_to(fs: &Fake, items: &[&str], archive: &str, hook: Hook) -> Result<(Vec<u8>, Progress)> {
        let items: Vec<String> = items.iter().map(|i| i.to_string()).collect();
        let mut out = Vec::new();
        let progress = pack_tree(
            fs,
            &items,
            archive,
            &mut |bytes| {
                out.extend_from_slice(bytes);
                Ok(())
            },
            hook,
        )?;
        Ok((out, progress))
    }

    #[test]
    fn a_file_is_another_once_it_or_its_contents_changed() {
        let fs = Fake::default();
        fs.add("/notes.txt", Some(10)).unwrap();
        let stat = fs.stat("/notes.txt").unwrap();
        let known = Some(Stamp::of(&stat));
        assert!(!Stamp::is_another(Some(Stamp::of(&stat)), known));
        // Written again: longer, or as long but later.
        assert!(Stamp::is_another(Some(Stamp::of(&Stat { size: 11, ..stat })), known));
        assert!(Stamp::is_another(Some(Stamp::of(&Stat { modified: WHEN + 1, ..stat })), known));
        // Another file has its name: one put in its place, or on another
        // file system.
        fs.add("/notes.txt", Some(10)).unwrap();
        assert!(Stamp::is_another(Some(Stamp::of(&fs.stat("/notes.txt").unwrap())), known));
        assert!(Stamp::is_another(Some(Stamp::of(&Stat { device: 2, ..stat })), known));
        // Read, or its permissions changed: what it holds is what it was.
        assert!(!Stamp::is_another(Some(Stamp::of(&Stat { mode: 0o600, ..stat })), known));
        // It is there where there was none; one that is gone is none.
        assert!(Stamp::is_another(known, None));
        assert!(!Stamp::is_another(None, known));
        assert!(!Stamp::is_another(None, None));
    }

    #[test]
    fn packing_takes_files_and_whole_folders() {
        let fs = sample();
        fs.add("/notes.md", Some(40)).unwrap();
        let mut seen = Vec::new();
        let (archive, packed) = pack(&fs, &["/src", "/notes.md"], &mut log(&mut seen)).unwrap();
        // As a count of the tree says, and the file beside it.
        assert_eq!(packed, Progress { items: 19, bytes: 62 });
        assert_eq!(seen.last().unwrap().1, packed);
        let entries = unpacked(&archive);
        let names: Vec<&str> = entries.iter().map(|(n, ..)| n.as_str()).collect();
        // Each under its own name, a folder before what is in it, an
        // empty folder kept.
        assert_eq!(names.len(), 19);
        assert_eq!(&names[..3], ["src/", "src/a.txt", "src/b/"]);
        assert!(names.contains(&"src/b/empty/") && names.contains(&"src/b/d/e") && names.contains(&"src/many/9"));
        assert_eq!(names[18], "notes.md");
        assert!(
            names.iter().position(|n| *n == "src/b/d/").unwrap()
                < names.iter().position(|n| *n == "src/b/d/e").unwrap()
        );
        for (name, held, mode) in &entries {
            assert_eq!(*mode, if name.ends_with('/') { 0o040_755 } else { 0o100_644 }, "{name}");
            if !name.ends_with('/') {
                let path = alloc::format!("/{name}");
                assert_eq!(*held, contents(&path, fs.get(&path).unwrap().unwrap()), "{name}");
            }
        }
        // The same again is the same archive.
        assert_eq!(pack(&fs, &["/src", "/notes.md"], &mut to_the_end).unwrap().0, archive);
    }

    #[test]
    fn packing_refuses_what_an_archive_cannot_hold() {
        let fs = sample();
        fs.add("/other", None).unwrap();
        fs.add("/other/a.txt", Some(1)).unwrap();
        // Two items of one name would be one entry.
        assert_eq!(
            pack(&fs, &["/src/a.txt", "/other/a.txt"], &mut to_the_end).unwrap_err(),
            Error::Archive(zip::Error::Twice)
        );
        assert_eq!(pack(&fs, &["/nothing"], &mut to_the_end).unwrap_err(), Error::Fs(FsError::NotFound));
        assert_eq!(pack(&fs, &["/"], &mut to_the_end).unwrap_err(), Error::Archive(zip::Error::Name));
        // The archive is not packed into itself, wherever it is made.
        fs.add("/out.zip", Some(9)).unwrap();
        let (archive, packed) = pack(&fs, &["/out.zip", "/other"], &mut to_the_end).unwrap();
        assert_eq!(packed.items, 2);
        assert_eq!(unpacked(&archive).len(), 2);
        // Stopped when told, after the item it was on.
        let mut stop =
            |_: &str, p: Progress| if p.items == 4 { ControlFlow::Break(()) } else { ControlFlow::Continue(()) };
        assert_eq!(pack(&fs, &["/src"], &mut stop).unwrap_err(), Error::Cancelled);
    }

    #[test]
    fn checksums_are_listed_by_the_names_below_the_list() {
        let fs = sample();
        let items = ["/src/a.txt".to_string(), "/src/b".to_string()];
        let mut seen = Vec::new();
        let (text, summed) = sum_tree(&fs, &items, "/src/SHA256SUMS", &mut log(&mut seen)).unwrap();
        // Files alone: the one named, and those in the folder.
        assert_eq!(summed, Progress { items: 3, bytes: 12 });
        let sum = |path: &str| {
            let mut s = Sum::new();
            s.update(&contents(path, fs.get(path).unwrap().unwrap()));
            s.finish()
        };
        assert_eq!(
            text,
            alloc::format!(
                "{}{}{}",
                sums::line(&sum("/src/a.txt"), "a.txt"),
                sums::line(&sum("/src/b/c.txt"), "b/c.txt"),
                sums::line(&sum("/src/b/d/e"), "b/d/e")
            )
        );
        // The list itself is no file of its own list.
        fs.add("/src/SHA256SUMS", Some(5)).unwrap();
        let (again, _) = sum_tree(&fs, &["/src".to_string()], "/src/SHA256SUMS", &mut to_the_end).unwrap();
        assert_eq!(again.lines().count(), 13);
        assert!(!again.contains("SHA256SUMS"));
        // A file elsewhere has no name in this list.
        fs.add("/elsewhere", Some(1)).unwrap();
        assert_eq!(
            sum_tree(&fs, &["/elsewhere".to_string()], "/src/SHA256SUMS", &mut to_the_end).unwrap_err(),
            Error::Outside
        );
        assert_eq!(
            sum_tree(&fs, &["/srcs".to_string()], "/src/SHA256SUMS", &mut to_the_end).unwrap_err(),
            Error::Fs(FsError::NotFound)
        );
        // No more files than a list holds.
        fs.add("/big", None).unwrap();
        for i in 0..=sums::MAX_FILES {
            fs.add(&alloc::format!("/big/{i}"), Some(0)).unwrap();
        }
        assert_eq!(
            sum_tree(&fs, &["/big".to_string()], "/big/SHA256SUMS", &mut to_the_end).unwrap_err(),
            Error::TooMany
        );
    }

    /// Puts links into [`sample`]'s tree: to a file and to the folder above
    /// in it, to a folder outside it, a device and nothing.
    fn link_sample(fs: &Fake) {
        fs.add("/outside", None).unwrap();
        fs.add("/outside/kept", Some(1000)).unwrap();
        fs.add("/dev", None).unwrap();
        fs.add("/dev/zero", Some(0)).unwrap();
        for (path, target) in [
            ("/src/b/file", "../a.txt"),
            ("/src/b/up", ".."),
            ("/src/folder", "/outside"),
            ("/src/zero", "/dev/zero"),
            ("/src/nowhere", "gone"),
        ] {
            fs.add_link(path, target);
        }
    }

    #[test]
    fn links_are_not_followed_out_of_a_tree_or_round_in_it() {
        let fs = sample();
        link_sample(&fs);
        // The 18 items there were, and 5 links of the paths they hold.
        let all = Progress { items: 23, bytes: 22 + 8 + 2 + 8 + 9 + 4 };
        let mut seen = Vec::new();
        assert_eq!(copy_tree(&fs, "/src", "/dst", &mut log(&mut seen)), Ok(all));
        assert_eq!(fs.below("/dst"), fs.below("/src"));
        assert_eq!(fs.read_link("/dst/b/file").unwrap(), "../a.txt");
        assert_eq!(measure_tree(&fs, "/dst", &mut to_the_end), Ok(all));
        assert_eq!(remove_tree(&fs, "/dst", &mut to_the_end), Ok(all));
        assert!(fs.get("/dst").is_none());
        // The same of a link itself, whether it leads to a folder or nowhere.
        for (link, bytes) in [("/src/folder", 8), ("/src/nowhere", 4)] {
            let one = Progress { items: 1, bytes };
            assert_eq!(measure_tree(&fs, link, &mut to_the_end), Ok(one));
            assert_eq!(copy_tree(&fs, link, "/copy", &mut to_the_end), Ok(one));
            assert_eq!(fs.read_link("/copy"), fs.read_link(link));
            assert_eq!(copy_tree(&fs, link, "/copy", &mut to_the_end), Err(Error::Fs(FsError::Exists)));
            assert_eq!(remove_tree(&fs, "/copy", &mut to_the_end), Ok(one));
            assert!(fs.get("/copy").is_none() && fs.get(link).is_some());
        }
        // What the links led to is as it was.
        assert_eq!(fs.get("/outside/kept"), Some(Some(1000)));
        assert_eq!(fs.get("/src/a.txt"), Some(Some(3)));
        // A path that leads through a link is followed up to its last name.
        assert_eq!(remove_tree(&fs, "/src/folder/kept", &mut to_the_end), Ok(Progress { items: 1, bytes: 1000 }));
        assert!(fs.below("/outside").is_empty());
    }

    #[test]
    fn a_folder_is_not_copied_into_itself_through_a_link() {
        let fs = sample();
        fs.add_link("/way", "/src/b/d");
        assert_eq!(copy_tree(&fs, "/src", "/way/copy", &mut to_the_end), Err(Error::IntoItself));
        // Beside what is copied, there is no harm in it.
        fs.add_link("/beside", "/src/many");
        assert_eq!(copy_tree(&fs, "/src/a.txt", "/beside/a", &mut to_the_end).map(|p| p.items), Ok(1));
        assert_eq!(copy_tree(&fs, "/src/b/empty", "/beside/b", &mut to_the_end).map(|p| p.items), Ok(1));
        assert_eq!(fs.get("/src/many/b"), Some(None));
        // Another file system has numbers of its own.
        fs.add("/other", None).unwrap();
        let next = fs.made.get() + 1;
        fs.nodes.borrow_mut().get_mut(&key("/src/b")).unwrap().inode = next;
        assert!(copy_tree(&fs, "/src", "/other/src", &mut to_the_end).is_ok());
    }

    #[test]
    fn folders_are_copied_with_their_permission_bits() {
        let fs = sample();
        for (path, mode) in [("/src", 0o700), ("/src/b", 0o2775), ("/src/b/empty", 0o555)] {
            fs.set_mode(path, mode).unwrap();
        }
        copy_tree(&fs, "/src", "/dst", &mut to_the_end).unwrap();
        assert_eq!(fs.below("/dst"), fs.below("/src"));
        assert_eq!(fs.node("/dst").unwrap().mode, 0o700);
        // Those of the system image say that nobody writes to it. Copies
        // are the user's to change.
        fs.add("/system", None).unwrap();
        fs.add("/system/share", None).unwrap();
        fs.add("/system/share/fonts", None).unwrap();
        assert_eq!(fs.node("/system/share").unwrap().mode, 0o555);
        copy_tree(&fs, "/system/share", "/share", &mut to_the_end).unwrap();
        assert_eq!((fs.node("/share").unwrap().mode, fs.node("/share/fonts").unwrap().mode), (0o755, 0o755));
    }

    #[test]
    fn a_move_to_another_file_system_copies_and_removes() {
        let fs = sample();
        link_sample(&fs);
        fs.add("/other", None).unwrap();
        let (count, tree) = (measure_tree(&fs, "/src", &mut to_the_end), fs.below("/src"));
        assert_eq!(move_tree(&fs, "/src", "/other/src", &mut to_the_end), count);
        assert_eq!(fs.below("/other/src"), tree);
        assert!(fs.get("/src").is_none() && fs.get("/outside/kept").is_some());
        // Within one, the item moves in one step, a link itself.
        let link = "/other/src/nowhere";
        assert_eq!(move_tree(&fs, link, "/other/moved", &mut to_the_end).map(|p| p.items), Ok(1));
        assert_eq!((fs.read_link("/other/moved").unwrap(), fs.get(link)), ("gone".to_string(), None));
        // Nothing is removed that was not copied whole.
        let mut stop =
            |_: &str, p: Progress| if p.items == 9 { ControlFlow::Break(()) } else { ControlFlow::Continue(()) };
        assert_eq!(move_tree(&fs, "/other/src", "/back", &mut stop), Err(Error::Cancelled));
        assert_eq!(fs.below("/other/src").len(), tree.len() - 1);
        assert_eq!(move_tree(&fs, "/other/src", "/other/src/x", &mut to_the_end), Err(Error::IntoItself));
    }

    #[test]
    fn an_archive_holds_links_as_links() {
        let fs = sample();
        link_sample(&fs);
        fs.set_mode("/src/b", 0o700).unwrap();
        fs.set_mode("/src/a.txt", 0o600).unwrap();
        let (archive, packed) = pack(&fs, &["/src", "/src/nowhere"], &mut to_the_end).unwrap();
        assert_eq!(packed.items, 24);
        let entries = unpacked(&archive);
        let held = |name: &str| {
            let (_, contents, mode) = entries.iter().find(|(n, ..)| n == name).unwrap();
            (core::str::from_utf8(contents).unwrap(), *mode)
        };
        assert_eq!(held("src/b/file"), ("../a.txt", 0o120_777));
        assert_eq!(held("src/b/up"), ("..", 0o120_777));
        assert_eq!(held("src/folder"), ("/outside", 0o120_777));
        assert_eq!(held("nowhere"), ("gone", 0o120_777));
        assert_eq!(held("src/a.txt"), ("/sr", 0o100_600));
        assert_eq!(held("src/b/"), ("", 0o040_700));
        // What the system image lets nobody write is not so in an archive.
        fs.add("/system", None).unwrap();
        fs.add("/system/motd", Some(4)).unwrap();
        assert_eq!(unpacked(&pack(&fs, &["/system/motd"], &mut to_the_end).unwrap().0)[0].2, 0o100_644);

        // An archive made in what it packs is left out, though the paths do
        // not say that it is there.
        fs.add_link("/way", "/src/b");
        fs.add("/src/b/out.zip", Some(50)).unwrap();
        let (archive, again) = pack_to(&fs, &["/src"], "/way/out.zip", &mut to_the_end).unwrap();
        assert_eq!(again.items, 23);
        assert!(!unpacked(&archive).iter().any(|(name, ..)| name.ends_with("out.zip")));
        assert_eq!(pack_to(&fs, &["/src/b/out.zip"], "/way/out.zip", &mut to_the_end).unwrap().1.items, 0);
    }

    #[test]
    fn checksums_are_of_what_links_to_files_lead_to() {
        let fs = sample();
        link_sample(&fs);
        let list = |items: &[&str]| {
            let items: Vec<String> = items.iter().map(|i| i.to_string()).collect();
            sum_tree(&fs, &items, "/src/SHA256SUMS", &mut to_the_end)
        };
        let line = |path: &str, size: u64, name: &str| {
            let mut sum = Sum::new();
            sum.update(&contents(path, size));
            sums::line(&sum.finish(), name)
        };
        let (text, summed) = list(&["/src"]).unwrap();
        // The 13 files, and the one link to a file.
        assert_eq!((text.lines().count(), summed), (14, Progress { items: 14, bytes: 22 + 3 }));
        assert!(text.contains(&line("/src/a.txt", 3, "a.txt")));
        assert!(text.contains(&line("/src/a.txt", 3, "b/file")));
        // A link that is asked for by name leads to a whole folder.
        assert_eq!(list(&["/src/folder"]).unwrap().0, line("/outside/kept", 1000, "folder/kept"));
        assert_eq!(list(&["/src/nowhere"]).unwrap_err(), Error::Fs(FsError::NotFound));
    }

    #[test]
    fn folders_are_made_where_links_lead() {
        let fs = Fake::default();
        fs.add("/data", None).unwrap();
        fs.add_link("/home", "data");
        assert_eq!(make_tree(&fs, "/home/user/x"), Ok(()));
        assert_eq!(fs.get("/data/user/x"), Some(None));
        // The name of a link that leads nowhere is taken.
        fs.add_link("/data/user/gone", "nowhere");
        assert_eq!(make_tree(&fs, "/home/user/gone/x"), Err(Error::Fs(FsError::Exists)));
        assert_eq!(fs.get("/data/user/nowhere"), None);
    }

    /// A tree with folders in folders, and a folder of many files.
    fn sample() -> Fake {
        let fs = Fake::default();
        fs.add("/src", None).unwrap();
        fs.add("/src/a.txt", Some(3)).unwrap();
        fs.add("/src/b", None).unwrap();
        fs.add("/src/b/c.txt", Some(4)).unwrap();
        fs.add("/src/b/d", None).unwrap();
        fs.add("/src/b/d/e", Some(5)).unwrap();
        fs.add("/src/b/empty", None).unwrap();
        fs.add("/src/many", None).unwrap();
        for i in 0..10 {
            fs.add(&alloc::format!("/src/many/{i}"), Some(1)).unwrap();
        }
        fs
    }

    /// A hook that keeps what it was told.
    fn log(seen: &mut Vec<(String, Progress)>) -> impl FnMut(&str, Progress) -> ControlFlow<()> + '_ {
        |path, p| {
            seen.push((path.to_string(), p));
            ControlFlow::Continue(())
        }
    }

    fn position(seen: &[(String, Progress)], path: &str) -> usize {
        seen.iter().position(|(p, _)| p == path).unwrap()
    }

    #[test]
    fn walks_copy_count_and_remove_whole_trees() {
        let fs = sample();
        let mut seen = Vec::new();
        let copied = copy_tree(&fs, "/src", "/dst", &mut log(&mut seen)).unwrap();
        assert_eq!(fs.below("/dst"), fs.below("/src"));
        // The folder and the 17 items in it.
        assert_eq!(copied, Progress { items: 18, bytes: 22 });
        assert_eq!(seen.last().unwrap().1, copied);
        // Each folder before what is in it.
        assert!(position(&seen, "/dst/b") < position(&seen, "/dst/b/d/e"));
        assert_eq!(measure_tree(&fs, "/dst", &mut to_the_end), Ok(copied));
        assert_eq!(measure_tree(&fs, "/dst/a.txt", &mut to_the_end), Ok(Progress { items: 1, bytes: 3 }));
        let mut seen = Vec::new();
        assert_eq!(remove_tree(&fs, "/src", &mut log(&mut seen)), Ok(copied));
        assert!(fs.get("/src").is_none() && fs.below("/src").is_empty());
        // Each folder after what was in it.
        assert!(position(&seen, "/src/b/d/e") < position(&seen, "/src/b/d"));
        assert_eq!(seen.last().unwrap().0, "/src");
        assert_eq!(remove_tree(&fs, "/dst/a.txt", &mut to_the_end), Ok(Progress { items: 1, bytes: 3 }));
        assert!(fs.get("/dst/a.txt").is_none() && fs.get("/dst/b/c.txt").is_some());
    }

    #[test]
    fn copies_go_nowhere_taken() {
        let fs = sample();
        assert_eq!(copy_tree(&fs, "/src", "/src/b/x", &mut to_the_end), Err(Error::IntoItself));
        fs.add("/dst", None).unwrap();
        assert_eq!(copy_tree(&fs, "/src", "/dst", &mut to_the_end), Err(Error::Fs(FsError::Exists)));
        assert_eq!(copy_tree(&fs, "/src/a.txt", "/dst/x/a", &mut to_the_end), Err(Error::Fs(FsError::NotFound)));
        assert_eq!(copy_tree(&fs, "/nothing", "/x", &mut to_the_end), Err(Error::Fs(FsError::NotFound)));
        assert!(fs.below("/dst").is_empty());
        // A link that leads nowhere has its name, and no copy goes on from
        // it.
        fs.add_link("/link", "dst/new");
        for from in ["/src", "/src/a.txt"] {
            assert_eq!(copy_tree(&fs, from, "/link", &mut to_the_end), Err(Error::Fs(FsError::Exists)), "{from}");
        }
        assert!(fs.below("/dst").is_empty());
    }

    #[test]
    fn folders_made_meanwhile_will_do() {
        let fs = Fake::default();
        fs.add("/home", None).unwrap();
        fs.add("/home/user", None).unwrap();
        // Another program makes `/home/user/.config` between this one's
        // look for it and its `mkdir`, as two saving their settings at
        // once on a new home do.
        fs.made_meanwhile("/home/user/.config", None);
        assert_eq!(make_tree(&fs, "/home/user/.config/wlan"), Ok(()));
        assert_eq!(fs.get("/home/user/.config/wlan"), Some(None));
        // Making it again finds it all there.
        assert_eq!(make_tree(&fs, "/home/user/.config/wlan"), Ok(()));
        // A file is no folder, whether it was there or made meanwhile.
        fs.add("/home/user/notes", Some(1)).unwrap();
        assert_eq!(make_tree(&fs, "/home/user/notes/x"), Err(Error::Fs(FsError::NotDir)));
        fs.made_meanwhile("/home/user/.config/editor", Some(1));
        assert_eq!(make_tree(&fs, "/home/user/.config/editor/x"), Err(Error::Fs(FsError::Exists)));
        assert_eq!(fs.get("/home/user/.config/editor/x"), None);
    }

    #[test]
    fn walks_stop_when_told() {
        let fs = sample();
        let stop_at = |n: u64| {
            move |_: &str, p: Progress| if p.items == n { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
        };
        assert_eq!(copy_tree(&fs, "/src", "/dst", &mut stop_at(5)), Err(Error::Cancelled));
        // What it did before it stopped stays done: the folder and 4 items.
        assert_eq!(fs.below("/dst").len(), 4);
        assert_eq!(remove_tree(&fs, "/src", &mut stop_at(3)), Err(Error::Cancelled));
        assert_eq!(fs.below("/src").len(), 17 - 3);
        assert_eq!(measure_tree(&fs, "/src", &mut stop_at(1)), Err(Error::Cancelled));
    }

    #[test]
    fn walks_follow_any_depth_on_a_small_stack() {
        // Far deeper than a walk that recursed could go on this stack.
        std::thread::Builder::new()
            .stack_size(128 << 10)
            .spawn(|| {
                let fs = Fake::default();
                let mut path = String::from("/deep");
                fs.add(&path, None).unwrap();
                for _ in 0..3_000 {
                    path.push_str("/d");
                    fs.add(&path, None).unwrap();
                }
                fs.add(&join(&path, "end"), Some(7)).unwrap();
                let all = Progress { items: 3_002, bytes: 7 };
                assert_eq!(copy_tree(&fs, "/deep", "/copy", &mut to_the_end), Ok(all));
                assert_eq!(measure_tree(&fs, "/copy", &mut to_the_end), Ok(all));
                assert_eq!(remove_tree(&fs, "/deep", &mut to_the_end), Ok(all));
                assert!(fs.get("/deep").is_none());
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn errors_flatten() {
        assert_eq!(flat(Ok::<_, IpcError>(Ok::<u8, FsError>(1))), Ok(1));
        assert_eq!(flat::<u8>(Ok(Err(FsError::NotFound))), Err(Error::Fs(FsError::NotFound)));
        assert_eq!(flat::<u8>(Err(IpcError::PeerClosed)), Err(Error::Ipc));
        assert_eq!(flat::<u8>(Err(IpcError::Kernel(abi::Error::TimedOut))), Err(Error::Ipc));
        // What could not be asked, or answered, is not a VFS gone silent.
        assert_eq!(flat::<u8>(Err(IpcError::TooLarge)), Err(Error::Fs(FsError::Invalid)));
        assert_eq!(flat::<u8>(Err(IpcError::Refused(ipc::Refusal::Malformed))), Err(Error::Fs(FsError::Invalid)));
        assert_eq!(Error::Cancelled.to_string(), "it was stopped");
    }

    #[test]
    fn transfers_get_time_for_their_size() {
        assert_eq!(transfer_timeout(0), TIMEOUT_NS);
        assert_eq!(transfer_timeout(1 << 20), TIMEOUT_NS + NS_PER_MIB);
        // 2 GiB, the largest file, at 8 MiB/s.
        assert_eq!(transfer_timeout(2 << 30), TIMEOUT_NS + 256_000_000_000);
        assert_eq!(transfer_timeout(u64::MAX), u64::MAX);
    }

    #[test]
    fn hooks_count_and_stop() {
        let mut seen = Vec::new();
        let mut hook = |path: &str, p: Progress| {
            seen.push((path.to_string(), p));
            if p.items == 2 { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
        };
        let mut p = Progress::default();
        assert_eq!(done(&mut hook, "/a", &mut p, 10), Ok(()));
        assert_eq!(done(&mut hook, "/a/b", &mut p, 5), Err(Error::Cancelled));
        assert_eq!(p, Progress { items: 2, bytes: 15 });
        assert_eq!(seen[0], ("/a".to_string(), Progress { items: 1, bytes: 10 }));
        assert_eq!(Progress { items: 1, bytes: 2 } + Progress { items: 3, bytes: 4 }, Progress { items: 4, bytes: 6 });
    }
}
