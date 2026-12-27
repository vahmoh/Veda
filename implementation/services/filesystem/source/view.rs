// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What a confined connection reaches (`vfs::confine`): the places of the
//! namespace it was confined to, each to read or to change too, and the
//! directories on the way to them, which it can look at and list but which
//! show it only what leads on to a place. Nothing else is there for it. As
//! OpenBSD's `unveil` does for a process, a program gives up the rest of
//! the file system for good before it handles what it cannot trust (the
//! browser's page processes). A loan another connection made it
//! (`vfs::borrow`, [`crate::loans`]) adds a place to read, and nothing more,
//! until its lender takes it back (`vfs::take_back`): the place leaves the
//! view, and nothing else does. The view's own places are the connection's
//! for good; a borrowed one stays the lender's, which confining again
//! neither keeps nor drops.
//!
//! Paths are their components, as `paths::components` makes them: absolute
//! and without `.` or `..`, so that no path names a place it is not in.
//!
//! What is asked of a view is the path that a request gives, and if symbolic
//! links lead on from it, the path that they lead to as well. So a place
//! that links lead on from comes with the one they led to when the view got
//! it ([`View::lead`]), as with `unveil`. A link that is changed later leads
//! nowhere that the view does not reach.
//!
//! `/dev/shm`, where programs keep the memory they share
//! ([`crate::shared_memory`]), is reached by places at or inside it alone:
//! one that holds it (`/dev`, as a program is given the devices to read, or
//! `/`) reaches the rest, so that no confined program reaches the memory of
//! others by being given what holds it.

use alloc::collections::BTreeSet;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// How a view reaches a path, from not at all to wholly: each reaches what
/// the ones before it do, and more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reach {
    /// Not at all: there is nothing there for the connection.
    None,
    /// A directory on the way to places of the view: it can be looked at
    /// (`stat`) and listed, which shows only the entries that lead on to a
    /// place, and nothing in it can be read or changed.
    Through,
    /// Inside a place to read.
    Read,
    /// Inside a place to change too.
    Write,
}

/// A place of a view: its path's components, whether it may be changed,
/// and the loan that added it, if it was borrowed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    comps: Vec<String>,
    write: bool,
    /// The number of the loan that added it ([`View::borrow`]), which takes
    /// it back; none for the view's own places.
    loan: Option<u64>,
    /// No one named it: links at a place that someone named lead there.
    is_led: bool,
}

impl Place {
    /// Whether the place holds `comps`: it is the place, or inside it.
    fn holds(&self, comps: &[&str]) -> bool {
        comps.len() >= self.comps.len() && self.comps.iter().zip(comps).all(|(a, b)| a == b)
    }

    /// Whether `comps` is on the way to the place: a directory it is in.
    fn beyond(&self, comps: &[&str]) -> bool {
        comps.len() < self.comps.len() && self.comps.iter().zip(comps).all(|(a, b)| a == b)
    }
}

/// The places a confined connection reaches.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct View {
    places: Vec<Place>,
}

