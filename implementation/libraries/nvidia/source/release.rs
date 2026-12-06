// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The one release of NVIDIA's driver Veda fetches.
//!
//! NVIDIA's driver is in two parts that must be of one release: kernel
//! modules, whose source NVIDIA publishes and which Veda builds into its
//! image (`implementation/ports/nvidia-modules`), and the rest (the
//! firmware for the chip's own processor, and the libraries a program uses
//! the card through, CUDA's among them), which is NVIDIA's own, is not
//! free software, and is no part of Veda's image. That part a person
//! fetches from NVIDIA, on their own computer, after agreeing to NVIDIA's
//! licence; [`RELEASE`] says from where, and what must arrive.
//!
//! The file is the installer NVIDIA publishes for Linux without its 32-bit
//! libraries, which nothing on Veda could run. Its size and SHA-256 are
//! those NVIDIA publishes beside it; a file that differs in either is not
//! used. Moving Veda to a later release is changing [`RELEASE`] and the
//! port together: a unit test here fails while they differ.

/// A release of NVIDIA's driver for Linux.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Release {
    /// The release's version, as NVIDIA writes it.
    pub version: &'static str,
    /// Where NVIDIA publishes the installer.
    pub url: &'static str,
    /// The installer's size, in bytes.
    pub size: u64,
    /// The installer's SHA-256.
    pub sha256: [u8; 32],
    /// Where NVIDIA publishes the licence the release is under, as text.
    pub licence: &'static str,
}

/// The release Veda fetches.
pub const RELEASE: Release = Release {
    version: "620.73.04",
    url: "https://download.nvidia.com/XFree86/Linux-x86_64/620.73.04/NVIDIA-Linux-x86_64-620.73.04-no-compat32.run",
    size: 412_406_429,
    sha256: digest("91f162952fa1d7a4fbdcc7a1a3a0266dfa079007be43d7235e5a6896bf29172a"),
    licence: "https://download.nvidia.com/XFree86/Linux-x86_64/620.73.04/license.txt",
};

/// A SHA-256 from its 64 hexadecimal digits; anything else does not
/// compile, being evaluated where a constant is made.
const fn digest(hex: &str) -> [u8; 32] {
    const fn nibble(digit: u8) -> u8 {
        match digit {
            b'0'..=b'9' => digit - b'0',
            b'a'..=b'f' => digit - b'a' + 10,
            _ => panic!("a SHA-256 is written in lower-case hexadecimal digits"),
        }
    }
    let hex = hex.as_bytes();
    assert!(hex.len() == 64, "a SHA-256 is 64 hexadecimal digits");
    let mut bytes = [0; 32];
    let mut i = 0;
    while i < 32 {
        bytes[i] = (nibble(hex[2 * i]) << 4) | nibble(hex[2 * i + 1]);
        i += 1;
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_digest_is_read_from_its_digits() {
        let read = digest("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
        assert!(read.iter().enumerate().all(|(i, &byte)| usize::from(byte) == i));
    }

    #[test]
    fn the_release_is_fetched_from_nvidia_over_tls() {
        for url in [RELEASE.url, RELEASE.licence] {
            assert!(url.starts_with("https://download.nvidia.com/"));
            assert!(url.contains(RELEASE.version));
        }
        assert!(RELEASE.url.ends_with(".run"));
    }

    /// The kernel modules Veda builds are of the release it fetches the
    /// rest of: the driver's two parts work only together.
    #[test]
    fn the_port_of_the_kernel_modules_is_of_this_release() {
        let port = include_str!("../../../ports/nvidia-modules/port.toml");
        let value = |key: &str| {
            port.lines()
                .find_map(|line| line.strip_prefix(key)?.trim_start().strip_prefix('=')?.trim().strip_prefix('"'))
                .and_then(|rest| rest.strip_suffix('"'))
        };
        assert_eq!(value("version"), Some(RELEASE.version));
        assert!(value("url").is_some_and(|url| url.contains(RELEASE.version)));
    }
}
