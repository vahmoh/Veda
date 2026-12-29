// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The engine on the graphics card: a Linux program in the GPU VM, which
//! the compute service starts for this service and no other
//! (`proto::compute::ENGINE_SERVICE`; [NVIDIA](../../../../documentation/NVIDIA.md)
//! has the GPU VM).
//!
//! **Its files** are those this service shows it, and no others
//! ([`Files`]): the compute service hands the GPU VM a connection that
//! speaks the file system's protocol, and for the engine this service is
//! at the other end of it, not the file system. What it shows is read
//! only, and three directories:
//!
//! ```text
//! /run/models/engine/   the engine and its libraries (the system image's
//!                       /system/models/gpu), its backends beside it
//! /run/models/cuda/     NVIDIA's CUDA libraries, where they were fetched
//! /run/models/model/    the model the engine is started with, read from
//!                       where models are kept as the engine reads it
//! ```
//!
//! No home is among them, nor any other file of Veda's; the engine runs
//! as a Linux user that is no account's, beside whichever account's
//! programs are there.
//!
//! **What it says** comes and goes on the program's channel, which the
//! compute service only hands on ([`Gpu`]): the same lines as Veda's own
//! engine reads and writes on its pipes.

use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use abi::signals;
use ipc::{Bytes, IpcError};
use models::catalogue::Entry;
use models::fit::{Layers, Plan};
use models::kept::{self, Folder, Refused};
use proto::compute::stream::{self, Ended, Signal};
use proto::compute::{ENGINE_HOME, Program, STREAM_BYTES, compute};
use proto::fs::{
    Attributes, DirEntry, DirPage, FsError, MAX_IO, PasswordError, Place, SocketAddress, SocketPeer, Space, Stat,
    Trouble, open_flags, vfs,
};
use proto::models::{Failure, ModelsError};
use proto::password::Password;
use runtime::object::{Channel, Handle, Message, Vmo};
use runtime::println;
use sha2::{Digest, Sha256};

use crate::engine::{Heard, Link};
use crate::shelf::Shelf;

/// Where the system image has the GPU VM's engine.
pub const ENGINE_FILES: &str = "/system/models/gpu";
/// The engine's program among them.
const PROGRAM: &str = "llama-server";

/// The directories the engine is shown. [`KEPT`] is the one it writes
/// to: the folder it keeps between two starts ([`models::kept`]), where
/// NVIDIA's driver is told to keep what it compiled for the card.
const KEPT: &str = "cache";
const ENGINE: &str = "engine";
const CUDA: &str = "cuda";
const MODEL: &str = "model";

/// The file system the engine's files are in, as their device number
/// says: none of the file system service's (`proto::fs::device`).
const DEVICE: u64 = 0x6D6F;
/// The lines of the engine's log that are kept.
const LOG_LINES: usize = 24;
/// How long the engine has to end once its input has.
const END_TIME: Duration = Duration::from_secs(5);
/// How long the compute service has to answer a question.
const ASK_NS: u64 = 30_000_000_000;
/// How long the engine's folder is left alone after a change before it is
/// written where models are kept (nanoseconds): NVIDIA's driver writes
/// what it compiled file after file, with seconds of compiling between,
/// and the folder is written whole each time.
const SETTLE_NS: u64 = 20_000_000_000;
/// The numbers of the folder's files and folders begin here, above every
/// other file's.
const KEPT_NUMBERS: u64 = 1 << 32;

/// Where a file the engine is shown is read from.
enum Source {
    /// A file of the system image.
    System(File),
    /// A file where models are kept, by its name there.
    Kept(String),
}

/// A file the engine is shown.
struct Shown {
    /// The directory it is in, and its name there.
    directory: &'static str,
    name: String,
    size: u64,
    executable: bool,
    source: Source,
}

/// The engine's files: this service's end of the connection the GPU VM
/// reads them through.
pub struct Files {
    shelf: Arc<Mutex<Box<dyn Shelf>>>,
    shown: Vec<Shown>,
    /// The files that are open, by descriptor.
    open: BTreeMap<u32, Open>,
    next: u32,
}

/// An open file.
enum Open {
    /// Which of [`Files::shown`].
    Shown(usize),
    /// A file of the engine's folder, by its path there (which follows
    /// the file when it is renamed), and how it was opened.
    Kept { path: String, write: bool, append: bool },
}

/// The most files the GPU VM has open at once here.
const MAX_OPEN: usize = 256;

