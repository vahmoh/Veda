// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Loans: a place to read, which a connection that is not confined lends
//! and a confined one takes (`vfs::lend`, `vfs::borrow`), as the browser
//! lends its network process the folder of a page the user opens, until
//! the lender takes it back (`vfs::take_back`), as the browser does once no
//! page it has open needs the folder. As a sandbox extension of Apple's
//! systems does, it lets a sandboxed process reach one more place without
//! its sandbox being opened wider.
//!
//! A loan is a secret of [`LOAN_SIZE`] bytes from the kernel's random
//! generator, which only its lender has, and those it hands it to: whoever
//! has it may take the loan, once, naming the place it was made for. A
//! loan not taken lapses after [`LAPSE_NS`], or as its lender's connection
//! closes, and a lender holds at most [`MAX_UNTAKEN`] at once. Secrets are
//! compared in constant time: no answer tells how near a guess came.
//!
//! A loan taken whose place joined the taker's view is held
//! ([`Loans::hold`]) until its lender takes it back with its secret, which
//! no one else can ([`Loans::take_back`]), or the lender's connection
//! closes: either way the place leaves the view ([`TakenBack`]). It is
//! forgotten as the taker's connection closes.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use proto::fs::{FsError, LOAN_SIZE};

use crate::same;

/// How long a loan waits to be taken: in nanoseconds, a minute.
pub const LAPSE_NS: u64 = 60_000_000_000;

/// The untaken loans one connection holds at most.
pub const MAX_UNTAKEN: usize = 16;

/// A loan not taken yet.
struct Loan {
    secret: [u8; LOAN_SIZE],
    /// The place's path, as its components, and the path that symbolic
    /// links lead to from there, if they did as it was lent.
    comps: Vec<String>,
    led: Option<Vec<String>>,
    /// The connection that lent it.
    lender: u64,
    /// When it lapses.
    until: u64,
}

/// A loan taken ([`Loans::take`]), which its lender may take back once it
/// is held ([`Loans::hold`]).
pub struct Taken {
    secret: [u8; LOAN_SIZE],
    comps: Vec<String>,
    led: Option<Vec<String>>,
    lender: u64,
    /// Its number, which the place it adds to a view is known by.
    id: u64,
}

impl Taken {
    /// The loan's number, which no other loan has: the place it adds to
    /// the taker's view is known by it (`View::borrow`).
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Where links at its place lead, if they did as it was lent.
    pub fn led(&self) -> Option<Vec<&str>> {
        self.led.as_ref().map(|comps| comps.iter().map(String::as_str).collect())
    }
}

/// A loan held: taken, and its place in the view of `borrower`.
struct Held {
    taken: Taken,
    borrower: u64,
}

/// A place taken back: the connection whose view it leaves, and the
/// number of the loan that added it there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakenBack {
    pub borrower: u64,
    pub id: u64,
    /// The place's path.
    pub path: String,
}

impl From<Held> for TakenBack {
    fn from(held: Held) -> TakenBack {
        let mut path = String::new();
        for c in &held.taken.comps {
            path.push('/');
            path.push_str(c);
        }
        if path.is_empty() {
            path.push('/');
        }
        TakenBack { borrower: held.borrower, id: held.taken.id, path }
    }
}

/// The loans the VFS has made: those not taken yet, and those held.
#[derive(Default)]
pub struct Loans {
    loans: Vec<Loan>,
    held: Vec<Held>,
    /// The number of the next loan taken.
    next: u64,
}

impl Loans {
    pub const fn new() -> Loans {
        Loans { loans: Vec::new(), held: Vec::new(), next: 0 }
    }

    /// Makes a loan of the place `comps`, from which links lead to `led` if
    /// they do, by connection `lender` at `now`, whose secret is `secret`
    /// (random bytes the caller drew): `TooMany` if the lender holds as many
    /// untaken loans as it may.
    pub fn lend(
        &mut self,
        lender: u64,
        (comps, led): (&[&str], Option<&[&str]>),
        secret: [u8; LOAN_SIZE],
        now: u64,
    ) -> Result<(), FsError> {
        self.loans.retain(|l| l.until > now);
        if self.loans.iter().filter(|l| l.lender == lender).count() >= MAX_UNTAKEN {
            return Err(FsError::TooMany);
        }
        let owned = |comps: &[&str]| comps.iter().map(|c| c.to_string()).collect();
        let (comps, led) = (owned(comps), led.map(owned));
        self.loans.push(Loan { secret, comps, led, lender, until: now.saturating_add(LAPSE_NS) });
        Ok(())
    }

    /// Takes the loan whose secret is `secret` at `now`, if it is a loan of
    /// the place `comps` that has not lapsed. Taken, it is gone, and its
    /// lender can take it back only once it is held.
    pub fn take(&mut self, secret: &[u8], comps: &[&str], now: u64) -> Option<Taken> {
        let found = self.loans.iter().position(|l| {
            let place = l.comps.len() == comps.len() && l.comps.iter().zip(comps).all(|(a, b)| a == b);
            same(&l.secret, secret) && l.until > now && place
        })?;
        let Loan { secret, comps, led, lender, .. } = self.loans.swap_remove(found);
        let id = self.next;
        self.next += 1;
        Some(Taken { secret, comps, led, lender, id })
    }

    /// Holds `taken`, whose place joined the view of connection `borrower`:
    /// its lender may take it back from now on.
    pub fn hold(&mut self, taken: Taken, borrower: u64) {
        self.held.push(Held { taken, borrower });
    }

    /// Connection `lender` takes back its loan whose secret is `secret`: one
    /// not taken yet can be taken no more, and one held is the place to
    /// take out of its borrower's view. Nothing, for another's loan, or one
    /// lapsed, or taken back already, or taken without being held.
    pub fn take_back(&mut self, lender: u64, secret: &[u8]) -> Option<TakenBack> {
        self.loans.retain(|l| !(l.lender == lender && same(&l.secret, secret)));
        let found = self.held.iter().position(|h| h.taken.lender == lender && same(&h.taken.secret, secret))?;
        Some(self.held.swap_remove(found).into())
    }

    /// Connection `conn` closed: the loans it made and that were not taken
    /// lapse, and the places of those held are taken back (returned), as
    /// no one can take them back after it; the loans it held are forgotten.
    pub fn forget(&mut self, conn: u64) -> Vec<TakenBack> {
        self.loans.retain(|l| l.lender != conn);
        self.held.retain(|h| h.borrower != conn);
        let (back, kept) = core::mem::take(&mut self.held).into_iter().partition(|h| h.taken.lender == conn);
        self.held = kept;
        back.into_iter().map(TakenBack::from).collect()
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/filesystem/loans/tests.rs"]
mod tests;
