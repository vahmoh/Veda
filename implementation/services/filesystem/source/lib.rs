// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The file systems of the VFS apart from the service around them (the
//! program, `main.rs`), so that they can be tested on the host.
//!
//! * [`image`]: the files of the read-only system image.
//! * [`files`]: the files that can be changed, `/home` and `/tmp`, as
//!   requests ask for them.
//! * [`volume`]: the volume they are in at work, for many requests at once.
//! * [`home`]: that volume on its disk, read as it is asked for and saved a
//!   change at a time.
//! * [`moving`]: the home that a disk holds as a start finds it, moved to
//!   this format if an older version of Veda made it, whose two
//!   [`slots`] held a [`snapshot`] of `/home` each.
//! * [`setup`]: what every start makes ready in it, and the [`samples`]
//!   that a new home gets.
//! * [`password`]: a new password for a home that is encrypted.
//! * [`paths`]: the names of a path, and [`walk`]: where it leads in them,
//!   through symbolic links.
//! * [`listing`]: the entries of directories, in pages.
//! * [`access`]: who may reach each account's home and the system services'
//!   private directories, which places of the namespace stay where they
//!   are, who may change the password of encrypted files, and how many
//!   connections a program may hold.
//! * [`renamed`]: the private directories of services that were renamed,
//!   moved to their new names as the file system starts.
//! * [`view`]: what a confined connection reaches (`vfs::confine`).
//! * [`loans`]: places to read that a connection lends a confined one
//!   (`vfs::lend`, `vfs::borrow`), and takes back (`vfs::take_back`).
//! * [`locks`]: the advisory locks on files that the VFS arbitrates
//!   between processes (`file::lock`), and the processes that own them
//!   (`vfs::lock_owner`).
//! * [`shared_memory`]: `/dev/shm`, the shared memory objects, named and
//!   sized.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod access;
pub mod files;
pub mod home;
pub mod image;
pub mod listing;
pub mod loans;
pub mod locks;
pub mod moving;
pub mod password;
pub mod paths;
pub mod renamed;
pub mod samples;
pub mod setup;
pub mod shared_memory;
pub mod slots;
pub mod snapshot;
pub mod view;
pub mod volume;
pub mod walk;

/// The system image, `/system`, which only a new version changes.
pub const SYSTEM: &str = "system";
/// The devices, `/dev`.
pub const DEV: &str = "dev";
/// Everyone's files, `/home`.
pub const HOME: &str = "home";
/// The first account's home in it, `/home/user`: Veda's one user's before
/// it had accounts, which a new home starts with, with the samples.
pub const USER: &str = "user";
/// Scratch space, which every start empties: `/tmp`.
pub const TMP: &str = "tmp";

/// Whether the contents of a file are a program: an ELF executable, or a
/// script that names its interpreter.
pub fn is_program(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x7fELF") || bytes.starts_with(b"#!")
}

/// Whether `a` and `b` are the same bytes, compared in a time that does not
/// depend on where they differ: no answer about a secret tells how near a
/// guess came.
pub(crate) fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_are_the_same_or_not() {
        assert!(same(&[1, 2, 3], &[1, 2, 3]) && same(&[], &[]));
        assert!(!same(&[1, 2, 3], &[1, 2, 4]) && !same(&[1, 2, 3], &[1, 2]) && !same(&[0], &[]));
    }
}