/// What a path names.
enum Named {
    /// A directory: the root (`""`) or one of the three that are shown.
    Directory(&'static str),
    File(usize),
    /// A path of the engine's folder (`""`: the folder), whether or not
    /// anything is there.
    Kept(String),
}

/// A directory's number: the root's is 1.
fn directory_inode(directory: &str) -> u64 {
    1 + [CUDA, ENGINE, MODEL].iter().position(|d| *d == directory).map_or(0, |at| at as u64 + 1)
}

fn refused(why: Refused) -> FsError {
    match why {
        Refused::Invalid => FsError::Invalid,
        Refused::NotFound => FsError::NotFound,
        Refused::Exists => FsError::Exists,
        Refused::IsFolder => FsError::IsDir,
        Refused::NotFolder => FsError::NotDir,
        Refused::NotEmpty => FsError::NotEmpty,
        Refused::Full => FsError::NoSpace,
    }
}

/// What is said of something in the engine's folder.
fn kept_stat(about: kept::About) -> Stat {
    Stat {
        size: about.size,
        is_dir: about.folder,
        modified: about.modified,
        inode: KEPT_NUMBERS + about.number,
        device: DEVICE,
        mode: Stat::usual_mode(about.folder, false, false),
        links: 1,
        owner: runtime::process::UID,
        group: runtime::process::UID,
        ..Stat::default()
    }
}

/// The folder the engine keeps ([`models::kept`]): the service's one,
/// from one engine to the next. An engine that is started while the last
/// one is still ending finds what that one wrote, written where models
/// are kept or not yet.
#[derive(Default)]
struct Kept {
    folder: Folder,
    /// It has been read from where models are kept.
    read: bool,
    /// The SHA-256 of it as it is where models are kept, if it is there.
    saved: Option<[u8; 32]>,
    /// When it last changed, if it has since it was written there.
    changed: Option<u64>,
    /// Said once: it could not be written there.
    unsaved: bool,
}

static THE_KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(|| Mutex::new(Kept::default()));

/// The engine's folder, read from where models are kept (`shelf`) the
/// first time.
fn kept_of(shelf: &Mutex<Box<dyn Shelf>>) -> MutexGuard<'static, Kept> {
    let mut kept = THE_KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if !kept.read {
        (kept.folder, kept.saved) = kept_folder(shelf);
        kept.read = true;
    }
    kept
}

/// Forgets what the engine kept, here and where models are kept: what
/// NVIDIA's driver compiled goes with the libraries it compiled with.
pub fn forget_kept(shelf: &Mutex<Box<dyn Shelf>>) {
    let mut kept = THE_KEPT.lock().unwrap_or_else(|e| e.into_inner());
    *kept = Kept { read: true, ..Kept::default() };
    let _ = shelf.lock().unwrap_or_else(|e| e.into_inner()).remove(kept::NAME);
}

impl Kept {
    /// Notes that the folder has changed, if it has.
    fn note(&mut self) {
        if self.folder.take_changed() {
            self.changed = Some(runtime::time::now_ns());
        }
    }

    /// Writes the folder where models are kept, if it has changed and
    /// has been left alone since for [`SETTLE_NS`] (or `now` says not to
    /// wait: the engine is gone). In place of what was there: a power cut
    /// in between loses what NVIDIA's driver compiled, which it compiles
    /// again.
    fn save(&mut self, shelf: &Mutex<Box<dyn Shelf>>, now: bool) {
        let Some(changed) = self.changed else { return };
        if !now && runtime::time::now_ns().saturating_sub(changed) < SETTLE_NS {
            return;
        }
        self.changed = None;
        let packed = self.folder.pack();
        let sha256: [u8; 32] = Sha256::digest(&packed).into();
        if self.saved == Some(sha256) {
            return;
        }
        let mut shelf = shelf.lock().unwrap_or_else(|e| e.into_inner());
        let _ = shelf.remove(kept::NAME);
        self.saved = None;
        let written = shelf.begin(kept::NAME, packed.len() as u64, &sha256).and_then(|_| {
            packed.chunks(1 << 20).try_for_each(|piece| shelf.append(kept::NAME, piece))?;
            shelf.finish(kept::NAME)
        });
        match written {
            Ok(()) => {
                self.saved = Some(sha256);
                self.unsaved = false;
                println!(
                    "what NVIDIA's driver compiled for the card is kept ({} files, {} MiB)",
                    packed.get(12..16).map_or(0, |n| u32::from_le_bytes([n[0], n[1], n[2], n[3]])),
                    packed.len() >> 20
                );
            }
            Err(e) => {
                let _ = shelf.remove(kept::NAME);
                if !self.unsaved {
                    println!("what NVIDIA's driver compiled for the card is not kept: {e}");
                }
                self.unsaved = true;
            }
        }
    }
}

