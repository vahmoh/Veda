// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `guest_files::options`.

use super::*;

#[test]
fn the_two_kinds_of_mount_hold_together() {
    let store = Options::store("/system/drivers/nvidia");
    assert_eq!(store.check(), Ok(()));
    assert!(store.read_only && store.stable);
    assert!(store.attr_timeout > Duration::from_secs(60) && !store.negative_timeout.is_zero());
    let home = Options::home("/home/ada", 1000, 1000);
    assert_eq!(home.check(), Ok(()));
    assert!(!home.read_only && !home.stable && home.negative_timeout.is_zero());
    assert_eq!((home.uid, home.gid), (1000, 1000));
    // A home may be shown read-only; a store may not be changed.
    assert_eq!(Options { read_only: true, ..home.clone() }.check(), Ok(()));
    assert_eq!(Options { read_only: false, ..store }.check(), Err(Unusable::StableButWritable));
}

#[test]
fn a_root_is_an_absolute_path() {
    assert_eq!(Options::store("system").check(), Err(Unusable::RootNotAbsolute));
    assert_eq!(Options::store("").check(), Err(Unusable::RootNotAbsolute));
    assert_eq!(Options::store("/a\0b").check(), Err(Unusable::RootNoPath));
    assert_eq!(Options::store(format!("/{}", "x".repeat(MAX_PATH))).check(), Err(Unusable::RootNoPath));
    assert_eq!(Options::store("/").root_prefix(), "");
    assert_eq!(Options::store("/home/ada/").root_prefix(), "/home/ada");
    assert_eq!(Options::store("/home/ada").root_prefix(), "/home/ada");
}
