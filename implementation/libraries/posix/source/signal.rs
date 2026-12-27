// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Signals, and the threads they are for.
//!
//! The layer keeps what Linux's kernel keeps of signals: the dispositions
//! (per process), each thread's mask and pending signals, the signals
//! pending for the process while every thread blocks them, and what each
//! pending signal says of itself (`siginfo_t`: who sent it, a timer's
//! value). A signal comes from the process itself (`raise`, `kill` of its
//! own process, `pthread_kill`, `SIGPIPE`, its timers: `crate::timer`) or
//! from another process, by way of the kernel, which keeps it among the
//! process's incoming signals until a thread takes them ([`take_incoming`]).
//! As on Linux, a signal for the process goes to a thread that does not
//! block it (the one that takes it, if it may; else one that waits for it,
//! `sigwait`; else any), and stays pending for the process while every
//! thread blocks it; a signal ignored when it comes is dropped, unless
//! blocked.
//!
//! A thread is interrupted when a signal becomes one it is to act on
//! (`crate::interrupt`): it runs the handler, or the default action, as its
//! system call returns, or at once if it runs the program's code, with the
//! signal and the handler's mask blocked meanwhile; a blocking call the
//! signal ended returns what it did, or `EINTR`, or starts again after the
//! handlers if each had `SA_RESTART` ([`returning`]). Handlers get the
//! registers of the code they interrupted (as their `ucontext_t`), and
//! where it resumes is what they leave there. A default action ends the
//! process (as the signal ends it: its parent's wait status says so) or
//! does nothing; nothing stops a process (`SIGSTOP`, `SIGTSTP`...).
//!
//! A thread is known by its thread pointer
//! (`architecture::thread_pointer`), unique while the thread lives, and has
//! a thread id, unique among the process's live threads: the main thread's
//! is the process id, as on Linux, and the others' are handed out as they
//! start ([`thread_created`]) and free again once they end
//! ([`thread_exited`]).

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::ThreadState as Registers;
use runtime::object::Process;
use runtime::sync::Mutex;

use crate::architecture::signal as arch;
use crate::error::SysResult;
use crate::linux::errno::{EAGAIN, EINTR, EINVAL, EPERM, ERESTARTSYS, ESRCH};
use crate::linux::{Sigaction, Siginfo, Timespec, sig, ucontext};
use crate::{interrupt, process, thread, time, user};

/// Thread ids are below this: the C library keeps flags in the high bits of
/// the words that hold them (a mutex's owner).
const TID_LIMIT: i32 = 1 << 30;

/// Where [`State::infos`] keeps what the signals pending for the process
/// say (no thread has this thread pointer).
const PROCESS: usize = usize::MAX;

/// A thread's id, name and signal state.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
struct ThreadState {
    /// 0 for a thread this layer has not met (the main thread before the
    /// C library set up thread-local storage).
    tid: i32,
    /// The name it gave itself (`PR_SET_NAME`), NUL-padded, or one it was
    /// given by the thread that created it: none (all zeros) is the
    /// process's.
    name: [u8; THREAD_NAME_SIZE],
    mask: u64,
    pending: u64,
    /// The mask it goes back to once a handler has run, which a call that
    /// waits with a mask of its own sets (`sigsuspend`, `ppoll`): the
    /// handler runs with that call's mask, and restores this one.
    saved_mask: Option<u64>,
    /// Signals it waits for (`sigtimedwait`), blocked as they are: one that
    /// comes is its.
    waiting: u64,
}

impl ThreadState {
    /// The pending signals it does not block.
    fn ready(&self) -> u64 {
        self.pending & !self.mask
    }

    /// Whether signal `s` would be its: it does not block it, or waits for
    /// it.
    fn wants(&self, s: u32) -> bool {
        (!self.mask | self.waiting) & bit(s) != 0
    }
}

/// What a pending signal says of itself (`siginfo_t`).
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    /// `si_code`: who sent it, and how (`sig::SI_USER`, ...).
    pub code: i32,
    /// The process that sent it (`kill`, `sigqueue`), or a timer's id.
    pub pid: i32,
    /// A timer's expirations it stands for, beyond the first.
    pub overrun: i32,
    /// `sigqueue`'s or a timer's value.
    pub value: u64,
    /// For a fault, the address it was at (`si_addr`).
    pub addr: Option<u64>,
    /// For a child's end (`SIGCHLD`), its exit status or signal
    /// (`si_status`).
    pub status: Option<i32>,
}

impl Info {
    /// What `kill` from process `pid` (this one, or another) says.
    pub fn user(pid: i32) -> Info {
        Info { code: sig::SI_USER, pid, ..Info::default() }
    }

    /// What `tkill`, `tgkill` and `raise` say.
    pub fn tkill() -> Info {
        Info { code: sig::SI_TKILL, pid: process::pid(), ..Info::default() }
    }

    /// The `siginfo_t` of signal `s`.
    pub fn siginfo(&self, s: u32) -> Siginfo {
        let mut info = Siginfo { signo: s as i32, code: self.code, pid: self.pid, ..Siginfo::default() };
        if let Some(addr) = self.addr {
            // `si_addr`, where a sender's id and user are.
            (info.pid, info.uid) = (addr as u32 as i32, (addr >> 32) as u32);
            return info;
        }
        if let Some(status) = self.status {
            (info.uid, info.status) = (crate::vfs::UID, status);
            return info;
        }
        if self.code == sig::SI_TIMER {
            // `si_timerid` and `si_overrun`, where a sender's id is.
            info.uid = self.overrun as u32;
        } else {
            info.uid = crate::vfs::UID;
        }
        if matches!(self.code, sig::SI_TIMER | sig::SI_QUEUE) {
            info.set_value(self.value);
        }
        info
    }
}

/// How a signal is aimed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    /// At one thread (`pthread_kill`, a timer's `SIGEV_THREAD_ID`).
    Thread(usize),
    /// At the process, preferably at this thread, if it may take it (the
    /// one that sends it, or takes it from the kernel).
    Process(Option<usize>),
}