/// The engine's folder as it is where models are kept, with its SHA-256
/// there; an empty one where there is none, or what is there is not one.
fn kept_folder(shelf: &Mutex<Box<dyn Shelf>>) -> (Folder, Option<[u8; 32]>) {
    let mut shelf = shelf.lock().unwrap_or_else(|e| e.into_inner());
    let Some(file) = shelf.files().into_iter().find(|f| f.name == kept::NAME && f.whole) else {
        return (Folder::default(), None);
    };
    let read = (|| {
        let mut packed = vec![0u8; usize::try_from(file.size).ok().filter(|&size| size as u64 <= 2 * kept::MAX_BYTES)?];
        let mut done = 0;
        while done < packed.len() {
            match shelf.read(kept::NAME, done as u64, &mut packed[done..]) {
                Ok(n) if n > 0 => done += n,
                _ => return None,
            }
        }
        (Sha256::digest(&packed).as_slice() == file.sha256).then(|| Folder::unpack(&packed)).flatten()
    })();
    match read {
        Some(folder) => (folder, Some(file.sha256)),
        None => {
            println!("what the engine kept is not what it wrote: it starts without");
            (Folder::default(), None)
        }
    }
}

impl Files {
    /// The files an engine started with `entry`'s model is shown; `Err`
    /// in words if the system has no engine for the GPU VM.
    pub fn gather(shelf: Arc<Mutex<Box<dyn Shelf>>>, entry: &Entry) -> Result<Files, String> {
        let mut shown = Vec::new();
        let listing = std::fs::read_dir(ENGINE_FILES).map_err(|e| format!("{ENGINE_FILES}: {e}"))?;
        for item in listing.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            let (Ok(file), Ok(about)) = (File::open(item.path()), item.metadata()) else { continue };
            if about.is_file() {
                let executable = name == PROGRAM;
                shown.push(Shown {
                    directory: ENGINE,
                    name,
                    size: about.len(),
                    executable,
                    source: Source::System(file),
                });
            }
        }
        if !shown.iter().any(|f| f.name == PROGRAM) {
            return Err(format!("{ENGINE_FILES} has no {PROGRAM}"));
        }
        let kept = shelf.lock().unwrap_or_else(|e| e.into_inner()).files();
        for file in kept.iter().filter(|f| f.whole) {
            // NVIDIA's libraries, under the names they are loaded by.
            let place = match file.name.strip_prefix(models::cuda::PREFIX) {
                Some(library) => Some((CUDA, library.to_string())),
                None if file.name == entry.file => Some((MODEL, file.name.clone())),
                None => None,
            };
            if let Some((directory, name)) = place {
                let source = Source::Kept(file.name.clone());
                shown.push(Shown { directory, name, size: file.size, executable: false, source });
            }
        }
        if !shown.iter().any(|f| f.directory == MODEL) {
            return Err("the model has not been fetched".into());
        }
        shown.sort_by(|a, b| (a.directory, &a.name).cmp(&(b.directory, &b.name)));
        Ok(Files { shelf, shown, open: BTreeMap::new(), next: 1 })
    }

    /// The engine's folder.
    fn kept(&self) -> MutexGuard<'static, Kept> {
        kept_of(&self.shelf)
    }

    /// Where NVIDIA's driver is told to keep what it compiles, and how
    /// much of it: the engine's environment.
    pub fn environment() -> [(String, String); 2] {
        [
            ("CUDA_CACHE_PATH".into(), format!("{ENGINE_HOME}/{KEPT}")),
            ("CUDA_CACHE_MAXSIZE".into(), kept::DRIVER_BYTES.to_string()),
        ]
    }

    /// Where the engine finds the model, and its program.
    pub fn model(entry: &Entry) -> String {
        format!("{ENGINE_HOME}/{MODEL}/{}", entry.file)
    }

    /// Answers the GPU VM's requests on `channel` until it closes it.
    pub fn serve(mut self, channel: Channel) -> Option<std::thread::JoinHandle<()>> {
        std::thread::Builder::new()
            .name("models-engine-files".into())
            .stack_size(512 << 10)
            .spawn(move || {
                loop {
                    let message = match channel.read() {
                        Ok(message) => message,
                        Err(abi::Error::ShouldWait) => {
                            // Until there is a request, or the engine's
                            // folder has been left alone for long enough
                            // to be written where models are kept.
                            let readable = signals::READABLE | signals::PEER_CLOSED;
                            let until = self.kept().changed.map_or(abi::DEADLINE_INFINITE, |at| at + SETTLE_NS);
                            match channel.wait(readable, until) {
                                Ok(_) => {}
                                Err(abi::Error::TimedOut) => self.kept().save(&self.shelf, false),
                                Err(_) => break,
                            }
                            continue;
                        }
                        Err(_) => break,
                    };
                    match vfs::dispatch(&mut self, message) {
                        Ok(reply) => {
                            if reply.send(&channel).is_err() {
                                break;
                            }
                        }
                        Err(e) => println!("the engine's files: a request that is none: {e}"),
                    }
                    let mut kept = self.kept();
                    kept.note();
                    kept.save(&self.shelf, false);
                }
                // The engine is gone: what it left is kept.
                let mut kept = self.kept();
                kept.note();
                kept.save(&self.shelf, true);
            })
            .ok()
    }

    fn named(&self, path: &str) -> Result<Named, FsError> {
        let rest = path.strip_prefix(ENGINE_HOME).ok_or(FsError::NotFound)?;
        if !rest.is_empty() && !rest.starts_with('/') {
            return Err(FsError::NotFound);
        }
        let rest = rest.trim_matches('/');
        if rest == KEPT {
            return Ok(Named::Kept(String::new()));
        }
        if let Some(within) = rest.strip_prefix(KEPT).and_then(|within| within.strip_prefix('/')) {
            return kept::path(within).filter(|path| !path.is_empty()).map(Named::Kept).ok_or(FsError::Invalid);
        }
        let mut parts = rest.split('/').filter(|part| !part.is_empty());
        let (directory, name, more) = (parts.next(), parts.next(), parts.next());
        if more.is_some() {
            return Err(FsError::NotFound);
        }
        let Some(directory) = directory else { return Ok(Named::Directory("")) };
        let directory = [ENGINE, CUDA, MODEL].into_iter().find(|d| *d == directory).ok_or(FsError::NotFound)?;
        let Some(name) = name else { return Ok(Named::Directory(directory)) };
        let found = self.shown.iter().position(|f| f.directory == directory && f.name == name);
        found.map(Named::File).ok_or(FsError::NotFound)
    }

    fn stat_of(&self, index: usize) -> Stat {
        let file = &self.shown[index];
        Stat {
            size: file.size,
            read_only: true,
            inode: 16 + index as u64,
            device: DEVICE,
            executable: file.executable,
            mode: Stat::usual_mode(false, file.executable, true),
            links: 1,
            owner: runtime::process::UID,
            group: runtime::process::UID,
            ..Stat::default()
        }
    }

    /// The entries of `directory`, in the order of their names.
    fn entries(&self, directory: &str) -> Vec<DirEntry> {
        let entry = |name: &str, is_dir, size, inode, executable| DirEntry {
            name: name.into(),
            is_dir,
            size,
            inode,
            executable,
            mode: Stat::usual_mode(is_dir, executable, name != KEPT),
            links: 1,
            owner: runtime::process::UID,
            group: runtime::process::UID,
            ..DirEntry::default()
        };
        if directory.is_empty() {
            let size = |d: &str| self.shown.iter().filter(|f| f.directory == d).count() as u64;
            // In the order of their names.
            let kept = self.kept().folder.about("").map_or((0, KEPT_NUMBERS), |a| (a.size, KEPT_NUMBERS + a.number));
            let shown = [CUDA, ENGINE, MODEL].iter().map(|d| entry(d, true, size(d), directory_inode(d), false));
            return core::iter::once(entry(KEPT, true, kept.0, kept.1, false)).chain(shown).collect();
        }
        let files = self.shown.iter().enumerate().filter(|(_, f)| f.directory == directory);
        files.map(|(i, f)| entry(&f.name, false, f.size, 16 + i as u64, f.executable)).collect()
    }
}

