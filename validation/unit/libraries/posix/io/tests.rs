// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::io`.

use super::*;

#[test]
fn flags_of_vectored_calls_that_can_be_done() {
    // The C library's pwrite and pwritev, but in append mode.
    assert!(rwf_possible(rwf::NOAPPEND, true, false));
    assert!(!rwf_possible(rwf::NOAPPEND, true, true));
    assert!(rwf_possible(0, true, true) && rwf_possible(0, false, false));
    assert!(rwf_possible(rwf::HIPRI | rwf::DSYNC | rwf::SYNC, true, true));
    // Appending, or reading only what is there, is not done.
    assert!(!rwf_possible(rwf::APPEND, true, false));
    let nowait = linux_raw_sys::general::RWF_NOWAIT;
    assert!(!rwf_possible(nowait, true, false) && !rwf_possible(nowait, false, false));
    // The append flags do not concern a read.
    assert!(rwf_possible(rwf::APPEND | rwf::NOAPPEND, false, false));
    assert!(!rwf_possible(0x100, false, false) && !rwf_possible(0x100, true, false));
}

/// A descriptor of the empty input, in the table (which the tests share).
fn null(mode: u32) -> (i32, Arc<Description>) {
    let desc = Description::new(Object::Null, mode);
    (fd::insert(desc.clone(), false, 0).unwrap(), desc)
}

#[test]
fn only_files_are_synced() {
    let (fd, _) = null(o::RDWR);
    assert_eq!(fsync(fd), Err(EINVAL));
    assert_eq!(sync_file_range(fd, 0, 10, crate::linux::sync_range::WRITE), Err(ESPIPE));
    assert_eq!(sync_file_range(fd, 0, 10, 8), Err(EINVAL));
    assert_eq!(sync_file_range(fd, -1, 10, 0), Err(EINVAL));
    assert_eq!(sync_file_range(fd, i64::MAX, 10, 0), Err(EINVAL));
    let _ = fd::remove(fd);
    assert_eq!(fsync(fd), Err(EBADF));
}

#[test]
fn a_pair_is_not_left_installed_when_its_numbers_cannot_be_stored() {
    let a = Description::new(Object::Null, o::RDWR);
    let b = Description::new(Object::Null, o::RDWR);
    // SAFETY: a null pointer, which is refused.
    assert_eq!(unsafe { install_pair(a.clone(), b.clone(), false, 0) }, Err(EFAULT));
    assert!(fd::snapshot().iter().all(|(_, d, _)| !Arc::ptr_eq(d, &a) && !Arc::ptr_eq(d, &b)));
    let mut out = [0i32; 2];
    // SAFETY: an `int[2]` of the test's.
    unsafe { install_pair(a.clone(), b, true, out.as_mut_ptr() as usize).unwrap() };
    assert!(Arc::ptr_eq(&fd::get(out[0]).unwrap(), &a) && fd::cloexec(out[1]) == Ok(true));
    let _ = (fd::remove(out[0]), fd::remove(out[1]));
}
