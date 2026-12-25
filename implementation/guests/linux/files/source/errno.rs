// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The VFS's errors as Linux's: the one place that says which errno a
//! guest's program gets for each.

use ipc::IpcError;
use proto::fs::FsError;
pub use rustix::io::Errno;

/// A call to the VFS that did not do what was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The VFS's answer.
    Fs(FsError),
    /// No answer came: the service is gone, or took too long.
    Ipc(IpcError),
    /// The VFS gave the file's memory, and the guest could not map it.
    Map,
}

impl From<FsError> for Failure {
    fn from(e: FsError) -> Failure {
        Failure::Fs(e)
    }
}

/// The errno for a VFS error.
///
/// | VFS | Linux | Why |
/// |-----|-------|-----|
/// | `NotFound` | `ENOENT` | |
/// | `NotDir` | `ENOTDIR` | |
/// | `IsDir` | `EISDIR` | |
/// | `Exists` | `EEXIST` | |
/// | `ReadOnly` | `EROFS` | |
/// | `Invalid` | `EINVAL` | A path or an argument the VFS does not take |
/// | `NoSpace` | `ENOSPC` | Also a file past the largest the VFS keeps, which it does not tell apart |
/// | `Io` | `EIO` | |
/// | `BadFd` | `EBADF` | |
/// | `TooMany` | `ENFILE` | The limit is the VFS's, of the mount's connection, not the calling program's (`EMFILE`) |
/// | `NotEmpty` | `ENOTEMPTY` | |
/// | `Denied` | `EACCES` | A place the connection may only read, or another program's |
/// | `IsSocket` | `ENXIO` | As `open(2)` says of a socket |
/// | `Refused` | `ECONNREFUSED` | |
/// | `WrongType` | `EPROTOTYPE` | |
/// | `Busy` | `EAGAIN` | |
/// | `Deadlock` | `EDEADLK` | |
/// | `Loop` | `ELOOP` | |
/// | `CrossDevice` | `EXDEV` | |
pub fn of(e: FsError) -> Errno {
    match e {
        FsError::NotFound => Errno::NOENT,
        FsError::NotDir => Errno::NOTDIR,
        FsError::IsDir => Errno::ISDIR,
        FsError::Exists => Errno::EXIST,
        FsError::ReadOnly => Errno::ROFS,
        FsError::Invalid => Errno::INVAL,
        FsError::NoSpace => Errno::NOSPC,
        FsError::Io => Errno::IO,
        FsError::BadFd => Errno::BADF,
        FsError::TooMany => Errno::NFILE,
        FsError::NotEmpty => Errno::NOTEMPTY,
        FsError::Denied => Errno::ACCESS,
        FsError::IsSocket => Errno::NXIO,
        FsError::Refused => Errno::CONNREFUSED,
        FsError::WrongType => Errno::PROTOTYPE,
        FsError::Busy => Errno::AGAIN,
        FsError::Deadlock => Errno::DEADLK,
        FsError::Loop => Errno::LOOP,
        FsError::CrossDevice => Errno::XDEV,
    }
}

impl Failure {
    /// The errno a request that met this failure is answered with: the
    /// VFS's error as [`of`] has it; `EIO` when no answer came; `ENOMEM`
    /// for memory that could not be mapped.
    pub fn errno(self) -> Errno {
        match self {
            Failure::Fs(e) => of(e),
            Failure::Ipc(_) => Errno::IO,
            Failure::Map => Errno::NOMEM,
        }
    }
}

/// What a reply's header carries for `errno`: Linux's number, negated.
pub fn code(errno: Errno) -> i32 {
    -errno.raw_os_error()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_vfs_error_has_its_errno() {
        // Linux's numbers, the same on AMD64 and ARM64.
        let table = [
            (FsError::NotFound, 2),
            (FsError::NotDir, 20),
            (FsError::IsDir, 21),
            (FsError::Exists, 17),
            (FsError::ReadOnly, 30),
            (FsError::Invalid, 22),
            (FsError::NoSpace, 28),
            (FsError::Io, 5),
            (FsError::BadFd, 9),
            (FsError::TooMany, 23),
            (FsError::NotEmpty, 39),
            (FsError::Denied, 13),
            (FsError::IsSocket, 6),
            (FsError::Refused, 111),
            (FsError::WrongType, 91),
            (FsError::Busy, 11),
            (FsError::Deadlock, 35),
            (FsError::Loop, 40),
            (FsError::CrossDevice, 18),
        ];
        for (error, number) in table {
            assert_eq!(of(error).raw_os_error(), number, "{error:?}");
            assert_eq!(code(of(error)), -number);
            assert_eq!(Failure::from(error).errno(), of(error));
        }
        // Each has an errno of its own.
        let mut numbers: Vec<i32> = table.iter().map(|(_, n)| *n).collect();
        numbers.sort_unstable();
        numbers.dedup();
        assert_eq!(numbers.len(), table.len());
    }

    #[test]
    fn a_call_that_was_not_answered_is_an_io_error() {
        assert_eq!(Failure::Ipc(IpcError::PeerClosed).errno(), Errno::IO);
        assert_eq!(Failure::Map.errno(), Errno::NOMEM);
    }
}