impl vfs::Server for Files {
    fn open(&mut self, path: String, flags: u32) -> Result<u32, FsError> {
        if self.open.len() >= MAX_OPEN {
            return Err(FsError::TooMany);
        }
        let changing = flags & (open_flags::WRITE | open_flags::CREATE | open_flags::TRUNCATE) != 0;
        let opened = match self.named(&path)? {
            Named::Directory(_) => return Err(FsError::IsDir),
            Named::File(_) if changing => return Err(FsError::ReadOnly),
            Named::File(index) => Open::Shown(index),
            Named::Kept(path) => {
                let write = flags & open_flags::WRITE != 0;
                let mut kept = self.kept();
                match kept.folder.about(&path) {
                    Some(about) if about.folder => return Err(FsError::IsDir),
                    Some(_) if flags & open_flags::CREATE != 0 && flags & open_flags::EXCLUSIVE != 0 => {
                        return Err(FsError::Exists);
                    }
                    Some(_) => {}
                    None if flags & open_flags::CREATE != 0 => {
                        kept.folder.create(&path, runtime::time::unix_time_ns()).map_err(refused)?;
                    }
                    None => return Err(FsError::NotFound),
                }
                if write && flags & open_flags::TRUNCATE != 0 {
                    kept.folder.resize(&path, 0, runtime::time::unix_time_ns()).map_err(refused)?;
                }
                Open::Kept { path, write, append: flags & open_flags::APPEND != 0 }
            }
        };
        let fd = self.next;
        self.next = self.next.wrapping_add(1).max(1);
        self.open.insert(fd, opened);
        Ok(fd)
    }

    fn close(&mut self, fd: u32) -> Result<(), FsError> {
        self.open.remove(&fd).map(|_| ()).ok_or(FsError::BadFd)
    }

