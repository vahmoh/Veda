// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The Linux system call interface, call by call.

use core::sync::atomic::{AtomicU64, Ordering};

use crate::error::SysResult;
use crate::fd::{self, Object};
use crate::linux::errno::*;
use crate::linux::{Timespec, clock, nr};
use crate::{
    epoll, eventfd, fs, io, lock, mem, memfd, process, sched, signal, socket, system, thread, time, timer, timerfd,
    user, vfs,
};

/// Deadline (monotonic ns) of a relative timeout, `None` for none.
unsafe fn deadline_ts(ts: usize) -> Result<Option<u64>, isize> {
    if ts == 0 {
        return Ok(None);
    }
    // SAFETY: the program passed a timespec.
    let t: Timespec = unsafe { user::read(ts)? };
    Ok(Some(time::monotonic_ns().saturating_add(t.to_ns().ok_or(EINVAL)?)))
}

/// The signal mask a waiting call gives (`ppoll`, `epoll_pwait`: its
/// address and size), if it gives one.
unsafe fn sigmask(at: usize, size: usize) -> Result<Option<u64>, isize> {
    if at == 0 {
        return Ok(None);
    }
    if size != 8 {
        return Err(EINVAL);
    }
    // SAFETY: the program passed a sigset.
    Ok(Some(unsafe { user::read(at)? }))
}

/// The mask `pselect6` gives: its sixth argument points at the mask's
/// address and size.
unsafe fn pselect_mask(at: usize) -> Result<Option<u64>, isize> {
    if at == 0 {
        return Ok(None);
    }
    // SAFETY: the program passed the pair.
    let [mask, size]: [usize; 2] = unsafe { user::read(at)? };
    // SAFETY: as above.
    unsafe { sigmask(mask, size) }
}

/// `fallocate` with mode 0: makes sure the file is at least
/// `offset + len` bytes long. One that others make longer meanwhile keeps
/// what they wrote.
fn fallocate(fd: i32, mode: u32, offset: i64, len: i64) -> SysResult {
    if mode != 0 {
        return Err(EOPNOTSUPP);
    }
    let end = offset.checked_add(len).filter(|&e| offset >= 0 && len > 0 && e >= 0).ok_or(EINVAL)? as u64;
    let desc = fd::get(fd)?;
    match &desc.object {
        Object::File(_) | Object::Memfd(_) if !desc.writable() => Err(EBADF),
        Object::File(f) => f.grow(end).map(|()| 0),
        Object::Memfd(m) => m.grow(end).map(|()| 0),
        _ => Err(ENODEV),
    }
}

/// Accepts the ids of the one user there is.
fn set_ids(ids: &[usize]) -> SysResult {
    let ok = ids.iter().all(|&id| id as u32 == vfs::UID || id as i32 == -1);
    if ok { Ok(0) } else { Err(EPERM) }
}

/// System calls that are not supported, each reported once.
static REPORTED: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

fn unsupported(n: usize) -> SysResult {
    if n < 512 && REPORTED[n / 64].fetch_or(1 << (n % 64), Ordering::Relaxed) & (1 << (n % 64)) == 0 {
        let name =
            runtime::object::process_self_info().map(|i| alloc::string::String::from(i.name())).unwrap_or_default();
        runtime::println!("{}: system call {} is not supported", name, n);
    }
    Err(ENOSYS)
}

/// Runs Linux system call `n`: one the architecture has of its own
/// (`architecture::syscall`), or one of the calls of Linux's generic ABI,
/// which every architecture has.
///
/// # Safety
/// The arguments are the program's: pointers must be valid for the call.
pub unsafe fn dispatch(n: usize, a: [usize; 6]) -> SysResult {
    // SAFETY: forwarded to the caller.
    let r = unsafe { crate::architecture::syscall::dispatch(n, a) }.unwrap_or_else(|| unsafe { generic(n, a) });
    // A program met a descriptor not ready, or emptied or filled it: the
    // epoll instances watching it look at it again (an edge-triggered one
    // reports it once it is ready again, whatever happened meanwhile).
    // SAFETY: the call's own arguments, which it used.
    if reads_or_writes(n) && epoll::watching() && (r == Err(EAGAIN) || unsafe { short(n, a, &r) }) {
        fd::not_ready(a[0] as i32);
    }
    r
}

