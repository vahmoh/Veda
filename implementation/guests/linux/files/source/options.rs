// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What a mount is told: which part of the VFS it shows, to whom, and how
//! much the kernel may remember of it.

use core::fmt;
use core::time::Duration;

use proto::fs::MAX_PATH;

/// How long the kernel goes by what it was told of a mount whose files do
/// not change ([`Options::store`]).
const STORE_TIMEOUT: Duration = Duration::from_secs(3600);
/// And of one that Veda's programs change too ([`Options::home`]).
const HOME_TIMEOUT: Duration = Duration::from_secs(1);
/// The most memory of whole files a mount keeps mapped at once, unless it
/// is told otherwise.
const MAP_BUDGET: u64 = 256 << 20;
/// How long a whole file stays mapped once nothing reads it.
const MAP_IDLE: Duration = Duration::from_secs(2);

/// The permission bits the mount shows, the VFS keeping none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Modes {
    /// Of a file that is no program.
    pub file: u16,
    /// Of a program: a file the VFS says is one, by its contents (an ELF
    /// file, shared libraries among them, or a script that starts with
    /// `#!`).
    pub program: u16,
    /// Of a directory.
    pub directory: u16,
}

impl Default for Modes {
    /// 0644, 0755 for programs and for directories.
    fn default() -> Modes {
        Modes { file: 0o644, program: 0o755, directory: 0o755 }
    }
}

/// What becomes of a `chmod` or a `chown` that asks for what the mount
/// does not show already (one that asks for what it shows succeeds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeChanges {
    /// It fails with `EPERM`, as on FAT.
    Refuse,
    /// It succeeds and changes nothing, as on FAT mounted `quiet`: for
    /// programs that copy a file's mode along with it and give up when
    /// they cannot (Python's `shutil.copy`, `tar`, `rsync`).
    Ignore,
}

/// What a mount is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// The VFS path that is the mount's root (`/home/ada`).
    pub root: String,
    /// Nothing is changed through the mount, which is mounted `ro`.
    pub read_only: bool,
    /// Nothing changes the files while the mount lasts: a store, not a
    /// home. Such a mount is read-only. Files are read whole, the kernel
    /// keeps what it read, listings included, and remembers names that are
    /// not there. See the crate's documentation.
    pub stable: bool,
    /// The owner every file is shown with.
    pub uid: u32,
    /// The group every file is shown with.
    pub gid: u32,
    /// The permission bits files are shown with. What cannot be changed
    /// (a read-only mount, or what the VFS says the connection may only
    /// read) is shown without its write bits.
    pub modes: Modes,
    /// What becomes of a `chmod` or a `chown`.
    pub mode_changes: ModeChanges,
    /// How long the kernel goes by a name it looked up without asking
    /// again.
    pub entry_timeout: Duration,
    /// How long it goes by a file's attributes.
    pub attr_timeout: Duration,
    /// How long it remembers that a name is not there (zero: not at all).
    pub negative_timeout: Duration,
    /// The most memory of whole files a stable mount keeps mapped at once,
    /// in bytes; a file larger than that is read a piece at a time. Zero:
    /// every file is.
    pub map_budget: u64,
    /// How long a whole file stays mapped once nothing reads it.
    pub map_idle: Duration,
}

impl Options {
    /// A read-only store at `root` that nothing changes while it is
    /// mounted (drivers' firmware and libraries): root's, long timeouts,
    /// files read whole.
    pub fn store(root: impl Into<String>) -> Options {
        Options {
            root: root.into(),
            read_only: true,
            stable: true,
            uid: 0,
            gid: 0,
            modes: Modes::default(),
            mode_changes: ModeChanges::Refuse,
            entry_timeout: STORE_TIMEOUT,
            attr_timeout: STORE_TIMEOUT,
            negative_timeout: STORE_TIMEOUT,
            map_budget: MAP_BUDGET,
            map_idle: MAP_IDLE,
        }
    }

    /// A home directory at `root`, to read and to change, which Veda's
    /// programs change too: shown as user `uid` and group `gid`'s, with
    /// short timeouts, and changes of mode ignored.
    pub fn home(root: impl Into<String>, uid: u32, gid: u32) -> Options {
        Options {
            root: root.into(),
            read_only: false,
            stable: false,
            uid,
            gid,
            modes: Modes::default(),
            mode_changes: ModeChanges::Ignore,
            entry_timeout: HOME_TIMEOUT,
            attr_timeout: HOME_TIMEOUT,
            negative_timeout: Duration::ZERO,
            map_budget: 0,
            map_idle: MAP_IDLE,
        }
    }

    /// Whether the options hold together; what is wrong with them if not.
    pub fn check(&self) -> Result<(), Unusable> {
        if !self.root.starts_with('/') {
            return Err(Unusable::RootNotAbsolute);
        }
        if self.root.len() > MAX_PATH || self.root.contains('\0') {
            return Err(Unusable::RootNoPath);
        }
        if self.stable && !self.read_only {
            return Err(Unusable::StableButWritable);
        }
        Ok(())
    }

    /// The root without the `/` that ends it (empty for the VFS's own
    /// root): what a node's path below the root is put after.
    pub(crate) fn root_prefix(&self) -> &str {
        self.root.trim_end_matches('/')
    }
}

/// What is wrong with a mount's options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unusable {
    /// The root is not an absolute path.
    RootNotAbsolute,
    /// The root is longer than a path of the VFS, or holds a NUL.
    RootNoPath,
    /// A mount that says its files do not change, yet may change them.
    StableButWritable,
}

impl fmt::Display for Unusable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Unusable::RootNotAbsolute => "the root is not an absolute path",
            Unusable::RootNoPath => "the root is no path of the VFS's",
            Unusable::StableButWritable => "a mount whose files do not change has to be read-only",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_kinds_of_mount_hold_together() {
        let store = Options::store("/system/drivers/nvidia");
        assert_eq!(store.check(), Ok(()));
        assert!(store.read_only && store.stable);
        assert!(store.attr_timeout > Duration::from_secs(60) && !store.negative_timeout.is_zero());
        let home = Options::home("/home/ada", 1000, 1000);
        assert_eq!(home.check(), Ok(()));
        assert!(!home.read_only && !home.stable && home.negative_timeout.is_zero());
        assert_eq!((home.uid, home.gid, home.mode_changes), (1000, 1000, ModeChanges::Ignore));
        // A home may be shown read-only; a store may not be changed.
        assert_eq!(Options { read_only: true, ..home.clone() }.check(), Ok(()));
        assert_eq!(Options { read_only: false, ..store }.check(), Err(Unusable::StableButWritable));
    }

    #[test]
    fn a_root_is_an_absolute_path() {
        assert_eq!(Options::store("system").check(), Err(Unusable::RootNotAbsolute));
        assert_eq!(Options::store("").check(), Err(Unusable::RootNotAbsolute));
        assert_eq!(Options::store("/a\0b").check(), Err(Unusable::RootNoPath));
        assert_eq!(Options::store(format!("/{}", "x".repeat(MAX_PATH))).check(), Err(Unusable::RootNoPath));
        assert_eq!(Options::store("/").root_prefix(), "");
        assert_eq!(Options::store("/home/ada/").root_prefix(), "/home/ada");
        assert_eq!(Options::store("/home/ada").root_prefix(), "/home/ada");
    }
}
