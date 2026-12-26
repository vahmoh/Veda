// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! How long the program a model runs in is heard.
//!
//! It is asked for one answer at a time, and the next waits for the end of
//! this one. So it is told to stop once nobody wants the answer any more,
//! or once it has said nothing of it for too long; and one that has not
//! ended the answer a while after that is not one to ask the next of,
//! whatever it said meanwhile: a program that only talks would be heard
//! for ever. What is counted is the time that passed, never the times it
//! was found silent.

use std::time::{Duration, Instant};

/// What is to be done with a program that is asked something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// It is heard.
    Hear,
    /// It is to be told to stop ([`Patience::stop`]).
    Stop,
    /// It was, and did not: it is to be ended.
    End,
}

/// The time a program has for one answer.
#[derive(Debug, Clone)]
pub struct Patience {
    /// How long it may say nothing of the answer, and how long it has to
    /// end the answer it was told to stop.
    silence: Duration,
    ending: Duration,
    /// When it was asked, or last said something of the answer.
    since: Instant,
    /// When it was told to stop.
    told: Option<Instant>,
}

impl Patience {
    pub fn new(silence: Duration, ending: Duration, now: Instant) -> Patience {
        Patience { silence, ending, since: now, told: None }
    }

    /// It said something of the answer.
    pub fn said(&mut self, now: Instant) {
        self.since = now;
    }

    /// It is told to stop.
    pub fn stop(&mut self, now: Instant) {
        self.told.get_or_insert(now);
    }

    /// Whether it was told to stop: what it says since is for nobody.
    pub fn is_stopped(&self) -> bool {
        self.told.is_some()
    }

    /// What is to be done with it at `now`, before it is heard again;
    /// `wanted` as long as somebody waits for the answer.
    pub fn next(&self, now: Instant, wanted: bool) -> Next {
        match self.told {
            Some(told) if now.saturating_duration_since(told) >= self.ending => Next::End,
            None if !wanted || now.saturating_duration_since(self.since) >= self.silence => Next::Stop,
            _ => Next::Hear,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SILENCE: Duration = Duration::from_secs(600);
    const ENDING: Duration = Duration::from_secs(15);

    #[test]
    fn a_program_that_says_nothing_is_told_to_stop_then_ended() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut patience = Patience::new(SILENCE, ENDING, start);
        assert_eq!(patience.next(at(599), true), Next::Hear);
        // It says something, and has as long again for the next.
        patience.said(at(599));
        assert_eq!(patience.next(at(1198), true), Next::Hear);
        assert_eq!(patience.next(at(1199), true), Next::Stop);
        patience.stop(at(1199));
        assert!(patience.is_stopped());
        assert_eq!(patience.next(at(1213), true), Next::Hear);
        assert_eq!(patience.next(at(1214), true), Next::End);
    }

    #[test]
    fn a_program_that_does_not_stop_talking_is_ended() {
        let start = Instant::now();
        let mut patience = Patience::new(SILENCE, ENDING, start);
        assert_eq!(patience.next(start, false), Next::Stop);
        patience.stop(start);
        // It says more of the answer without a pause, and is told again.
        let mut now = start;
        while patience.next(now, false) == Next::Hear {
            patience.said(now);
            patience.stop(now);
            now += Duration::from_millis(1);
        }
        assert_eq!((patience.next(now, false), now - start), (Next::End, ENDING));
    }
}
