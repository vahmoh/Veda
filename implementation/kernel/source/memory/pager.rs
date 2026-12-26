// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Pagers: memory that a program supplies a page at a time, as each is
//! first touched (`abi::nr::PAGER_CREATE`), as a file system does the files
//! that programs map.
//!
//! A [`Pager`] has memories ([`Memory`]), each known by a key. A VMO has all
//! of one or a part ([`super::vmo::VmoKind::Paged`]). Handles, slices,
//! mappings and the address spaces of forked processes hold VMOs, and each
//! VMO its memory, which so lasts as long as anyone can reach it. As the
//! last lets go, the pager is told, by a request of no bytes, and the key
//! is free.
//!
//! A page that is there stays there, and its pager alone changes it, for all
//! who have it. One that is not is asked for by the first who needs it, and
//! no one asks again until it is answered: whoever needs it meanwhile waits
//! for the same [`Answer`]. That comes as the page is supplied, as it cannot
//! be had, or as its pager or its memory goes. A frame is set aside for a
//! page as it is asked for. So whoever needs it learns at once if memory is
//! short, as with other memory, and a page that was asked for can always be
//! supplied.
//!
//! What waits for a page is a thread whose access faulted
//! (`scheduler::user_exception`), or one in a call that reads its own
//! memory ([`super::user`]) or a VMO's. It holds no lock. A call of the
//! pager's own process fails instead (`ShouldWait`), as it could be waiting
//! for itself.
//!
//! What the kernel keeps for a pager is bounded: a request and a frame for
//! a page that is not there, and `abi::PAGER_MAX_MEMORIES` keys, those that
//! the pager has yet to hear are free among them.

use alloc::collections::BTreeMap;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::ops::Range;

use abi::signals::READABLE;
use abi::{Error, PagerRequest};

use super::{PAGE_SIZE, freeing, phys, phys_to_virt};
use crate::architecture::memory::sync_instructions;
use crate::capability::{Signals, new_koid};
use crate::scheduler::{self, WakeReason};
use crate::synchronization::SpinLock;

/// The most pages one request is for.
const REQUEST_PAGES: u64 = 256;

/// The most pages a call asks for at once, of those it reads next.
const CALL_PAGES: u64 = 64;

/// The answer to a request for a page, and those who wait for it.
struct Answer {
    /// [`LOOK_AGAIN`](Answer::LOOK_AGAIN) or [`FAILED`](Answer::FAILED),
    /// once it is given.
    signals: Signals,
}

impl Answer {
    /// The page is there, or its memory is not used any more.
    const LOOK_AGAIN: u32 = 1;
    /// The page cannot be had.
    const FAILED: u32 = 2;

    fn give(&self, answer: u32) {
        self.signals.update(0, answer);
    }

    /// Has the current thread wait for the answer: `Io` if the page cannot
    /// be had, `Canceled` if the thread is killed first. An interruption
    /// waits until the thread returns to its code.
    fn wait(&self) -> Result<(), Error> {
        let cur = scheduler::current();
        let id = new_koid();
        loop {
            match self.signals.active() {
                0 => {}
                Answer::LOOK_AGAIN => return Ok(()),
                _ => return Err(Error::Io),
            }
            self.signals.add_waiter(id, cur.clone(), Answer::LOOK_AGAIN | Answer::FAILED);
            let reason = scheduler::block(None);
            self.signals.remove_waiter(id);
            if reason == WakeReason::Killed {
                return Err(Error::Canceled);
            }
        }
    }
}

/// A page that was asked for and is not answered yet.
struct Asked {
    /// The frame set aside for it.
    frame: u64,
    /// The place of its request in the pager's queue, until that is taken.
    place: u64,
    /// Its answer, if anyone waits for that.
    answer: Option<Arc<Answer>>,
}

/// Memory whose pages a pager supplies.
pub struct Memory {
    pub koid: u64,
    key: u64,
    /// How many pages it has.
    pages: u64,
    pager: Weak<Pager>,
    /// The pager's process, by its kernel object id.
    owner: u64,
    state: SpinLock<State>,
}

#[derive(Default)]
struct State {
    /// The pages that are there: page -> frame.
    there: BTreeMap<u64, u64>,
    asked: BTreeMap<u64, Asked>,
}

