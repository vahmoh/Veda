// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `guest_files::attr`.

use super::*;

const HOUR: i64 = 3_600_000_000_000;

fn home() -> Options {
    Options::home("/home/ada", 1002, 100)
}

#[test]
fn times_are_utc() {
    // Two hours ahead of UTC: the VFS's 14:00 is Linux's 12:00.
    assert_eq!(utc_of_local(14 * HOUR as u64, 2 * HOUR), 12 * HOUR as u64);
    assert_eq!(local_of_utc(12 * HOUR as u64, 2 * HOUR), 14 * HOUR as u64);
    assert_eq!(utc_of_local(local_of_utc(20 * HOUR as u64, -5 * HOUR), -5 * HOUR), 20 * HOUR as u64);
    // Unknown stays unknown; a known time never becomes it, nor "now".
    assert_eq!(utc_of_local(0, 2 * HOUR), 0);
    assert_eq!(utc_of_local(5, 2 * HOUR), 1);
    assert_eq!(local_of_utc(0, -HOUR), 1);
    assert_eq!(local_of_utc(u64::MAX, HOUR), u64::MAX);
}

#[test]
fn files_are_shown_with_their_bits() {
    let file = Stat { size: 1000, mode: 0o640, ..Stat::default() };
    assert_eq!(mode(&file, false), 0o100640);
    assert_eq!(mode(&Stat { is_dir: true, mode: 0o1777, ..file }, false), 0o041777);
    assert_eq!(mode(&Stat { socket: true, ..file }, false), 0o140640);
    assert_eq!(mode(&Stat { char_device: true, ..file }, false), 0o020640);
    // What cannot be changed has no write bits.
    assert_eq!(mode(&file, true), 0o100440);
    assert_eq!(mode(&Stat { read_only: true, mode: 0o4775, ..file }, false), 0o104555);
    // A link has them all, wherever it is, and nothing passes for a
    // type.
    assert_eq!(mode(&Stat { symlink: true, read_only: true, ..file }, true), 0o120777);
    assert_eq!(mode(&Stat { mode: u32::MAX, ..file }, false), 0o107777);
}

#[test]
fn the_vfss_one_user_is_the_mounts() {
    assert_eq!((shown_id(USER, 1003), kept_id(1003, 1003)), (1003, USER));
    assert_eq!((shown_id(USER, 0), kept_id(0, 0)), (0, USER));
    // Anyone else is who they are.
    for other in [0, 7, 1003] {
        assert_eq!((shown_id(other, 1002), kept_id(other, 1002)), (other, other));
    }
}

#[test]
fn attributes_are_what_the_vfs_says() {
    let stat = Stat {
        size: 1025,
        modified: 1_700_000_000_500_000_000 + 2 * HOUR as u64,
        changed: 1_700_000_009_000_000_007 + 2 * HOUR as u64,
        inode: 42,
        device: 1,
        mode: 0o750,
        links: 3,
        owner: USER,
        group: 7,
        ..Stat::default()
    };
    let a = attr(&stat, &home(), 2 * HOUR);
    assert_eq!((a.ino, a.size, a.blocks, a.nlink), (42, 1025, 3, 3));
    assert_eq!((a.mode, a.uid, a.gid, a.rdev, a.blksize), (0o100750, 1002, 7, 0, 32768));
    assert_eq!((a.mtime, a.ctime), ((1_700_000_000, 500_000_000), (1_700_000_009, 7)));
    assert_eq!(a.atime, a.mtime);
    let a = attr(&Stat { owner: 7, group: USER, changed: 0, ..stat }, &home(), 2 * HOUR);
    assert_eq!((a.uid, a.gid, a.ctime), (7, 100, a.mtime));

    let dir = Stat { size: 7, is_dir: true, inode: 2, mode: 0o755, owner: USER, ..Stat::default() };
    let a = attr(&dir, &Options::store("/system"), 0);
    assert_eq!((a.size, a.blocks, a.mode, a.uid, a.mtime), (7, 0, 0o040555, 0, (0, 0)));
    // A size no offset reaches is not passed on.
    assert_eq!(attr(&Stat { size: u64::MAX, ..stat }, &home(), 0).size, i64::MAX as u64);
}

#[test]
fn an_entry_says_what_a_stat_would() {
    let directory = Stat { is_dir: true, read_only: true, device: 2, inode: 5, ..Stat::default() };
    let entry = DirEntry {
        name: "libcuda.so".into(),
        is_dir: false,
        size: 4096,
        modified: 99,
        inode: 17,
        executable: true,
        mode: 0o700,
        links: 2,
        owner: 5,
        group: 6,
        changed: 100,
        ..DirEntry::default()
    };
    let stat = stat_of_entry(&entry, &directory);
    let expected = Stat {
        size: 4096,
        modified: 99,
        inode: 17,
        executable: true,
        read_only: true,
        device: 2,
        mode: 0o700,
        links: 2,
        owner: 5,
        group: 6,
        changed: 100,
        ..Stat::default()
    };
    assert_eq!(stat, expected);
    let link = DirEntry { symlink: true, ..DirEntry::default() };
    assert!(stat_of_entry(&link, &directory).symlink);
}
