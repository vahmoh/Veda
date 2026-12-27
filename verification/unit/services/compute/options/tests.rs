// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `compute::options`.

use super::*;

#[test]
fn a_computer_in_use_fetches_nvidias_file() {
    let options = Options::read(["live", "agent.endpoint=x"]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(options, Options::default());
    assert!(options.source.is_nvidias());
    assert_eq!((options.source.url.as_str(), options.source.size), (RELEASE.url, RELEASE.size));
    assert_eq!(options.idle_seconds, IDLE_SECONDS);
    assert!(!options.without_card);
    let options = Options::read(["compute.without-card"]).unwrap_or_else(|e| panic!("{e}"));
    assert!(options.without_card && options.source.is_nvidias());
}

#[test]
fn a_test_names_another_file_whole() {
    let digest = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    let sha = format!("compute.sha256={digest}");
    let all = ["compute.installer=http://10.0.2.2:8080/driver.run", "compute.size=4096", &sha, "compute.idle=3"];
    let options = Options::read(all).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(options.source.url, "http://10.0.2.2:8080/driver.run");
    assert_eq!((options.source.size, options.source.sha256[1], options.source.sha256[31]), (4096, 0x11, 0xff));
    // It must still be the release the kernel modules are of.
    assert_eq!(options.source.version, RELEASE.version);
    assert!(!options.source.is_nvidias());
    assert_eq!(options.idle_seconds, 3);
    // Not a part of it, and nothing that is not understood.
    for bad in [
        &all[..1],
        &all[..2],
        &all[1..3],
        &["compute.installer=file:///x", "compute.size=1", &sha][..],
        &["compute.size=large"],
        &["compute.sha256=abc"],
        &["compute.sha256=zz112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"],
        &["compute.idle=soon"],
        &["compute.speed=fast"],
        &["compute.without-card=yes"],
        &["compute.idle"],
    ] {
        assert!(Options::read(bad.iter().copied()).is_err(), "{bad:?}");
    }
}
