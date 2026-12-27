// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The system: name, memory, limits, processors, randomness.

use runtime::object::{Handle, Vmo};
use runtime::sync::Mutex;

use crate::error::{self, SysResult};
use crate::linux::errno::{EFAULT, EINVAL, EPERM, ESRCH};
use crate::linux::{Rlimit, Sysinfo, Utsname, prctl, rlimit};
use crate::{fd, memfd, signal, user};

/// The release `uname` reports.
const RELEASE: &str = env!("CARGO_PKG_VERSION");

fn field(s: &str) -> [u8; 65] {
    let mut f = [0u8; 65];
    let n = s.len().min(64);
    f[..n].copy_from_slice(&s.as_bytes()[..n]);
    f
}

pub unsafe fn uname(buf: usize) -> SysResult {
    let mut version = alloc::string::String::from("Veda ");
    version.push_str(RELEASE);
    let u = Utsname {
        sysname: field("Veda"),
        nodename: field("veda"),
        release: field(RELEASE),
        version: field(&version),
        machine: field(runtime::architecture::MACHINE),
        domainname: field("(none)"),
    };
    // SAFETY: the program passed a struct utsname.
    unsafe { user::write(buf, u)? };
    Ok(0)
}

/// `veda_process_memory()` (`<veda/memory.h>`): the bytes of memory this
/// process holds, as the kernel counts them: the pages committed to its
/// private memory and to the memory objects it maps, each once.
#[unsafe(no_mangle)]
pub extern "C" fn veda_process_memory() -> usize {
    let _layer = crate::interrupt::Layer::enter();
    runtime::object::process_self_info().map_or(0, |i| i.memory_bytes as usize)
}

/// `veda_process_set_memory_class(class)` (`<veda/memory.h>`): moves this
/// process to a memory class (`abi::memory_class`, as `VEDA_MEMORY_*`), only
/// ever towards the most expendable: what the system ends first when memory
/// runs out. EINVAL for no such class, EACCES for a less expendable one.
#[unsafe(no_mangle)]
pub extern "C" fn veda_process_set_memory_class(class: core::ffi::c_int) -> core::ffi::c_int {
    let _layer = crate::interrupt::Layer::enter();
    let Ok(class) = usize::try_from(class) else { return EINVAL as core::ffi::c_int };
    match runtime::process::set_memory_class(None, class) {
        Ok(()) => 0,
        Err(e) => error::kernel(e) as core::ffi::c_int,
    }
}

/// `veda_memory_file(fd, vmo)` (`<veda/memory.h>`): a handle to the memory
/// of the memory file on `fd`, with the descriptor's rights, written to
/// `vmo`. EBADF for no descriptor, EINVAL for one of anything else.
///
/// # Safety
/// `vmo` has room for a handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn veda_memory_file(fd: core::ffi::c_int, vmo: *mut abi::RawHandle) -> core::ffi::c_int {
    let _layer = crate::interrupt::Layer::enter();
    let handle = fd::get(fd).and_then(|desc| match &desc.object {
        fd::Object::Memfd(m) => m.memory(),
        _ => Err(EINVAL),
    });
    match handle {
        Ok(_) if vmo.is_null() => EFAULT as core::ffi::c_int,
        Ok(h) => {
            // SAFETY: as the caller promises; the handle is the caller's now.
            unsafe { vmo.write(h.0.into_raw()) };
            0
        }
        Err(e) => e as core::ffi::c_int,
    }
}

/// `veda_memory_file_create(vmo, size, fd)` (`<veda/memory.h>`): a memory
/// file whose memory is the first `size` bytes of `vmo`'s, on a descriptor
/// written to `fd`, with the handle's rights. The descriptor has a handle
/// of its own: `vmo` stays the caller's. EBADF for no handle, EINVAL for
/// one of anything but memory, of less than `size` bytes, or without the
/// right to wait.
///
/// # Safety
/// `fd` has room for a descriptor.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn veda_memory_file_create(
    vmo: abi::RawHandle,
    size: u64,
    fd: *mut core::ffi::c_int,
) -> core::ffi::c_int {
    let _layer = crate::interrupt::Layer::enter();
    if fd.is_null() {
        return EFAULT as core::ffi::c_int;
    }
    // SAFETY: never dropped, so never closed here.
    let given = core::mem::ManuallyDrop::new(unsafe { Handle::from_raw(vmo) });
    let own = given.duplicate(None).map(Vmo::from_handle).map_err(error::kernel);
    match own.and_then(|own| memfd::of_memory(own, size)) {
        Ok(made) => {
            // SAFETY: as the caller promises.
            unsafe { fd.write(made) };
            0
        }
        Err(e) => e as core::ffi::c_int,
    }
}