struct State {
    actions: [Sigaction; sig::NSIG as usize],
    /// The threads that are processes of their own, sharing this one's
    /// memory (children `vfork` made, `crate::own`): they take none of the
    /// process's signals, and have dispositions of their own unless they
    /// share its (`None`).
    apart: BTreeMap<usize, Option<[Sigaction; sig::NSIG as usize]>>,
    /// Threads by thread pointer.
    threads: BTreeMap<usize, ThreadState>,
    /// Thread pointers by thread id.
    tids: BTreeMap<i32, usize>,
    /// Where the search for a free thread id starts.
    next_tid: i32,
    /// The main thread's thread pointer (0 before it has one), which takes
    /// a signal for the process that no thread sends, if it may.
    main: usize,
    /// Signals pending for the process: every thread blocked them as they
    /// came.
    pending: u64,
    /// What each pending signal says, by thread pointer ([`PROCESS`] for
    /// the process's) and signal.
    infos: BTreeMap<(usize, u32), Info>,
    /// Tells a thread whether it has signals ready (pending, not blocked):
    /// sets or clears the word `crate::interrupt` looks at as the thread
    /// leaves the layer.
    mark: fn(usize, bool),
}

static STATE: Mutex<State> = Mutex::new(State {
    actions: [Sigaction { handler: sig::DFL, flags: 0, restorer: 0, mask: 0 }; sig::NSIG as usize],
    apart: BTreeMap::new(),
    threads: BTreeMap::new(),
    tids: BTreeMap::new(),
    next_tid: 1,
    main: 0,
    pending: 0,
    infos: BTreeMap::new(),
    mark: interrupt::mark_ready,
});

/// Thread pointers exist (the C library has set up thread-local storage).
static THREADS_READY: AtomicBool = AtomicBool::new(false);

impl State {
    /// Changes thread `tp`'s state (a fresh one if it has none), keeping
    /// what tells it whether it has signals ready right.
    fn update<R>(&mut self, tp: usize, f: impl FnOnce(&mut ThreadState) -> R) -> R {
        let t = self.threads.entry(tp).or_default();
        let was = t.ready() != 0;
        let r = f(t);
        let is = t.ready() != 0;
        if was != is && tp != 0 {
            (self.mark)(tp, is);
        }
        r
    }

    /// Thread `tp`'s state, without making one.
    fn get(&self, tp: usize) -> ThreadState {
        self.threads.get(&tp).copied().unwrap_or_default()
    }

    /// Forgets thread `tp`: its state, its id, and its pending signals.
    fn forget(&mut self, tp: usize) {
        self.apart.remove(&tp);
        if let Some(t) = self.threads.remove(&tp)
            && self.tids.get(&t.tid) == Some(&tp)
        {
            self.tids.remove(&t.tid);
        }
        self.infos.retain(|&(owner, _), _| owner != tp);
    }

    /// A thread id that neither a live thread nor the process (`pid`) has:
    /// the first from where the last search ended (as Linux numbers them,
    /// after the process's), wrapping below [`TID_LIMIT`].
    fn free_tid(&mut self, pid: i32) -> Option<i32> {
        // Among this many consecutive ids, one is free.
        for _ in 0..self.tids.len() + 2 {
            let tid = self.next_tid;
            self.next_tid = if tid + 1 >= TID_LIMIT { 1 } else { tid + 1 };
            if tid != pid && !self.tids.contains_key(&tid) {
                return Some(tid);
            }
        }
        None
    }

    /// Thread `tp`'s disposition of signal `s`: its own, if it is a
    /// process of its own with dispositions of its own, else the process's.
    fn action(&self, tp: usize, s: u32) -> Sigaction {
        match self.apart.get(&tp) {
            Some(Some(own)) => own[s as usize],
            _ => self.actions[s as usize],
        }
    }

    /// [`State::action`], to change.
    fn action_mut(&mut self, tp: usize, s: u32) -> &mut Sigaction {
        match self.apart.get_mut(&tp) {
            Some(Some(own)) => &mut own[s as usize],
            _ => &mut self.actions[s as usize],
        }
    }

    /// Whether thread `tp` ignores signal `s`: by its disposition, or
    /// because its default action does nothing.
    fn ignores(&self, tp: usize, s: u32) -> bool {
        match self.action(tp, s).handler {
            sig::IGN => true,
            sig::DFL => !abi::posix_signal::ends_process(s as usize),
            _ => false,
        }
    }

    /// Whether thread `tp` is a process of its own ([`State::apart`]).
    fn is_apart(&self, tp: usize) -> bool {
        self.apart.contains_key(&tp)
    }

    /// Makes signal `s` pending for `target`, with what it says: returns
    /// the thread to interrupt, if any (one that is to act on it, or that
    /// waits for it). As on Linux, a signal ignored as it comes is dropped
    /// unless the thread it is for blocks it (until it is unblocked, which
    /// may find it handled); one for the process goes to the preferred
    /// thread if that may take it, else to a thread that waits for it, else
    /// to one that does not block it, and while every thread blocks it, it
    /// is the process's.
    fn generate(&mut self, s: u32, info: Info, target: Target) -> Option<usize> {
        // What a thread that is a process of its own sends its process is
        // its own.
        let target = match target {
            Target::Process(Some(tp)) if self.is_apart(tp) => Target::Thread(tp),
            t => t,
        };
        let tp = match target {
            Target::Thread(tp) => {
                if self.ignores(tp, s) && self.get(tp).mask & bit(s) == 0 {
                    return None;
                }
                Some(tp)
            }
            Target::Process(prefer) => {
                let receiver = prefer
                    .or(Some(self.main))
                    .filter(|tp| *tp != 0 && self.threads.contains_key(tp) && !self.is_apart(*tp));
                let blocked = receiver.is_some_and(|tp| self.get(tp).mask & bit(s) != 0);
                if self.ignores(self.main, s) && !blocked {
                    return None;
                }
                let apart = &self.apart;
                let mine = || self.threads.iter().filter(|(tp, _)| !apart.contains_key(*tp));
                receiver
                    .filter(|&tp| self.get(tp).wants(s))
                    .or_else(|| mine().find(|(_, t)| t.waiting & bit(s) != 0).map(|(&tp, _)| tp))
                    .or_else(|| mine().find(|(_, t)| t.mask & bit(s) == 0).map(|(&tp, _)| tp))
            }
        };
        let Some(tp) = tp else {
            if self.pending & bit(s) == 0 {
                self.pending |= bit(s);
                self.infos.insert((PROCESS, s), info);
            }
            return None;
        };
        // A signal pending is pending once (Linux queues only real-time
        // signals): the first keeps what it says, but that a timer's
        // expirations came meanwhile (its overruns).
        if self.get(tp).pending & bit(s) == 0 {
            self.update(tp, |t| t.pending |= bit(s));
            self.infos.insert((tp, s), info);
        } else if let Some(first) = self.infos.get_mut(&(tp, s))
            && first.code == sig::SI_TIMER
            && info.code == sig::SI_TIMER
            && first.pid == info.pid
        {
            first.overrun = first.overrun.saturating_add(1).saturating_add(info.overrun);
        }
        self.get(tp).wants(s).then_some(tp)
    }

