// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `apps_common::store`.

use std::path::PathBuf;

use super::*;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(std::format!("apps-common-store-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

#[test]
fn settings_are_kept_in_the_accounts_home() {
    // Given no home, a program has the first account's.
    assert_eq!(config("paint/settings"), PathBuf::from("/home/user/.config/paint/settings"));
}

#[test]
fn a_file_is_replaced_whole_and_read_within_its_limit() {
    let dir = scratch("replace");
    let path = dir.join("config").join("state");
    write(&path, b"first").unwrap();
    write(&path, b"second").unwrap();
    assert_eq!(read(&path, 6).unwrap(), b"second");
    // Nothing is left beside it.
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    assert!(read(&path, 5).is_err(), "longer than its limit");
    assert!(read(&dir.join("none"), 5).is_err());
    fs::remove_dir_all(&dir).unwrap();
}
