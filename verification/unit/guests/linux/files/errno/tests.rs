// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `guest_files::errno`.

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
