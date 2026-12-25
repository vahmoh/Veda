// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the VFS says of a file, as Linux's attributes.
//!
//! The VFS keeps of a file: what it is (a file, a directory, a socket, a
//! device), its size, one time (when it last changed), a number that tells
//! it from every other file of its file system, whether the connection may
//! change it, and whether it is a program, which the VFS reads off its
//! contents. It keeps no owner, no permission bits, no time of access or
//! of creation, and no count of links: a file has one name. The rest of
//! what Linux shows is made here, the same way every time:
//!
//! | Linux | Shown |
//! |-------|-------|
//! | Type | As the VFS says |
//! | Permission bits | The mount's ([`Modes`]): a program's for what the VFS says is one. No write bits on a read-only mount, nor on what the VFS says may only be read |
//! | Owner, group | The mount's |
//! | Size | A file's bytes; a directory's number of entries, as the VFS counts |
//! | Blocks | The size in units of 512 bytes, rounded up; none for a directory |
//! | Times of access, change and status change | All the VFS's one time, in UTC (the VFS keeps local time) |
//! | Inode number | The VFS's, which is the same for as long as the system runs |
//! | Links | 1; 0 for a file that was removed while open. Also 1 for a directory, which tells tools that count on directories' links that these say nothing |
//! | Preferred block size | 32 KiB: the largest power of two that one call of the VFS carries |
//!
//! Inode numbers tell files apart within one of the VFS's file systems
//! (the writable one, the system image): a mount whose root is the VFS's
//! own `/` would show the same number twice.

use proto::fs::{DirEntry, Stat};

use crate::options::{Modes, Options};
use crate::wire::{Attr, kind};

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

/// The mode of a file the VFS says `stat` of: its type, and the mount's
/// permission bits for it.
pub fn mode(stat: &Stat, modes: &Modes, read_only: bool) -> u32 {
    let (kind, bits) = if stat.is_dir {
        (kind::DIRECTORY, modes.directory)
    } else if stat.socket {
        (kind::SOCKET, modes.file)
    } else if stat.char_device {
        (kind::CHARACTER, modes.file)
    } else if stat.executable {
        (kind::REGULAR, modes.program)
    } else {
        (kind::REGULAR, modes.file)
    };
    let bits = if read_only || stat.read_only { bits & !0o222 } else { bits };
    kind | (bits & 0o777) as u32
}

/// The attributes of a file the VFS says `stat` of, as a mount with
/// `options` shows them: `links` names it has, local time being
/// `utc_offset` nanoseconds ahead of UTC.
pub fn attr(stat: &Stat, options: &Options, links: u32, utc_offset: i64) -> Attr {
    let modified = utc_of_local(stat.modified, utc_offset);
    let time = (modified / 1_000_000_000, (modified % 1_000_000_000) as u32);
    Attr {
        ino: stat.inode,
        // The kernel takes no size past the largest offset.
        size: stat.size.min(i64::MAX as u64),
        blocks: if stat.is_dir { 0 } else { stat.size.div_ceil(512) },
        atime: time,
        mtime: time,
        ctime: time,
        mode: mode(stat, &options.modes, options.read_only),
        nlink: links,
        uid: options.uid,
        gid: options.gid,
        rdev: 0,
        blksize: BLOCK_SIZE,
    }
}

/// What a listing's entry says of a file, as a stat of it would: what the
/// entry lacks (whether the file may be changed, its file system) is its
/// directory's, `of`.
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
        ..Stat::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000_000_000;

    fn home() -> Options {
        Options::home("/home/ada", 1000, 100)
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
    fn files_are_shown_with_the_mounts_bits() {
        let modes = Modes::default();
        let file = Stat { size: 1000, ..Stat::default() };
        assert_eq!(mode(&file, &modes, false), 0o100644);
        assert_eq!(mode(&Stat { executable: true, ..file }, &modes, false), 0o100755);
        assert_eq!(mode(&Stat { is_dir: true, ..file }, &modes, false), 0o040755);
        assert_eq!(mode(&Stat { socket: true, ..file }, &modes, false), 0o140644);
        assert_eq!(mode(&Stat { char_device: true, ..file }, &modes, false), 0o020644);
        // What cannot be changed has no write bits.
        assert_eq!(mode(&file, &modes, true), 0o100444);
        assert_eq!(mode(&Stat { read_only: true, executable: true, ..file }, &modes, false), 0o100555);
        assert_eq!(mode(&Stat { is_dir: true, ..file }, &modes, true), 0o040555);
        // A mount that shows every file as a program, and nothing else of
        // what the bits could say.
        let all = Modes { file: 0o7755, ..modes };
        assert_eq!(mode(&file, &all, false), 0o100755);
    }

    #[test]
    fn attributes_are_made_the_same_way_every_time() {
        let stat = Stat {
            size: 1025,
            modified: 1_700_000_000_500_000_000 + 2 * HOUR as u64,
            inode: 42,
            device: 1,
            executable: true,
            ..Stat::default()
        };
        let a = attr(&stat, &home(), 1, 2 * HOUR);
        assert_eq!((a.ino, a.size, a.blocks, a.nlink), (42, 1025, 3, 1));
        assert_eq!((a.mode, a.uid, a.gid, a.rdev, a.blksize), (0o100755, 1000, 100, 0, 32768));
        assert_eq!(a.mtime, (1_700_000_000, 500_000_000));
        assert_eq!((a.atime, a.ctime), (a.mtime, a.mtime));

        let dir = Stat { size: 7, is_dir: true, inode: 2, ..Stat::default() };
        let a = attr(&dir, &Options::store("/system"), 1, 0);
        assert_eq!((a.size, a.blocks, a.mode, a.uid, a.mtime), (7, 0, 0o040555, 0, (0, 0)));
        // A file removed while open has no name left.
        assert_eq!(attr(&stat, &home(), 0, 0).nlink, 0);
        // A size no offset reaches is not passed on.
        assert_eq!(attr(&Stat { size: u64::MAX, ..stat }, &home(), 1, 0).size, i64::MAX as u64);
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
            socket: false,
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
            ..Stat::default()
        };
        assert_eq!(stat, expected);
    }
}
