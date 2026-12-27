// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::fs`.

use super::*;

#[test]
fn open_flags_for_the_vfs() {
    assert_eq!(vfs_flags(o::RDONLY), open_flags::READ);
    assert_eq!(vfs_flags(o::RDONLY | o::TRUNC), open_flags::READ);
    assert_eq!(
        vfs_flags(o::WRONLY | o::CREAT | o::TRUNC),
        open_flags::WRITE | open_flags::CREATE | open_flags::TRUNCATE
    );
    assert_eq!(
        vfs_flags(o::RDWR | o::CREAT | o::EXCL),
        open_flags::READ | open_flags::WRITE | open_flags::CREATE | open_flags::EXCLUSIVE
    );
    assert_eq!(vfs_flags(o::WRONLY | o::APPEND), open_flags::WRITE | open_flags::APPEND);
    assert_eq!(vfs_flags(o::RDONLY | o::APPEND), open_flags::READ | open_flags::APPEND);
    // EXCL without CREAT means nothing.
    assert_eq!(vfs_flags(o::RDONLY | o::EXCL), open_flags::READ);
    // A link met is refused, but a file to be made anew follows none.
    assert_eq!(vfs_flags(o::RDONLY | o::NOFOLLOW), open_flags::READ | open_flags::NO_FOLLOW);
    assert_eq!(
        vfs_flags(o::WRONLY | o::CREAT | o::NOFOLLOW),
        open_flags::WRITE | open_flags::CREATE | open_flags::NO_FOLLOW
    );
    assert_eq!(
        vfs_flags(o::WRONLY | o::CREAT | o::EXCL | o::NOFOLLOW),
        open_flags::WRITE | open_flags::CREATE | open_flags::EXCLUSIVE
    );
}

#[test]
fn times_to_set() {
    const HOUR: i64 = 3_600_000_000_000;
    let t = |sec: i64, nsec: i64| Timespec { sec, nsec };
    // No times are now; the second is the last change's, in local time
    // here.
    assert_eq!(new_modified(None, HOUR), Ok(Some(0)));
    assert_eq!(new_modified(Some([t(5, 6), t(7, 8)]), HOUR), Ok(Some(HOUR as u64 + 7_000_000_008)));
    assert_eq!(new_modified(Some([t(5, 6), t(7, utime::NOW)]), HOUR), Ok(Some(0)));
    assert_eq!(new_modified(Some([t(5, 6), t(7, utime::OMIT)]), HOUR), Ok(None));
    // Before 1970 is the first time there is, which is not now.
    assert_eq!(new_modified(Some([t(0, 0), t(-9, 0)]), 0), Ok(Some(1)));
    // Neither may be no time, whether it is kept or not.
    for bad in [-1, 1_000_000_000, utime::NOW + 1] {
        assert_eq!(new_modified(Some([t(1, bad), t(1, 0)]), 0), Err(EINVAL), "{bad}");
        assert_eq!(new_modified(Some([t(1, 0), t(1, bad)]), 0), Err(EINVAL), "{bad}");
    }
}

#[test]
fn changes_to_owners_and_bits() {
    assert_eq!(ownership(0, 5), Attributes { owner: Some(0), group: Some(5), mode: None });
    assert_eq!(ownership(u32::MAX, 5), Attributes { group: Some(5), ..Attributes::default() });
    assert_eq!(ownership(u32::MAX, u32::MAX), Attributes::default());
    // Only the bits of a mode: `chmod` is often given all `stat` says.
    assert_eq!(bits(0o104755), Attributes { mode: Some(0o4755), ..Attributes::default() });
}