pub unsafe fn sysinfo(buf: usize) -> SysResult {
    let i = runtime::object::system_info().unwrap_or_default();
    let s = Sysinfo {
        uptime: (i.uptime_ns / 1_000_000_000) as i64,
        totalram: i.total_memory,
        freeram: i.free_memory,
        procs: i.process_count.min(u16::MAX as u32) as u16,
        mem_unit: 1,
        ..Default::default()
    };
    // SAFETY: the program passed a struct sysinfo.
    unsafe { user::write(buf, s)? };
    Ok(0)
}

/// The limits: what Linux gives a process by default, the stack being the
/// size Veda gives the main thread.
fn limit(resource: u32) -> Result<Rlimit, isize> {
    let unlimited = Rlimit { cur: rlimit::INFINITY, max: rlimit::INFINITY };
    Ok(match resource {
        rlimit::STACK => {
            let s = runtime::process::POSIX_STACK as u64;
            Rlimit { cur: s, max: s }
        }
        rlimit::NOFILE => Rlimit { cur: fd::MAX_FDS as u64, max: fd::MAX_FDS as u64 },
        rlimit::CORE => Rlimit { cur: 0, max: 0 },
        0..16 => unlimited,
        _ => return Err(EINVAL),
    })
}

/// The limits the program set (`setrlimit`), by resource: kept for it to
/// read back, as none is enforced.
static SET: Mutex<[Option<Rlimit>; 16]> = Mutex::new([None; 16]);

/// The limits the program set, as a process `fork` is about to make has
/// them.
pub fn limits() -> [Option<Rlimit>; 16] {
    *SET.lock()
}

/// In a process `fork` made: the limits set are `set`, the original's.
///
/// # Safety
/// As `runtime::sync::Mutex::reset_after_fork`: in the copy, before it has
/// another thread.
pub unsafe fn forked(set: [Option<Rlimit>; 16]) {
    // SAFETY: per the caller.
    unsafe { SET.reset_after_fork(set) };
}

/// `prlimit64` (and `getrlimit`, `setrlimit`) on this process. Limits are
/// kept as set, lowered (or a soft one raised to its hard one), but they are
/// not enforced; another process's are not this one's (`EPERM` for a child,
/// `ESRCH` for no such process).
pub unsafe fn prlimit(pid: i32, resource: u32, new: usize, old: usize) -> SysResult {
    if pid != 0 && pid != crate::process::pid() {
        return Err(if crate::process::is_child(pid) { EPERM } else { ESRCH });
    }
    let default = limit(resource)?;
    let mut set = SET.lock();
    let current = set[resource as usize].unwrap_or(default);
    if new != 0 {
        // SAFETY: the program passed a struct rlimit.
        let n: Rlimit = unsafe { user::read(new)? };
        if n.cur > n.max || n.max > current.max {
            return Err(if n.cur > n.max { EINVAL } else { EPERM });
        }
        set[resource as usize] = Some(n);
    }
    if old != 0 {
        // SAFETY: as above.
        unsafe { user::write(old, current)? };
    }
    Ok(0)
}

/// `getrandom`: the kernel's random bytes, all of them or an error (a
/// buffer is never left part random, part not). The kernel's generator is
/// seeded before any program runs, so the flags (`GRND_NONBLOCK`,
/// `GRND_RANDOM`, `GRND_INSECURE`) change nothing.
pub unsafe fn getrandom(buf: usize, len: usize, flags: u32) -> SysResult {
    const KNOWN: u32 = 1 | 2 | 4;
    if flags & !KNOWN != 0 {
        return Err(EINVAL);
    }
    // SAFETY: the program passed `len` bytes.
    let out = unsafe { user::slice_mut(buf, len)? };
    runtime::object::try_random_bytes(out).map_err(error::kernel)?;
    Ok(len)
}

pub unsafe fn prctl(option: u32, arg: usize) -> SysResult {
    match option {
        prctl::SET_NAME => {
            // Its first 15 bytes at most, up to its NUL, as Linux reads it.
            let mut name = [0u8; signal::THREAD_NAME_SIZE];
            for (i, b) in name.iter_mut().take(signal::THREAD_NAME_SIZE - 1).enumerate() {
                // SAFETY: the program passed a NUL-terminated name.
                *b = unsafe { user::read(arg + i)? };
                if *b == 0 {
                    break;
                }
            }
            signal::set_thread_name(&name);
            Ok(0)
        }
        prctl::GET_NAME => {
            // A thread's own name, or else the process's.
            let out = signal::thread_name().unwrap_or_else(|| {
                let info = runtime::object::process_self_info().unwrap_or_default();
                let name = info.name();
                let mut out = [0u8; signal::THREAD_NAME_SIZE];
                let n = name.len().min(signal::THREAD_NAME_SIZE - 1);
                out[..n].copy_from_slice(&name.as_bytes()[..n]);
                out
            });
            // SAFETY: the program passed 16 bytes.
            unsafe { user::write(arg, out)? };
            Ok(0)
        }
        _ => Err(EINVAL),
    }
}