    fn read(&mut self, fd: u32, offset: u64, len: u32) -> Result<Bytes, FsError> {
        let index = match self.open.get(&fd).ok_or(FsError::BadFd)? {
            Open::Shown(index) => *index,
            Open::Kept { path, .. } => {
                let kept = self.kept();
                let bytes = kept.folder.read(path, offset, len.min(MAX_IO) as usize).map_err(refused)?;
                return Ok(Bytes(bytes.to_vec()));
            }
        };
        let file = &self.shown[index];
        let len = u64::from(len.min(MAX_IO)).min(file.size.saturating_sub(offset)) as usize;
        let mut bytes = vec![0u8; len];
        let mut done = 0;
        while done < len {
            let at = offset + done as u64;
            let n = match &file.source {
                Source::System(system) => system.read_at(&mut bytes[done..], at).map_err(|_| FsError::Io)?,
                Source::Kept(name) => {
                    let mut shelf = self.shelf.lock().unwrap_or_else(|e| e.into_inner());
                    shelf.read(name, at, &mut bytes[done..]).map_err(|_| FsError::Io)?
                }
            };
            if n == 0 {
                return Err(FsError::Io);
            }
            done += n;
        }
        Ok(Bytes(bytes))
    }

    fn write(&mut self, fd: u32, offset: u64, data: Bytes) -> Result<u32, FsError> {
        let Some(Open::Kept { path, write: true, append }) = self.open.get(&fd) else {
            return Err(if self.open.contains_key(&fd) { FsError::ReadOnly } else { FsError::BadFd });
        };
        let mut kept = self.kept();
        let offset = match (append, kept.folder.about(path)) {
            (true, Some(about)) => about.size,
            _ => offset,
        };
        kept.folder.write(path, offset, &data.0, runtime::time::unix_time_ns()).map_err(refused)?;
        Ok(data.0.len() as u32)
    }

    fn stat(&mut self, path: String) -> Result<Stat, FsError> {
        match self.named(&path)? {
            Named::Kept(path) => self.kept().folder.about(&path).map(kept_stat).ok_or(FsError::NotFound),
            Named::File(index) => Ok(self.stat_of(index)),
            Named::Directory(directory) => Ok(Stat {
                size: self.entries(directory).len() as u64,
                is_dir: true,
                read_only: true,
                inode: directory_inode(directory),
                device: DEVICE,
                mode: Stat::usual_mode(true, false, true),
                links: 1,
                owner: runtime::process::UID,
                group: runtime::process::UID,
                ..Stat::default()
            }),
        }
    }

    fn stat_open(&mut self, fd: u32) -> Result<Stat, FsError> {
        match self.open.get(&fd).ok_or(FsError::BadFd)? {
            Open::Shown(index) => Ok(self.stat_of(*index)),
            Open::Kept { path, .. } => self.kept().folder.about(path).map(kept_stat).ok_or(FsError::NotFound),
        }
    }

    fn read_dir_page(&mut self, path: String, after: String, max: u32) -> Result<DirPage, FsError> {
        let entries = match self.named(&path)? {
            Named::Directory(directory) => self.entries(directory),
            Named::File(_) => return Err(FsError::NotDir),
            Named::Kept(path) => {
                let listed = self.kept().folder.list(&path).map_err(refused)?;
                let entry = |(name, about): (String, kept::About)| DirEntry {
                    name,
                    is_dir: about.folder,
                    size: about.size,
                    modified: about.modified,
                    inode: KEPT_NUMBERS + about.number,
                    mode: Stat::usual_mode(about.folder, false, false),
                    links: 1,
                    owner: runtime::process::UID,
                    group: runtime::process::UID,
                    ..DirEntry::default()
                };
                listed.into_iter().map(entry).collect()
            }
        };
        let mut rest: Vec<DirEntry> = entries.into_iter().filter(|e| e.name > after).collect();
        // A page is at most as many entries as were asked for, and as a
        // message carries.
        let most = (max.max(1) as usize).min(128);
        let more = rest.len() > most;
        rest.truncate(most);
        Ok(DirPage { entries: rest, more })
    }

    fn mkdir(&mut self, path: String) -> Result<(), FsError> {
        match self.named(&path) {
            Ok(Named::Kept(path)) => self.kept().folder.make_folder(&path).map_err(refused),
            Ok(_) => Err(FsError::Exists),
            Err(_) => Err(FsError::ReadOnly),
        }
    }

    fn remove(&mut self, path: String) -> Result<(), FsError> {
        match self.named(&path)? {
            Named::Kept(path) if !path.is_empty() => self.kept().folder.remove(&path).map_err(refused),
            _ => Err(FsError::ReadOnly),
        }
    }

    fn rename(&mut self, from: String, to: String) -> Result<(), FsError> {
        self.moved(&from, &to, false)
    }

    /// No file is handed over whole: the model is read from where it is
    /// kept as the engine reads it, and is in memory once, the GPU VM's.
    fn read_file(&mut self, _path: String) -> Result<(Vmo, u64), FsError> {
        Err(FsError::Invalid)
    }

    fn write_file(&mut self, _path: String, _data: Vmo, _len: u64) -> Result<(), FsError> {
        Err(FsError::ReadOnly)
    }

