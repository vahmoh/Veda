// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The agent's private directory, `/home/.private/agent`, on the home disk.
//! Only the agent service can open it (the file system checks who is
//! asking), so the user's keys for the language model services and what
//! the agent remembers about them stay out of reach of other programs.
//!
//! The keys that came with the system are in the system image's private
//! directory of the agent's (`agent::keys`), which it reads and nobody
//! writes.
//!
//! The store has a connection to the file system of its own, the only one
//! that needs the agent's access to private directories: the actions the
//! agent runs for the user act through another (see `worker::user_files`),
//! which can give that access up.
//!
//! A file is replaced in one step: written under a temporary name, which
//! then takes the file's place (the file system's `replace`), so a crash
//! leaves the old file or the new one, never neither.

use files::fs::{Error, Fs, FsError};

/// The agent's private directory.
pub const DIR: &str = "/home/.private/agent";

/// The stored files: the settings, the keys (`agent::keys::file`), memory,
/// the permissions and the timers.
pub const CONFIG: &str = "config.json";
/// Where an earlier version kept the key of the speech service it used:
/// removed as the agent starts (`Shared::load`).
pub const RETIRED_KEY: &str = "deepgram-key";
/// What the agent remembers about the user.
pub const MEMORY: &str = "memory.json";
/// The memory file as it was when it could not be read, kept aside.
pub const MEMORY_BROKEN: &str = "memory-broken.json";
/// The actions the user always allows.
pub const PERMISSIONS: &str = "permissions.json";
/// Timers and reminders.
pub const TIMERS: &str = "timers.json";

/// The private directory, through a connection of its own.
pub struct Store {
    fs: Fs,
}

impl Store {
    /// Opens (and creates) the private directory.
    pub fn open() -> Store {
        let fs = Fs::connect();
        if let Err(e) = fs.mkdir_all(DIR) {
            println!("cannot create {}: {}", DIR, e);
        }
        Store { fs }
    }

    fn path(name: &str) -> String {
        format!("{DIR}/{name}")
    }

    /// Where a new version of `name` is written before it takes its place.
    fn temporary(name: &str) -> String {
        format!("{DIR}/{name}.new")
    }

    /// A stored text file, if it exists. A file that is missing while a new
    /// version of it is there was being replaced when the agent stopped (by
    /// an older agent, which removed the file before renaming its new
    /// version): the new version, complete, takes its place.
    pub fn read(&self, name: &str) -> Option<String> {
        let bytes = match self.fs.read(&Self::path(name)) {
            Ok(bytes) => bytes,
            Err(Error::Fs(FsError::NotFound)) => {
                let bytes = self.fs.read(&Self::temporary(name)).ok()?;
                println!("recovered {} from an interrupted save", name);
                self.replace(name);
                bytes
            }
            Err(_) => return None,
        };
        String::from_utf8(bytes).ok()
    }

    /// A text file that came with the system, in the folder at `folder` of
    /// its image, if it has one there.
    pub fn came(&self, folder: &str, name: &str) -> Option<String> {
        String::from_utf8(self.fs.read(&format!("{folder}/{name}")).ok()?).ok()
    }

    /// Whether a stored file is there.
    pub fn exists(&self, name: &str) -> bool {
        self.fs.exists(&Self::path(name))
    }

    /// Keeps a stored file that cannot be read aside, as `aside` (in place
    /// of one kept before), so that what was in it is not lost when the
    /// file is written anew.
    pub fn keep_aside(&self, name: &str, aside: &str) -> bool {
        let result = match self.fs.client() {
            Some(c) => match c.replace(Self::path(name), Self::path(aside)) {
                Ok(Ok(())) => return true,
                Ok(Err(e)) => Error::Fs(e),
                Err(_) => Error::Ipc,
            },
            None => Error::Unavailable,
        };
        println!("cannot keep {} aside: {}", name, result);
        false
    }

    /// Replaces a stored file in one step (see the module documentation).
    pub fn write(&self, name: &str, text: &str) -> bool {
        if let Err(e) = self.fs.write(&Self::temporary(name), text.as_bytes()) {
            println!("cannot save {}: {}", name, e);
            return false;
        }
        self.replace(name)
    }

    /// Moves the new version of `name` into its place.
    fn replace(&self, name: &str) -> bool {
        let result = match self.fs.client() {
            Some(c) => match c.replace(Self::temporary(name), Self::path(name)) {
                Ok(Ok(())) => return true,
                Ok(Err(e)) => Error::Fs(e),
                Err(_) => Error::Ipc,
            },
            None => Error::Unavailable,
        };
        println!("cannot save {}: {}", name, result);
        false
    }

    /// Removes a stored file, and any new version of it a failed save left
    /// (which [`Store::read`] would otherwise take for the file).
    pub fn remove(&self, name: &str) {
        let _ = self.fs.remove(&Self::temporary(name));
        let _ = self.fs.remove(&Self::path(name));
    }
}
