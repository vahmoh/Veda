// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::time`.

use super::*;

#[test]
fn linux_clocks_are_read_from_veda_clocks() {
    assert_eq!(kernel_clock(clock::REALTIME), Some(abi::clock::UTC));
    assert_eq!(kernel_clock(clock::REALTIME_COARSE), Some(abi::clock::UTC));
    assert_eq!(kernel_clock(clock::BOOTTIME), Some(abi::clock::MONOTONIC));
    // CPU time, and a process's clock (`clock_getcpuclockid`'s ids are
    // negative).
    assert_eq!(kernel_clock(clock::THREAD_CPUTIME_ID), None);
    assert_eq!(kernel_clock(-6i32 as u32), None);
}

#[test]
fn time_zones_are_posix_strings_of_their_offsets() {
    assert_eq!(posix_tz(0).as_bytes(), b"UTC0");
    assert_eq!(posix_tz(120).as_bytes(), b"<+02>-2");
    assert_eq!(posix_tz(-300).as_bytes(), b"<-05>+5");
    assert_eq!(posix_tz(330).as_bytes(), b"<+0530>-5:30");
    assert_eq!(posix_tz(-210).as_bytes(), b"<-0330>+3:30");
    assert_eq!(posix_tz(14 * 60 + 45).as_bytes(), b"<+1445>-14:45");
}
