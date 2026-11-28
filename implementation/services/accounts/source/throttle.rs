// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! How long an account waits after wrong passwords.
//!
//! The first [`FREE`] wrong passwords cost nothing but the time each takes
//! to check. Each one after that makes the next wait: 30 seconds, then a
//! minute, five minutes, and fifteen for every one after those, so that
//! someone guessing at the keyboard tries four passwords an hour. The
//! right password clears the count. Every account counts its own, wherever
//! they were given (the lock screen, or Settings, where an account gives
//! its password to change it, or an administrator theirs), so that
//! guessing one account's password keeps no other from signing in.
//!
//! The accounts service keeps every account's count on disk
//! ([`Throttles::record`]), so a service restarted (or a machine started
//! again) waits just as long. The wait is kept as the Unix time it ends at,
//! since the system's own clock starts again with the machine; a record
//! read back is checked ([`Throttles::parse`]), and a wait longer than any
//! there is (the clock was put back) is cut to the longest. A damaged
//! record counts as the wrong passwords that cost nothing, for every
//! account, so that the next one waits.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;

use proto::accounts::{FIRST_UID, LAST_UID, MAX_ACCOUNTS};

/// Wrong passwords that cost nothing but the time to check them.
pub const FREE: u32 = 4;
/// The wait after each wrong password past those (seconds), the last for
/// every one after it.
const WAITS_S: [u64; 4] = [30, 60, 300, 900];
/// The longest wait (seconds).
pub const MAX_WAIT_S: u64 = WAITS_S[WAITS_S.len() - 1];

/// The wrong passwords given since the right one, and when the wait they
/// make ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Throttle {
    failures: u32,
    /// When another password is taken (Unix time, s).
    until: u64,
}

impl Throttle {
    /// No wrong password yet.
    pub fn new() -> Throttle {
        Throttle::default()
    }

    /// The wrong passwords given since the right one.
    pub fn failures(&self) -> u32 {
        self.failures
    }

    /// Seconds from `now` (Unix time, s) until another password is taken:
    /// 0 if one is now.
    pub fn wait(&self, now: u64) -> u64 {
        self.until.saturating_sub(now).min(MAX_WAIT_S)
    }

    /// A wrong password at `now`: how long the next must wait (s).
    pub fn failed(&mut self, now: u64) -> u64 {
        self.failures = self.failures.saturating_add(1);
        let wait = match self.failures.checked_sub(FREE + 1) {
            None => 0,
            Some(past) => WAITS_S[(past as usize).min(WAITS_S.len() - 1)],
        };
        self.until = now.saturating_add(wait);
        wait
    }

    /// The right password: the count starts again.
    pub fn succeeded(&mut self) {
        *self = Throttle::default();
    }

    /// What is kept on disk: the count and when the wait ends.
    pub fn record(&self) -> String {
        format!("{} {}\n", self.failures, self.until)
    }

    /// The record read back at `now`. A damaged one counts as the wrong
    /// passwords that cost nothing, so that the next one waits; a wait
    /// longer than any there is ends [`MAX_WAIT_S`] from now.
    pub fn parse(text: &str, now: u64) -> Throttle {
        Throttle::read(text, now).unwrap_or(Throttle { failures: FREE, until: now })
    }

    /// The record read back at `now`, if it is not damaged.
    fn read(text: &str, now: u64) -> Option<Throttle> {
        let mut words = text.split_ascii_whitespace();
        let mut number = || words.next().and_then(|w| w.parse::<u64>().ok());
        match (number(), number(), number()) {
            (Some(failures), Some(until), None) if failures <= u32::MAX as u64 => {
                Some(Throttle { failures: failures as u32, until: until.min(now.saturating_add(MAX_WAIT_S)) })
            }
            _ => None,
        }
    }
}

/// Every account's wrong passwords: the record of the accounts that gave
/// any since their right one, a line each (`<uid> <failures> <until>`), and
/// what the others have.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Throttles {
    accounts: BTreeMap<u32, Throttle>,
    /// What an account the record does not name has: no wrong password, or,
    /// read back from a damaged record, those that cost nothing (kept as a
    /// line of its own, `* <failures> <until>`).
    others: Throttle,
}

impl Throttles {
    /// No wrong password yet, for any account.
    pub fn new() -> Throttles {
        Throttles::default()
    }

    /// Account `uid`'s wrong passwords.
    pub fn of(&self, uid: u32) -> Throttle {
        self.accounts.get(&uid).copied().unwrap_or(self.others)
    }

    /// Account `uid`'s wrong passwords, to change.
    pub fn of_mut(&mut self, uid: u32) -> &mut Throttle {
        self.accounts.entry(uid).or_insert(self.others)
    }

    /// Takes account `uid`'s wrong passwords as `throttle` (those the lock
    /// screen counted before Veda had accounts).
    pub fn set(&mut self, uid: u32, throttle: Throttle) {
        self.accounts.insert(uid, throttle);
    }

    /// Forgets account `uid`, which was removed: its user id is never
    /// another's, and what it had is no one's.
    pub fn forget(&mut self, uid: u32) {
        self.accounts.remove(&uid);
    }

    /// What is kept on disk: a line for each account with wrong passwords
    /// since its right one, and one for the others, if they have any.
    pub fn record(&self) -> String {
        let mut out = String::new();
        if self.others != Throttle::default() {
            out.push_str(&format!("* {}", self.others.record()));
        }
        for (uid, t) in self.accounts.iter().filter(|(_, t)| **t != Throttle::default()) {
            out.push_str(&format!("{uid} {}", t.record()));
        }
        out
    }