/// Whether read or write call `n` moved fewer bytes than it was asked to,
/// but some: what tells its descriptor was emptied (all there was read) or
/// filled (all there was room for written). Edge-triggered epoll's users
/// count on that as on Linux: tokio, after such a read or write, waits for
/// the next event before it reads or writes again.
///
/// # Safety
/// `a` must be the call's arguments, which it used.
unsafe fn short(n: usize, a: [usize; 6], r: &SysResult) -> bool {
    let Ok(done) = *r else { return false };
    // SAFETY (whole match): per the caller, the buffers' descriptions are
    // the program's.
    let asked = unsafe {
        match n {
            nr::READ | nr::WRITE | nr::RECVFROM | nr::SENDTO => a[2],
            nr::READV | nr::WRITEV => io::iovecs(a[1], a[2]).map(|v| v.iter().map(|v| v.len).sum()).unwrap_or(0),
            nr::RECVMSG | nr::SENDMSG => user::read::<crate::linux::Msghdr>(a[1])
                .and_then(|m| io::iovecs(m.iov, m.iovlen))
                .map(|v| v.iter().map(|v| v.len).sum())
                .unwrap_or(0),
            _ => return false,
        }
    };
    0 < done && done < asked
}

/// Whether call `n` reads or writes the descriptor its first argument is.
fn reads_or_writes(n: usize) -> bool {
    matches!(
        n,
        nr::READ
            | nr::WRITE
            | nr::READV
            | nr::WRITEV
            | nr::RECVFROM
            | nr::SENDTO
            | nr::RECVMSG
            | nr::SENDMSG
            | nr::RECVMMSG
            | nr::SENDMMSG
            | nr::ACCEPT
            | nr::ACCEPT4
    )
}

