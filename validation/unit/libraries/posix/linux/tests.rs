// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::linux`.

use super::*;

#[test]
fn layouts_match_the_kernel() {
    use core::mem::{offset_of, size_of};
    assert_eq!(size_of::<Stat>(), 144);
    assert_eq!(offset_of!(Stat, mode), 24);
    assert_eq!(offset_of!(Stat, size), 48);
    assert_eq!(offset_of!(Stat, mtime), 88);
    assert_eq!(size_of::<Termios>(), 36);
    assert_eq!(size_of::<Utsname>(), 390);
    assert_eq!(size_of::<Rusage>(), 144);
    assert_eq!(offset_of!(Sysinfo, procs), 80);
    assert_eq!(offset_of!(Sysinfo, totalhigh), 88);
    assert_eq!(offset_of!(Sysinfo, mem_unit), 104);
    assert_eq!(size_of::<Sigaction>(), 32);
    assert_eq!(size_of::<Statfs>(), 120);
    assert_eq!(size_of::<Flock>(), 32);
    assert_eq!(size_of::<Siginfo>(), 128);
    assert_eq!(size_of::<Pollfd>(), 8);
    assert_eq!(size_of::<Msghdr>(), 56);
    assert_eq!(offset_of!(Msghdr, iov), 16);
    assert_eq!(offset_of!(Msghdr, control), 32);
    assert_eq!(offset_of!(Msghdr, flags), 48);
    assert_eq!(size_of::<SockaddrIn>(), 16);
    assert_eq!(size_of::<SockaddrIn6>(), 28);
    assert_eq!(offset_of!(SockaddrIn6, scope_id), 24);
    assert_eq!(size_of::<Linger>(), 8);
    assert_eq!(size_of::<SockaddrUn>(), 110);
    assert_eq!(size_of::<Ucred>(), 12);
    assert_eq!(size_of::<Cmsghdr>(), 16);
    assert_eq!(offset_of!(Cmsghdr, kind), 12);
    assert_eq!(size_of::<Mmsghdr>(), 64);
    assert_eq!(size_of::<EpollEvent>(), 12);
    assert_eq!(size_of::<Itimerval>(), 32);
    assert_eq!(size_of::<Sigevent>(), 64);
    assert_eq!(offset_of!(Sigevent, tid), 16);
}

#[test]
fn a_timers_value_is_where_siginfo_keeps_sigval() {
    let mut info = Siginfo::default();
    info.set_value(0x1122_3344_5566_7788);
    assert_eq!(info.value(), 0x1122_3344_5566_7788);
    // `si_value` is the 8 bytes from offset 24.
    let bytes = unsafe { core::slice::from_raw_parts(&info as *const Siginfo as *const u8, 128) };
    assert_eq!(bytes[24..32], 0x1122_3344_5566_7788u64.to_ne_bytes());
}

#[test]
fn timespecs() {
    assert_eq!(Timespec::from_ns(1_500_000_001), Timespec { sec: 1, nsec: 500_000_001 });
    assert_eq!(Timespec { sec: 2, nsec: 5 }.to_ns(), Some(2_000_000_005));
    assert_eq!(Timespec { sec: -1, nsec: 0 }.to_ns(), None);
    assert_eq!(Timespec { sec: 0, nsec: 1_000_000_000 }.to_ns(), None);
}
