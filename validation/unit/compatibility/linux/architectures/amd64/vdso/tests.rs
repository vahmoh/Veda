// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `linux_compatibility::architecture::vdso` (AMD64).

use super::*;

/// Numbers the divisions are checked at: edges and a spread between.
fn numbers() -> impl Iterator<Item = u64> {
    let edges = [0, 1, 999, 1000, 999_999_999, 1_000_000_000, 1_000_000_001, u64::MAX - 1, u64::MAX];
    let mut x = 0x9e37_79b9_7f4a_7c15u64;
    let spread = core::iter::from_fn(move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        Some(x)
    });
    edges
        .into_iter()
        .chain((1..=19).flat_map(|e| {
            let p = 10u64.pow(e);
            [p - 1, p, p + 1]
        }))
        .chain(spread.take(100_000))
}

#[test]
fn seconds_are_a_multiplication_away() {
    for ns in numbers() {
        let seconds = (((ns >> 9) as u128 * PER_SECOND as u128) >> 75) as u64;
        assert_eq!(seconds, ns / 1_000_000_000, "{ns}");
        let into = ns % 1_000_000_000;
        assert_eq!((into * PER_MICROSECOND) >> 38, into / 1000, "{into}");
    }
}

/// The code run where it runs in a program, on the host (Linux), whose
/// kernel answers the system calls it makes as Linux compatibility
/// would.
#[cfg(target_os = "linux")]
mod running {
    use std::vec::Vec;

    use linux_raw_sys::general::*;

    use super::*;
    use crate::vdso::{DATA, MONOTONIC_CLOCKS, TEXT, UTC_CLOCKS};

