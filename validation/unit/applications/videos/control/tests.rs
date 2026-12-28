// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videos::control`.

use super::*;

#[test]
fn volumes() {
    assert_eq!(volume(40, None, None), None);
    assert_eq!(volume(40, Some(75), None), Some(75));
    assert_eq!(volume(40, None, Some(-10)), Some(30));
    assert_eq!(volume(40, Some(50), Some(10)), Some(60));
    assert_eq!(volume(40, Some(250), None), Some(100));
    assert_eq!(volume(40, None, Some(i64::MIN)), Some(0));
    assert_eq!(volume(40, Some(i64::MAX), Some(i64::MAX)), Some(100));
}

#[test]
fn seek_targets() {
    assert_eq!(seek_target(5_000, 60_000, 30.0, false, 0), Ok(30_000));
    assert_eq!(seek_target(5_000, 60_000, 30.0, true, 0), Ok(35_000));
    assert_eq!(seek_target(5_000, 60_000, -10.0, true, 0), Ok(0), "no further back than the start");
    assert_eq!(seek_target(5_000, 60_000, -1.0, false, 0), Err(SeekError::BeforeStart));
    assert_eq!(seek_target(5_000, 60_000, 60.0, false, 0), Err(SeekError::PastEnd));
    assert_eq!(seek_target(5_000, 60_000, 59.9, false, 500), Ok(59_500), "kept off the very end");
    assert_eq!(seek_target(5_000, 60_000, f64::NAN, false, 0), Err(SeekError::NotANumber));
    assert_eq!(seek_target(5_000, 60_000, f64::INFINITY, true, 0), Err(SeekError::NotANumber));
    assert_eq!(seek_target(0, 0, 0.0, false, 0), Err(SeekError::PastEnd), "nothing to go to");
}