    fn truncate(&mut self, fd: u32, len: u64) -> Result<(), FsError> {
        let Some(Open::Kept { path, write: true, .. }) = self.open.get(&fd) else {
            return Err(if self.open.contains_key(&fd) { FsError::ReadOnly } else { FsError::BadFd });
        };
        self.kept().folder.resize(path, len, runtime::time::unix_time_ns()).map_err(refused)
    }

    fn sync(&mut self) -> Result<(), FsError> {
        Ok(())
    }

    fn space(&mut self, path: String) -> Result<Space, FsError> {
        if let Ok(Named::Kept(_)) = self.named(&path) {
            return Ok(Space { total: kept::MAX_BYTES, used: self.kept().folder.bytes(), persistent: true });
        }
        let total = self.shown.iter().map(|f| f.size).sum();
        Ok(Space { total, used: total, persistent: false })
    }

    fn trouble(&mut self) -> Option<Trouble> {
        None
    }

    fn may_change_password(&mut self) -> bool {
        false
    }

    fn change_password(&mut self, _current: Password, _new: Password) -> Result<Channel, PasswordError> {
        Err(PasswordError::Denied)
    }

    fn open_file(&mut self, _path: String, _flags: u32) -> Result<(Channel, Stat), FsError> {
        Err(FsError::Invalid)
    }

    fn replace(&mut self, from: String, to: String) -> Result<(), FsError> {
        self.moved(&from, &to, true)
    }

    fn set_modified(&mut self, path: String, modified: u64) -> Result<(), FsError> {
        let Named::Kept(path) = self.named(&path)? else { return Err(FsError::ReadOnly) };
        let when = if modified == 0 { runtime::time::unix_time_ns() } else { modified };
        self.kept().folder.set_modified(&path, when).map_err(refused)
    }

    fn copy_file(&mut self, _from: String, _to: String) -> Result<(), FsError> {
        Err(FsError::ReadOnly)
    }

    fn renounce_private(&mut self) -> Result<(), FsError> {
        Ok(())
    }

    fn bind_socket(
        &mut self,
        _at: SocketAddress,
        _kind: u32,
        _name: Bytes,
        _koid: u64,
        _inbox: Channel,
    ) -> Result<u64, FsError> {
        Err(FsError::Denied)
    }

    fn listen_socket(&mut self, _id: u64) -> Result<(), FsError> {
        Err(FsError::Denied)
    }

    fn connect_socket(
        &mut self,
        _to: SocketAddress,
        _kind: u32,
        _from: u64,
        _koid: u64,
        _ends: Vec<Handle>,
    ) -> Result<SocketPeer, FsError> {
        Err(FsError::Denied)
    }

    fn send_to_socket(
        &mut self,
        _to: SocketAddress,
        _from: u64,
        _koid: u64,
        _data: Bytes,
        _rights: Bytes,
        _handles: Vec<Handle>,
    ) -> Result<(), FsError> {
        Err(FsError::Denied)
    }

    /// What is shown is all there is: nothing to narrow it to.
    fn confine(&mut self, _view: Vec<Place>) -> Result<(), FsError> {
        Ok(())
    }

    fn lend(&mut self, _path: String) -> Result<Bytes, FsError> {
        Err(FsError::Denied)
    }

    fn borrow(&mut self, _path: String, _pass: Bytes) -> Result<(), FsError> {
        Err(FsError::Denied)
    }

    fn take_back(&mut self, _pass: Bytes) -> Result<(), FsError> {
        Err(FsError::Denied)
    }

    fn lock_owner(&mut self, _id: u64) -> Result<Bytes, FsError> {
        Err(FsError::Denied)
    }

    fn link(&mut self, _from: String, _to: String) -> Result<(), FsError> {
        Err(FsError::ReadOnly)
    }

    fn symlink(&mut self, _target: String, _path: String) -> Result<(), FsError> {
        Err(FsError::ReadOnly)
    }

    /// Nothing here is a symbolic link.
    fn read_link(&mut self, path: String) -> Result<String, FsError> {
        vfs::Server::stat(self, path)?;
        Err(FsError::Invalid)
    }

    fn stat_link(&mut self, path: String) -> Result<Stat, FsError> {
        vfs::Server::stat(self, path)
    }

    fn set_attributes(&mut self, _path: String, _follow: bool, _changes: Attributes) -> Result<(), FsError> {
        Err(FsError::ReadOnly)
    }
}

impl Files {
    /// Gives what is at `from` in the engine's folder the path `to`
    /// there, in place of what is at `to` if `replace` says so. The files
    /// that are open stay open, under their new paths.
    fn moved(&mut self, from: &str, to: &str, replace: bool) -> Result<(), FsError> {
        let (Named::Kept(from), Named::Kept(to)) = (self.named(from)?, self.named(to)?) else {
            return Err(FsError::ReadOnly);
        };
        if from.is_empty() || to.is_empty() {
            return Err(FsError::ReadOnly);
        }
        self.kept().folder.rename(&from, &to, replace).map_err(refused)?;
        let inside = format!("{from}/");
        for open in self.open.values_mut() {
            if let Open::Kept { path, .. } = open
                && (*path == from || path.starts_with(&inside))
            {
                *path = format!("{to}{}", &path[from.len()..]);
            }
        }
        Ok(())
    }
}

