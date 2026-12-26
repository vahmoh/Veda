// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Veda's system calls in a Linux guest of the driver VM.
//!
//! A program built for the guest (with `--cfg veda_guest`, which its
//! configuration sets) makes its system calls here instead of the way
//! Veda's programs do: the ones on Veda's objects, and its log, through the
//! bridge (`/dev/veda`, `hv::bridge`), the rest with Linux's own
//! (`architecture::linux`; time from the processor's clock counter, which
//! the guest reads as Veda does; futexes; sleeping). So the
//! program uses `runtime`, and everything built on it (`ipc`, `proto`), as
//! a Veda program does. What makes no sense in the guest (processes,
//! hardware, virtual machines) is `NotSupported`.

use core::sync::atomic::{AtomicI32, Ordering};

use abi::{ClockInfo, Error, HandleBasicInfo, RawHandle, WaitItem, clock, info_topic, map_flags, nr};
use hv::bridge::{self as b, op};

use crate::architecture::linux::{self, nr as sys};
use crate::sync::Lazy;

const EINTR: isize = 4;
const ETIMEDOUT: isize = 110;
const EAGAIN: isize = 11;
const AT_FDCWD: usize = -100isize as usize;
const O_RDWR: usize = 2;
const O_CLOEXEC: usize = 0o2_000_000;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_SHARED: usize = 1;
const FUTEX_WAIT_PRIVATE: usize = 128;
const FUTEX_WAKE_PRIVATE: usize = 129;

/// A Linux system call: its result, or `-errno`.
fn linux(nr: usize, a: [usize; 6]) -> isize {
    // SAFETY: the callers pass the arguments the call takes.
    unsafe { linux::syscall(nr, a) }
}

/// `/dev/veda`, opened the first time it is needed (-1: it cannot be).
static DEVICE: AtomicI32 = AtomicI32::new(0);

fn device() -> Result<usize, Error> {
    match DEVICE.load(Ordering::Acquire) {
        0 => {
            let fd = linux(sys::OPENAT, [AT_FDCWD, c"/dev/veda".as_ptr() as usize, O_RDWR | O_CLOEXEC, 0, 0, 0]);
            let fd = if fd < 0 { -1 } else { fd as i32 };
            match DEVICE.compare_exchange(0, fd, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) if fd >= 0 => Ok(fd as usize),
                Ok(_) => Err(Error::NotSupported),
                // Another thread opened it first.
                Err(other) => {
                    if fd >= 0 {
                        linux(sys::CLOSE, [fd as usize, 0, 0, 0, 0, 0]);
                    }
                    if other < 0 { Err(Error::NotSupported) } else { Ok(other as usize) }
                }
            }
        }
        fd if fd < 0 => Err(Error::NotSupported),
        fd => Ok(fd as usize),
    }
}

/// `_IOWR(0xB9, op, size)`.
const fn command(op: u32, size: usize) -> usize {
    (3 << 30) | ((size & 0x3FFF) << 16) | (0xB9 << 8) | op as usize
}

/// Carries out bridge operation `op` with `req`; its Veda status as a
/// result.
fn bridge<T>(op: u32, req: &mut T) -> Result<(), Error> {
    let fd = device()?;
    loop {
        match linux(sys::IOCTL, [fd, command(op, core::mem::size_of::<T>()), req as *mut T as usize, 0, 0, 0]) {
            0 => break,
            r if r == -EINTR => continue,
            _ => return Err(Error::Io),
        }
    }
    // SAFETY: every request starts with its status (`hv::bridge`).
    let status = unsafe { *(req as *const T as *const u32) };
    match status {
        b::OK => Ok(()),
        s => Err(Error::from_code(s as i32).unwrap_or(Error::Internal)),
    }
}

/// How Veda's clocks follow the processor's clock counter (asked once).
fn clock_info() -> ClockInfo {
    static INFO: Lazy<ClockInfo> = Lazy::new(|| {
        let mut r = b::Clock::default();
        let _ = bridge(op::CLOCK, &mut r);
        r.info
    });
    *INFO
}