    /// The record read back at `now` (see the module's comment).
    pub fn parse(text: &str, now: u64) -> Throttles {
        let damaged = Throttles { accounts: BTreeMap::new(), others: Throttle { failures: FREE, until: now } };
        let mut out = Throttles::new();
        let mut others = false;
        for (i, line) in text.lines().enumerate() {
            if i > MAX_ACCOUNTS {
                return damaged;
            }
            let Some((who, rest)) = line.split_once(' ') else { return damaged };
            let Some(t) = Throttle::read(rest, now) else { return damaged };
            match who {
                "*" if !others => {
                    others = true;
                    out.others = t;
                }
                uid => match uid.parse::<u32>() {
                    Ok(uid) if (FIRST_UID..=LAST_UID).contains(&uid) && !out.accounts.contains_key(&uid) => {
                        out.accounts.insert(uid, t);
                    }
                    _ => return damaged,
                },
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_wrong_passwords_cost_nothing_then_waits_grow() {
        let mut t = Throttle::new();
        let now = 1_000_000;
        for _ in 0..FREE {
            assert_eq!(t.failed(now), 0);
            assert_eq!(t.wait(now), 0);
        }
        let waits: std::vec::Vec<u64> = (0..6).map(|_| t.failed(now)).collect();
        assert_eq!(waits, [30, 60, 300, 900, 900, 900]);
        assert_eq!(t.wait(now), 900);
        assert_eq!(t.wait(now + 899), 1);
        assert_eq!(t.wait(now + 900), 0);
        assert_eq!(t.failures(), FREE + 6);
        // The right password: the count starts again.
        t.succeeded();
        assert_eq!((t.failures(), t.wait(now)), (0, 0));
        assert_eq!(t.failed(now), 0);
    }

    #[test]
    fn the_count_outlives_a_restart() {
        let mut t = Throttle::new();
        for _ in 0..=FREE {
            t.failed(500);
        }
        let back = Throttle::parse(&t.record(), 510);
        assert_eq!(back, t);
        assert_eq!(back.wait(510), 20);
        // The next wrong password waits longer, as it would have.
        let mut back = back;
        assert_eq!(back.failed(530), 60);
    }

    #[test]
    fn records_read_back_are_checked() {
        let now = 10_000;
        // A clock put back does not make the wait longer than any there is.
        assert_eq!(Throttle::parse("9 99999999\n", now).wait(now), MAX_WAIT_S);
        // A damaged record: the next wrong password waits.
        for damaged in ["", "x", "1", "1 2 3", "-1 5", "99999999999 5", "5 x"] {
            let mut t = Throttle::parse(damaged, now);
            assert_eq!((t.failures(), t.wait(now)), (FREE, 0), "{damaged:?}");
            assert_eq!(t.failed(now), 30, "{damaged:?}");
        }
        assert_eq!(Throttle::parse("0 0\n", now), Throttle::new());
    }

    #[test]
    fn counts_and_times_do_not_overflow() {
        let mut t = Throttle { failures: u32::MAX, until: 0 };
        assert_eq!(t.failed(u64::MAX), MAX_WAIT_S);
        assert_eq!((t.failures(), t.wait(u64::MAX)), (u32::MAX, 0));
    }

    #[test]
    fn each_account_counts_its_own() {
        let now = 1_000_000;
        let mut all = Throttles::new();
        for _ in 0..=FREE {
            all.of_mut(1001).failed(now);
        }
        assert_eq!(all.of(1001).wait(now), 30);
        // Another account signs in as before.
        assert_eq!((all.of(1000).failures(), all.of(1000).wait(now)), (0, 0));
        all.of_mut(1000).failed(now);
        // The record names those with wrong passwords, and is read back.
        assert_eq!(all.record(), std::format!("1000 1 {now}\n1001 5 {}\n", now + 30));
        let back = Throttles::parse(&all.record(), now + 10);
        assert_eq!(back.of(1001).wait(now + 10), 20);
        assert_eq!(back.of(1000).failures(), 1);
        // The right password, or an account removed, leaves it out.
        let mut back = back;
        back.of_mut(1000).succeeded();
        back.forget(1001);
        assert_eq!(back.record(), "");
        assert_eq!(Throttles::parse("", now), Throttles::new());
    }

    #[test]
    fn a_damaged_record_makes_every_accounts_next_password_wait() {
        let now = 50_000;
        for damaged in [
            "x",
            "1000",
            "1000 1",
            "1000 1 2 3",
            "999 1 2",
            "60000 1 2",
            "1000 1 2\n1000 3 4",
            "* 1 2\n* 1 2",
            "1001 x 5",
        ] {
            let mut t = Throttles::parse(damaged, now);
            assert_eq!(t.of(1000).failures(), FREE, "{damaged:?}");
            assert_eq!(t.of_mut(1234).failed(now), 30, "{damaged:?}");
            // ... and it says so when written back, for those it does not
            // name.
            assert!(t.record().starts_with("* "), "{damaged:?}");
            let again = Throttles::parse(&t.record(), now);
            assert_eq!(again.of(1500).failures(), FREE, "{damaged:?}");
        }
        // A record of more accounts than there may be is damaged.
        let many: std::string::String =
            (0..=MAX_ACCOUNTS as u32 + 1).map(|i| std::format!("{} 1 0\n", 1000 + i)).collect();
        assert_eq!(Throttles::parse(&many, now).of(1000).failures(), FREE);
        // A record of the lock screen's from before accounts reads as the
        // first account's.
        assert_eq!(Throttle::parse("6 50030", now).wait(now), 30);
    }
}