impl Memory {
    /// How many pages it has.
    pub fn pages(&self) -> u64 {
        self.pages
    }

    /// The bytes of memory it takes: its pages that are there, and the
    /// frames set aside for those asked for.
    pub fn committed_bytes(&self) -> u64 {
        let state = self.state.lock();
        (state.there.len() + state.asked.len()) as u64 * PAGE_SIZE
    }

    /// The frame of page `page`, if it is there.
    pub fn page(&self, page: u64) -> Option<u64> {
        self.state.lock().there.get(&page).copied()
    }

    /// Calls `each` with the pages of `range` that are there and their
    /// frames, until it returns `false`.
    pub fn each_page(&self, range: Range<u64>, mut each: impl FnMut(u64, u64) -> bool) {
        self.state.lock().there.range(range).all(|(&page, &frame)| each(page, frame));
    }

    /// Asks for those of `pages` that are neither there nor asked for, and
    /// returns the first one's answer, to wait for: `None` if that page is
    /// there. `Io` if there is no pager any more, `NoMemory` if there is no
    /// frame for the first.
    fn ask(&self, pages: Range<u64>) -> Result<Option<Arc<Answer>>, Error> {
        let pager = self.pager.upgrade().ok_or(Error::Io)?;
        let first = pages.start;
        let mut state = self.state.lock();
        if state.there.contains_key(&first) {
            return Ok(None);
        }
        for page in pages {
            if state.there.contains_key(&page) || state.asked.contains_key(&page) {
                continue;
            }
            let Some(frame) = phys::alloc_user() else { break };
            let place = pager.inner.lock().queue(Wanted { key: self.key, page: Some(page) });
            state.asked.insert(page, Asked { frame, place, answer: None });
        }
        let asked = state.asked.get_mut(&first).ok_or(Error::NoMemory)?;
        let answer = asked.answer.get_or_insert_with(|| Arc::new(Answer { signals: Signals::new(0) })).clone();
        drop(state);
        pager.show();
        Ok(Some(answer))
    }

    /// Supplies page `page`, all of which `fill` writes: it stays as it is
    /// if it is there already. One that no one asked for is left out if
    /// memory is short.
    pub fn supply(&self, page: u64, fill: impl FnOnce(&mut [u8]) -> Result<(), Error>) -> Result<(), Error> {
        let set_aside = {
            let state = self.state.lock();
            if state.there.contains_key(&page) {
                return Ok(());
            }
            state.asked.get(&page).map(|asked| asked.frame)
        };
        let Some(frame) = set_aside.or_else(phys::alloc_user) else { return Ok(()) };
        // SAFETY: a frame that is this page's alone, direct-mapped, which no
        // one else reaches before the page is there.
        let bytes = unsafe { core::slice::from_raw_parts_mut(phys_to_virt(frame) as *mut u8, PAGE_SIZE as usize) };
        if let Err(e) = fill(bytes) {
            if set_aside.is_none() {
                phys::free(frame);
            }
            return Err(e);
        }
        let asked = {
            let mut state = self.state.lock();
            state.there.insert(page, frame);
            state.asked.remove(&page)
        };
        if let Some(asked) = asked {
            self.answer(asked, Answer::LOOK_AGAIN);
        }
        Ok(())
    }

    /// The bytes of `range` are others now: `write` writes those of each
    /// page that is there, by where they start in `range`. Changes at most
    /// `most` pages, and returns the byte to go on from, if there may be
    /// more.
    pub fn update(
        &self,
        range: Range<u64>,
        most: usize,
        mut write: impl FnMut(usize, &mut [u8]) -> Result<(), Error>,
    ) -> Result<Option<u64>, Error> {
        let mut pages = range.start / PAGE_SIZE..range.end.div_ceil(PAGE_SIZE);
        for _ in 0..most {
            let next = self.state.lock().there.range(pages.clone()).next().map(|(&page, &frame)| (page, frame));
            let Some((page, frame)) = next else { return Ok(None) };
            let start = range.start.max(page * PAGE_SIZE);
            let end = range.end.min((page + 1) * PAGE_SIZE);
            let at = phys_to_virt(frame) + start % PAGE_SIZE;
            // SAFETY: bytes of a frame that is the page's for as long as the
            // memory is there, direct-mapped. The kernel reads or writes
            // them only while it is locked, as it is now; programs that
            // have the page see it change, as with any memory they share.
            let bytes = unsafe { core::slice::from_raw_parts_mut(at as *mut u8, (end - start) as usize) };
            write((start - range.start) as usize, bytes)?;
            // It may be code that is running.
            sync_instructions(at, end - start);
            pages.start = page + 1;
        }
        Ok(Some(pages.start * PAGE_SIZE).filter(|&next| next < range.end))
    }

