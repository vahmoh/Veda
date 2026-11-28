// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the accounts service keeps, in its private directory
//! (`/home/.private/accounts`), which no other program sees:
//!
//! * `accounts`: the database (`accounts::database`), every account with
//!   its password's record;
//! * `throttle`: every account's wrong passwords, and when the wait they
//!   make ends (`accounts::throttle`).
//!
//! A file is written whole under another name first, then put in place
//! (`vfs::replace`), so that a record is never seen half written; the
//! database is read back once written, and taken only if it reads as it was
//! written.
//!
//! And the accounts' homes: made with the folders every home has
//! (`files::path::FOLDERS`), removed whole, or moved into an
//! administrator's home with what they hold; and the places every
//! account's programs share ([`SHARED`]), emptied between sessions.

use accounts::database::{Database, DatabaseError};
use accounts::throttle::Throttles;
use files::fs::{Error, Fs, FsError};
use files::path;
use runtime::println;

/// The service's private directory.
pub const DIR: &str = "/home/.private/accounts";
const DATABASE: &str = "/home/.private/accounts/accounts";
const THROTTLE: &str = "/home/.private/accounts/throttle";
/// The longest record of wrong passwords read (bytes): a line for every
/// account there may be.
const MAX_THROTTLE: usize = 16 * 1024;
/// The places every account's programs reach, which keep nothing from one
/// session to the next: the temporary files, and the shared memory objects.
/// None of the system's own keeps anything there.
pub const SHARED: [&str; 2] = ["/tmp", "/dev/shm"];

/// The database as it was found.
pub enum Found {
    /// None is kept yet: the service starts for the first time.
    None,
    Read(Database),
    /// It is there, but is not a database that is taken.
    Damaged(DatabaseError),
    /// The file system did not say what is there.
    Unreadable(Error),
}

/// Why something could not be kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteError;

/// The private directory, and the homes.
pub struct Store {
    fs: Fs,
}

impl Store {
    /// Connects to the file system (waiting for it, as it starts first).
    pub fn open() -> Store {
        let fs = Fs::connect();
        if let Err(e) = fs.mkdir_all(DIR) {
            println!("cannot make {DIR}: {e}");
        }
        Store { fs }
    }

    /// The database kept.
    pub fn database(&self) -> Found {
        match self.fs.read_limited(DATABASE, accounts::database::MAX_RECORD) {
            Ok(bytes) => match Database::parse(&bytes) {
                Ok(db) => Found::Read(db),
                Err(e) => Found::Damaged(e),
            },
            Err(Error::Fs(FsError::NotFound)) => Found::None,
            Err(Error::TooLarge) => Found::Damaged(DatabaseError::TooLarge),
            Err(e) => Found::Unreadable(e),
        }
    }

    /// Keeps `db`, and reads it back: what is kept must be what was made.
    pub fn set_database(&self, db: &Database) -> Result<(), WriteError> {
        write(&self.fs, DATABASE, db.record().as_bytes())?;
        match self.database() {
            Found::Read(back) if back == *db => Ok(()),
            _ => Err(WriteError),
        }
    }

    /// Every account's wrong passwords, at `now` (Unix time, s).
    pub fn throttles(&self, now: u64) -> Throttles {
        match self.fs.read_limited(THROTTLE, MAX_THROTTLE) {
            Ok(bytes) => Throttles::parse(core::str::from_utf8(&bytes).unwrap_or("damaged"), now),
            Err(Error::Fs(FsError::NotFound)) => Throttles::new(),
            // Damaged, or not to be read: as damaged, so that the next wrong
            // password waits.
            Err(_) => Throttles::parse("damaged", now),
        }
    }

    /// Keeps every account's wrong passwords.
    pub fn set_throttles(&self, t: &Throttles) -> Result<(), WriteError> {
        write(&self.fs, THROTTLE, t.record().as_bytes())
    }

    /// Makes `home` with the folders every home has, those of them that are
    /// not there.
    pub fn make_home(&self, home: &str) -> Result<(), WriteError> {
        let mut result = self.fs.mkdir_all(home).map_err(|e| println!("cannot make {home}: {e}"));
        for folder in path::FOLDERS {
            let dir = path::join(home, folder);
            if let Err(e) = self.fs.mkdir_all(&dir) {
                println!("cannot make {dir}: {e}");
                result = Err(());
            }
        }
        result.map_err(|()| WriteError)
    }

