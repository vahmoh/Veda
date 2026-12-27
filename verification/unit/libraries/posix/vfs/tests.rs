// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::vfs`.

use super::*;

#[test]
fn metadata() {
    let file = Stat {
        size: 1000,
        modified: 1_700_000_000_500_000_000,
        inode: 42,
        device: 1,
        mode: 0o640,
        links: 3,
        owner: 5,
        group: 7,
        changed: 1_700_000_001_000_000_000,
        ..Default::default()
    };
    let s = to_linux(&file, 0);
    assert_eq!(s.mode, 0o100640);
    assert_eq!((s.ino, s.dev, s.nlink, s.size, s.blocks), (42, 1, 3, 1000, 2));
    assert_eq!((s.uid, s.gid), (5, 7));
    assert_eq!(s.mtime, linux::Timespec { sec: 1_700_000_000, nsec: 500_000_000 });
    assert_eq!(s.ctime, linux::Timespec { sec: 1_700_000_001, nsec: 0 });
    assert_eq!(s.atime, s.mtime);
    // Where no other change is known of, the contents'.
    assert_eq!(to_linux(&Stat { changed: 0, ..file }, 0).ctime, s.mtime);

    let mode = |st: Stat| to_linux(&st, 0).mode;
    assert_eq!(mode(Stat { is_dir: true, mode: 0o1777, ..Default::default() }), 0o41777);
    assert_eq!(mode(Stat { char_device: true, mode: 0o666, ..Default::default() }), 0o20666);
    assert_eq!(mode(Stat { socket: true, mode: 0o700, ..Default::default() }), 0o140700);
    // A link has every bit, and nothing passes for a kind of file.
    assert_eq!(mode(Stat { symlink: true, mode: 0o644, ..Default::default() }), 0o120777);
    assert_eq!(mode(Stat { mode: u32::MAX, ..Default::default() }), 0o107777);
}

#[test]
fn the_one_user_goes_by_the_owners_bits() {
    use crate::linux::access::{R_OK, W_OK, X_OK};
    // Whoever the owner is said to be.
    for owner in [0, UID] {
        let st = Stat { mode: 0o647, owner, ..Default::default() };
        assert!(allows(&st, 0) && allows(&st, R_OK | W_OK), "{owner}");
        assert!(!allows(&st, X_OK) && !allows(&st, R_OK | X_OK), "{owner}");
    }
    assert!(!allows(&Stat { mode: 0o077, ..Default::default() }, R_OK));
    assert!(allows(&Stat { mode: 0o500, ..Default::default() }, X_OK));
}

#[test]
fn a_umask_takes_bits_from_new_files() {
    assert_eq!(new_mode(0o666), 0o644);
    assert_eq!(new_mode(0o100777), 0o755);
    assert_eq!(set_umask(0o100077), USUAL_UMASK);
    assert_eq!((new_mode(0o666), new_mode(0o4777)), (0o600, 0o4700));
    assert_eq!(set_umask(USUAL_UMASK), 0o077);
}

#[test]
fn times_are_utc_for_posix_programs() {
    // Two hours ahead of UTC: the VFS's 14:00 is POSIX's 12:00.
    const HOUR: u64 = 3_600_000_000_000;
    let offset = 2 * HOUR as i64;
    let file = Stat { modified: 14 * HOUR, ..Default::default() };
    assert_eq!(to_linux(&file, offset).mtime, linux::Timespec { sec: 12 * 3600, nsec: 0 });
    assert_eq!(local_of_utc(12 * HOUR, offset), 14 * HOUR);
    assert_eq!(utc_of_local(local_of_utc(20 * HOUR, -offset), -offset), 20 * HOUR);
    // Unknown stays unknown, and no time set is "now" (0) to the VFS.
    assert_eq!(utc_of_local(0, offset), 0);
    assert_eq!(local_of_utc(0, -offset), 1);
}
