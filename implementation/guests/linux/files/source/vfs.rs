// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What a mount asks of the VFS: the calls of `proto::fs::vfs` it makes,
//! behind a trait, so that [`crate::server`] is tested without a VFS, and
//! [`Remote`], which makes them on a connection.
//!
//! **Whole files.** `vfs.read_file` gives a file as memory (a VMO), which
//! the guest maps through the bridge and reads at the speed of memory. The
//! file system service hands out the system image's files as the image's
//! own pages, shared with everyone who reads them: no copy is made, and no
//! memory taken. Every other file (the writable file system's: `/home`,
//! the installed packages, `/tmp`) it copies whole into a VMO made for the
//! call: one copy inside the service, and the file's size in memory twice
//! over for as long as the mapping is held. A mapping also counts, by its
//! size, against what the guest may keep of Veda's memory. So a whole file
//! is held only while it is read ([`crate::lru`]).
//!
//! **Deadlines.** A call that is not answered within [`TIMEOUT`] fails
//! (`EIO` for the guest's program), so that a file system service that
//! hangs does not hang every program that touches the mount for ever.

use ipc::{Bytes, IpcError};
use proto::fs::{Attributes, DirPage, Space, Stat, vfs};
use runtime::vm::Mapping;

use crate::errno::Failure;

/// How long a call to the VFS may take: long enough for the largest file
/// to be copied on a busy machine.
const TIMEOUT: u64 = 30_000_000_000;

/// The VFS, as a mount uses it. Paths are the VFS's own, absolute. A
/// symbolic link that is a path's last name is not followed, but where a
/// call says so: the guest's kernel follows links itself.
pub trait Vfs {
    /// A whole file's bytes, held in memory until dropped.
    type Whole: AsRef<[u8]>;

    /// What is at `path`, links followed.
    fn stat(&mut self, path: &str) -> Result<Stat, Failure>;
    fn stat_link(&mut self, path: &str) -> Result<Stat, Failure>;
    /// Opens a file (`proto::fs::open_flags`, which say whether links are
    /// followed); returns a descriptor of the connection's.
    fn open(&mut self, path: &str, flags: u32) -> Result<u32, Failure>;
    /// What the open file `fd` is now, whatever has its name.
    fn stat_open(&mut self, fd: u32) -> Result<Stat, Failure>;
    fn close(&mut self, fd: u32) -> Result<(), Failure>;
    /// Up to `len` (at most `proto::fs::MAX_IO`) bytes at `offset`; fewer
    /// only where the file ends.
    fn read(&mut self, fd: u32, offset: u64, len: u32) -> Result<Vec<u8>, Failure>;
    /// Writes `data` (at most `proto::fs::MAX_IO` bytes) at `offset`.
    fn write(&mut self, fd: u32, offset: u64, data: &[u8]) -> Result<u32, Failure>;
    fn truncate(&mut self, fd: u32, len: u64) -> Result<(), Failure>;
    /// The page of directory `path`'s entries after the name `after`.
    fn read_dir_page(&mut self, path: &str, after: &str) -> Result<DirPage, Failure>;
    fn mkdir(&mut self, path: &str) -> Result<(), Failure>;
    /// Removes a file, a link or an empty directory.
    fn remove(&mut self, path: &str) -> Result<(), Failure>;
    /// Moves `from` to `to`; over what is there if `replace`.
    fn rename(&mut self, from: &str, to: &str, replace: bool) -> Result<(), Failure>;
    /// Gives the file at `from` the name `to` too.
    fn link(&mut self, from: &str, to: &str) -> Result<(), Failure>;
    /// Makes a symbolic link at `path` that holds `target`.
    fn symlink(&mut self, target: &str, path: &str) -> Result<(), Failure>;
    /// What the symbolic link at `path` holds.
    fn read_link(&mut self, path: &str) -> Result<String, Failure>;
    fn set_attributes(&mut self, path: &str, changes: Attributes) -> Result<(), Failure>;
    /// Sets when a file last changed, as the VFS keeps times (0: now);
    /// links are followed.
    fn set_modified(&mut self, path: &str, modified: u64) -> Result<(), Failure>;
    fn space(&mut self, path: &str) -> Result<Space, Failure>;
    fn sync(&mut self) -> Result<(), Failure>;
    /// The whole file at `path`.
    fn whole(&mut self, path: &str) -> Result<Self::Whole, Failure>;
    /// How far local time, which the VFS keeps, is ahead of UTC, in
    /// nanoseconds.
    fn utc_offset(&self) -> i64;
}

/// A whole file, mapped into this program.
pub struct Mapped {
    /// None for an empty file, which has nothing to map.
    map: Option<Mapping>,
}

