// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the service is told at its start, on the kernel command line
//! (`init` hands it the options that begin with `compute.`): nothing, on a
//! computer in use. The options are for testing Veda, where NVIDIA's
//! server is not there to fetch from and a test cannot wait minutes:
//!
//! - `compute.installer=URL`, `compute.size=BYTES`, `compute.sha256=HEX`:
//!   another file than NVIDIA's installer, all three together. The file is
//!   still checked against that size and SHA-256, and must still say it is
//!   the release the kernel modules are of.
//! - `compute.idle=SECONDS`: how long the GPU VM runs with no program on
//!   it before the service stops it.
//! - `compute.without-card`: on a computer with no card NVIDIA's driver
//!   drives, the service goes on as if it had one, and the GPU VM's
//!   program is told to start no driver. Everything but the driver is as
//!   on a computer with a card: the fetching, the GPU VM, the programs and
//!   their files (with `gpu-virtual-machine`, which has the device manager
//!   keep a GPU VM without cards).
//!
//! The kernel command line is the computer's owner's, as the system image
//! is: who can change it can change the kernel modules too.

use nvidia::release::{RELEASE, Release};

/// How long the GPU VM runs with no program on it, unless told otherwise:
/// long enough that a person trying programs one after another does not
/// wait for it each time, short enough that its memory is not kept from
/// everything else for long.
pub const IDLE_SECONDS: u64 = 5 * 60;

/// The file the driver is fetched as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub url: String,
    pub size: u64,
    pub sha256: [u8; 32],
    /// The release it must say it is.
    pub version: &'static str,
}

impl Source {
    /// NVIDIA's installer of `release`.
    pub fn of(release: &Release) -> Source {
        Source { url: release.url.into(), size: release.size, sha256: release.sha256, version: release.version }
    }

    /// Whether it is NVIDIA's own file, not a test's.
    pub fn is_nvidias(&self) -> bool {
        *self == Source::of(&RELEASE)
    }
}

/// What the service was told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub source: Source,
    pub idle_seconds: u64,
    pub without_card: bool,
}

/// A SHA-256 from its 64 hexadecimal digits.
fn sha256(hex: &str) -> Option<[u8; 32]> {
    let mut bytes = [0; 32];
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    for (byte, digits) in bytes.iter_mut().zip(hex.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(core::str::from_utf8(digits).ok()?, 16).ok()?;
    }
    Some(bytes)
}

impl Options {
    /// Reads the options among `arguments`; `Err` says, in words, which
    /// one is not understood. Nothing is half taken: with an error the
    /// service runs as on a computer in use ([`Options::default`]).
    pub fn read<'a>(arguments: impl IntoIterator<Item = &'a str>) -> Result<Options, String> {
        let mut options = Options::default();
        let (mut url, mut size, mut digest) = (None, None, None);
        for argument in arguments {
            if argument == "compute.without-card" {
                options.without_card = true;
                continue;
            }
            let Some(option) = argument.strip_prefix("compute.") else { continue };
            let Some((name, value)) = option.split_once('=') else {
                return Err(format!("{argument} is not understood"));
            };
            let bad = || format!("compute.{name}={value} is not understood");
            match name {
                "installer" if value.starts_with("http://") || value.starts_with("https://") => url = Some(value),
                "size" => size = Some(value.parse::<u64>().map_err(|_| bad())?),
                "sha256" => digest = Some(sha256(value).ok_or_else(bad)?),
                "idle" => options.idle_seconds = value.parse().map_err(|_| bad())?,
                _ => return Err(bad()),
            }
        }
        match (url, size, digest) {
            (None, None, None) => {}
            (Some(url), Some(size), Some(sha256)) => {
                options.source = Source { url: url.into(), size, sha256, version: RELEASE.version };
            }
            _ => return Err("compute.installer, compute.size and compute.sha256 go together".into()),
        }
        Ok(options)
    }
}

impl Default for Options {
    fn default() -> Options {
        Options { source: Source::of(&RELEASE), idle_seconds: IDLE_SECONDS, without_card: false }
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/compute/options/tests.rs"]
mod tests;
