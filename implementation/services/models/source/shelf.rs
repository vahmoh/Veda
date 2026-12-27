// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Where the models are kept: on the model disk, or in memory on a
//! computer that has none; and those that came with the system.
//!
//! **The model disk** is the model partition of an installed Veda, which
//! the boot configuration names (`models.disk=`), or else the disk whose
//! serial number is `veda-models` (`proto::block::MODEL_DISK`): either is
//! this service's alone to read and write, as its driver sees to. It is
//! kept in the format of [`models::store`], which goes on with a fetch
//! where a power cut or a restart ended it.
//!
//! **In memory**, each model is a file of anonymous memory of its own
//! (`memfd_create`): gone when the computer is switched off, and when
//! this service ends. What that costs in memory is the model once, not
//! twice: the engine is handed that same memory to read the model from
//! ([`Shelf::memory`]), where a model from the disk is first read into
//! memory for it.
//!
//! **With the system** ([`with_system`]) come files of its image: the
//! models of speech, where the image was built with them
//! (`models::speech::FOLDER`). The image is in memory whole for as long as
//! the computer runs, so those files are there to be used at no further
//! cost: an engine is handed the image's own pages. They are here beside
//! either kind of shelf, checked as the image was built, and nothing
//! writes or removes them.

use std::collections::BTreeMap;
use std::ffi::c_int;
use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::fs::FileExt;

use abi::Rights;
use ipc::Bytes;
use models::speech;
use models::store::{self, BLOCK, Disk, StoreError};
use proto::block::{self as blk, block};
use proto::fs::{FsError, vfs};
use runtime::println;
use runtime::time::Duration;

unsafe extern "C" {
    /// `<veda/memory.h>`: a memory file of the first `size` bytes of `vmo`,
    /// on a descriptor written to `fd`.
    fn veda_memory_file_create(vmo: abi::RawHandle, size: u64, fd: *mut c_int) -> c_int;
}

/// How long the model disk's driver has to register it after the service
/// starts: the drivers start alongside.
const ATTACH: Duration = Duration::from_secs(3);
/// How often the registry is asked for the disk meanwhile: a computer
/// that is starting has better things to wake its processors for.
const LOOK: Duration = Duration::from_millis(200);
/// How long the disk has for one request.
const DISK_TIMEOUT_NS: u64 = 30_000_000_000;

/// A file on the shelf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub name: String,
    pub size: u64,
    pub sha256: [u8; 32],
    /// The bytes of it that are here.
    pub done: u64,
    pub whole: bool,
    /// It came with the system: it is not the shelf's to remove.
    pub system: bool,
}

/// Where the models are kept.
pub trait Shelf: Send {
    fn kind(&self) -> proto::models::Store;
    /// What is here. A file that came with the system and was fetched too
    /// (for an earlier system) is here twice, the system's first.
    fn files(&self) -> Vec<Kept>;
    /// Its room for files, and the largest file it can take now (bytes).
    fn space(&self) -> (u64, u64);
    /// Begins a file, or goes on with one that was begun: the bytes of
    /// it that are here, which the next ones follow.
    fn begin(&mut self, name: &str, size: u64, sha256: &[u8; 32]) -> Result<u64, StoreError>;
    fn append(&mut self, name: &str, data: &[u8]) -> Result<(), StoreError>;
    /// Makes what arrived of a file safe from a power cut, where that
    /// means anything.
    fn checkpoint(&mut self, name: &str) -> Result<(), StoreError>;
    fn finish(&mut self, name: &str) -> Result<(), StoreError>;
    /// A fetch stopped: what the shelf was told last is what is here.
    fn pause(&mut self, name: &str);
    fn remove(&mut self, name: &str) -> Result<(), StoreError>;
    fn read(&mut self, name: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StoreError>;
    /// The memory a whole file is in, where the shelf keeps it in
    /// memory: a descriptor the engine can be handed.
    fn memory(&self, name: &str) -> Option<RawFd>;
}

/// The model disk, as [`models::store`] reads and writes it.
struct BlockDisk {
    disk: block::Client,
    /// Sectors in one of the store's blocks.
    per_block: u64,
    blocks: u64,
}

impl BlockDisk {
    /// Connects to the model disk (the service `partition` if an
    /// installation named one); `None` if the computer has none that the
    /// store can be kept on.
    fn connect(partition: Option<&str>) -> Option<BlockDisk> {
        let name = partition.map_or_else(|| blk::service_name(blk::MODEL_DISK), String::from);
        let until = runtime::time::deadline_after(ATTACH);
        loop {
            let names = proto::with_registry(|r| r.list()).ok().and_then(Result::ok).unwrap_or_default();
            if names.contains(&name) {
                break;
            }
            if runtime::time::now_ns() > until {
                return None;
            }
            runtime::time::sleep(LOOK);
        }
        let disk = block::Client::new(proto::connect(&name).ok()?);
        disk.set_timeout(DISK_TIMEOUT_NS);
        let info = disk.info().ok()?;
        let sector = u64::from(info.sector_size);
        if info.read_only || sector == 0 || !(BLOCK as u64).is_multiple_of(sector) {
            println!(
                "the model disk cannot be used: sectors of {} bytes{}",
                sector,
                if info.read_only { ", read-only" } else { "" }
            );
            return None;
        }
        let per_block = BLOCK as u64 / sector;
        Some(BlockDisk { disk, per_block, blocks: info.sectors / per_block })
    }
}

/// The blocks of one request to the disk.
const TRANSFER_BLOCKS: usize = blk::MAX_TRANSFER as usize / BLOCK;

impl Disk for BlockDisk {
    fn blocks(&self) -> u64 {
        self.blocks
    }