    /// Whether `home` is there.
    pub fn has_home(&self, home: &str) -> bool {
        self.fs.is_dir(home)
    }

    /// Removes `home` with everything in it.
    pub fn remove_home(&self, home: &str) -> Result<(), WriteError> {
        match self.fs.remove_all(home) {
            Ok(()) | Err(Error::Fs(FsError::NotFound)) => Ok(()),
            Err(e) => {
                println!("cannot remove {home}: {e}");
                Err(WriteError)
            }
        }
    }

    /// Sets `home` aside, with what it holds, under a name no account's home
    /// has (`<name>.removed`, with a number if that is taken: login names
    /// have no dots), so that no later account of its name finds it: where
    /// it went. Only the system's services reach it there.
    pub fn set_aside(&self, home: &str) -> Result<String, WriteError> {
        let base = format!("{}.removed", path::file_name(home));
        let to = path::join(path::parent(home), &self.fs.unique_name(path::parent(home), &base));
        match self.fs.rename(home, &to) {
            Ok(()) => Ok(to),
            Err(e) => {
                println!("cannot set {home} aside as {to}: {e}");
                Err(WriteError)
            }
        }
    }

    /// Moves `home`, with what it holds, into `into` (an administrator's
    /// home), as a folder named `name` in its `REMOVED_ACCOUNTS` (with a
    /// number, if one of that name is there): where it went.
    pub fn move_home(&self, home: &str, into: &str, name: &str) -> Result<String, WriteError> {
        let removed = path::join(into, proto::accounts::REMOVED_ACCOUNTS);
        if let Err(e) = self.fs.mkdir_all(&removed) {
            println!("cannot make {removed}: {e}");
            return Err(WriteError);
        }
        let to = path::join(&removed, &self.fs.unique_name(&removed, name));
        match self.fs.rename(home, &to) {
            Ok(()) => Ok(to),
            Err(e) => {
                println!("cannot move {home} to {to}: {e}");
                Err(WriteError)
            }
        }
    }

    /// Empties the places every account's programs share ([`SHARED`]),
    /// keeping the places themselves, so that no account finds what
    /// another's programs left there: how many things were removed.
    pub fn clear_shared(&self) -> usize {
        let mut removed = 0;
        for place in SHARED {
            let entries = match self.fs.read_dir(place) {
                Ok(entries) => entries,
                Err(e) => {
                    println!("cannot empty {place}: {e}");
                    continue;
                }
            };
            for entry in entries {
                let path = path::join(place, &entry.name);
                match self.fs.remove_all(&path) {
                    Ok(()) => removed += 1,
                    // Gone meanwhile.
                    Err(Error::Fs(FsError::NotFound)) => {}
                    Err(e) => println!("cannot remove {path}: {e}"),
                }
            }
        }
        removed
    }
}

impl Store {
    /// Moves what Veda's one user had outside their home before accounts
    /// into the first account's, `home`: the Linux root `/home/linux`, which
    /// is `~/.linux` now (no account's programs reach anything of `/home`
    /// but their home). Left as it is if one is there already.
    pub fn move_legacy(&self, home: &str) {
        const LINUX: &str = "/home/linux";
        let to = path::join(home, ".linux");
        if !self.fs.is_dir(LINUX) || self.fs.exists(&to) {
            return;
        }
        match self.fs.rename(LINUX, &to) {
            Ok(()) => println!("moved {LINUX} to {to}, the first account's Linux root"),
            Err(e) => println!("cannot move {LINUX} to {to}: {e}"),
        }
    }
}

/// Writes `data` as `path`, whole: under another name first, then put in
/// its place.
fn write(fs: &Fs, path: &str, data: &[u8]) -> Result<(), WriteError> {
    let new = format!("{path}.new");
    if let Err(e) = fs.write(&new, data) {
        println!("cannot write {new}: {e}");
        return Err(WriteError);
    }
    fs.replace(&new, path).map_err(|e| println!("cannot put {new} in place: {e}")).map_err(|()| WriteError)
}
