// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `filesystem::paths`.

use super::*;
use std::format;

#[test]
fn paths_are_normalised_and_bounded() {
    let names = |path| components(path).unwrap();
    assert_eq!(names("/a//b/./c/../d/"), ["a", "b", "d"]);
    assert_eq!(names("/../.."), Vec::<&str>::new());
    assert_eq!(components(&format!("/{}", "n".repeat(MAX_NAME))).map(|v| v.len()), Ok(1));
    assert_eq!(components(&format!("/{}", "n".repeat(MAX_NAME + 1))), Err(FsError::Invalid));
    assert_eq!(components("/a\0b"), Err(FsError::Invalid));
    // The longest path, and one byte more.
    let longest = "/a".repeat(MAX_PATH / 2);
    assert_eq!(components(&longest).map(|v| v.len()), Ok(MAX_PATH / 2));
    assert_eq!(components(&format!("{longest}/b")), Err(FsError::Invalid));
    // What `..` takes away does not count.
    assert!(components(&format!("{longest}/b/..")).is_ok());
}