    fn read(&mut self, block: u64, buf: &mut [u8]) -> Result<(), String> {
        for (i, piece) in buf.chunks_mut(TRANSFER_BLOCKS * BLOCK).enumerate() {
            let lba = (block + (i * TRANSFER_BLOCKS) as u64) * self.per_block;
            let sectors = (piece.len() / BLOCK) as u64 * self.per_block;
            let read = self.disk.read(lba, sectors as u32).map_err(|e| format!("{e:?}"))?;
            let Bytes(data) = read.map_err(|e| e.to_string())?;
            if data.len() != piece.len() {
                return Err("the disk answered with another number of bytes".into());
            }
            piece.copy_from_slice(&data);
        }
        Ok(())
    }

    fn write(&mut self, block: u64, data: &[u8]) -> Result<(), String> {
        for (i, piece) in data.chunks(TRANSFER_BLOCKS * BLOCK).enumerate() {
            let lba = (block + (i * TRANSFER_BLOCKS) as u64) * self.per_block;
            let written = self.disk.write(lba, Bytes(piece.to_vec())).map_err(|e| format!("{e:?}"))?;
            written.map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), String> {
        self.disk.flush().map_err(|e| format!("{e:?}"))?.map_err(|e| e.to_string())
    }
}

/// The shelf on the model disk.
struct OnDisk(store::Store<BlockDisk>);

fn kept(file: &store::File) -> Kept {
    Kept {
        name: file.name.clone(),
        size: file.size,
        sha256: file.sha256,
        done: file.done,
        whole: file.whole,
        system: false,
    }
}

impl Shelf for OnDisk {
    fn kind(&self) -> proto::models::Store {
        proto::models::Store::Disk
    }

    fn files(&self) -> Vec<Kept> {
        self.0.files().iter().map(kept).collect()
    }

    fn space(&self) -> (u64, u64) {
        (self.0.capacity(), self.0.free().1)
    }

    fn begin(&mut self, name: &str, size: u64, sha256: &[u8; 32]) -> Result<u64, StoreError> {
        self.0.begin(name, size, sha256).map(|file| file.done)
    }

    fn append(&mut self, name: &str, data: &[u8]) -> Result<(), StoreError> {
        self.0.append(name, data)
    }

    fn checkpoint(&mut self, name: &str) -> Result<(), StoreError> {
        self.0.checkpoint(name).map(|_| ())
    }

    fn finish(&mut self, name: &str) -> Result<(), StoreError> {
        self.0.finish(name)
    }

    fn pause(&mut self, name: &str) {
        self.0.pause(name);
    }

    fn remove(&mut self, name: &str) -> Result<(), StoreError> {
        self.0.remove(name)
    }

