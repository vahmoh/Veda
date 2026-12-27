// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `linux_compatibility::namespace`.

use super::*;

#[test]
fn a_root_holds_the_programs_tree_but_vedas_own_places() {
    let root = "/home/linux";
    assert_eq!(map_to_vfs(root, "/"), "/home/linux");
    assert_eq!(map_to_vfs(root, "/lib64/ld-linux-x86-64.so.2"), "/home/linux/lib64/ld-linux-x86-64.so.2");
    assert_eq!(map_to_vfs(root, "/etc/passwd"), "/home/linux/etc/passwd");
    assert_eq!(map_to_vfs(root, "/home/user/a.txt"), "/home/user/a.txt");
    assert_eq!(map_to_vfs(root, "/tmp"), "/tmp");
    assert_eq!(map_to_vfs(root, "/dev/null"), "/dev/null");
    assert_eq!(map_to_vfs(root, "/system/bin/gcc"), "/system/bin/gcc");
    // A name that only starts like one of Veda's places is the root's.
    assert_eq!(map_to_vfs(root, "/homes"), "/home/linux/homes");
    assert_eq!(map_to_program(root, "/home/linux"), "/");
    assert_eq!(map_to_program(root, "/home/linux/usr/bin"), "/usr/bin");
    assert_eq!(map_to_program(root, "/home/user"), "/home/user");
    assert_eq!(map_to_program(root, "/home/linuxx"), "/home/linuxx");
}

#[test]
fn without_a_root_the_tree_is_vedas() {
    assert_eq!(map_to_vfs("", "/etc/passwd"), "/system/etc/passwd");
    assert_eq!(map_to_vfs("", "/etc"), "/system/etc");
    assert_eq!(map_to_vfs("", "/etcetera"), "/etcetera");
    assert_eq!(map_to_vfs("", "/home/user"), "/home/user");
    assert_eq!(map_to_vfs("", "/usr/lib"), "/usr/lib");
    assert_eq!(map_to_program("", "/system/etc/passwd"), "/system/etc/passwd");
}
