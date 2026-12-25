// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the VFS says of a file, as Linux's attributes.
//!
//! | Linux | Shown |
//! |-------|-------|
//! | Type | As the VFS says |
//! | Permission bits | As the VFS keeps them. No write bits on a read-only mount, nor on what the VFS says may only be read; every bit for a symbolic link, as on Linux |
//! | Owner, group | As the VFS keeps them, but that the VFS's one user ([`USER`]) is the mount's |
//! | Size | A file's bytes; a directory's number of entries, as the VFS counts; the length of the path a symbolic link holds |
//! | Blocks | The size in units of 512 bytes, rounded up; none for a directory |
//! | Times of change and status change | The VFS's, in UTC (the VFS keeps local time) |
//! | Time of access | The time of change: the VFS keeps none |
//! | Inode number | The VFS's, which is the same for as long as the system runs |
//! | Links | As the VFS counts them; for a file that lost a name while open, as many as it had without that. 1 for a directory, which tells tools that count on directories' links that these say nothing |
//! | Preferred block size | 32 KiB: the largest power of two that one call of the VFS carries |
//!
//! Inode numbers tell files apart within one of the VFS's file systems
//! (the writable one, the system image): a mount whose root is the VFS's
//! own `/` would show the same number twice.

use proto::fs::{DirEntry, Stat};

use crate::options::Options;
use crate::wire::{Attr, kind};

/// The number of the VFS's one user, and of that user's group: whose files
/// are that nobody gave to another (POSIX programs run as it).
pub const USER: u32 = runtime::process::UID;

/// The preferred size of a read or a write (`st_blksize`).
const BLOCK_SIZE: u32 = 32 * 1024;
const _: () = assert!(BLOCK_SIZE <= proto::fs::MAX_IO);

/// A time of the VFS's (nanoseconds since 1970 in local time; 0: unknown)
/// in UTC, local time being `offset` nanoseconds ahead of UTC.
pub fn utc_of_local(ns: u64, offset: i64) -> u64 {
    if ns == 0 { 0 } else { (ns as i128 - offset as i128).clamp(1, u64::MAX as i128) as u64 }
}

/// A time in UTC as the VFS keeps it, in local time: never 0, which tells
/// the VFS "now".
pub fn local_of_utc(ns: u64, offset: i64) -> u64 {
    (ns as i128 + offset as i128).clamp(1, u64::MAX as i128) as u64
}

/// The mode of a file the VFS says `stat` of: its type and its permission
/// bits, on a mount that changes nothing if `read_only`.
pub fn mode(stat: &Stat, read_only: bool) -> u32 {
    let kind = if stat.is_dir {
        kind::DIRECTORY
    } else if stat.symlink {
        // What it leads to has the bits that count.
        return kind::LINK | 0o777;
    } else if stat.socket {
        kind::SOCKET
    } else if stat.char_device {
        kind::CHARACTER
    } else {
        kind::REGULAR
    };
    let bits = if read_only || stat.read_only { stat.mode & !0o222 } else { stat.mode };
    kind | bits & 0o7777
}

/// The number the guest has for the VFS's `number` of an owner or a group:
/// the mount's, `mounts`, for the one user's.
pub fn shown_id(number: u32, mounts: u32) -> u32 {
    if number == USER { mounts } else { number }
}

/// The number the VFS keeps for the guest's `number`, as [`shown_id`] shows
/// it.
pub fn kept_id(number: u32, mounts: u32) -> u32 {
    if number == mounts { USER } else { number }
}

/// The attributes of a file the VFS says `stat` of, as a mount with
/// `options` shows them, local time being `utc_offset` nanoseconds ahead of
/// UTC.
pub fn attr(stat: &Stat, options: &Options, utc_offset: i64) -> Attr {
    let time = |local| {
        let ns = utc_of_local(local, utc_offset);
        (ns / 1_000_000_000, (ns % 1_000_000_000) as u32)
    };
    let modified = time(stat.modified);
    Attr {
        ino: stat.inode,
        // The kernel takes no size past the largest offset.
        size: stat.size.min(i64::MAX as u64),
        blocks: if stat.is_dir { 0 } else { stat.size.div_ceil(512) },
        atime: modified,
        mtime: modified,
        // What is known of no other change is that of the contents.
        ctime: if stat.changed == 0 { modified } else { time(stat.changed) },
        mode: mode(stat, options.read_only),
        nlink: stat.links,
        uid: shown_id(stat.owner, options.uid),
        gid: shown_id(stat.group, options.gid),
        rdev: 0,
        blksize: BLOCK_SIZE,
    }
}

/// What a listing's entry says of a file, as a stat of it would: what the
/// entry lacks (whether the file may be changed, its file system) is its
/// directory's, `of`; when it was made, which nothing shows, is not said.
pub fn stat_of_entry(entry: &DirEntry, of: &Stat) -> Stat {
    Stat {
        size: entry.size,
        is_dir: entry.is_dir,
        read_only: of.read_only,
        modified: entry.modified,
        inode: entry.inode,
        device: of.device,
        executable: entry.executable,
        char_device: false,
        socket: entry.socket,
        symlink: entry.symlink,
        mode: entry.mode,
        links: entry.links,
        owner: entry.owner,
        group: entry.group,
        changed: entry.changed,
        created: 0,
    }
}

#[cfg(test)]
mod tests {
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
}
