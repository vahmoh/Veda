// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::lock`.

use super::*;

#[test]
fn spans_are_read_as_linux_reads_them() {
    // From the start: a length, to the end and past it, or back.
    assert_eq!(span(0, 10, 5), Ok((10, 14)));
    assert_eq!(span(0, 10, 0), Ok((10, LOCK_END)));
    assert_eq!(span(0, 10, -4), Ok((6, 9)));
    assert_eq!(span(0, 10, -10), Ok((0, 9)));
    // From an offset or an end, which a negative start goes back from.
    assert_eq!(span(100, -10, 1), Ok((90, 90)));
    assert_eq!(span(100, 0, 0), Ok((100, LOCK_END)));
    // Before the file's start.
    assert_eq!(span(0, -1, 1), Err(EINVAL));
    assert_eq!(span(100, -101, 0), Err(EINVAL));
    assert_eq!(span(0, 10, -11), Err(EINVAL));
    assert_eq!(span(0, 0, i64::MIN), Err(EINVAL));
    // Past the largest offset; up to it is a span.
    assert_eq!(span(1, i64::MAX, 1), Err(EOVERFLOW));
    assert_eq!(span(0, i64::MAX, 2), Err(EOVERFLOW));
    assert_eq!(span(0, 2, i64::MAX), Err(EOVERFLOW));
    assert_eq!(span(0, 1, i64::MAX), Ok((1, LOCK_END)));
    assert_eq!(span(0, i64::MAX, 1), Ok((LOCK_END, LOCK_END)));
    assert_eq!(span(0, 0, i64::MAX), Ok((0, LOCK_END - 1)));
    // Far from either end: what overflows nothing is a span.
    assert_eq!(span(i64::MAX, -i64::MAX, 0), Ok((0, LOCK_END)));
    assert_eq!(span(i64::MAX, i64::MIN, 0), Err(EINVAL));
}

/// A descriptor of the empty input, in the table (which the tests share).
fn null(mode: u32) -> i32 {
    fd::insert(Description::new(Object::Null, mode), false, 0).unwrap()
}

#[test]
fn what_is_no_file_takes_no_locks() {
    use crate::linux::flock::{EX, MAND, NB, SH, UN};
    let (rw, ro) = (null(o::RDWR), null(o::RDONLY));
    assert_eq!(flock(rw, EX), Err(ENOLCK));
    assert_eq!(flock(rw, SH | NB), Err(ENOLCK));
    assert_eq!(flock(rw, UN), Ok(0));
    assert_eq!(flock(rw, 0), Err(EINVAL));
    assert_eq!(flock(rw, SH | EX), Err(EINVAL));
    // Mandatory locks are ignored, as on Linux, even for no descriptor.
    assert_eq!(flock(-1, MAND | SH), Ok(0));
    assert_eq!(flock(-1, SH), Err(EBADF));
    let lock_with = |fd: i32, cmd: u32, l: Flock| {
        let mut l = l;
        // SAFETY: a `struct flock` of the test's.
        let r = unsafe { fcntl(fd, cmd, &mut l as *mut Flock as usize) };
        (r, l.kind)
    };
    let of = |kind: i16| Flock { kind, ..Default::default() };
    assert_eq!(lock_with(rw, fcntl::SETLK, of(fcntl::F_WRLCK)).0, Err(ENOLCK));
    assert_eq!(lock_with(rw, fcntl::SETLKW, of(fcntl::F_RDLCK)).0, Err(ENOLCK));
    assert_eq!(lock_with(rw, fcntl::OFD_SETLK, of(fcntl::F_RDLCK)).0, Err(ENOLCK));
    assert_eq!(lock_with(rw, fcntl::SETLK, of(fcntl::F_UNLCK)).0, Ok(0));
    // None is held, so none is in the way.
    assert_eq!(lock_with(rw, fcntl::GETLK, of(fcntl::F_WRLCK)), (Ok(0), fcntl::F_UNLCK));
    assert_eq!(lock_with(ro, fcntl::GETLK, of(fcntl::F_WRLCK)), (Ok(0), fcntl::F_UNLCK));
    assert_eq!(lock_with(rw, fcntl::OFD_GETLK, of(fcntl::F_UNLCK)), (Ok(0), fcntl::F_UNLCK));
    // A lock the descriptor's access does not allow, no lock at all, a
    // test of none, an OFD lock naming a process, bytes before the
    // start or an origin that is none.
    assert_eq!(lock_with(ro, fcntl::SETLK, of(fcntl::F_WRLCK)).0, Err(EBADF));
    assert_eq!(lock_with(rw, fcntl::SETLK, of(7)).0, Err(EINVAL));
    assert_eq!(lock_with(rw, fcntl::GETLK, of(fcntl::F_UNLCK)).0, Err(EINVAL));
    assert_eq!(lock_with(rw, fcntl::OFD_SETLK, Flock { pid: 1, ..of(fcntl::F_RDLCK) }).0, Err(EINVAL));
    assert_eq!(lock_with(rw, fcntl::SETLK, Flock { start: -1, ..of(fcntl::F_RDLCK) }).0, Err(EINVAL));
    assert_eq!(lock_with(rw, fcntl::SETLK, Flock { whence: 3, ..of(fcntl::F_RDLCK) }).0, Err(EINVAL));
    let _ = (fd::remove(rw), fd::remove(ro));
}
