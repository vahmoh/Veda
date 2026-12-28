// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::signal`.

use super::*;
use std::sync::Mutex as StdMutex;

/// What [`State::mark`] was told, in the tests.
static MARKS: StdMutex<Vec<(usize, bool)>> = StdMutex::new(Vec::new());

fn record(tp: usize, ready: bool) {
    MARKS.lock().unwrap().push((tp, ready));
}

fn state() -> State {
    State {
        actions: [Sigaction::default(); sig::NSIG as usize],
        apart: BTreeMap::new(),
        threads: BTreeMap::new(),
        tids: BTreeMap::new(),
        next_tid: 1,
        main: 0,
        pending: 0,
        infos: BTreeMap::new(),
        mark: |_, _| {},
    }
}

/// A state with threads `tps`, each with its mask, the first the main
/// thread.
fn with_threads(tps: &[(usize, u64)]) -> State {
    let mut st = state();
    for (i, &(tp, mask)) in tps.iter().enumerate() {
        let tid = 1000 + i as i32;
        st.update(tp, |t| {
            t.tid = tid;
            t.mask = mask;
        });
        st.tids.insert(tid, tp);
    }
    st.main = tps[0].0;
    st
}

const HANDLER: Sigaction = Sigaction { handler: 0x1000, flags: 0, restorer: 0, mask: 0 };

#[test]
fn a_process_of_its_own_takes_none_of_the_processs_signals() {
    // Thread 2 is a child `vfork` made, with dispositions of its own.
    let mut st = with_threads(&[(1, !0), (2, 0)]);
    st.actions[10] = HANDLER;
    st.apart.insert(2, Some(st.actions));
    // The process's signal waits for its own thread, which blocks it,
    // rather than going to the child.
    assert_eq!(st.generate(10, Info::default(), Target::Process(None)), None);
    assert_eq!(st.pending, bit(10));
    assert_eq!(st.get(2).pending, 0);
    // What the child sends itself is its own, by its own dispositions:
    // it ignores signal 12, which the process handles.
    st.apart.get_mut(&2).unwrap().as_mut().unwrap()[12].handler = sig::IGN;
    st.actions[12] = HANDLER;
    assert_eq!(st.generate(12, Info::default(), Target::Process(Some(2))), None);
    assert_eq!(st.generate(10, Info::default(), Target::Process(Some(2))), Some(2));
    assert_eq!(st.get(2).pending, bit(10));
    assert_eq!(st.action(2, 12).handler, sig::IGN);
    assert_eq!(st.action(1, 12).handler, HANDLER.handler);
}

#[test]
fn signals_pending_for_the_process_go_to_the_thread_that_takes_them() {
    let mut st = with_threads(&[(0x100, bit(10)), (0x200, bit(10) | bit(12))]);
    st.actions[10] = HANDLER;
    // Every thread blocks 10: the process keeps it.
    assert_eq!(st.generate(10, Info::user(7), Target::Process(Some(0x200))), None);
    assert_eq!(st.pending, bit(10));
    // Blocked still, a thread does not take it; waiting for it, it does.
    st.claim(0x100, 0);
    assert_eq!((st.pending, st.get(0x100).pending), (bit(10), 0));
    st.claim(0x200, bit(10));
    assert_eq!(st.take(0x200, bit(10)), Some((10, Info::user(7))));
    assert_eq!(st.pending, 0);
    // Unblocked, it is the thread's, ready to run.
    st.generate(10, Info::user(8), Target::Process(None));
    st.update(0x100, |t| t.mask = 0);
    st.claim(0x100, 0);
    assert_eq!((st.pending, st.get(0x100).ready()), (0, bit(10)));
}

#[test]
fn a_signal_for_the_process_goes_to_a_thread_that_may_take_it() {
    let mut st = with_threads(&[(0x100, bit(10)), (0x200, 0), (0x300, bit(10))]);
    st.actions[10] = HANDLER;
    // The preferred thread blocks it: another that does not takes it, and
    // is interrupted.
    assert_eq!(st.generate(10, Info::user(5), Target::Process(Some(0x100))), Some(0x200));
    assert_eq!(st.get(0x200).ready(), bit(10));
    // One that waits for it (`sigwait`) comes before one that does not
    // block it.
    st.take(0x200, bit(10));
    st.update(0x300, |t| t.waiting = bit(10));
    assert_eq!(st.generate(10, Info::user(5), Target::Process(Some(0x100))), Some(0x300));
    assert_eq!((st.get(0x300).pending, st.get(0x300).ready()), (bit(10), 0));
    // The preferred thread takes it if it may; with none preferred, the
    // main thread.
    st.update(0x100, |t| t.mask = 0);
    assert_eq!(st.generate(12, Info::user(5), Target::Process(Some(0x100))), Some(0x100));
    st.take(0x100, bit(12));
    assert_eq!(st.generate(12, Info::user(5), Target::Process(None)), Some(0x100));
}