    /// Gives thread `tp` the signals pending for the process that it does
    /// not block, or that it waits for (`want`).
    fn claim(&mut self, tp: usize, want: u64) {
        let claimed = self.pending & (!self.get(tp).mask | want);
        if claimed == 0 {
            return;
        }
        self.pending &= !claimed;
        for s in signals(claimed) {
            let info = self.infos.remove(&(PROCESS, s)).unwrap_or_default();
            self.infos.insert((tp, s), info);
        }
        self.update(tp, |t| t.pending |= claimed);
    }

    /// Takes the lowest pending signal of `set` from thread `tp`, with what
    /// it says.
    fn take(&mut self, tp: usize, set: u64) -> Option<(u32, Info)> {
        let s = self.update(tp, |t| {
            let found = t.pending & set;
            (found != 0).then(|| {
                let s = found.trailing_zeros() + 1;
                t.pending &= !bit(s);
                s
            })
        })?;
        Some((s, self.infos.remove(&(tp, s)).unwrap_or_default()))
    }

    /// Drops the signals ready for thread `tp` that are ignored now (their
    /// disposition changed since they came, or they were blocked then).
    fn drop_ignored(&mut self, tp: usize) {
        let ignored = signals(self.get(tp).ready()).filter(|&s| self.ignores(tp, s)).fold(0, |set, s| set | bit(s));
        if ignored != 0 {
            self.update(tp, |t| t.pending &= !ignored);
            self.infos.retain(|&(owner, s), _| owner != tp || ignored & bit(s) == 0);
        }
    }
}

/// The signals of a set, lowest first.
fn signals(set: u64) -> impl Iterator<Item = u32> {
    (1..sig::NSIG).filter(move |&s| set & bit(s) != 0)
}

/// The calling thread's thread pointer (0 before there are any).
fn current() -> usize {
    if !THREADS_READY.load(Ordering::Acquire) {
        return 0;
    }
    crate::architecture::thread_pointer()
}

/// Whether the C library has set up thread-local storage: what the
/// layer's word for each thread needs.
pub fn threads_are_ready() -> bool {
    THREADS_READY.load(Ordering::Acquire)
}

/// From now on threads have thread pointers: the calling thread, the main
/// one, gets the process id for its thread id.
pub fn threads_ready() {
    THREADS_READY.store(true, Ordering::Release);
    let (tp, pid) = (current(), process::pid());
    let mut st = STATE.lock();
    // What was recorded before thread pointers existed is the main thread's.
    let early = st.threads.get(&0).copied().unwrap_or_default();
    st.forget(0);
    st.update(tp, |t| *t = ThreadState { tid: pid, ..early });
    st.tids.insert(pid, tp);
    st.main = tp;
    st.next_tid = if pid + 1 >= TID_LIMIT { 1 } else { pid + 1 };
}

/// A thread with thread pointer `tp` is about to start: its id, and a fresh
/// state with the creating thread's mask and name (as a thread inherits
/// them on Linux). `EAGAIN` if no id is free.
pub fn thread_created(tp: usize) -> Result<i32, isize> {
    let me = current();
    let pid = process::pid();
    let mut st = STATE.lock();
    // A thread that had this pointer has ended.
    st.forget(tp);
    let tid = st.free_tid(pid).ok_or(EAGAIN)?;
    let ThreadState { mask, name, .. } = st.get(me);
    st.update(tp, |t| *t = ThreadState { tid, mask, name, ..Default::default() });
    st.tids.insert(tid, tp);
    Ok(tid)
}

/// The thread [`thread_created`] made ready for `tp` did not start.
pub fn thread_not_started(tp: usize) {
    STATE.lock().forget(tp);
}

/// The calling thread is ending: its id is free again, its state gone, and
/// with it the signals pending for it alone (as on Linux).
pub fn thread_exited() {
    let tp = current();
    let mut st = STATE.lock();
    st.forget(tp);
    if st.main == tp {
        st.main = 0;
    }
}

/// What a process `fork` makes has of the signals' state (`crate::fork`):
/// the dispositions, and the calling thread's mask and name.
pub struct Copy {
    actions: [Sigaction; sig::NSIG as usize],
    thread: ThreadState,
}

/// The signals' state, as a process `fork` is about to make has it.
pub fn fork_copy() -> Copy {
    let tp = current();
    let st = STATE.lock();
    Copy { actions: st.actions, thread: st.get(tp) }
}

/// In a process `fork` made, whose one thread is the calling one, now its
/// main thread, of id `pid`: the dispositions and that thread's mask and
/// name are the original's ([`fork_copy`]), no signal is pending (as on
/// Linux), and no other thread is known. Nothing is ready for the thread,
/// nor was an interruption of it put off: the kernel interrupted no thread
/// of this process yet.
///
/// # Safety
/// As `runtime::sync::Mutex::reset_after_fork`: in the copy, before it has
/// another thread.
pub unsafe fn forked(copy: Copy, pid: i32) {
    let tp = current();
    let thread = ThreadState { tid: pid, name: copy.thread.name, mask: copy.thread.mask, ..ThreadState::default() };
    let state = State {
        actions: copy.actions,
        apart: BTreeMap::new(),
        threads: BTreeMap::from([(tp, thread)]),
        tids: BTreeMap::from([(pid, tp)]),
        next_tid: if pid + 1 >= TID_LIMIT { 1 } else { pid + 1 },
        main: tp,
        pending: 0,
        infos: BTreeMap::new(),
        mark: interrupt::mark_ready,
    };
    // SAFETY: per the caller.
    unsafe { STATE.reset_after_fork(state) };
    STOPPING.store(false, Ordering::Release);
    arch::clear_word(interrupt::READY | interrupt::DEFERRED);
}

