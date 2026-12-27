// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `nvidia::release`.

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
    let port = include_str!("../../../../../implementation/ports/nvidia-modules/port.toml");
    let value = |key: &str| {
        port.lines()
            .find_map(|line| line.strip_prefix(key)?.trim_start().strip_prefix('=')?.trim().strip_prefix('"'))
            .and_then(|rest| rest.strip_suffix('"'))
    };
    assert_eq!(value("version"), Some(RELEASE.version));
    assert!(value("url").is_some_and(|url| url.contains(RELEASE.version)));
}