/// The engine as a program in the GPU VM.
pub struct Gpu {
    stream: Channel,
    /// What it wrote of a line that has not ended.
    partial: Vec<u8>,
    lines: VecDeque<String>,
    log: VecDeque<String>,
    ended: Option<Ended>,
}

fn engine_failure(detail: impl Into<String>) -> Failure {
    Failure::new(ModelsError::Engine, detail)
}

/// Sends the engine's program an event; `false` once it is gone. A GPU
/// VM that is behind is waited for.
fn send<T: ipc::Encode + Clone>(stream: &Channel, ordinal: u32, payload: T) -> bool {
    loop {
        match ipc::send_event(stream, ordinal, payload.clone()) {
            Ok(()) => return true,
            Err(IpcError::Kernel(abi::Error::ShouldWait)) => {
                let until = runtime::time::now_ns() + ASK_NS;
                let writable = signals::WRITABLE | signals::PEER_CLOSED;
                if !matches!(stream.wait(writable, until), Ok(seen) if seen & signals::WRITABLE != 0) {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
}

impl Gpu {
    /// Starts the engine in the GPU VM with `entry`'s model, as `plan`
    /// says; `cuda` says whether it is to compute on the card.
    pub fn start(shelf: &Arc<Mutex<Box<dyn Shelf>>>, entry: &Entry, plan: &Plan, cuda: bool) -> Result<Gpu, Failure> {
        let files = Files::gather(shelf.clone(), entry).map_err(engine_failure)?;
        let service =
            proto::connect(compute::NAME).map_err(|_| engine_failure("the compute service is not running"))?;
        let service = compute::Client::new(service);
        let channels = Channel::create().and_then(|files| Channel::create().map(|stream| (files, stream)));
        let Ok(((serving, shown), (ours, theirs))) = channels else {
            return Err(engine_failure("no channels for the engine"));
        };
        if files.serve(serving).is_none() {
            return Err(engine_failure("no thread to show the engine its files with"));
        }
        // On the card: every layer of it, or as many as the engine finds
        // the card's memory holds. On the GPU VM's processors: none.
        let layers = match (cuda, plan.layers) {
            (true, Layers::Card) => "all",
            (true, Layers::Fit) => "auto",
            _ => "0",
        };
        let directory = format!("{ENGINE_HOME}/{ENGINE}");
        let arguments = [PROGRAM, "--host", "stdio", "--model", &Files::model(entry), "--alias", entry.id]
            .into_iter()
            .map(String::from)
            .chain(["--ctx-size".into(), plan.window.to_string(), "--threads".into(), plan.threads.to_string()])
            .chain(["--parallel", "1", "--cache-ram", "0", "--no-webui", "--gpu-layers", layers].map(String::from))
            .collect();
        let program = Program {
            file: format!("{directory}/{PROGRAM}"),
            arguments,
            // Its own libraries, then NVIDIA's CUDA libraries; the
            // driver's are found as every program on the card finds them.
            environment: core::iter::once(("LD_LIBRARY_PATH".into(), format!("{directory}:{ENGINE_HOME}/{CUDA}")))
                .chain(Files::environment())
                .collect(),
            directory,
            home: ENGINE_HOME.into(),
            files: shown,
            stream: theirs,
        };
        // The GPU VM is started for it, and NVIDIA's driver in it, where
        // they are not: that takes as long as it takes.
        service.set_timeout(0);
        match service.run(program) {
            Ok(Ok(())) => {}
            Ok(Err(failure)) => return Err(engine_failure(format!("the GPU VM did not run the engine: {failure}"))),
            Err(e) => return Err(engine_failure(format!("the compute service failed: {e}"))),
        }
        Ok(Gpu { stream: ours, partial: Vec::new(), lines: VecDeque::new(), log: VecDeque::new(), ended: None })
    }

    /// Takes `message`, what the program said next or what became of it.
    fn take(&mut self, message: &mut Message) {
        let Ok((header, mut d)) = ipc::open(message) else { return };
        match header.ordinal {
            stream::OUTPUT => {
                let Ok(Bytes(bytes)) = <Bytes as ipc::Decode>::decode(&mut d) else { return };
                self.partial.extend_from_slice(&bytes);
                while let Some(end) = self.partial.iter().position(|&b| b == b'\n') {
                    let line: Vec<u8> = self.partial.drain(..=end).collect();
                    self.lines.push_back(String::from_utf8_lossy(&line).into_owned());
                }
                // A line longer than any of the protocol's is none.
                if self.partial.len() > models::wire::MAX_LINE {
                    self.partial.clear();
                }
            }
            stream::ERRORS => {
                let Ok(Bytes(bytes)) = <Bytes as ipc::Decode>::decode(&mut d) else { return };
                for line in String::from_utf8_lossy(&bytes).lines().filter(|l| !l.trim().is_empty()) {
                    if self.log.len() == LOG_LINES {
                        self.log.pop_front();
                    }
                    self.log.push_back(line.chars().take(200).collect());
                }
            }
            stream::ENDED => {
                let ended = <Ended as ipc::Decode>::decode(&mut d);
                self.ended = Some(ended.unwrap_or(Ended { status: 0, signal: 0, problem: String::new() }));
            }
            _ => {}
        }
    }
}

impl Link for Gpu {
    fn say(&mut self, line: &str) -> bool {
        self.ended.is_none()
            && line
                .as_bytes()
                .chunks(STREAM_BYTES)
                .all(|piece| send(&self.stream, stream::INPUT, Bytes(piece.to_vec())))
    }

    fn hear(&mut self, within: Duration) -> Heard {
        let until = runtime::time::deadline_after(runtime::time::Duration::from_nanos(within.as_nanos() as u64));
        loop {
            // The next is taken once the lines of the last are: what the
            // program goes on to say waits in the channel, which holds so
            // much and no more.
            if let Some(line) = self.lines.pop_front() {
                return Heard::Line(line);
            }
            if self.ended.is_some() {
                return Heard::Ended;
            }
            match self.stream.read() {
                Ok(mut message) => {
                    self.take(&mut message);
                    // It may have said nothing that is a line for long.
                    if self.lines.is_empty() && self.ended.is_none() && runtime::time::now_ns() >= until {
                        return Heard::Nothing;
                    }
                }
                Err(abi::Error::ShouldWait) => {
                    let readable = signals::READABLE | signals::PEER_CLOSED;
                    if self.stream.wait(readable, until).is_err() {
                        return Heard::Nothing;
                    }
                }
                Err(_) => {
                    let problem = "the GPU VM ended".to_string();
                    self.ended = Some(Ended { status: 0, signal: 0, problem });
                }
            }
        }
    }

    fn log(&self) -> String {
        let mut said: Vec<String> = self.log.iter().cloned().collect();
        if let Some(ended) = self.ended.as_ref().filter(|e| !e.problem.is_empty()) {
            said.push(ended.problem.clone());
        }
        said.join(" | ")
    }

    /// The end of its input asks it to end, which it does in order; one
    /// that does not within a few seconds is ended.
    fn stop(&mut self) {
        if self.ended.is_none() && send(&self.stream, stream::INPUT_END, ()) {
            let until = std::time::Instant::now() + END_TIME;
            while self.ended.is_none() && std::time::Instant::now() < until {
                self.lines.clear();
                if matches!(self.hear(Duration::from_millis(200)), Heard::Ended) {
                    break;
                }
            }
        }
        if self.ended.is_none() {
            send(&self.stream, stream::SIGNAL, Signal::Kill);
        }
        // The channel closing ends what is left of it.
    }
}

/// The graphics card, as the compute service has it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Card {
    /// The first card NVIDIA's driver drives, as it is named; empty where
    /// there is none.
    pub name: String,
    /// The memory of all the cards it drives and what of it is in use
    /// (bytes); 0 until the driver has started them.
    pub memory: u64,
    pub used: u64,
    /// NVIDIA's driver is here, and has a card and a GPU VM to drive.
    pub driven: bool,
    /// Why not, in words.
    pub note: String,
}

/// Asks the compute service what card there is.
pub fn card() -> Card {
    use proto::compute::{Driver, Support};
    let Ok(channel) = proto::connect(compute::NAME) else { return Card::default() };
    let service = compute::Client::new(channel);
    service.set_timeout(ASK_NS);
    let Ok(status) = service.status() else { return Card::default() };
    let Some(found) = status.cards.iter().find(|c| c.support == Support::Driven) else { return Card::default() };
    let (driven, note) = match (status.usable, status.driver) {
        (false, _) if found.card.screen && !found.card.given => {
            (false, "the screen is on it: Veda does not compute on it yet")
        }
        (false, _) => (false, "this computer cannot give it to the GPU VM"),
        (true, Driver::Installed) => (true, ""),
        (true, Driver::Fetching) => (false, "NVIDIA's driver is being fetched"),
        (true, Driver::Absent) => (false, "NVIDIA's driver has not been fetched (Settings, or `gpu install`)"),
    };
    // The engine spreads a model over every card driven. The driver says
    // megabytes.
    let driven_cards = status.cards.iter().filter(|c| c.support == Support::Driven);
    let (memory, used) = driven_cards.fold((0u64, 0u64), |(memory, used), c| {
        (memory.saturating_add(c.memory << 20), used.saturating_add(c.used << 20))
    });
    Card { name: found.name.clone(), memory, used, driven, note: note.into() }
}