#[test]
fn a_signal_ignored_as_it_comes_is_dropped_unless_blocked() {
    let mut st = with_threads(&[(0x100, 0)]);
    // SIGCHLD does nothing by default, SIGUSR1 ignored: dropped.
    assert_eq!(st.generate(sig::CHLD, Info::user(5), Target::Thread(0x100)), None);
    st.actions[10].handler = sig::IGN;
    st.generate(10, Info::user(5), Target::Process(None));
    assert_eq!((st.get(0x100).pending, st.pending), (0, 0));
    // Blocked, it waits: for `sigwait`, or a handler by the time it is
    // unblocked; still ignored then, it is dropped.
    st.update(0x100, |t| t.mask = bit(sig::CHLD));
    st.generate(sig::CHLD, Info::user(5), Target::Thread(0x100));
    assert_eq!(st.get(0x100).pending, bit(sig::CHLD));
    st.update(0x100, |t| t.mask = 0);
    st.drop_ignored(0x100);
    assert_eq!(st.get(0x100).pending, 0);
    // SIGTERM ends the process by default: not dropped.
    st.generate(15, Info::user(5), Target::Thread(0x100));
    assert_eq!(st.get(0x100).ready(), bit(15));
}

#[test]
fn a_pending_signal_keeps_what_its_first_sender_said() {
    let mut st = with_threads(&[(0x100, bit(10))]);
    st.actions[10] = HANDLER;
    st.generate(10, Info::user(5), Target::Thread(0x100));
    st.generate(10, Info::user(6), Target::Thread(0x100));
    let timer = Info { code: sig::SI_TIMER, pid: 3, overrun: 2, value: 99, addr: None, status: None };
    st.generate(14, timer, Target::Thread(0x100));
    assert_eq!(st.take(0x100, bit(10)), Some((10, Info::user(5))));
    assert_eq!(st.take(0x100, bit(10)), None);
    let (s, info) = st.take(0x100, bit(14)).unwrap();
    let si = info.siginfo(s);
    assert_eq!((si.signo, si.code, si.pid, si.uid, si.value()), (14, sig::SI_TIMER, 3, 2, 99));
    // A thread that ends takes what its signals said with it.
    st.generate(10, Info::user(5), Target::Thread(0x100));
    st.forget(0x100);
    assert!(st.infos.is_empty());
}

#[test]
fn threads_are_told_when_they_have_signals_ready() {
    let mut st = with_threads(&[(0x100, 0), (0x200, bit(12))]);
    st.mark = record;
    st.actions[10] = HANDLER;
    st.actions[12] = HANDLER;
    MARKS.lock().unwrap().clear();
    st.generate(10, Info::user(5), Target::Thread(0x100));
    // Blocked: pending, not ready.
    st.generate(12, Info::user(5), Target::Thread(0x200));
    st.update(0x200, |t| t.mask = 0);
    st.take(0x200, bit(12) | bit(5));
    assert_eq!(*MARKS.lock().unwrap(), [(0x100, true), (0x200, true), (0x200, false)]);
}

#[test]
fn thread_ids_are_unique_among_live_threads() {
    let mut st = state();
    let pid = 2;
    // Neither the process's id nor a live thread's; wrapping below the
    // limit.
    st.tids.insert(TID_LIMIT - 1, 0x1000);
    st.tids.insert(1, 0x2000);
    st.next_tid = TID_LIMIT - 2;
    assert_eq!(st.free_tid(pid), Some(TID_LIMIT - 2));
    assert_eq!(st.free_tid(pid), Some(3));
    assert_eq!(st.free_tid(pid), Some(4));
    // An ended thread's id comes back once the search reaches it.
    st.tids.remove(&1);
    st.next_tid = TID_LIMIT - 1;
    assert_eq!(st.free_tid(pid), Some(1));
    // Ids handed out are never 0 or above the limit.
    let mut st = state();
    let mut seen = alloc::collections::BTreeSet::new();
    for i in 0..1000 {
        let tid = st.free_tid(pid).unwrap();
        assert!(tid > 0 && tid < TID_LIMIT && tid != pid && seen.insert(tid));
        st.tids.insert(tid, 0x10_000 + i);
    }
}

#[test]
fn a_thread_names_itself_as_linux_cuts_the_name() {
    assert_eq!(thread_name(), None);
    set_thread_name(b"a-thread-of-many-words\0");
    assert_eq!(thread_name(), Some(*b"a-thread-of-man\0"));
    set_thread_name(b"short\0garbage");
    assert_eq!(thread_name().as_ref().map(|n| &n[..6]), Some(&b"short\0"[..]));
    // No name: the process's, again.
    set_thread_name(b"\0");
    assert_eq!(thread_name(), None);
}

#[test]
fn handler_contexts_hold_the_registers_and_mask_where_the_c_library_reads_them() {
    assert!(ucontext::SIGMASK.is_multiple_of(8) && ucontext::SIGMASK + 8 <= ucontext::SIZE);
    let regs = arch::tests::registers();
    let mut c = Context::new(&regs, 0x8000_0000_0000_0001);
    let bytes = unsafe { core::slice::from_raw_parts(&c as *const Context as *const u8, size_of::<Context>()) };
    assert!(size_of::<Context>() >= ucontext::SIZE);
    assert_eq!(bytes[ucontext::SIGMASK..ucontext::SIGMASK + 8], 0x8000_0000_0000_0001u64.to_ne_bytes());
    assert_eq!(c.mask(), 0x8000_0000_0000_0001);
    // No signal stack (SS_DISABLE), and the registers given.
    assert_eq!(bytes[ucontext::STACK_FLAGS..ucontext::STACK_FLAGS + 4], 2i32.to_ne_bytes());
    let mut back = Registers::default();
    c.registers(&mut back);
    assert_eq!(back, regs);
}