fn now_ns() -> u64 {
    let info = clock_info();
    let ticks = crate::architecture::clock_ticks();
    ((ticks.saturating_sub(info.ticks_at_zero) as u128 * info.ns_per_tick as u128) >> 32) as u64
}

/// How long from now until Veda's monotonic `deadline`, as a Linux
/// `timespec` (`None`: never).
fn timeout(deadline: u64) -> Option<[i64; 2]> {
    (deadline != abi::DEADLINE_INFINITE).then(|| {
        let ns = deadline.saturating_sub(now_ns());
        [(ns / 1_000_000_000) as i64, (ns % 1_000_000_000) as i64]
    })
}

/// The wait of `OBJECT_WAIT_MANY` and `OBJECT_WAIT_ONE`.
fn wait(items: &mut [WaitItem], deadline: u64) -> Result<usize, Error> {
    let mut r = b::Wait { count: items.len() as u32, items: items.as_mut_ptr() as u64, deadline, ..b::Wait::default() };
    bridge(op::WAIT, &mut r)?;
    Ok(r.satisfied as usize)
}

/// Makes Veda system call `n`, as [`crate::sys::call2`] does.
pub(crate) fn call(n: usize, a: [usize; 6]) -> Result<(usize, usize), Error> {
    let one = |v: usize| Ok((v, 0));
    match n {
        nr::DEBUG_WRITE => {
            linux(sys::WRITE, [2, a[0], a[1], 0, 0, 0]);
            one(0)
        }
        nr::CLOCK_GET => {
            let info = clock_info();
            match a[0] {
                clock::MONOTONIC => one(now_ns() as usize),
                clock::REALTIME => one((info.realtime_at_zero + now_ns()) as usize),
                clock::UTC => one((info.utc_at_zero + now_ns()) as usize),
                _ => Err(Error::InvalidArgs),
            }
        }
        nr::CLOCK_INFO => {
            // SAFETY: the caller passes a `ClockInfo` to fill.
            unsafe { (a[0] as *mut ClockInfo).write(clock_info()) };
            one(0)
        }
        nr::SLEEP => {
            loop {
                let Some(t) = timeout(a[0] as u64) else {
                    linux(sys::NANOSLEEP, [&[i64::MAX, 0] as *const _ as usize, 0, 0, 0, 0, 0]);
                    continue;
                };
                if t == [0, 0] || linux(sys::NANOSLEEP, [&t as *const _ as usize, 0, 0, 0, 0, 0]) == 0 {
                    break;
                }
            }
            one(0)
        }
        nr::YIELD => {
            linux(sys::SCHED_YIELD, [0; 6]);
            one(0)
        }
        nr::RANDOM => {
            // Linux may fill less than asked of more than 256 bytes (a
            // signal came): ask again for the rest.
            let mut done = 0;
            while done < a[1] {
                match linux(sys::GETRANDOM, [a[0] + done, a[1] - done, 0, 0, 0, 0]) {
                    r if r == -EINTR => {}
                    r if r <= 0 => return Err(Error::Io),
                    r => done += r as usize,
                }
            }
            one(0)
        }
        nr::HANDLE_CLOSE => {
            let mut r = b::Close { handle: a[0] as u32, ..b::Close::default() };
            bridge(op::CLOSE, &mut r).map(|_| (0, 0))
        }
        nr::HANDLE_DUPLICATE | nr::HANDLE_REPLACE => {
            let rights = if a[1] as u32 == u32::MAX { 0 } else { a[1] as u32 };
            let mut r = b::Duplicate { handle: a[0] as u32, rights, ..b::Duplicate::default() };
            bridge(op::DUPLICATE, &mut r)?;
            if n == nr::HANDLE_REPLACE {
                let mut c = b::Close { handle: a[0] as u32, ..b::Close::default() };
                let _ = bridge(op::CLOSE, &mut c);
            }
            one(r.out as usize)
        }
        nr::OBJECT_INFO if a[1] == info_topic::HANDLE_BASIC => {
            let mut r = b::ObjectInfo { handle: a[0] as u32, ..b::ObjectInfo::default() };
            bridge(op::OBJECT_INFO, &mut r)?;
            if a[3] < core::mem::size_of::<HandleBasicInfo>() {
                return Err(Error::BufferTooSmall);
            }
            let info = HandleBasicInfo { koid: r.koid, object_type: r.object_type, rights: r.rights };
            // SAFETY: the caller passes room for the information.
            unsafe { (a[2] as *mut HandleBasicInfo).write_unaligned(info) };
            one(core::mem::size_of::<HandleBasicInfo>())
        }
        nr::OBJECT_SIGNAL => {
            let mut r = b::Signal { handle: a[0] as u32, clear: a[1] as u32, set: a[2] as u32, ..b::Signal::default() };
            bridge(op::SIGNAL, &mut r).map(|_| (0, 0))
        }
        nr::OBJECT_WAIT_ONE => {
            let mut item = [WaitItem { handle: a[0] as RawHandle, signals: a[1] as u32, ..WaitItem::default() }];
            wait(&mut item, a[2] as u64)?;
            one(item[0].observed as usize)
        }
        nr::OBJECT_WAIT_MANY => {
            // SAFETY: the caller passes `count` items.
            let items = unsafe { core::slice::from_raw_parts_mut(a[0] as *mut WaitItem, a[1]) };
            wait(items, a[2] as u64).map(|n| (n, 0))
        }
        // The bridge makes channels of one handle per end.
        nr::CHANNEL_CREATE if a[1] != 0 => Err(Error::NotSupported),
        nr::CHANNEL_CREATE => {
            let mut r = b::ChannelCreate::default();
            bridge(op::CHANNEL_CREATE, &mut r)?;
            // SAFETY: the caller passes room for both handles.
            unsafe { (a[0] as *mut [u32; 2]).write_unaligned(r.out) };
            one(0)
        }
        nr::CHANNEL_WRITE => {
            let mut r = b::ChannelWrite {
                handle: a[0] as u32,
                bytes: a[1] as u64,
                bytes_len: a[2] as u32,
                handles: a[3] as u64,
                handles_len: a[4] as u32,
                ..b::ChannelWrite::default()
            };
            bridge(op::CHANNEL_WRITE, &mut r).map(|_| (0, 0))
        }
        nr::CHANNEL_READ => {
            let mut r = b::ChannelRead {
                handle: a[0] as u32,
                bytes: a[1] as u64,
                bytes_capacity: a[2] as u32,
                handles: a[3] as u64,
                handles_capacity: a[4] as u32,
                ..b::ChannelRead::default()
            };
            let result = bridge(op::CHANNEL_READ, &mut r);
            if a[5] != 0 {
                // SAFETY: the caller passes room for both lengths.
                unsafe { (a[5] as *mut [u32; 2]).write_unaligned([r.bytes_len, r.handles_len]) };
            }
            result.map(|_| (0, 0))
        }
        nr::EVENT_CREATE => {
            let mut r = b::EventCreate::default();
            bridge(op::EVENT_CREATE, &mut r)?;
            one(r.out as usize)
        }
        nr::VMO_CREATE => {
            let mut r = b::Vmo { size: a[0] as u64, flags: a[1] as u32, ..b::Vmo::default() };
            bridge(op::VMO_CREATE, &mut r)?;
            one(r.handle as usize)
        }
        nr::VMO_GET_SIZE => {
            let mut r = b::Vmo { handle: a[0] as u32, ..b::Vmo::default() };
            bridge(op::VMO_SIZE, &mut r)?;
            one(r.size as usize)
        }
        nr::VMO_READ | nr::VMO_WRITE => {
            let operation = if n == nr::VMO_READ { op::VMO_READ } else { op::VMO_WRITE };
            let mut done = 0;
            while done < a[3] {
                let len = (a[3] - done).min(b::MAX_COPY as usize);
                let mut r = b::VmoCopy {
                    handle: a[0] as u32,
                    offset: (a[1] + done) as u64,
                    buffer: (a[2] + done) as u64,
                    len: len as u64,
                    ..b::VmoCopy::default()
                };
                bridge(operation, &mut r)?;
                done += len;
            }
            one(a[3])
        }
        nr::LOG_READ => {
            let len = a[2].min(b::MAX_COPY as usize);
            let mut r =
                b::LogRead { offset: a[0] as u64, buffer: a[1] as u64, len: len as u64, ..b::LogRead::default() };
            bridge(op::LOG_READ, &mut r)?;
            Ok((r.len as usize, r.next as usize))
        }
        nr::VM_MAP => {
            // Only into this program, wherever Linux puts it.
            if a[0] != 0 || a[5] & (map_flags::FIXED | map_flags::REPLACE) != 0 {
                return Err(Error::NotSupported);
            }
            let len = a[3].next_multiple_of(4096);
            let mut r = b::VmoMap {
                handle: a[1] as u32,
                offset: a[2] as u64,
                len: len as u64,
                flags: (a[5] & (map_flags::READ | map_flags::WRITE)) as u32,
                ..b::VmoMap::default()
            };
            bridge(op::VMO_MAP, &mut r)?;
            let prot = PROT_READ | if a[5] & map_flags::WRITE != 0 { PROT_WRITE } else { 0 };
            let addr = linux(sys::MMAP, [0, len, prot, MAP_SHARED, device()?, r.gpa as usize]);
            if addr < 0 {
                return Err(Error::NoMemory);
            }
            one(addr as usize)
        }
        nr::VM_UNMAP if a[0] == 0 => {
            let r = linux(sys::MUNMAP, [a[1], a[2].next_multiple_of(4096), 0, 0, 0, 0]);
            if r < 0 { Err(Error::InvalidArgs) } else { one(0) }
        }
        nr::PROCESS_EXIT => {
            linux(sys::EXIT_GROUP, [a[0], 0, 0, 0, 0, 0]);
            one(0)
        }
        nr::FUTEX_WAIT => {
            let t = timeout(a[2] as u64);
            let ts = t.as_ref().map_or(0, |t| t as *const _ as usize);
            match linux(sys::FUTEX, [a[0], FUTEX_WAIT_PRIVATE, a[1], ts, 0, 0]) {
                r if r == -ETIMEDOUT => Err(Error::TimedOut),
                r if r == -EAGAIN => Err(Error::ShouldWait),
                _ => one(0),
            }
        }
        nr::FUTEX_WAKE => {
            // Linux takes how many as an `int`: a larger number is negative
            // there, and wakes one thread only.
            let count = a[1].min(i32::MAX as usize);
            let r = linux(sys::FUTEX, [a[0], FUTEX_WAKE_PRIVATE, count, 0, 0, 0]);
            one(r.max(0) as usize)
        }
        _ => Err(Error::NotSupported),
    }
}