/// The calling thread's id.
pub fn current_tid() -> i32 {
    let tid = STATE.lock().get(current()).tid;
    if tid != 0 { tid } else { process::pid() }
}

/// How many bytes a thread's name takes, its NUL with them (Linux's
/// `TASK_COMM_LEN`).
pub const THREAD_NAME_SIZE: usize = 16;

/// The calling thread's name, NUL-padded, if it or the thread that created
/// it gave it one (`PR_SET_NAME`).
pub fn thread_name() -> Option<[u8; THREAD_NAME_SIZE]> {
    let name = STATE.lock().get(current()).name;
    (name != [0; THREAD_NAME_SIZE]).then_some(name)
}

/// Names the calling thread `name` (cut to fit, as Linux cuts it, with its
/// NUL).
pub fn set_thread_name(name: &[u8]) {
    let mut padded = [0u8; THREAD_NAME_SIZE];
    let n = name.iter().position(|&b| b == 0).unwrap_or(name.len()).min(THREAD_NAME_SIZE - 1);
    padded[..n].copy_from_slice(&name[..n]);
    let tp = current();
    STATE.lock().update(tp, |t| t.name = padded);
}

fn bit(s: u32) -> u64 {
    1 << (s - 1)
}

/// Signals that can be neither caught, ignored nor blocked.
const UNCATCHABLE: u64 = (1 << (sig::KILL - 1)) | (1 << (sig::STOP - 1));

fn valid(s: u32) -> bool {
    (1..sig::NSIG).contains(&s)
}

/// Interrupts the threads `tps` (their thread pointers): for each, a signal
/// it is to act on, or waits for, came.
fn interrupt_threads(st: &State, tps: impl IntoIterator<Item = usize>) -> Vec<i32> {
    tps.into_iter().filter(|&tp| tp != 0).map(|tp| st.get(tp).tid).filter(|&tid| tid != 0).collect()
}

/// Has the threads with ids `tids` act on what came for them (after the
/// lock is let go: interrupting one takes the threads' handles).
fn poke(tids: Vec<i32>) {
    for tid in tids {
        thread::interrupt(tid);
    }
}

pub unsafe fn rt_sigaction(s: u32, act: usize, old: usize, size: usize) -> SysResult {
    if !valid(s) || size != 8 {
        return Err(EINVAL);
    }
    let new: Option<Sigaction> = if act != 0 {
        // SAFETY: the program passed a sigaction.
        Some(unsafe { user::read(act)? })
    } else {
        None
    };
    if new.is_some() && bit(s) & UNCATCHABLE != 0 {
        return Err(EINVAL);
    }
    let prev = {
        let me = current();
        let mut st = STATE.lock();
        let prev = st.action(me, s);
        if let Some(a) = new {
            *st.action_mut(me, s) = a;
            // Ignoring a pending signal discards it, blocked or not: of the
            // threads whose disposition it is.
            if st.ignores(me, s) {
                let own = matches!(st.apart.get(&me), Some(Some(_)));
                let threads: Vec<usize> =
                    st.threads.keys().copied().filter(|&tp| if own { tp == me } else { !st.is_apart(tp) }).collect();
                for tp in &threads {
                    st.update(*tp, |t| t.pending &= !bit(s));
                }
                if !own {
                    st.pending &= !bit(s);
                }
                st.infos.retain(|&(owner, signal), _| {
                    signal != s || !(threads.contains(&owner) || owner == PROCESS && !own)
                });
            }
        }
        prev
    };
    if old != 0 {
        // SAFETY: as above.
        unsafe { user::write(old, prev)? };
    }
    Ok(0)
}

/// Sets the calling thread's mask (`how` as `sigprocmask` has it) to
/// `new`, if given; returns the one it had. Signals pending for the process
/// that it no longer blocks become its own.
fn set_mask(how: u32, new: Option<u64>) -> Result<u64, isize> {
    let tp = current();
    let mut st = STATE.lock();
    let prev = st.update(tp, |t| {
        let prev = t.mask;
        if let Some(v) = new {
            t.mask = match how {
                sig::BLOCK => prev | v,
                sig::UNBLOCK => prev & !v,
                sig::SETMASK => v,
                _ => return Err(EINVAL),
            } & !UNCATCHABLE;
        }
        Ok(prev)
    })?;
    st.claim(tp, 0);
    Ok(prev)
}

pub unsafe fn rt_sigprocmask(how: u32, set: usize, old: usize, size: usize) -> SysResult {
    if size != 8 {
        return Err(EINVAL);
    }
    let new = if set != 0 {
        // SAFETY: the program passed a sigset.
        Some(unsafe { user::read::<u64>(set)? })
    } else {
        None
    };
    let prev = set_mask(how, new)?;
    if old != 0 {
        // SAFETY: as above.
        unsafe { user::write(old, prev)? };
    }
    // What it unblocked runs as the call returns.
    Ok(0)
}

pub unsafe fn rt_sigpending(set: usize) -> SysResult {
    let pending = {
        let st = STATE.lock();
        st.get(current()).pending | st.pending
    };
    // SAFETY: the program passed a sigset.
    unsafe { user::write(set, pending)? };
    Ok(0)
}

/// Sends signal `s` to the calling thread (`SIGPIPE`, `raise`): it acts on
/// it as its system call returns.
pub fn raise(s: u32) {
    if !valid(s) {
        return;
    }
    let tp = current();
    STATE.lock().generate(s, Info::tkill(), Target::Thread(tp));
}

