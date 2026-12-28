// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::process`.

use super::*;

#[test]
fn file_actions_are_laid_out_as_musl_has_them() {
    // musl's struct fdop: two pointers, five ints, then `char path[]`.
    assert_eq!(FDOP_PATH, 36);
    assert_eq!(size_of::<FdOp>(), 40);
}

#[test]
fn spawn_attributes_are_laid_out_as_musl_has_them() {
    use core::mem::offset_of;
    // Two ints, two 128-byte sigset_ts, two ints, a pointer and its
    // padding to 64 bytes.
    assert_eq!(offset_of!(SpawnAttr, default), 8);
    assert_eq!(offset_of!(SpawnAttr, mask), 136);
    assert_eq!(offset_of!(SpawnAttr, func), 272);
    assert_eq!(size_of::<SpawnAttr>(), 336);
}

#[test]
fn children_inherit_signals_as_the_attributes_say() {
    let pipe = 1 << (sig::PIPE - 1);
    let chld = 1 << (sig::CHLD - 1);
    let none = SpawnAttr { flags: 0, pgrp: 0, default: [0; 16], mask: [0; 16], prio: 0, pol: 0, func: 0, pad: [0; 56] };
    // Without attributes: what the caller ignores and blocks.
    assert_eq!(none.signals(pipe | chld, chld), (pipe | chld, chld));
    // Some back to their default, another mask.
    let mut attr = none;
    attr.flags = SETSIGDEF | SETSIGMASK;
    attr.default[0] = pipe;
    attr.mask[0] = pipe;
    assert_eq!(attr.signals(pipe | chld, chld), (chld, pipe));
    // Set, but not asked for: no effect.
    attr.flags = 0;
    assert_eq!(attr.signals(pipe, 0), (pipe, 0));
}

#[test]
fn a_childs_end_sends_sigchld_once_whoever_hears_of_it_first() {
    // SAFETY: no handle, so dropping the process closes nothing.
    let child = || Process(unsafe { Handle::from_raw(abi::INVALID_HANDLE) });
    let one = || (BTreeMap::from([(7, child())]), BTreeSet::new());
    // The children's watcher leaves the child; a wait takes it.
    let (watcher, wait) = (false, true);

    // The watcher hears first, then the wait for the child.
    let (mut children, mut told) = one();
    assert!(end_heard(&mut children, &mut told, 7, watcher));
    assert!(children.contains_key(&7));
    assert!(!end_heard(&mut children, &mut told, 7, wait));
    assert!(children.is_empty() && told.is_empty());

    // The wait hears first: it takes the child, and the watcher, which
    // finds none, has nothing to send.
    let (mut children, mut told) = one();
    assert!(end_heard(&mut children, &mut told, 7, wait));
    assert!(!end_heard(&mut children, &mut told, 7, watcher));
    assert!(children.is_empty() && told.is_empty());

    // A wait that leaves the child (`WNOWAIT`) first, then the watcher,
    // then the wait that takes it.
    let (mut children, mut told) = one();
    assert!(end_heard(&mut children, &mut told, 7, false));
    assert!(!end_heard(&mut children, &mut told, 7, watcher));
    assert!(!end_heard(&mut children, &mut told, 7, wait));
    assert!(children.is_empty() && told.is_empty());

    // A later child with the id of one waited for sends its own, each
    // child apart from the others, and no child none.
    let (mut children, mut told) = one();
    children.insert(8, child());
    assert!(end_heard(&mut children, &mut told, 7, wait));
    children.insert(7, child());
    assert!(end_heard(&mut children, &mut told, 7, watcher));
    assert!(end_heard(&mut children, &mut told, 8, watcher));
    assert!(!end_heard(&mut children, &mut told, 9, watcher));
}

#[test]
fn wait_statuses() {
    // WIFEXITED, WEXITSTATUS
    assert_eq!(wait_status(0), 0);
    assert_eq!(wait_status(3), 3 << 8);
    assert_eq!(wait_status(256 + 7), 7 << 8);
    // WIFSIGNALED, WTERMSIG
    assert_eq!(wait_status(abi::EXIT_CODE_SIGNALED - 6), 6);
    assert_eq!(wait_status(abi::EXIT_CODE_CRASHED), 11);
    assert_eq!(wait_status(abi::EXIT_CODE_KILLED), 9);
}