    /// The pages of `range` that were asked for cannot be had. Takes at most
    /// as many as a step frees ([`freeing::STEP`]), and returns the page to
    /// go on from, if there may be more.
    pub fn fail(&self, range: Range<u64>) -> Option<u64> {
        let failed: Vec<(u64, Asked)> =
            self.state.lock().asked.extract_if(range, |_, _| true).take(freeing::STEP).collect();
        let next = failed.last().filter(|_| failed.len() == freeing::STEP).map(|(page, _)| page + 1);
        for (_, asked) in failed {
            phys::free(asked.frame);
            self.answer(asked, Answer::FAILED);
        }
        next
    }

    /// Answers those who wait for a page that was `asked` for: its request
    /// leaves the queue, if it still waits there.
    fn answer(&self, asked: Asked, answer: u32) {
        if let Some(pager) = self.pager.upgrade() {
            pager.inner.lock().queue.remove(&asked.place);
            pager.show();
        }
        if let Some(waited_for) = asked.answer {
            waited_for.give(answer);
        }
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        let State { there, asked } = core::mem::take(&mut *self.state.lock());
        if let Some(pager) = self.pager.upgrade() {
            let mut inner = pager.inner.lock();
            for asked in asked.values() {
                inner.queue.remove(&asked.place);
            }
            // Unless it never was known by its key ([`Pager::admit`]).
            if let Some(Key::Used(memory)) = inner.keys.get(&self.key)
                && core::ptr::eq(memory.as_ptr(), self)
            {
                let place = inner.queue(Wanted { key: self.key, page: None });
                inner.keys.insert(self.key, Key::Gone(place));
            }
            drop(inner);
            pager.show();
        }
        for asked in asked.into_values() {
            phys::free(asked.frame);
            // Whoever waits for the page finds that its mapping is gone.
            if let Some(answer) = asked.answer {
                answer.give(Answer::LOOK_AGAIN);
            }
        }
        freeing::free(there);
    }
}

/// Pages of a pager's memory, the first of which the current thread needs
/// and is not there.
pub struct Absent {
    memory: Arc<Memory>,
    pages: Range<u64>,
}

impl Absent {
    pub fn new(memory: &Arc<Memory>, pages: Range<u64>) -> Absent {
        Absent { memory: memory.clone(), pages }
    }

    /// Waits until the page can be looked for again: `Io` if it cannot be
    /// had, `NoMemory` if there is no frame for it, `Canceled` if the thread
    /// is killed as it waits. The caller holds no lock.
    pub fn wait(self) -> Result<(), Error> {
        self.wait_for(1)
    }

    /// [`Absent::wait`], for a call that needs the first `count` of the
    /// pages: `ShouldWait` in the pager's own process.
    pub fn wait_in_call(self, count: u64) -> Result<(), Error> {
        if scheduler::current().process.as_ref().is_some_and(|p| p.koid == self.memory.owner) {
            return Err(Error::ShouldWait);
        }
        self.wait_for(count.min(CALL_PAGES))
    }

    fn wait_for(self, count: u64) -> Result<(), Error> {
        let Range { start, end } = self.pages;
        let answer = self.memory.ask(start..end.min(start + count))?;
        // To wait for a page of it is not to use the memory.
        drop(self.memory);
        answer.map_or(Ok(()), |answer| answer.wait())
    }
}

/// What a pager is to hear of the memory of `key`: that page `page` of it
/// is needed, or that no one can reach it any more.
struct Wanted {
    key: u64,
    page: Option<u64>,
}

/// What a key stands for.
enum Key {
    /// Memory that someone can reach.
    Used(Weak<Memory>),
    /// Memory that is gone: the place in the queue of the request that says
    /// so.
    Gone(u64),
}