/// Takes the signals other processes sent this one from the kernel, and
/// makes each pending as `kill` from the process that sent it would (the
/// calling thread taking those it may): what a thread does when it is
/// interrupted, and has put off.
pub fn take_incoming() {
    interrupt::taking_incoming();
    let mut sent = abi::SentSignals::default();
    let taken = runtime::sys::call(abi::nr::SIGNAL_TAKE, [&raw mut sent as usize, 0, 0, 0, 0, 0]);
    if !matches!(taken, Ok(n) if n > 0) {
        return;
    }
    let me = current();
    let mut st = STATE.lock();
    let mut woken = Vec::new();
    for s in signals(sent.set) {
        let info = Info::user(process::pid_of(sent.senders[s as usize - 1]));
        woken.extend(st.generate(s, info, Target::Process(Some(me))).filter(|&tp| tp != me));
    }
    let tids = interrupt_threads(&st, woken);
    drop(st);
    poke(tids);
}

/// Whether every thread's blocking call is to end, as a host replaces the
/// program (`crate::host::stop_others`).
static STOPPING: AtomicBool = AtomicBool::new(false);

/// Has every blocking call that is interrupted end, while `on`.
pub fn set_stopping(on: bool) {
    STOPPING.store(on, Ordering::Release);
}

/// Whether the calling thread, interrupted in a wait, has a signal to act
/// on (or one it waits for, `sigtimedwait`), after taking what other
/// processes sent: then the blocking call it is in ends; else the wait goes
/// on. Ready signals now ignored are dropped. Every one ends while a host
/// has its threads end ([`set_stopping`]).
pub fn interrupted() -> bool {
    if STOPPING.load(Ordering::Acquire) {
        return true;
    }
    take_incoming();
    let tp = current();
    let mut st = STATE.lock();
    st.drop_ignored(tp);
    let t = st.get(tp);
    t.ready() != 0 || t.pending & t.waiting != 0 || st.pending & t.waiting != 0
}

/// What delivering the signals ready for a thread came to.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Delivered {
    /// Handlers that ran.
    pub handlers: usize,
    /// Whether each that ran had `SA_RESTART`.
    pub restart: bool,
    /// Whether a handler changed where the thread resumes (or what with).
    pub redirected: bool,
}

/// A signal the calling thread is to act on now ([`take_next`]).
#[derive(Debug, Clone, Copy)]
pub struct Next {
    pub signal: u32,
    /// What it says of itself.
    pub info: Info,
    /// Its disposition as it was taken (before `SA_RESETHAND` reset it).
    pub action: Sigaction,
    /// The mask its handler leaves the thread with as it returns (its
    /// context's, which the handler may change): the thread's, or one a
    /// call that waits with a mask of its own set aside, for the first
    /// handler.
    pub restore: u64,
}

/// Takes the calling thread's next ready signal, lowest first, with what
/// it says and what is to be done of it: what acting on a signal begins
/// with (a timer's expirations taken, `SA_RESETHAND`, the mask a call set
/// aside). `None` once none is ready, the thread's mask then its own again
/// if a call had set it aside and no handler took it.
pub fn take_next() -> Option<Next> {
    let tp = current();
    let next = loop {
        let mut st = STATE.lock();
        st.claim(tp, 0);
        let ready = st.get(tp).ready();
        if ready == 0 {
            if let Some(m) = st.get(tp).saved_mask {
                st.update(tp, |t| {
                    t.mask = m;
                    t.saved_mask = None;
                });
                st.claim(tp, 0);
                continue;
            }
            return None;
        }
        let s = ready.trailing_zeros() + 1;
        let (_, info) = st.take(tp, bit(s)).unwrap_or_default();
        let action = st.action(tp, s);
        let handled = action.handler != sig::IGN && action.handler != sig::DFL;
        if handled && action.flags & sig::SA_RESETHAND != 0 {
            st.action_mut(tp, s).handler = sig::DFL;
        }
        // The mask a handler restores: one a call set aside, for the
        // first handler.
        let saved = if handled { st.update(tp, |t| t.saved_mask.take()) } else { None };
        let restore = saved.unwrap_or(st.get(tp).mask);
        break Next { signal: s, info, action, restore };
    };
    if next.info.code == sig::SI_TIMER {
        crate::timer::taken(next.info.pid, next.info.overrun);
    }
    Some(next)
}

/// Blocks what a handler of signal `s` with disposition `a` runs with: the
/// signal, unless `SA_NODEFER`, and the handler's mask.
pub fn block_for_handler(s: u32, a: &Sigaction) {
    let tp = current();
    STATE.lock().update(tp, |t| {
        let mut block = a.mask;
        if a.flags & sig::SA_NODEFER == 0 {
            block |= bit(s);
        }
        t.mask = (t.mask | block) & !UNCATCHABLE;
    });
}

/// Sets the calling thread's mask to `mask` (but the signals none blocks),
/// as a handler's context leaves it: those pending for the process that it
/// no longer blocks become its own.
pub fn restore_mask(mask: u64) {
    let tp = current();
    let mut st = STATE.lock();
    st.update(tp, |t| t.mask = mask & !UNCATCHABLE);
    st.claim(tp, 0);
}

/// Makes signal `s` pending for the calling thread as a fault of its own
/// raises it (`SIGSEGV`, `SIGILL`...): one it blocks or ignores is
/// unblocked and given its default action first, as Linux forces it, so
/// that a fault no handler takes ends the process.
pub fn force(s: u32, info: Info) {
    if !valid(s) {
        return;
    }
    let tp = current();
    let mut st = STATE.lock();
    let blocked = st.get(tp).mask & bit(s) != 0;
    if blocked || st.action(tp, s).handler == sig::IGN {
        st.action_mut(tp, s).handler = sig::DFL;
        st.update(tp, |t| t.mask &= !bit(s));
    }
    st.generate(s, info, Target::Thread(tp));
}

/// As [`force`], with the signal's default action whatever its
/// disposition: as Linux ends a thread whose handler for `SIGSEGV` cannot
/// be entered for `SIGSEGV` itself (`force_sigsegv`).
pub fn force_default(s: u32, info: Info) {
    if !valid(s) {
        return;
    }
    let tp = current();
    let mut st = STATE.lock();
    st.action_mut(tp, s).handler = sig::DFL;
    st.update(tp, |t| t.mask &= !bit(s));
    st.generate(s, info, Target::Thread(tp));
}