impl AsRef<[u8]> for Mapped {
    fn as_ref(&self) -> &[u8] {
        match &self.map {
            // SAFETY: nothing writes the memory while it is mapped here:
            // `read_file` gives either the system image's pages, which
            // never change, or a copy made for the call, which nobody else
            // has.
            Some(map) => unsafe { map.as_slice() },
            None => &[],
        }
    }
}

/// The VFS at the other end of a connection.
pub struct Remote {
    client: vfs::Client,
}

impl Remote {
    /// The VFS that `client` is connected to.
    pub fn new(client: vfs::Client) -> Remote {
        client.set_timeout(TIMEOUT);
        Remote { client }
    }
}

/// A call's two layers of failure as one.
fn answer<T>(result: Result<Result<T, proto::fs::FsError>, IpcError>) -> Result<T, Failure> {
    match result {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(e)) => Err(Failure::Fs(e)),
        Err(e) => Err(Failure::Ipc(e)),
    }
}

impl Vfs for Remote {
    type Whole = Mapped;

    fn stat(&mut self, path: &str) -> Result<Stat, Failure> {
        answer(self.client.stat(path.into()))
    }

    fn stat_link(&mut self, path: &str) -> Result<Stat, Failure> {
        answer(self.client.stat_link(path.into()))
    }

    fn open(&mut self, path: &str, flags: u32) -> Result<u32, Failure> {
        answer(self.client.open(path.into(), flags))
    }

    fn stat_open(&mut self, fd: u32) -> Result<Stat, Failure> {
        answer(self.client.stat_open(fd))
    }

    fn close(&mut self, fd: u32) -> Result<(), Failure> {
        answer(self.client.close(fd))
    }

    fn read(&mut self, fd: u32, offset: u64, len: u32) -> Result<Vec<u8>, Failure> {
        answer(self.client.read(fd, offset, len)).map(|bytes| bytes.0)
    }

    fn write(&mut self, fd: u32, offset: u64, data: &[u8]) -> Result<u32, Failure> {
        answer(self.client.write(fd, offset, Bytes(data.to_vec())))
    }

    fn truncate(&mut self, fd: u32, len: u64) -> Result<(), Failure> {
        answer(self.client.truncate(fd, len))
    }

    fn read_dir_page(&mut self, path: &str, after: &str) -> Result<DirPage, Failure> {
        answer(self.client.read_dir_page(path.into(), after.into(), 0))
    }

    fn mkdir(&mut self, path: &str) -> Result<(), Failure> {
        answer(self.client.mkdir(path.into()))
    }

    fn remove(&mut self, path: &str) -> Result<(), Failure> {
        answer(self.client.remove(path.into()))
    }

    fn rename(&mut self, from: &str, to: &str, replace: bool) -> Result<(), Failure> {
        answer(match replace {
            true => self.client.replace(from.into(), to.into()),
            false => self.client.rename(from.into(), to.into()),
        })
    }

    fn link(&mut self, from: &str, to: &str) -> Result<(), Failure> {
        answer(self.client.link(from.into(), to.into()))
    }

    fn symlink(&mut self, target: &str, path: &str) -> Result<(), Failure> {
        answer(self.client.symlink(target.into(), path.into()))
    }

    fn read_link(&mut self, path: &str) -> Result<String, Failure> {
        answer(self.client.read_link(path.into()))
    }

    fn set_attributes(&mut self, path: &str, changes: Attributes) -> Result<(), Failure> {
        answer(self.client.set_attributes(path.into(), false, changes))
    }

    fn set_modified(&mut self, path: &str, modified: u64) -> Result<(), Failure> {
        answer(self.client.set_modified(path.into(), modified))
    }

    fn space(&mut self, path: &str) -> Result<Space, Failure> {
        answer(self.client.space(path.into()))
    }

    fn sync(&mut self) -> Result<(), Failure> {
        answer(self.client.sync())
    }

    fn whole(&mut self, path: &str) -> Result<Mapped, Failure> {
        let (vmo, size) = answer(self.client.read_file(path.into()))?;
        let Ok(size) = usize::try_from(size) else { return Err(Failure::Map) };
        if size == 0 {
            return Ok(Mapped { map: None });
        }
        // The bridge maps whole pages; the file's bytes are the first of
        // them. A VMO shorter than the size it came with does not map.
        let map = Mapping::new(vmo, size, runtime::vm::READ).map_err(|_| Failure::Map)?;
        Ok(Mapped { map: Some(map) })
    }

    fn utc_offset(&self) -> i64 {
        // The clocks are read a moment apart: to the nearest minute, as
        // Veda's zones are.
        const MINUTE: i128 = 60_000_000_000;
        let ahead = runtime::time::unix_time_ns() as i128 - runtime::time::utc_time_ns() as i128;
        let minutes = if ahead >= 0 { (ahead + MINUTE / 2) / MINUTE } else { (ahead - MINUTE / 2) / MINUTE };
        (minutes * MINUTE) as i64
    }
}
