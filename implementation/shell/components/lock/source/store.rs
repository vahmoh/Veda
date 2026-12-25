// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the lock service keeps, in its private directory
//! (`/home/.private/lock`), which no other program sees:
//!
//! * `idle`: how long the screen waits without input before it locks, when
//!   the user has chosen (`lock::idle`);
//! * before Veda had accounts, `password` and `throttle`: the password's
//!   record and the count of wrong ones, which the lock service hands over
//!   to the accounts service as it starts ([`Store::legacy`]), and then
//!   removes.
//!
//! A file is written whole under another name first, then put in place
//! (`vfs::replace`), so that a record is never seen half written, and read
//! back once written: taken only if it reads as it was written.

use lock::idle;
use proto::fs::FsError;
use proto::vfs;
use runtime::object::Vmo;
use runtime::println;
use zeroize::Zeroizing;

/// The lock service's private directory.
const DIR: &str = "/home/.private/lock";
const PASSWORD: &str = "/home/.private/lock/password";
const THROTTLE: &str = "/home/.private/lock/throttle";
const IDLE: &str = "/home/.private/lock/idle";
/// The longest records read (bytes): the password's is some 100 bytes
/// long, one longer is damaged.
const MAX_PASSWORD: u64 = 4096;
const MAX_THROTTLE: u64 = 64;
const MAX_IDLE: u64 = 16;
/// How long the store waits for the file system, once that has started,
/// before it gives up.
const VFS_TIMEOUT_NS: u64 = 10_000_000_000;

/// What the lock screen kept before Veda had accounts.
pub enum Legacy {
    /// Nothing: no password was set (or it was handed over).
    None,
    /// The password's record (as it was, damaged or not), and the count
    /// of wrong ones.
    Kept(Zeroizing<String>, String),
    /// The file system did not say: nothing is handed over, and the first
    /// account waits for it.
    Unreadable,
}

/// The private directory.
pub struct Store {
    vfs: Option<vfs::Client>,
}

/// Why something could not be kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteError;

impl Store {
    /// Connects to the file system (waiting for it, as it starts first).
    pub fn open() -> Store {
        let vfs = proto::connect(vfs::NAME).ok().map(vfs::Client::new);
        if let Some(v) = &vfs {
            let _ = v.mkdir(DIR.into());
            v.set_timeout(VFS_TIMEOUT_NS);
        } else {
            println!("no file system: the time the screen locks after cannot be kept");
        }
        Store { vfs }
    }

    /// What the lock screen kept before Veda had accounts.
    pub fn legacy(&self) -> Legacy {
        let Some(vfs) = &self.vfs else { return Legacy::Unreadable };
        match vfs.stat(PASSWORD.into()) {
            Ok(Err(FsError::NotFound)) => return Legacy::None,
            Ok(Ok(_)) => {}
            _ => return Legacy::Unreadable,
        }
        let Some(bytes) = shell_common::read_file(vfs, PASSWORD, MAX_PASSWORD) else { return Legacy::Unreadable };
        // A record that is not one (empty, not text) is handed over as
        // damaged, never as none: it signs no one in, as it unlocked no
        // screen.
        let record =
            String::from_utf8(bytes).ok().filter(|r| !r.trim().is_empty()).unwrap_or_else(|| String::from("damaged"));
        let throttle = shell_common::read_file(vfs, THROTTLE, MAX_THROTTLE)
            .and_then(|b| String::from_utf8(b).ok())
            .unwrap_or_default();
        Legacy::Kept(Zeroizing::new(record), throttle)
    }

    /// Removes what the lock screen kept before accounts, once the accounts
    /// service has it.
    pub fn forget_legacy(&self) {
        let Some(vfs) = &self.vfs else { return };
        for path in [PASSWORD, THROTTLE] {
            if !matches!(vfs.remove(path.into()), Ok(Ok(())) | Ok(Err(FsError::NotFound))) {
                println!("cannot remove {path}");
            }
        }
    }

    /// How long the user chose the screen waits without input before it
    /// locks (s), if they did. A record that cannot be read, or is not a
    /// time taken, counts as none chosen: the default holds.
    pub fn idle(&self) -> Option<u32> {
        let vfs = self.vfs.as_ref()?;
        if !matches!(vfs.stat(IDLE.into()), Ok(Ok(_))) {
            return None;
        }
        let text = shell_common::read_file(vfs, IDLE, MAX_IDLE).and_then(|b| String::from_utf8(b).ok());
        let chosen = text.as_deref().and_then(idle::parse);
        if chosen.is_none() {
            println!("the record of when the screen locks is damaged: it locks as it does by default");
        }
        chosen
    }

    /// Keeps `seconds` as the time the screen waits without input.
    pub fn set_idle(&self, seconds: u32) -> Result<(), WriteError> {
        let vfs = self.vfs.as_ref().ok_or(WriteError)?;
        write(vfs, IDLE, idle::record(seconds).as_bytes())?;
        // Read back: what is kept must be what was chosen.
        if self.idle() == Some(seconds) { Ok(()) } else { Err(WriteError) }
    }
}

/// Writes `data` as `path`, whole: under another name first, then put in
/// its place.
fn write(vfs: &vfs::Client, path: &str, data: &[u8]) -> Result<(), WriteError> {
    let new = format!("{path}.new");
    let vmo = Vmo::create(data.len().max(1)).map_err(|_| WriteError)?;
    vmo.write(0, data).map_err(|_| WriteError)?;
    let _ = vfs.mkdir(DIR.into());
    match vfs.write_file(new.clone(), vmo, data.len() as u64) {
        Ok(Ok(())) => {}
        _ => return Err(WriteError),
    }
    match vfs.replace(new, path.into()) {
        Ok(Ok(())) => Ok(()),
        _ => Err(WriteError),
    }
}