/// Acts on the calling thread's ready signals: runs their handlers, with
/// `context` the registers of the code they interrupted (as their
/// `ucontext_t` has them, and as they leave them), or the default action.
/// A mask a call set to wait with ([`ThreadState::saved_mask`]) is the
/// thread's again once the first handler has run, or at the end.
pub fn deliver(mut context: Option<&mut Registers>) -> Delivered {
    let tp = current();
    let mut done = Delivered { restart: true, ..Delivered::default() };
    loop {
        let Some(Next { signal: s, info, action, restore }) = take_next() else { return done };
        match action.handler {
            sig::IGN => {}
            sig::DFL => {
                if abi::posix_signal::ends_process(s as usize) {
                    process::exit_by_signal(s);
                }
            }
            _ => {
                let changed = call_handler(tp, s, &info, &action, restore, context.as_deref_mut());
                done.handlers += 1;
                done.restart &= action.flags & sig::SA_RESTART != 0;
                done.redirected |= changed;
            }
        }
    }
}

/// What a system call returns once the signals ready for the calling
/// thread are acted on (as a system call returns on Linux): its result
/// `r`, the caller's registers being `caller`; `again` carries the call
/// out anew. A blocking call a signal ended (`ERESTARTSYS`) starts again
/// once the handlers have run if each had `SA_RESTART`, or no handler ran
/// (nothing is to come of the signal), unless a handler sent the thread
/// elsewhere; else it ends with `EINTR`.
pub fn returning(mut r: SysResult, caller: &mut arch::Caller, mut again: impl FnMut() -> SysResult) {
    loop {
        let interrupted = r == Err(ERESTARTSYS);
        let shown = if interrupted { Err(EINTR) } else { r };
        caller.set_result(crate::error::encode(shown) as u64);
        if !has_ready() {
            if interrupted {
                // Nothing came of what interrupted it.
                r = again();
                continue;
            }
            return;
        }
        let done = act(caller);
        if interrupted && done.restart && !done.redirected {
            r = again();
            continue;
        }
        return;
    }
}

/// Acts on the calling thread's ready signals, if it has any, as its system
/// call returns to `caller`, whose registers the handlers see and may
/// change: what came after it looked as the call ended.
pub fn act_on_ready(caller: &mut arch::Caller) {
    if has_ready() {
        act(caller);
    }
}

/// [`deliver`]s with the caller's registers, which the handlers may change.
fn act(caller: &mut arch::Caller) -> Delivered {
    let before = caller.state();
    let mut regs = before;
    let mut done = deliver(Some(&mut regs));
    arch::redirected(&before, &mut regs);
    done.redirected |= regs != before;
    caller.resume(&regs);
    done
}

/// Whether the calling thread has signals ready, after taking those other
/// processes sent if it put that off: what a system call looks at as it
/// returns. Its word says whether either may be so, without the lock, as
/// every change of what is ready says it ([`State::mark`]): signals pending
/// for the process become a thread's only as it unblocks them, which
/// claims them, or as one is made ready.
pub fn has_ready() -> bool {
    if !threads_are_ready() || !interrupt::anything_to_do() {
        return false;
    }
    if interrupt::put_off() {
        take_incoming();
    }
    let tp = current();
    let mut st = STATE.lock();
    st.claim(tp, 0);
    st.drop_ignored(tp);
    let t = st.get(tp);
    t.ready() != 0 || t.saved_mask.is_some()
}

/// A signal handler's context (`ucontext_t`): the registers of the code it
/// interrupted (`uc_mcontext`, where it resumes), no signal stack, and the
/// mask to restore when it returns (`uc_sigmask`), which the handler may
/// change, as the C library's thread cancellation does.
#[repr(C, align(16))]
struct Context([u64; ucontext::SIZE.div_ceil(8)]);

impl Context {
    const MASK: usize = ucontext::SIGMASK / 8;

    fn new(registers: &Registers, mask: u64) -> Context {
        let mut c = Context([0; ucontext::SIZE.div_ceil(8)]);
        c.0[Self::MASK] = mask;
        c.0[ucontext::STACK_FLAGS / 8] = sig::SS_DISABLE as u64;
        // SAFETY: the 256 bytes of `uc_mcontext` are within the context.
        unsafe { arch::store_mcontext(registers, c.mcontext()) };
        c
    }

    fn mcontext(&mut self) -> *mut core::ffi::c_void {
        // SAFETY: within the context, whose size the architecture gives.
        unsafe { (self.0.as_mut_ptr() as *mut u8).add(ucontext::MCONTEXT).cast() }
    }

    fn mask(&self) -> u64 {
        self.0[Self::MASK]
    }

    /// The registers it holds, into `registers`.
    fn registers(&mut self, registers: &mut Registers) {
        // SAFETY: as in `mcontext`.
        unsafe { arch::load_mcontext(self.mcontext(), registers) };
    }
}

/// Runs a handler on this thread, outside the layer, with the signal (and
/// the handler's mask) blocked while it runs; `restore` is the mask it
/// leaves (its context's: the handler may change it), and `registers`
/// those of the code it interrupted (zeros if they are not known), which
/// it may change. Returns whether it changed them.
fn call_handler(
    tp: usize,
    s: u32,
    info: &Info,
    a: &Sigaction,
    restore: u64,
    registers: Option<&mut Registers>,
) -> bool {
    block_for_handler(s, a);
    let given = registers.as_ref().map_or(Registers::default(), |r| **r);
    let mut context = Context::new(&given, restore);
    if a.flags & sig::SA_SIGINFO != 0 {
        let mut siginfo = info.siginfo(s);
        // SAFETY: the program installed this three-argument handler.
        let f: extern "C" fn(i32, *mut Siginfo, *mut Context) = unsafe { core::mem::transmute(a.handler) };
        interrupt::outside_layer(|| f(s as i32, &mut siginfo, &mut context));
    } else {
        // SAFETY: the program installed this handler.
        let f: extern "C" fn(i32) = unsafe { core::mem::transmute(a.handler) };
        interrupt::outside_layer(|| f(s as i32));
    }
    let mut st = STATE.lock();
    st.update(tp, |t| t.mask = context.mask() & !UNCATCHABLE);
    st.claim(tp, 0);
    drop(st);
    let Some(registers) = registers else { return false };
    let mut left = given;
    context.registers(&mut left);
    let changed = left != given;
    *registers = left;
    changed
}

