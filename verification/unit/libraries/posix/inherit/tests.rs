// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::inherit`.

use super::*;

#[test]
fn inheritance_round_trips() {
    let i = Inherited {
        ignored: 1 << 12,
        mask: (1 << 9) | (1 << 63),
        nice: -7,
        umask: Some(0o077),
        name: Some("a=b".into()),
        fds: alloc::vec![(3, Pseudo::Dir("/home/user/a=b".into())), (0, Pseudo::Null), (2, Pseudo::Log),],
        carried: alloc::vec![(4, b"/tmp/s:1=".to_vec()), (5, alloc::vec![]), (6, alloc::vec![0xff, 0])],
        closed: alloc::vec![0, 2],
        main_stack: None,
    };
    let entries = i.entries();
    assert_eq!(entries[0], "posix.sigign=1000");
    let pairs: Vec<(&str, &str)> = entries.iter().map(|e| e.split_once('=').unwrap()).collect();
    assert_eq!(Inherited::parse(pairs), i);
    // Nothing to say, nothing said.
    assert!(Inherited::default().entries().is_empty());
}

#[test]
fn malformed_entries_are_left_out() {
    let parsed = Inherited::parse([
        ("posix.sigign", "zz"),
        ("posix.sigmask", "10000000000000000"),
        ("posix.nice", "20"),
        ("posix.nice", "x"),
        ("posix.umask", "8"),
        ("posix.umask", "1000"),
        ("posix.closed", "3,-1,x"),
        ("posix.fd.-1", "null"),
        ("posix.fd.x", "null"),
        ("posix.fd.4", "pipe"),
        ("posix.fd.5", "dir:relative"),
        ("posix.fd.6", "log"),
        ("PATH", "/system/bin"),
        ("posix.carried.7", "zz"),
        ("posix.carried.8", "abc"),
        ("posix.carried.-9", "00"),
        ("posix.carried.x", "00"),
    ]);
    assert_eq!(parsed, Inherited { fds: alloc::vec![(6, Pseudo::Log)], ..Default::default() });
}

#[test]
fn the_main_stack_comes_from_the_loader_alone() {
    let parsed = Inherited::parse([("posix.stack", "7ffff0000000:800000")]);
    assert_eq!(parsed.main_stack, Some((0x7fff_f000_0000, 0x80_0000)));
    // It is never passed on to a child, whose loader says its own.
    assert!(parsed.entries().is_empty());
    for bad in ["7ffff0000000", "x:800000", "1:y", ""] {
        assert_eq!(Inherited::parse([("posix.stack", bad)]).main_stack, None, "{bad}");
    }
}