/// The calls of Linux's generic ABI.
///
/// # Safety
/// As [`dispatch`].
unsafe fn generic(n: usize, a: [usize; 6]) -> SysResult {
    let fd0 = a[0] as i32;
    // SAFETY (whole match): the arguments are passed on as the program gave
    // them, each call documenting what it requires of them.
    unsafe {
        match n {
            nr::READ => io::read(fd0, a[1], a[2]),
            nr::WRITE => io::write(fd0, a[1], a[2]),
            nr::OPENAT => fs::openat(fd0, a[1], a[2] as u32, a[3] as u32),
            nr::CLOSE => io::close(fd0),
            nr::FSTAT => fs::fstat(fd0, a[1]),
            nr::NEWFSTATAT => fs::fstatat(fd0, a[1], a[2], a[3] as u32),
            // With the mask they give for as long as they wait, as
            // `sigsuspend` has it.
            nr::PPOLL => {
                let (deadline, mask) = (deadline_ts(a[2])?, sigmask(a[3], a[4])?);
                signal::with_mask(mask, || io::poll(a[0], a[1], deadline))
            }
            nr::PSELECT6 => {
                let (deadline, mask) = (deadline_ts(a[4])?, pselect_mask(a[5])?);
                signal::with_mask(mask, || io::select(fd0, a[1], a[2], a[3], deadline))
            }
            nr::LSEEK => io::lseek(fd0, a[1] as i64, a[2] as u32),
            nr::MMAP => mem::mmap(a[0], a[1], a[2] as u32, a[3] as u32, a[4] as i32, a[5] as i64),
            nr::MPROTECT => mem::mprotect(a[0], a[1], a[2] as u32),
            nr::MUNMAP => mem::munmap(a[0], a[1]),
            // There is no program break: allocators map memory instead.
            nr::BRK => Ok(0),
            nr::MREMAP | nr::MINCORE => Err(ENOSYS),
            nr::MADVISE => mem::madvise(a[0], a[1], a[2] as u32),
            nr::MSYNC | nr::MLOCK | nr::MUNLOCK | nr::MLOCKALL | nr::MUNLOCKALL => Ok(0),
            nr::RT_SIGACTION => signal::rt_sigaction(a[0] as u32, a[1], a[2], a[3]),
            nr::RT_SIGPROCMASK => signal::rt_sigprocmask(a[0] as u32, a[1], a[2], a[3]),
            nr::RT_SIGPENDING => signal::rt_sigpending(a[0]),
            nr::RT_SIGSUSPEND => signal::rt_sigsuspend(a[0]),
            nr::RT_SIGTIMEDWAIT => signal::rt_sigtimedwait(a[0], a[1], a[2]),
            nr::RT_SIGQUEUEINFO => signal::sigqueue(fd0, 0, a[1] as u32, a[2]),
            nr::RT_TGSIGQUEUEINFO => signal::sigqueue(fd0, a[1] as i32, a[2] as u32, a[3]),
            nr::GETITIMER => timer::getitimer(a[0] as u32, a[1]),
            nr::SETITIMER => timer::setitimer(a[0] as u32, a[1], a[2]),
            nr::TIMER_CREATE => timer::timer_create(a[0] as u32, a[1], a[2]),
            nr::TIMER_SETTIME => timer::timer_settime(fd0, a[1] as u32, a[2], a[3]),
            nr::TIMER_GETTIME => timer::timer_gettime(fd0, a[1]),
            nr::TIMER_GETOVERRUN => timer::timer_getoverrun(fd0),
            nr::TIMER_DELETE => timer::timer_delete(fd0),
            nr::SIGALTSTACK => signal::sigaltstack(a[1]),
            nr::IOCTL => io::ioctl(fd0, a[1] as u32, a[2]),
            nr::PREAD64 => io::pread(fd0, a[1], a[2], a[3] as i64),
            nr::PWRITE64 => io::pwrite(fd0, a[1], a[2], a[3] as i64),
            nr::READV => io::readv(fd0, a[1], a[2], None),
            nr::WRITEV => io::writev(fd0, a[1], a[2], None),
            nr::PREADV => io::readv(fd0, a[1], a[2], Some(a[3] as i64)),
            nr::PWRITEV => io::writev(fd0, a[1], a[2], Some(a[3] as i64)),
            nr::PREADV2 => io::preadv2(fd0, a[1], a[2], a[3] as i64, a[5] as u32),
            nr::PWRITEV2 => io::pwritev2(fd0, a[1], a[2], a[3] as i64, a[5] as u32),
            // Only the newer call has flags.
            nr::FACCESSAT => fs::faccessat(fd0, a[1], a[2] as u32, 0),
            nr::FACCESSAT2 => fs::faccessat(fd0, a[1], a[2] as u32, a[3] as u32),
            nr::PIPE2 => io::pipe2(a[0], a[1] as u32),
            nr::SOCKETPAIR => socket::socketpair(a[0], a[1], a[2], a[3]),
            nr::SOCKET => socket::socket(a[0], a[1], a[2]),
            nr::BIND => socket::bind(fd0, a[1], a[2]),
            nr::CONNECT => socket::connect(fd0, a[1], a[2]),
            nr::LISTEN => socket::listen(fd0, a[1] as i32),
            nr::ACCEPT => socket::accept4(fd0, a[1], a[2], 0),
            nr::ACCEPT4 => socket::accept4(fd0, a[1], a[2], a[3] as u32),
            nr::GETSOCKNAME => socket::name(fd0, a[1], a[2], false),
            nr::GETPEERNAME => socket::name(fd0, a[1], a[2], true),
            nr::SETSOCKOPT => socket::setsockopt(fd0, a[1] as u32, a[2] as u32, a[3], a[4]),
            nr::GETSOCKOPT => socket::getsockopt(fd0, a[1] as u32, a[2] as u32, a[3], a[4]),
            nr::SENDTO => socket::sendto(fd0, a[1], a[2], a[3] as u32, a[4], a[5]),
            nr::RECVFROM => socket::recvfrom(fd0, a[1], a[2], a[3] as u32, a[4], a[5]),
            nr::SENDMSG => socket::sendmsg(fd0, a[1], a[2] as u32),
            nr::RECVMSG => socket::recvmsg(fd0, a[1], a[2] as u32),
            nr::SENDMMSG => socket::sendmmsg(fd0, a[1], a[2], a[3] as u32),
            nr::RECVMMSG => socket::recvmmsg(fd0, a[1], a[2], a[3] as u32, deadline_ts(a[4])?),
            nr::SHUTDOWN => socket::shutdown(fd0, a[1] as u32),
            nr::EPOLL_CREATE1 => epoll::epoll_create1(a[0] as u32),
            nr::EPOLL_CTL => epoll::epoll_ctl(fd0, a[1] as u32, a[2] as i32, a[3]),
            nr::EPOLL_PWAIT => {
                let (deadline, mask) = (epoll::deadline_ms(a[3] as i32), sigmask(a[4], a[5])?);
                signal::with_mask(mask, || epoll::epoll_wait(fd0, a[1], a[2] as i32, deadline))
            }
            nr::EPOLL_PWAIT2 => {
                let (deadline, mask) = (deadline_ts(a[3])?, sigmask(a[4], a[5])?);
                signal::with_mask(mask, || epoll::epoll_wait(fd0, a[1], a[2] as i32, deadline))
            }
            nr::EVENTFD2 => eventfd::eventfd2(a[0] as u32, a[1] as u32),
            nr::TIMERFD_CREATE => timerfd::create(a[0] as u32, a[1] as u32),
            nr::TIMERFD_SETTIME => timerfd::settime(a[0] as i32, a[1] as u32, a[2], a[3]),
            nr::TIMERFD_GETTIME => timerfd::gettime(a[0] as i32, a[1]),
            nr::MEMFD_CREATE => memfd::memfd_create(a[0], a[1] as u32),
            nr::PIDFD_OPEN => process::pidfd_open(fd0, a[1] as u32),
            nr::SCHED_YIELD => {
                runtime::thread::yield_now();
                Ok(0)
            }
            nr::DUP => io::dup(fd0),
            nr::DUP3 => io::dup3(fd0, a[1] as i32, a[2] as u32, false),
            nr::CLOSE_RANGE => io::close_range(a[0] as u32, a[1] as u32, a[2] as u32),
            nr::NANOSLEEP => time::clock_nanosleep(clock::MONOTONIC, 0, a[0], a[1]),
            nr::CLOCK_NANOSLEEP => time::clock_nanosleep(a[0] as u32, a[1] as u32, a[2], a[3]),
            nr::GETPID | nr::GETPGID | nr::GETSID | nr::SETSID => Ok(process::pid() as usize),
            nr::GETTID => Ok(signal::current_tid() as usize),
            nr::GETPPID => Ok(process::ppid() as usize),
            nr::SETPGID => Ok(0),
            nr::GETUID | nr::GETEUID | nr::GETGID | nr::GETEGID => Ok(vfs::UID as usize),
            nr::SETUID | nr::SETGID => set_ids(&a[..1]),
            nr::SETREUID | nr::SETREGID => set_ids(&a[..2]),
            nr::SETRESUID | nr::SETRESGID => set_ids(&a[..3]),
            nr::GETRESUID | nr::GETRESGID => {
                for p in &a[..3] {
                    user::write(*p, vfs::UID)?;
                }
                Ok(0)
            }
            nr::GETGROUPS => {
                if a[0] > 0 {
                    user::write(a[1], vfs::UID)?;
                }
                Ok(1)
            }
            nr::SETGROUPS => Err(EPERM),
            // A copy of this process (threads are made by `__clone`).
            nr::CLONE => crate::fork::clone(a[0]),
            nr::EXECVE => Err(ENOSYS),
            nr::EXIT => thread::exit_thread(),
            nr::EXIT_GROUP => process::exit(a[0] as i32),
            nr::WAIT4 => process::wait4(fd0, a[1], a[2] as u32, a[3]),
            nr::WAITID => process::waitid(a[0] as u32, a[1] as i32, a[2], a[3] as u32),
            nr::KILL => process::kill(fd0, a[1] as u32),
            nr::TKILL => signal::send_to_thread(fd0, a[1] as u32),
            nr::TGKILL if fd0 == process::pid() => signal::send_to_thread(a[1] as i32, a[2] as u32),
            nr::TGKILL => Err(ESRCH),
            nr::UNAME => system::uname(a[0]),
            // The machine's names are the system's: no program changes them.
            nr::SETHOSTNAME | nr::SETDOMAINNAME => Err(EPERM),
            nr::FCNTL => io::fcntl(fd0, a[1] as u32, a[2]),
            nr::FLOCK => lock::flock(fd0, a[1] as u32),
            nr::FSYNC | nr::FDATASYNC => io::fsync(fd0),
            nr::SYNC_FILE_RANGE => io::sync_file_range(fd0, a[1] as i64, a[2] as i64, a[3] as u32),
            nr::SYNC => io::sync(),
            nr::SYNCFS => io::syncfs(fd0),
            // Advice: taken as given.
            nr::FADVISE64 | nr::READAHEAD => fd::get(fd0).map(|_| 0),
            nr::TRUNCATE => fs::truncate(a[0], a[1] as i64),
            nr::FTRUNCATE => io::ftruncate(fd0, a[1] as i64),
            nr::FALLOCATE => fallocate(fd0, a[1] as u32, a[2] as i64, a[3] as i64),
            nr::GETDENTS64 => fs::getdents64(fd0, a[1], a[2]),
            nr::GETCWD => fs::getcwd(a[0], a[1]),
            nr::CHDIR => fs::chdir(a[0]),
            nr::FCHDIR => fs::fchdir(fd0),
            nr::RENAMEAT => fs::renameat(fd0, a[1], a[2] as i32, a[3], 0),
            nr::RENAMEAT2 => fs::renameat(fd0, a[1], a[2] as i32, a[3], a[4] as u32),
            nr::MKDIRAT => fs::mkdirat(fd0, a[1], a[2] as u32),
            nr::UNLINKAT => fs::unlinkat(fd0, a[1], a[2] as u32),
            nr::LINKAT => fs::linkat(fd0, a[1], a[2] as i32, a[3], a[4] as u32),
            nr::SYMLINKAT => fs::symlinkat(a[0], a[1] as i32, a[2]),
            // Veda has no device nodes to make.
            nr::MKNODAT => Err(EPERM),
            nr::READLINKAT => fs::readlinkat(fd0, a[1], a[2], a[3]),
            // As with `faccessat`.
            nr::FCHMODAT => fs::fchmodat(fd0, a[1], a[2] as u32, 0),
            nr::FCHMODAT2 => fs::fchmodat(fd0, a[1], a[2] as u32, a[3] as u32),
            nr::FCHOWNAT => fs::fchownat(fd0, a[1], a[2] as u32, a[3] as u32, a[4] as u32),
            nr::FCHMOD => fs::fchmod(fd0, a[1] as u32),
            nr::FCHOWN => fs::fchown(fd0, a[1] as u32, a[2] as u32),
            nr::UMASK => Ok(vfs::set_umask(a[0] as u32) as usize),
            nr::UTIMENSAT => fs::utimensat(fd0, a[1], a[2], a[3] as u32),
            nr::STATFS => fs::statfs(a[0], a[1]),
            nr::FSTATFS => fs::fstatfs(fd0, a[1]),
            nr::GETTIMEOFDAY => time::gettimeofday(a[0]),
            nr::CLOCK_GETTIME => time::clock_gettime(a[0] as u32, a[1]),
            nr::CLOCK_GETRES => time::clock_getres(a[0] as u32, a[1]),
            nr::TIMES => time::times(a[0]),
            nr::GETRLIMIT => system::prlimit(0, a[0] as u32, 0, a[1]),
            nr::SETRLIMIT => system::prlimit(0, a[0] as u32, a[1], 0),
            nr::PRLIMIT64 => system::prlimit(fd0, a[1] as u32, a[2], a[3]),
            nr::GETRUSAGE => process::getrusage(fd0, a[1]),
            nr::SYSINFO => system::sysinfo(a[0]),
            nr::PRCTL => system::prctl(a[0] as u32, a[1]),
            nr::FUTEX => thread::futex(a[0], a[1] as u32, a[2] as u32, a[3], a[4], a[5] as u32),
            nr::SET_TID_ADDRESS => thread::set_tid_address(a[0]),
            nr::SET_ROBUST_LIST => Ok(0),
            nr::SCHED_GETAFFINITY => sched::sched_getaffinity(a[0] as i32, a[1], a[2]),
            nr::SCHED_SETAFFINITY => sched::sched_setaffinity(a[0] as i32, a[1], a[2]),
            nr::SCHED_GETSCHEDULER => sched::sched_getscheduler(a[0] as i32),
            nr::SCHED_GETPARAM => sched::sched_getparam(a[0] as i32, a[1]),
            nr::SCHED_SETSCHEDULER => sched::sched_setscheduler(a[0] as i32, Some(a[1] as u32), a[2]),
            nr::SCHED_SETPARAM => sched::sched_setscheduler(a[0] as i32, None, a[1]),
            nr::SCHED_GET_PRIORITY_MAX => sched::priority_range(a[0] as u32).map(|(_, max)| max as usize),
            nr::SCHED_GET_PRIORITY_MIN => sched::priority_range(a[0] as u32).map(|(min, _)| min as usize),
            nr::GETPRIORITY => sched::getpriority(a[0] as u32, a[1] as u32),
            nr::SETPRIORITY => sched::setpriority(a[0] as u32, a[1] as u32, a[2] as i32),
            nr::GETCPU => {
                for p in &a[..2] {
                    if *p != 0 {
                        user::write(*p, 0u32)?;
                    }
                }
                Ok(0)
            }
            nr::GETRANDOM => system::getrandom(a[0], a[1], a[2] as u32),
            nr::STATX => fs::statx(fd0, a[1], a[2] as u32, a[3] as u32, a[4]),
            nr::MEMBARRIER => mem::membarrier(a[0] as u32, a[1] as u32),
            // musl does without it.
            nr::RSEQ => Err(ENOSYS),
            _ => unsupported(n),
        }
    }
}