/// Waits, as a call that waits for a signal handler does (`pause`,
/// `sigsuspend`), until the calling thread has a signal to act on: it does
/// as the call returns, which then ends with `EINTR`.
fn wait_for_handler() -> SysResult {
    let tp = current();
    loop {
        {
            let mut st = STATE.lock();
            st.claim(tp, 0);
            st.drop_ignored(tp);
            if st.get(tp).ready() != 0 {
                return Err(EINTR);
            }
        }
        // Interrupted only with a signal to act on, which the next look
        // finds.
        let _ = interrupt::sleep_until(abi::DEADLINE_INFINITE);
    }
}

/// `pause` (x86-64's own system call: others have `ppoll`).
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
pub fn pause() -> SysResult {
    wait_for_handler()
}

/// Sleeps until `deadline` (monotonic ns) unless the calling thread has a
/// signal to act on first (it does as its call returns); returns whether it
/// had.
pub fn sleep_until(deadline: u64) -> bool {
    interrupt::sleep_until(deadline).is_err()
}

pub unsafe fn rt_sigsuspend(mask: usize) -> SysResult {
    // SAFETY: the program passed a sigset.
    let m: u64 = unsafe { user::read(mask)? };
    let tp = current();
    {
        let mut st = STATE.lock();
        st.update(tp, |t| {
            t.saved_mask = Some(t.mask);
            t.mask = m & !UNCATCHABLE;
        });
        st.claim(tp, 0);
    }
    // The handler runs with this mask as the call returns, and the thread's
    // own comes back after it.
    wait_for_handler()
}

/// Runs `call` (a wait: `ppoll`, `pselect6`, `epoll_pwait`) with the
/// calling thread's mask `mask`, if given: as `sigsuspend`, the handler of
/// a signal that ends it runs with that mask, and the thread's own comes
/// back afterwards; otherwise it is back as the call ends. A signal that
/// was pending, which the mask lets in, ends it too: `call` looks for one
/// before it waits ([`interrupt::to_act_on`]), as none interrupts it.
pub fn with_mask(mask: Option<u64>, call: impl FnOnce() -> SysResult) -> SysResult {
    let Some(m) = mask else { return call() };
    let tp = current();
    {
        let mut st = STATE.lock();
        st.update(tp, |t| {
            t.saved_mask = Some(t.mask);
            t.mask = m & !UNCATCHABLE;
        });
        st.claim(tp, 0);
    }
    let r = call();
    // Interrupted, the call ends with a signal ready, whose handler
    // restores the mask; else it is back now.
    let mut st = STATE.lock();
    if r != Err(EINTR) || st.get(tp).ready() == 0 {
        st.update(tp, |t| {
            if let Some(saved) = t.saved_mask.take() {
                t.mask = saved;
            }
        });
        st.claim(tp, 0);
    }
    r
}

/// `sigtimedwait`: takes a pending signal of `set`, waiting until `timeout`
/// (forever if there is none) for one; `EINTR` if a signal not of `set`
/// is to be acted on first (as the call returns).
pub unsafe fn rt_sigtimedwait(set: usize, info: usize, timeout: usize) -> SysResult {
    // SAFETY: the program passed a sigset.
    let want: u64 = unsafe { user::read::<u64>(set)? } & !UNCATCHABLE;
    let deadline = if timeout == 0 {
        abi::DEADLINE_INFINITE
    } else {
        // SAFETY: the program passed a timespec.
        let t: Timespec = unsafe { user::read(timeout)? };
        time::monotonic_ns().saturating_add(t.to_ns().ok_or(EINVAL)?)
    };
    let tp = current();
    let taken = loop {
        {
            // Waiting for them before looking: one that comes after is the
            // thread's.
            let mut st = STATE.lock();
            st.update(tp, |t| t.waiting = want);
            st.claim(tp, want);
            if let Some(found) = st.take(tp, want) {
                st.update(tp, |t| t.waiting = 0);
                break found;
            }
            st.drop_ignored(tp);
            if st.get(tp).ready() != 0 {
                st.update(tp, |t| t.waiting = 0);
                return Err(EINTR);
            }
        }
        if interrupt::sleep_until(deadline).is_ok() && time::monotonic_ns() >= deadline {
            let mut st = STATE.lock();
            st.update(tp, |t| t.waiting = 0);
            st.claim(tp, want);
            match st.take(tp, want) {
                Some(found) => break found,
                None => return Err(EAGAIN),
            }
        }
    };
    let (s, what) = taken;
    if what.code == sig::SI_TIMER {
        crate::timer::taken(what.pid, what.overrun);
    }
    if info != 0 {
        // SAFETY: the program passed a siginfo.
        unsafe { user::write(info, what.siginfo(s))? };
    }
    Ok(s as usize)
}

/// `kill` aimed at this process (signal 0: only whether it exists): it goes
/// to the calling thread if that does not block it (and is acted on as its
/// call returns), else to another as [`State::generate`] says. `SIGKILL`
/// ends the process.
pub fn send_self(s: u32) -> SysResult {
    send_self_with(s, Info::user(process::pid()))
}

/// [`send_self`], with what the signal says (a child's end, which a wait
/// for the child heard of: `process::wait_child`).
pub fn send_self_with(s: u32, info: Info) -> SysResult {
    if s == 0 {
        return Ok(0);
    }
    if !valid(s) {
        return Err(EINVAL);
    }
    if s == sig::KILL {
        process::exit_by_signal(s);
    }
    let me = current();
    let mut st = STATE.lock();
    let woken = st.generate(s, info, Target::Process(Some(me))).filter(|&tp| tp != me);
    let tids = interrupt_threads(&st, woken);
    drop(st);
    poke(tids);
    Ok(0)
}

/// Generates signal `s` for this process from inside the layer (a timer's,
/// from the timers' thread, which is no thread of the program's), with what
/// it says: it goes to a thread as [`State::generate`] says.
pub fn send_process(s: u32, info: Info) {
    let mut st = STATE.lock();
    let woken = st.generate(s, info, Target::Process(None));
    let tids = interrupt_threads(&st, woken);
    drop(st);
    poke(tids);
}

