// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the screensaver service keeps, in its private directory
//! (`/home/.private/screensaver`), which no other program sees: `choice`,
//! the user's choice of screensaver, of the time it starts after and of
//! the clock over it (`screensaver::choice`).
//!
//! The record is written whole under another name first, then put in place
//! (`vfs::replace`), so that it is never seen half written, and read back
//! once written: a choice is kept only if it reads as it was made.

use proto::screensaver::SaverChoice;
use proto::vfs;
use runtime::object::Vmo;
use runtime::println;
use screensaver::choice;

/// The service's private directory, and the record in it.
const DIR: &str = "/home/.private/screensaver";
const CHOICE: &str = "/home/.private/screensaver/choice";
/// How long the store waits for the file system, once that has started,
/// before it gives up.
const VFS_TIMEOUT_NS: u64 = 10_000_000_000;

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
        match &vfs {
            Some(v) => {
                let _ = v.mkdir(DIR.into());
                v.set_timeout(VFS_TIMEOUT_NS);
            }
            None => println!("no file system: the screensaver keeps no choice"),
        }
        Store { vfs }
    }

    /// The choice the user made, or what is shown until they make one. A
    /// record that cannot be read counts as none made, part by part.
    pub fn choice(&self) -> SaverChoice {
        let Some(vfs) = &self.vfs else { return choice::default() };
        if !matches!(vfs.stat(CHOICE.into()), Ok(Ok(_))) {
            return choice::default();
        }
        let text = shell_common::read_file(vfs, CHOICE, choice::MAX_RECORD as u64)
            .and_then(|b| String::from_utf8(b).ok())
            .unwrap_or_default();
        choice::parse(&text)
    }

    /// Keeps `c` as the user's choice.
    pub fn set_choice(&self, c: &SaverChoice) -> Result<(), WriteError> {
        let vfs = self.vfs.as_ref().ok_or(WriteError)?;
        let data = choice::record(c);
        let new = format!("{CHOICE}.new");
        let vmo = Vmo::create(data.len().max(1)).map_err(|_| WriteError)?;
        vmo.write(0, data.as_bytes()).map_err(|_| WriteError)?;
        let _ = vfs.mkdir(DIR.into());
        if !matches!(vfs.write_file(new.clone(), vmo, data.len() as u64), Ok(Ok(()))) {
            return Err(WriteError);
        }
        if !matches!(vfs.replace(new, CHOICE.into()), Ok(Ok(()))) {
            return Err(WriteError);
        }
        // Read back: what is kept must be what was chosen.
        if self.choice() == *c { Ok(()) } else { Err(WriteError) }
    }
}