    #[repr(C)]
    #[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    struct Timespec {
        sec: i64,
        nsec: i64,
    }

    fn split(ns: u64) -> Timespec {
        Timespec { sec: (ns / 1_000_000_000) as i64, nsec: (ns % 1_000_000_000) as i64 }
    }

    fn nanoseconds(t: Timespec) -> u64 {
        t.sec as u64 * 1_000_000_000 + t.nsec as u64
    }

    /// A system call of the host's.
    fn host(n: u32, a: [usize; 6]) -> isize {
        let r: isize;
        // SAFETY: the tests' calls, of their own memory.
        unsafe {
            core::arch::asm!(
                "syscall",
                inlateout("rax") n as isize => r,
                in("rdi") a[0], in("rsi") a[1], in("rdx") a[2], in("r10") a[3], in("r8") a[4], in("r9") a[5],
                lateout("rcx") _, lateout("r11") _,
                options(nostack),
            );
        }
        r
    }

    /// The host's time of clock `clk`.
    fn host_clock(clk: u32) -> Timespec {
        let mut t = Timespec::default();
        assert_eq!(host(__NR_clock_gettime, [clk as usize, &raw mut t as usize, 0, 0, 0, 0]), 0);
        t
    }

    /// The counter, as the code reads it.
    fn ticks() -> u64 {
        // SAFETY: LFENCE and RDTSC, which every x86-64 processor has.
        unsafe {
            core::arch::x86_64::_mm_lfence();
            core::arch::x86_64::_rdtsc()
        }
    }

    /// The image and its data page, mapped as the loader maps them.
    struct Vdso {
        base: usize,
        len: usize,
        functions: Vec<Function>,
    }

    impl Vdso {
        fn map() -> Vdso {
            let code = code().unwrap();
            let image = crate::vdso::build(&code);
            let len = DATA + image.len().next_multiple_of(abi::PAGE_SIZE);
            let (rw, private) = ((PROT_READ | PROT_WRITE) as usize, (MAP_PRIVATE | MAP_ANONYMOUS) as usize);
            let base = host(__NR_mmap, [0, len, rw, private, usize::MAX, 0]);
            assert!(base > 0, "mmap: {base}");
            let base = base as usize;
            // SAFETY: memory just mapped, which the image fits above the
            // data page.
            unsafe { core::ptr::copy_nonoverlapping(image.as_ptr(), (base + DATA) as *mut u8, image.len()) };
            let rx = (PROT_READ | PROT_EXEC) as usize;
            assert_eq!(host(__NR_mprotect, [base + DATA, len - DATA, rx, 0, 0, 0]), 0);
            Vdso { base, len, functions: code.functions }
        }

        /// Puts the scale on the data page.
        fn scale(&self, scale: Option<ClockInfo>) {
            let page = crate::vdso::data(scale);
            // SAFETY: the data page, the mapping's first, writable.
            unsafe { core::ptr::copy_nonoverlapping(page.as_ptr(), self.base as *mut u8, page.len()) };
        }

        /// Function `name`, as a function of type `F`.
        fn function<F: Copy>(&self, name: &str) -> F {
            let f = self.functions.iter().find(|f| f.name == name).unwrap();
            let at = self.base + DATA + TEXT + f.offset;
            assert_eq!(core::mem::size_of::<F>(), core::mem::size_of::<usize>());
            // SAFETY: `F` is the function's type, as Linux declares it.
            unsafe { core::mem::transmute_copy(&at) }
        }

        fn clock_gettime(&self, clk: i32) -> (i32, Timespec) {
            let f: unsafe extern "C" fn(i32, *mut Timespec) -> i32 = self.function("__vdso_clock_gettime");
            let mut t = Timespec::default();
            // SAFETY: a clock and a timespec, as it takes them.
            (unsafe { f(clk, &mut t) }, t)
        }

        fn clock_getres(&self, clk: i32) -> (i32, Timespec) {
            let f: unsafe extern "C" fn(i32, *mut Timespec) -> i32 = self.function("__vdso_clock_getres");
            let mut t = Timespec { sec: -1, nsec: -1 };
            // SAFETY: as above.
            (unsafe { f(clk, &mut t) }, t)
        }

        /// `gettimeofday`, with a time zone if `zone`: what it returns,
        /// the time, and the zone.
        fn gettimeofday(&self, zone: bool) -> (i32, Timespec, [i32; 2]) {
            let f: unsafe extern "C" fn(*mut Timespec, *mut [i32; 2]) -> i32 = self.function("__vdso_gettimeofday");
            let (mut tv, mut tz) = (Timespec::default(), [-7, -7]);
            let zone_at = if zone { &raw mut tz } else { core::ptr::null_mut() };
            // SAFETY: a timeval (a timespec's layout) and a timezone.
            (unsafe { f(&mut tv, zone_at) }, tv, tz)
        }

        /// `time`: what it returns, and what it stored.
        fn time(&self) -> (i64, i64) {
            let f: unsafe extern "C" fn(*mut i64) -> i64 = self.function("__vdso_time");
            let mut t = 0;
            // SAFETY: a time_t, or none.
            let (stored, returned) = unsafe { (f(&mut t), f(core::ptr::null_mut())) };
            assert!(returned - stored <= 1);
            (stored, t)
        }
    }

    impl Drop for Vdso {
        fn drop(&mut self) {
            host(__NR_munmap, [self.base, self.len, 0, 0, 0, 0]);
        }
    }

    /// The clocks each is read as, of those below 32.
    fn read_here() -> impl Iterator<Item = (i32, bool)> {
        (0..32).filter(|c| (UTC_CLOCKS | MONOTONIC_CLOCKS) & 1 << c != 0).map(|c| (c, UTC_CLOCKS & 1 << c != 0))
    }

    #[test]
    fn the_clocks_are_the_counter_by_the_scale() {
        let v = Vdso::map();
        // The counter before the clocks started: the monotonic clocks
        // 0, the real-time ones what they were at the start, split
        // into seconds exactly, as the arithmetic is for every number.
        for utc in numbers().take(20_000) {
            let scale =
                ClockInfo { ticks_at_zero: u64::MAX, ns_per_tick: 1 << 32, utc_at_zero: utc, ..Default::default() };
            v.scale(Some(scale));
            for (clk, real) in read_here() {
                assert_eq!(v.clock_gettime(clk), (0, split(if real { utc } else { 0 })), "clock {clk}");
            }
            let tv = split(utc);
            assert_eq!(v.gettimeofday(false), (0, Timespec { sec: tv.sec, nsec: tv.nsec / 1000 }, [-7, -7]));
            assert_eq!(v.time(), (tv.sec, tv.sec));
        }
        // A scale that is no whole number of nanoseconds a tick, from
        // now: what the counter said before and after a reading bounds it.
        let (start, per_tick, utc) = (ticks(), 0x1_5555_5555u64, 1_762_000_000_123_456_789);
        let scale = ClockInfo { ticks_at_zero: start, ns_per_tick: per_tick, utc_at_zero: utc, ..Default::default() };
        v.scale(Some(scale));
        let at = |t: u64| ((u128::from(t - start) * u128::from(per_tick)) >> 32) as u64;
        for _ in 0..10_000 {
            for (clk, real) in read_here() {
                let before = at(ticks()) + if real { utc } else { 0 };
                let (r, t) = v.clock_gettime(clk);
                let after = at(ticks()) + if real { utc } else { 0 };
                assert_eq!(r, 0);
                assert!((before..=after).contains(&nanoseconds(t)), "clock {clk}: {before} {t:?} {after}");
            }
        }
        // The real time saturates, as the kernel's sum.
        let scale = ClockInfo { ticks_at_zero: 0, ns_per_tick: 1 << 32, utc_at_zero: u64::MAX, ..Default::default() };
        v.scale(Some(scale));
        assert_eq!(v.clock_gettime(CLOCK_REALTIME as i32), (0, split(u64::MAX)));
        // Each clock read here counts in what the system call says.
        let resolution = split(posix::host::RESOLUTION_NS);
        for (clk, _) in read_here() {
            assert_eq!(v.clock_getres(clk), (0, resolution));
        }
    }

    #[test]
    fn what_is_not_read_here_is_the_system_call_s() {
        let v = Vdso::map();
        let scale = ClockInfo { ticks_at_zero: ticks(), ns_per_tick: 1 << 32, ..Default::default() };
        for scale in [Some(scale), None] {
            v.scale(scale);
            // The clocks of CPU time, a process's, Linux's TAI, and
            // clocks that are none: what the host says of each.
            let pid_clock = !(std::process::id() as i32) << 3 | 2;
            for clk in [2, 3, 11, 32, 12345, -1, pid_clock] {
                let mut t = Timespec::default();
                let expected = host(__NR_clock_gettime, [clk as usize, &raw mut t as usize, 0, 0, 0, 0]);
                assert_eq!(v.clock_gettime(clk).0 as isize, expected, "clock {clk}");
                let expected = host(__NR_clock_getres, [clk as usize, &raw mut t as usize, 0, 0, 0, 0]);
                assert_eq!(v.clock_getres(clk).0 as isize, expected, "clock {clk}");
            }
            // A time zone is the system call's to give.
            let (r, _, zone) = v.gettimeofday(true);
            assert_eq!(r, 0);
            assert_ne!(zone, [-7, -7]);
            // The processor's number too.
            let f: unsafe extern "C" fn(*mut u32, *mut u32, usize) -> i64 = v.function("__vdso_getcpu");
            let (mut cpu, mut node) = (u32::MAX, u32::MAX);
            // SAFETY: two numbers to write, and no cache.
            assert_eq!(unsafe { f(&mut cpu, &mut node, 0) }, 0);
            assert!(cpu < 1 << 16 && node < 1 << 16);
        }
        // Without a scale every clock is the host's, and the time.
        let before = (host_clock(CLOCK_MONOTONIC), host_clock(CLOCK_REALTIME));
        let read = (v.clock_gettime(CLOCK_MONOTONIC as i32), v.clock_gettime(CLOCK_REALTIME as i32));
        let (seconds, _) = v.time();
        let (r, tv, _) = v.gettimeofday(false);
        let after = (host_clock(CLOCK_MONOTONIC), host_clock(CLOCK_REALTIME));
        assert_eq!((read.0.0, read.1.0, r), (0, 0, 0));
        assert!(before.0 <= read.0.1 && read.0.1 <= after.0);
        assert!(before.1 <= read.1.1 && read.1.1 <= after.1);
        assert!(before.1.sec <= seconds && seconds <= after.1.sec);
        assert!(before.1.sec <= tv.sec && tv.sec <= after.1.sec && tv.nsec < 1_000_000);
    }
}
