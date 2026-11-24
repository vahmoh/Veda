// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The settings and paired devices on the home disk, in the Bluetooth
//! service's private directory (`/home/.private/bluetooth`), which the file
//! system opens to no other program.
//!
//! The file holds the paired devices' link keys, which reconnecting needs:
//! the `bluetooth` API never returns them and no application reads the
//! file, but they are not encrypted on the disk. The text is zeroed in
//! memory once written. A new file is written beside the old and takes its
//! place, so a save cut short leaves the previous one whole.

use bluetooth::store::{self, Settings};
use files::fs::{Error, Fs};
use zeroize::Zeroize;

const DIR: &str = "/home/.private/bluetooth";
const PATH: &str = "/home/.private/bluetooth/devices";
const TEMP: &str = "/home/.private/bluetooth/devices.new";

/// Reads the settings (the defaults if the file is missing or unreadable).
pub fn load(fs: &Fs) -> Settings {
    match fs.read_limited(PATH, store::MAX_FILE) {
        Ok(mut data) => {
            let s = store::parse(&data);
            data.zeroize();
            s
        }
        Err(_) => Settings::default(),
    }
}

/// Writes the settings.
pub fn save(fs: &Fs, settings: &Settings) -> bool {
    let mut text = store::serialize(settings);
    let ok = write(fs, text.as_bytes()).is_ok();
    text.zeroize();
    ok
}

fn write(fs: &Fs, data: &[u8]) -> Result<(), Error> {
    fs.mkdir_all(DIR)?;
    fs.write(TEMP, data)?;
    if fs.rename(TEMP, PATH).is_ok() {
        return Ok(());
    }
    // Renaming over an existing file is not supported everywhere: replace
    // it instead.
    let _ = fs.remove(PATH);
    fs.rename(TEMP, PATH)
}