#[derive(Default)]
struct Inner {
    keys: BTreeMap<u64, Key>,
    /// The requests that wait to be taken, by their places, which only
    /// grow: the oldest first.
    queue: BTreeMap<u64, Wanted>,
    next: u64,
}

impl Inner {
    /// Queues a request, and returns its place.
    fn queue(&mut self, wanted: Wanted) -> u64 {
        let place = self.next;
        self.next += 1;
        self.queue.insert(place, wanted);
        place
    }
}

pub struct Pager {
    pub koid: u64,
    /// `READABLE` while requests wait to be taken.
    pub signals: Signals,
    /// The process that made it, by its kernel object id.
    owner: u64,
    inner: SpinLock<Inner>,
}

impl Pager {
    /// A pager of the process with the kernel object id `owner`.
    pub fn new(owner: u64) -> Arc<Pager> {
        Arc::new(Pager { koid: new_koid(), signals: Signals::new(0), owner, inner: SpinLock::new(Inner::default()) })
    }

    /// New memory of `pages` pages with the key `key`, none of which is
    /// there. It is known by its key once it is [`admit`](Pager::admit)ted.
    /// `AlreadyExists` if someone can reach memory of that key.
    pub fn create_memory(self: &Arc<Pager>, key: u64, pages: u64) -> Result<Arc<Memory>, Error> {
        let inner = self.inner.lock();
        match inner.keys.get(&key) {
            Some(Key::Used(_)) => return Err(Error::AlreadyExists),
            None if inner.keys.len() >= abi::PAGER_MAX_MEMORIES => return Err(Error::LimitReached),
            _ => {}
        }
        Ok(Arc::new(Memory {
            koid: new_koid(),
            key,
            pages,
            pager: Arc::downgrade(self),
            owner: self.owner,
            state: SpinLock::new(State::default()),
        }))
    }

    /// User space has a handle to `memory` now, new memory of this pager's.
    pub fn admit(&self, memory: &Arc<Memory>) {
        let mut inner = self.inner.lock();
        if let Some(Key::Gone(place)) = inner.keys.insert(memory.key, Key::Used(Arc::downgrade(memory))) {
            // That the key's last memory is gone goes unsaid: it would be
            // taken for the end of this one.
            inner.queue.remove(&place);
        }
        drop(inner);
        self.show();
    }

    /// The memory of `key`, if someone can reach it.
    pub fn memory(&self, key: u64) -> Option<Arc<Memory>> {
        match self.inner.lock().keys.get(&key) {
            Some(Key::Used(memory)) => memory.upgrade(),
            _ => None,
        }
    }

    /// Takes up to `max` of the requests that wait, oldest first. Pages that
    /// follow each other, asked for one after the other, are one request.
    pub fn take(&self, max: usize) -> Vec<PagerRequest> {
        let mut taken = Vec::new();
        let mut inner = self.inner.lock();
        while taken.len() < max
            && let Some((_, Wanted { key, page })) = inner.queue.pop_first()
        {
            let Some(first) = page else {
                inner.keys.remove(&key);
                taken.push(PagerRequest { key, offset: 0, len: 0 });
                continue;
            };
            let mut count = 1;
            while count < REQUEST_PAGES
                && let Some(next) = inner.queue.first_entry()
                && next.get().key == key
                && next.get().page == Some(first + count)
            {
                next.remove();
                count += 1;
            }
            taken.push(PagerRequest { key, offset: first * PAGE_SIZE, len: count * PAGE_SIZE });
        }
        drop(inner);
        self.show();
        taken
    }

    /// Shows by [`READABLE`] whether requests wait.
    fn show(&self) {
        let none = self.inner.lock().queue.is_empty();
        if none {
            self.signals.update(READABLE, 0);
        } else {
            self.signals.update(0, READABLE);
        }
    }
}

impl Drop for Pager {
    /// No one supplies its memories any more: whoever waits for one of their
    /// pages gives up.
    fn drop(&mut self) {
        let keys = core::mem::take(&mut self.inner.lock().keys);
        for key in keys.into_values() {
            if let Key::Used(memory) = key
                && let Some(memory) = memory.upgrade()
            {
                while memory.fail(0..memory.pages).is_some() {}
            }
        }
    }
}