    fn read(&mut self, name: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StoreError> {
        self.0.read(name, offset, buf)
    }

    fn memory(&self, _name: &str) -> Option<RawFd> {
        None
    }
}

/// A file of anonymous memory.
struct InMemory {
    file: File,
    kept: Kept,
}

/// The shelf in memory.
#[derive(Default)]
struct Memory {
    files: BTreeMap<String, InMemory>,
}

/// What stays the rest of the system's of the memory that is free,
/// whatever is kept on the shelf.
fn spare() -> (u64, u64) {
    let info = runtime::object::system_info().unwrap_or_default();
    (info.total_memory, info.free_memory.saturating_sub(models::fit::reserve(info.total_memory)))
}

fn memory_error(what: &str, e: std::io::Error) -> StoreError {
    StoreError::Disk(format!("{what}: {e}"))
}

impl Shelf for Memory {
    fn kind(&self) -> proto::models::Store {
        proto::models::Store::Memory
    }

    fn files(&self) -> Vec<Kept> {
        self.files.values().map(|f| f.kept.clone()).collect()
    }

    fn space(&self) -> (u64, u64) {
        spare()
    }

    fn begin(&mut self, name: &str, size: u64, sha256: &[u8; 32]) -> Result<u64, StoreError> {
        if let Some(file) = self.files.get(name) {
            let same = file.kept.size == size && file.kept.sha256 == *sha256;
            return if same { Ok(file.kept.done) } else { Err(StoreError::Exists) };
        }
        let free = spare().1;
        if size > free {
            return Err(StoreError::Full { needs: size, free });
        }
        // SAFETY: the name is a C string, and the call takes nothing else
        // of this program's.
        let fd = unsafe { libc::memfd_create(c"model".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return Err(memory_error("no memory file", std::io::Error::last_os_error()));
        }
        // SAFETY: the descriptor is new, and this value's alone.
        let file = unsafe { File::from_raw_fd(fd) };
        file.set_len(size).map_err(|e| memory_error("no memory for the model", e))?;
        let kept = Kept { name: name.into(), size, sha256: *sha256, done: 0, whole: false, system: false };
        self.files.insert(name.into(), InMemory { file, kept });
        Ok(0)
    }

    fn append(&mut self, name: &str, data: &[u8]) -> Result<(), StoreError> {
        let file = self.files.get_mut(name).ok_or(StoreError::NotFound)?;
        if file.kept.whole {
            return Err(StoreError::Whole);
        }
        if file.kept.done + data.len() as u64 > file.kept.size {
            return Err(StoreError::Size);
        }
        file.file.write_all_at(data, file.kept.done).map_err(|e| memory_error("no memory for the model", e))?;
        file.kept.done += data.len() as u64;
        Ok(())
    }

    fn checkpoint(&mut self, _name: &str) -> Result<(), StoreError> {
        Ok(())
    }

    fn finish(&mut self, name: &str) -> Result<(), StoreError> {
        let file = self.files.get_mut(name).ok_or(StoreError::NotFound)?;
        if file.kept.done != file.kept.size {
            return Err(StoreError::Size);
        }
        file.kept.whole = true;
        Ok(())
    }

    fn pause(&mut self, _name: &str) {}

    fn remove(&mut self, name: &str) -> Result<(), StoreError> {
        self.files.remove(name).map(|_| ()).ok_or(StoreError::NotFound)
    }

    fn read(&mut self, name: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StoreError> {
        let file = self.files.get(name).ok_or(StoreError::NotFound)?;
        let len = usize::try_from(file.kept.done.saturating_sub(offset)).unwrap_or(usize::MAX).min(buf.len());
        file.file.read_exact_at(&mut buf[..len], offset).map_err(|e| memory_error("the model's memory", e))?;
        Ok(len)
    }

    fn memory(&self, name: &str) -> Option<RawFd> {
        self.files.get(name).filter(|f| f.kept.whole).map(|f| f.file.as_raw_fd())
    }
}

/// The shelf of this computer: the model disk if it has one (the service
/// `partition`, where an installation named its model partition) and
/// `in_memory` does not say otherwise, else memory.
pub fn open(in_memory: bool, partition: Option<&str>) -> Box<dyn Shelf> {
    if !in_memory && let Some(disk) = BlockDisk::connect(partition) {
        let blocks = disk.blocks();
        match store::Store::open(disk) {
            Ok(store) => {
                let size = models::fit::size(blocks * BLOCK as u64);
                println!("the model disk: {size}, {} files", store.files().len());
                return Box::new(OnDisk(store));
            }
            Err(e) => println!("{e}: models are kept in memory"),
        }
    }
    Box::new(Memory::default())
}

/// A shelf, and the files that came with the system beside it.
struct WithSystem {
    system: BTreeMap<String, InMemory>,
    shelf: Box<dyn Shelf>,
}

impl Shelf for WithSystem {
    fn kind(&self) -> proto::models::Store {
        self.shelf.kind()
    }

    fn files(&self) -> Vec<Kept> {
        self.system.values().map(|f| f.kept.clone()).chain(self.shelf.files()).collect()
    }

    fn space(&self) -> (u64, u64) {
        self.shelf.space()
    }

    fn begin(&mut self, name: &str, size: u64, sha256: &[u8; 32]) -> Result<u64, StoreError> {
        self.shelf.begin(name, size, sha256)
    }

    fn append(&mut self, name: &str, data: &[u8]) -> Result<(), StoreError> {
        self.shelf.append(name, data)
    }

    fn checkpoint(&mut self, name: &str) -> Result<(), StoreError> {
        self.shelf.checkpoint(name)
    }

    fn finish(&mut self, name: &str) -> Result<(), StoreError> {
        self.shelf.finish(name)
    }

    fn pause(&mut self, name: &str) {
        self.shelf.pause(name);
    }

    fn remove(&mut self, name: &str) -> Result<(), StoreError> {
        self.shelf.remove(name)
    }

    /// Of the shelf's: what the system came with is in memory, and is read
    /// there.
    fn read(&mut self, name: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StoreError> {
        self.shelf.read(name, offset, buf)
    }

    fn memory(&self, name: &str) -> Option<RawFd> {
        self.system.get(name).map(|f| f.file.as_raw_fd()).or_else(|| self.shelf.memory(name))
    }
}

/// The memory of the file at `path` of the system's image, `size` bytes, on
/// a descriptor that only reads it; `Ok(None)` where the image has none, and
/// `Err` in words where it has another or cannot be read.
fn of_the_image(files: &vfs::Client, path: &str, size: u64) -> Result<Option<File>, String> {
    let (memory, length) = match files.read_file(path.into()) {
        Ok(Ok(found)) => found,
        Ok(Err(FsError::NotFound)) => return Ok(None),
        Ok(Err(e)) => return Err(e.to_string()),
        Err(e) => return Err(e.to_string()),
    };
    if length != size {
        return Err(format!("it has {length} bytes, not {size}"));
    }
    // What an engine is handed is read, and nothing else: the image's
    // memory may be run too, being where its programs run from.
    let reads = Rights::BASIC | Rights::READ | Rights::MAP;
    let memory = memory.0.duplicate(Some(reads)).map_err(|e| e.to_string())?;
    let mut fd = -1;
    // SAFETY: a handle of this program's, and a descriptor to write.
    match unsafe { veda_memory_file_create(memory.raw(), size, &mut fd) } {
        // SAFETY: the descriptor is new, and this value's alone.
        0 => Ok(Some(unsafe { File::from_raw_fd(fd) })),
        e => Err(std::io::Error::from_raw_os_error(e).to_string()),
    }
}

/// `shelf`, and beside it those of `files` that came with this system, in
/// `folder` of its image.
pub fn with_system(shelf: Box<dyn Shelf>, folder: &str, files: &[speech::File]) -> Box<dyn Shelf> {
    let Ok(channel) = proto::connect(vfs::NAME) else { return shelf };
    let image = vfs::Client::new(channel);
    let mut system = BTreeMap::new();
    for file in files {
        match of_the_image(&image, &format!("{folder}/{}", file.name), file.size) {
            Ok(Some(memory)) => {
                let (name, size) = (String::from(file.name), file.size);
                let kept = Kept { name, size, sha256: file.sha256, done: size, whole: true, system: true };
                system.insert(file.name.into(), InMemory { file: memory, kept });
            }
            Ok(None) => {}
            Err(why) => println!("the system's {} cannot be used: {why}", file.name),
        }
    }
    if system.is_empty() { shelf } else { Box::new(WithSystem { system, shelf }) }
}