/// The handle the guest starts with in `role` (a new one each time).
pub(crate) fn bootstrap(role: u32) -> Option<RawHandle> {
    let mut r = b::Bootstrap { role, ..b::Bootstrap::default() };
    bridge(op::BOOTSTRAP, &mut r).ok().map(|_| r.out)
}

/// A watch: a Linux file that is readable while one of some signals of a
/// handle is active, so that a program waits on Veda's objects and on
/// Linux's files at once, with one `poll` (the watch's file among the
/// others: [`AsFd`](std::os::fd::AsFd)).
///
/// Once `poll` finds its file ready (any of its events), [`Watch::take`]
/// says what it saw: the signals active then, after which the next `poll`
/// waits for them again; or that the watch failed, when the monitor did
/// not keep its wait (it was at its limits) or the handle is gone. A watch
/// that failed sees nothing more, and its file stays ready (in error): the
/// program stops polling it, and makes another after a while, or ends what
/// it was doing.
#[derive(Debug)]
pub struct Watch {
    file: std::fs::File,
}

impl Watch {
    /// Watches `signals` of `handle`.
    pub fn new(handle: RawHandle, signals: u32) -> Result<Watch, Error> {
        use std::os::fd::FromRawFd;
        let mut r = b::Watch { handle, signals, ..Default::default() };
        bridge(op::WATCH, &mut r)?;
        // SAFETY: the bridge made the file for this program; nothing else
        // owns it.
        let fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(r.fd) };
        Ok(Watch { file: std::fs::File::from(fd) })
    }

    /// What the watch saw, if `ready`: whether `poll` found its file ready
    /// (readable, or in error: any of its events). The signals active then,
    /// or `None` if it was not ready; `Io` if the watch failed (see
    /// [`Watch`]). Its file is read only if it was ready, so this never
    /// blocks.
    pub fn take(&self, ready: bool) -> Result<Option<u32>, Error> {
        use std::io::Read;
        if !ready {
            return Ok(None);
        }
        let mut observed = [0u8; 4];
        loop {
            match (&self.file).read(&mut observed) {
                Ok(4) => return Ok(Some(u32::from_ne_bytes(observed))),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                // EIO: the monitor's wait failed.
                _ => return Err(Error::Io),
            }
        }
    }
}

