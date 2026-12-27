// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `abi`.

use super::*;

#[test]
fn faults_are_crashes_and_being_ended_is_not() {
    assert!(crashed(EXIT_CODE_CRASHED) && crashed(EXIT_CODE_PANICKED));
    // `abort` (a Rust panic on the standard library), a bad access.
    assert!(crashed(EXIT_CODE_SIGNALED - 6) && crashed(EXIT_CODE_SIGNALED - 11));
    // Killed, ended for memory or by another's signal; a plain exit.
    for code in [EXIT_CODE_KILLED, EXIT_CODE_OUT_OF_MEMORY, EXIT_CODE_SIGNALED - 9, EXIT_CODE_SIGNALED - 15, 0, 1, -1] {
        assert!(!crashed(code), "{code}");
    }
    assert_eq!(exit_signal(EXIT_CODE_SIGNALED - 6), Some(6));
    // Ended for memory: SIGKILL, as Linux's OOM killer ends a process.
    assert_eq!(exit_signal(EXIT_CODE_OUT_OF_MEMORY), Some(9));
}

#[test]
fn errors_round_trip_through_their_codes() {
    for e in Error::ALL {
        assert_eq!(Error::from_code(e as i32), Some(e));
        assert_eq!(Error::from_return(e.as_return()), Err(e));
    }
    assert_eq!(Error::from_return(Error::Interrupted.as_return()), Err(Error::Interrupted));
}

#[test]
fn a_signal_sent_twice_before_it_is_taken_keeps_its_first_sender() {
    let mut sent = SentSignals::default();
    sent.add(10, 7);
    sent.add(10, 8);
    sent.add(posix_signal::MAX, 9);
    sent.add(1, 3);
    assert_eq!(sent.set, (1 << 9) | (1 << 63) | 1);
    assert_eq!((sent.senders[9], sent.senders[63], sent.senders[0]), (7, 9, 3));
}

#[test]
fn signals_that_stop_or_change_nothing_end_no_process() {
    // SIGHUP, SIGINT, SIGQUIT, SIGKILL, SIGUSR1, SIGALRM, SIGTERM, a
    // real-time signal: ended.
    for s in [1, 2, 3, 9, 10, 14, 15, 34, posix_signal::MAX] {
        assert!(posix_signal::ends_process(s), "{s}");
    }
    // SIGCHLD, SIGCONT, SIGSTOP, SIGTSTP, SIGTTIN, SIGTTOU, SIGURG,
    // SIGWINCH: not.
    for s in [17, 18, 19, 20, 21, 22, 23, 28] {
        assert!(!posix_signal::ends_process(s), "{s}");
    }
}