impl View {
    /// A view of `places`: the components of each one's path, and whether
    /// it may be changed. Where one place holds another, the inner one says
    /// how what is inside it is reached (`/dev` to read, `/dev/null` to
    /// change).
    pub fn new<'a>(places: impl IntoIterator<Item = (Vec<&'a str>, bool)>) -> View {
        let places = places.into_iter().map(|(comps, write)| Place {
            comps: comps.iter().map(|c| c.to_string()).collect(),
            write,
            loan: None,
            is_led: false,
        });
        View { places: places.collect() }
    }

    /// Adds where the links at one of the view's places lead.
    pub fn lead(&mut self, comps: &[&str], write: bool) {
        self.push(comps, write, None, true);
    }

    fn push(&mut self, comps: &[&str], write: bool, loan: Option<u64>, is_led: bool) {
        let comps = comps.iter().map(|c| c.to_string()).collect();
        self.places.push(Place { comps, write, loan, is_led });
    }

    /// How the view reaches the path of `comps`.
    pub fn reach(&self, comps: &[&str]) -> Reach {
        reach(self.places.iter(), comps)
    }

    /// How many places the view has, borrowed or its own, that someone
    /// named.
    pub fn len(&self) -> usize {
        self.places.iter().filter(|p| !p.is_led).count()
    }

    /// Whether the view has no places, and so reaches nothing.
    pub fn is_empty(&self) -> bool {
        self.places.is_empty()
    }

    /// How many of those the view borrowed.
    pub fn borrowed(&self) -> usize {
        self.places.iter().filter(|p| !p.is_led && p.loan.is_some()).count()
    }

    /// The view's own places, without what it borrowed.
    fn own(&self) -> impl Iterator<Item = &Place> + Clone {
        self.places.iter().filter(|p| p.loan.is_none())
    }

    /// Whether a loan of `comps` would add it to the view ([`View::borrow`]):
    /// none of the view's own places holds it.
    pub fn would_borrow(&self, comps: &[&str]) -> bool {
        reach(self.own(), comps) < Reach::Read
    }

    /// Adds `comps` as a place to read, as taking loan number `loan` does
    /// (`vfs::borrow`), unless one of the view's own places holds it already
    /// (it reaches it for good), and where links at it lead (`led`), if they
    /// do, in the same way: whether either was added. A place borrowed
    /// before that holds it does not keep it out: each loan adds a place of
    /// its own, which it alone takes back ([`View::take_back`]). So no own
    /// place holds a borrowed one, and the view reaches nothing less after:
    /// what is inside the new place is reached as the innermost place there
    /// says (one of the view's inside it, or the new one, read as a
    /// borrowed place around it was), and what is not, as before.
    pub fn borrow(&mut self, comps: &[&str], led: Option<&[&str]>, loan: u64) -> bool {
        let (count, places) = (self.places.len(), [(Some(comps), false), (led, true)]);
        for (comps, is_led) in places {
            if let Some(comps) = comps.filter(|comps| self.would_borrow(comps)) {
                self.push(comps, false, Some(loan), is_led);
            }
        }
        self.places.len() > count
    }

    /// Takes back what loan number `loan` added, as its lender does
    /// (`vfs::take_back`): whether there was anything. Nothing else leaves
    /// the view, and it reaches nothing more after: what was inside the
    /// place is reached as the innermost place left there says (one inside
    /// it, as before, or a borrowed one around it, read as it was: no own
    /// place holds a borrowed one), or not at all.
    pub fn take_back(&mut self, loan: u64) -> bool {
        let count = self.places.len();
        self.places.retain(|p| p.loan != Some(loan));
        self.places.len() < count
    }

    /// Confines the view again, to `narrower`'s places, as confining a
    /// connection again does (`vfs::confine`): whether it may, as its own
    /// places admit `narrower` ([`View::admits`]). The places it borrowed
    /// stay, borrowed: they are their lenders' to take back, and a view
    /// makes no borrowed place its own by naming it. (Nor do the new own
    /// places hold a borrowed one, which none of the old ones did.)
    pub fn confine(&mut self, narrower: View) -> bool {
        let own = View { places: self.own().cloned().collect() };
        if !own.admits(&narrower) {
            return false;
        }
        let borrowed = self.places.drain(..).filter(|p| p.loan.is_some());
        let places = narrower.places.into_iter().chain(borrowed).collect();
        self.places = places;
        true
    }

    /// The names in directory `dir`, which is on the way to places, that
    /// lead on to them: all that a listing of it shows.
    pub fn leading_on(&self, dir: &[&str]) -> BTreeSet<&str> {
        let beyond = self.places.iter().filter(|place| place.beyond(dir));
        beyond.map(|place| place.comps[dir.len()].as_str()).collect()
    }

    /// Whether `narrower` reaches nothing this view does not, and nothing
    /// more wholly: what confining a connection again may make of its view.
    pub fn admits(&self, narrower: &View) -> bool {
        // How a view reaches a path changes only at its places: comparing
        // the two at each of `narrower`'s, and at each of this view's that
        // one of `narrower`'s holds, compares them everywhere.
        let mine = self.places.iter().filter(|q| narrower.places.iter().any(|p| p.holds(&strs(&q.comps))));
        narrower.places.iter().chain(mine).all(|p| {
            let comps = strs(&p.comps);
            narrower.reach(&comps) <= self.reach(&comps)
        })
    }
}

/// The components of `/dev/shm`, which only places at or inside it reach.
const SHM: [&str; 2] = ["dev", "shm"];

/// Whether `comps` is `/dev/shm` or inside it.
fn in_shm<S: AsRef<str>>(comps: &[S]) -> bool {
    comps.len() >= SHM.len() && comps.iter().zip(SHM).all(|(c, s)| c.as_ref() == s)
}

/// How `places` reach the path of `comps`.
fn reach<'a>(places: impl Iterator<Item = &'a Place> + Clone, comps: &[&str]) -> Reach {
    // Inside `/dev/shm`, the places there alone count.
    let shm = in_shm(comps);
    let places = places.filter(move |p| !shm || in_shm(&p.comps));
    // The innermost place that holds it says how.
    let holder = places.clone().filter(|p| p.holds(comps)).max_by_key(|p| p.comps.len());
    match holder {
        Some(p) if p.write => Reach::Write,
        Some(_) => Reach::Read,
        None if places.into_iter().any(|p| p.beyond(comps)) => Reach::Through,
        None => Reach::None,
    }
}

/// Components as the `&str`s paths are looked up by.
fn strs(comps: &[String]) -> Vec<&str> {
    comps.iter().map(String::as_str).collect()
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/filesystem/view/tests.rs"]
mod tests;