impl std::os::fd::AsFd for Watch {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.file.as_fd()
    }
}

/// A Linux dma-buf of `len` bytes of VMO `vmo` from `offset` (pages),
/// writable by devices if `writable`: so that Linux's drivers use Veda's
/// memory (a display scans it out, a GPU renders into it) without copies.
/// The VMO stays mapped into the guest while the dma-buf lives.
pub fn dmabuf(vmo: RawHandle, offset: u64, len: u64, writable: bool) -> Result<std::os::fd::OwnedFd, Error> {
    use std::os::fd::FromRawFd;
    let flags = map_flags::READ | if writable { map_flags::WRITE } else { 0 };
    let mut r = b::VmoDmabuf { handle: vmo, offset, len, flags: flags as u32, ..Default::default() };
    bridge(op::VMO_DMABUF, &mut r)?;
    // SAFETY: the bridge made the file for this program; nothing else owns it.
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(r.fd) })
}

#[cfg(test)]
mod tests {
    use core::sync::atomic::AtomicU32;
    use std::thread;
    use std::time::Duration;

    use super::*;

    #[test]
    fn everyone_is_woken_at_once() {
        const WAITERS: usize = 4;
        static WORD: AtomicU32 = AtomicU32::new(0);
        let word = || WORD.as_ptr() as usize;
        let wake = |count| call(nr::FUTEX_WAKE, [word(), count, 0, 0, 0, 0]).unwrap().0;
        let waiters: [_; WAITERS] = core::array::from_fn(|_| {
            thread::spawn(move || {
                while WORD.load(Ordering::Acquire) == 0 {
                    let _ = call(nr::FUTEX_WAIT, [word(), 0, abi::DEADLINE_INFINITE as usize, 0, 0, 0]);
                }
            })
        });
        // Those that are woken wait again: once all are asleep, one call
        // that wakes "everyone" (as `sync` says it) is to wake them all.
        let woken = (0..200)
            .map(|_| {
                thread::sleep(Duration::from_millis(5));
                wake(usize::MAX >> 1)
            })
            .find(|&woken| woken == WAITERS);
        WORD.store(1, Ordering::Release);
        while waiters.iter().any(|waiter| !waiter.is_finished()) {
            wake(1);
        }
        assert_eq!(woken, Some(WAITERS), "no call woke all of them");
    }
}
