// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `apps_common::process`.

use super::*;

fn p(koid: u64, parent: u64) -> ProcessInfo {
    ProcessInfo { koid, parent_koid: parent, ..Default::default() }
}

#[test]
fn applications_and_what_they_started() {
    // init (1) started filesystem (2), device-manager (3), the Terminal
    // (10) as an application; device-manager started a driver (4); the
    // Terminal a program (11), which started another (12). Nothing is
    // known of 20's parent.
    let procs = [p(1, 0), p(2, 1), p(3, 1), p(4, 3), p(10, 1), p(11, 10), p(12, 11), p(20, 99)];
    let c = Classifier::new(&procs, [10]);
    for system in [1, 2, 3, 4, 20, 404] {
        assert!(c.is_system(system), "{system}");
    }
    for app in [10, 11, 12] {
        assert!(!c.is_system(app), "{app}");
    }
    // Without the launcher, nothing is known to be an application.
    let c = Classifier::from_tasks(&procs, None);
    assert!(c.is_system(10) && c.is_system(11));
    // A loop in the ancestry (which the kernel never gives) ends.
    assert!(Classifier::new(&[p(5, 6), p(6, 5)], []).is_system(5));
}