/// Generates signal `s` for thread `tid` of this process from inside the
/// layer (a timer's `SIGEV_THREAD_ID`, from the timers' thread, which has
/// no thread pointer); `false` if there is no such thread.
pub fn send_thread(tid: i32, s: u32, info: Info) -> bool {
    send_thread_from(0, tid, s, info)
}

/// [`send_thread`] from the thread whose thread pointer is `me` (0: none of
/// the program's), which acts on what it sends itself as its call returns.
fn send_thread_from(me: usize, tid: i32, s: u32, info: Info) -> bool {
    let mut st = STATE.lock();
    let Some(&tp) = st.tids.get(&tid) else { return false };
    let woken = st.generate(s, info, Target::Thread(tp)).filter(|&tp| tp != me);
    let tids = interrupt_threads(&st, woken);
    drop(st);
    poke(tids);
    true
}

/// `tkill` and `tgkill`: signal `s` (0: none, only whether the thread
/// exists) for thread `tid` of this process, which takes it as the module's
/// documentation says.
pub fn send_to_thread(tid: i32, s: u32) -> SysResult {
    send_to_thread_with(tid, s, Info::tkill())
}

fn send_to_thread_with(tid: i32, s: u32, info: Info) -> SysResult {
    if s != 0 && !valid(s) {
        return Err(EINVAL);
    }
    if !STATE.lock().tids.contains_key(&tid) {
        return Err(ESRCH);
    }
    if s == 0 {
        return Ok(0);
    }
    if s == sig::KILL {
        process::exit_by_signal(s);
    }
    if !send_thread_from(current(), tid, s, info) {
        return Err(ESRCH);
    }
    Ok(0)
}

/// `rt_sigqueueinfo` and `rt_tgsigqueueinfo` (`sigqueue`): signal `s` with
/// the value `info` carries, to this process (`tid` 0) or one of its
/// threads; another process gets the signal without it (`crate::process`).
pub unsafe fn sigqueue(pid: i32, tid: i32, s: u32, info: usize) -> SysResult {
    // SAFETY: the program passed a siginfo.
    let given: Siginfo = unsafe { user::read(info)? };
    // Only the kernel may say it sent a signal, as on Linux.
    if given.code >= 0 || given.code == sig::SI_TKILL {
        return Err(EPERM);
    }
    let what = Info { code: given.code, pid: process::pid(), value: given.value(), ..Info::default() };
    match (pid == process::pid(), tid) {
        (true, 0) => send_self_with(s, what),
        (true, tid) => send_to_thread_with(tid, s, what),
        (false, 0) => process::kill(pid, s),
        (false, _) => Err(ESRCH),
    }
}

/// The signals whose disposition is to be ignored, which a program it
/// starts inherits (handlers become the default there).
pub fn ignored() -> u64 {
    let me = current();
    let st = STATE.lock();
    (1..sig::NSIG).filter(|&s| st.action(me, s).handler == sig::IGN).fold(0, |set, s| set | bit(s))
}

/// The calling thread's mask, which a program it starts inherits.
pub fn current_mask() -> u64 {
    STATE.lock().get(current()).mask
}

/// What a program inherits from the one that started it: the signals to
/// ignore, and the main thread's (the caller's) mask.
pub fn inherit(ignored: u64, mask: u64) {
    let tp = current();
    let mut st = STATE.lock();
    for s in (1..sig::NSIG).filter(|&s| ignored & bit(s) & !UNCATCHABLE != 0) {
        st.actions[s as usize].handler = sig::IGN;
    }
    st.update(tp, |t| t.mask = mask & !UNCATCHABLE);
}

/// Gives every signal with a handler its default action again, as `execve`
/// does (the program that had the handlers is gone): those ignored stay so.
pub fn reset_handlers() {
    let me = current();
    let mut st = STATE.lock();
    for s in 1..sig::NSIG {
        let a = st.action_mut(me, s);
        if a.handler != sig::IGN && a.handler != sig::DFL {
            *a = Sigaction { handler: sig::DFL, flags: 0, restorer: 0, mask: 0 };
        }
    }
}

/// Passes on to `program`, for which this process stands in, the signals
/// pending for this process and those that come still (from its interval
/// timers: other processes' are the program's own by now), but what tells
/// of this process's children, until the program ends. For the process's
/// one thread, which runs no handler again.
pub fn pass_on(program: &Process) {
    let tp = current();
    take_incoming();
    loop {
        {
            let mut st = STATE.lock();
            st.update(tp, |t| (t.mask, t.waiting) = (u64::MAX, u64::MAX));
            st.claim(tp, u64::MAX);
            while let Some((s, info)) = st.take(tp, u64::MAX) {
                if info.status.is_none() {
                    let _ = program.signal(s as usize, 0);
                }
            }
        }
        // Interrupted, it has another to pass on.
        match interrupt::wait_one(&program.0, abi::signals::TERMINATED, abi::DEADLINE_INFINITE) {
            Err(abi::Error::Interrupted) => {}
            _ => return,
        }
    }
}

/// Whether the process's children go as they end, as nothing is to wait
/// for them: `SIGCHLD` is ignored, or its handler asked for that
/// (`SA_NOCLDWAIT`), as on Linux.
pub fn children_go() -> bool {
    let a = STATE.lock().actions[sig::CHLD as usize];
    a.handler == sig::IGN || a.flags & sig::SA_NOCLDWAIT != 0
}

/// Makes thread `tp` a process of its own (a child `vfork` made, which
/// shares this process's memory, `crate::own`): it takes none of the
/// process's signals from now on, and has a copy of the process's
/// dispositions unless it shares them (`share`).
pub fn set_apart(tp: usize, share: bool) {
    let mut st = STATE.lock();
    let own = (!share).then_some(st.actions);
    st.apart.insert(tp, own);
}

pub unsafe fn sigaltstack(old: usize) -> SysResult {
    if old != 0 {
        // stack_t { ss_sp, ss_flags = SS_DISABLE, ss_size }.
        // SAFETY: the program passed a stack_t.
        unsafe { user::write::<[usize; 3]>(old, [0, sig::SS_DISABLE as usize, 0])? };
    }
    Ok(0)
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/posix/signal/tests.rs"]
mod tests;
