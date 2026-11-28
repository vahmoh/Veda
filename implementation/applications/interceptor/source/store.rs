// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What is kept between sessions: the career's best results and the
//! settings, in `~/.config/interceptor/save` (the text of
//! [`Save::to_text`]), read at start and written whenever they change.

use interceptor::career::Save;
use proto::fs::vfs;
use runtime::object::Vmo;

/// Its directory, in the home of the account the game runs as (`HOME`).
fn dir() -> String {
    let home = std::env::var("HOME").ok().filter(|h| h.starts_with('/')).unwrap_or_else(|| "/home/user".into());
    format!("{home}/.config/interceptor")
}

/// The save, in it.
fn path() -> String {
    format!("{}/save", dir())
}
/// The largest save read (bytes): what the game writes is well under a
/// kilobyte; anything much larger is not its file.
const MOST: u64 = 8 * 1024;

/// The save file's keeper.
pub struct Store {
    vfs: Option<vfs::Client>,
    /// Its directory has been made (it is made before the first save).
    made: bool,
}

impl Store {
    pub fn new() -> Store {
        Store { vfs: proto::connect(vfs::NAME).ok().map(vfs::Client::new), made: false }
    }

    /// The save, or a new one where there is none (or it cannot be read,
    /// or is too large to be one).
    pub fn load(&self) -> Save {
        let Some(vfs) = &self.vfs else { return Save::default() };
        let Some(stat) = vfs.stat(path()).ok().and_then(|r| r.ok()) else { return Save::default() };
        if stat.size > MOST {
            // Not read (and replaced at the next save).
            println!("{} is too large to be a save: ignored", path());
            return Save::default();
        }
        let Some((vmo, len)) = vfs.read_file(path()).ok().and_then(|r| r.ok()) else {
            return Save::default();
        };
        // No more than was looked at, should it have grown since.
        let mut buf: Vec<u8> = vec![0; len.min(MOST) as usize];
        if vmo.read(0, &mut buf).is_err() {
            return Save::default();
        }
        Save::parse(&String::from_utf8_lossy(&buf))
    }

    /// Writes `save`; false if it could not be.
    pub fn store(&mut self, save: &Save) -> bool {
        let Some(vfs) = &self.vfs else { return false };
        let text = save.to_text();
        let data = text.as_bytes();
        // The directories, the first time (each may exist already).
        if !self.made {
            let mut made = String::new();
            for part in dir().split('/').filter(|p| !p.is_empty()) {
                made.push('/');
                made.push_str(part);
                let _ = vfs.mkdir(made.clone());
            }
            self.made = true;
        }
        let Ok(vmo) = Vmo::create(data.len().max(1)) else { return false };
        if vmo.write(0, data).is_err() {
            return false;
        }
        let stored = matches!(vfs.write_file(path(), vmo, data.len() as u64), Ok(Ok(())));
        // Its directory made again next time, should it have gone.
        self.made &= stored;
        stored
    }
}
