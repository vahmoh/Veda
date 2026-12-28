// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `driver_virtual_machine::role`.

use super::*;

#[test]
fn the_two_machines_share_nothing_of_veda() {
    for name in Role::Gpu.connects().iter().chain(Role::Gpu.provides()) {
        assert!(!Role::Drivers.connects().contains(name) && !Role::Drivers.provides().contains(name));
    }
    // Neither reaches the files, which the GPU VM is handed narrowed.
    for role in [Role::Drivers, Role::Gpu] {
        assert!(!role.connects().contains(&proto::fs::vfs::NAME));
    }
}

#[test]
fn the_driver_vm_is_the_default() {
    assert_eq!(Role::named("gpu"), Some(Role::Gpu));
    assert_eq!(Role::named("drivers"), None);
    assert_eq!(Role::Drivers.option(), "");
    assert_ne!(Role::Drivers.initramfs(), Role::Gpu.initramfs());
}
