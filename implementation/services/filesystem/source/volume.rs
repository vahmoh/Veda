// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A home at work: many requests at once, saves, and what is done
//! meanwhile, apart from the disk itself.
//!
//! The service is one thread and never waits for the disk. It runs a
//! request with [`Volume::attempt`]; one that has to wait says so
//! ([`Stop::Wait`]), and is run again, whole, once [`Volume::ready`] names
//! it. What the disk is to do comes from [`Volume::next_task`], many things
//! at once, and [`Volume::done`] is told how each ended, in any order.
//!
//! What goes on beside the requests ([`Volume::work`]):
//!
//! * **Saves.** What changed in `/home` is saved once nothing changed for
//!   half a second, and after five seconds at the latest; at once if someone
//!   asks for it, if room or memory is short, or if the home has a new lock.
//!   `/tmp` is on the disk too, to take no memory, but no one needs it saved.
//! * **Early writes.** Files' contents go to the disk before their save when
//!   many wait, and so leave memory. A program that writes faster than the
//!   disk waits ([`Volume::may_change`]).
//! * **Clearing** what was removed, a piece at a time, and telling the drive
//!   which blocks are free then.
//!
//! A save that fails is tried again, whole. Until then what changed stays in
//! memory, as much as may wait to be written.
//!
//! Without a disk the home is in memory alone, and none of this but clearing
//! is done.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet, VecDeque};
use alloc::rc::Rc;
use alloc::vec::Vec;

use encryption::Lock;
use proto::fs::FsError;

use crate::home::{Attempt, BLOCK, Cover, Home, Operation, Page, Step, Stop, Waiting, Wanted};

/// Changes are saved once nothing changed for this long...
const SAVE_QUIET_NS: u64 = 500_000_000;
/// ... or at the latest this long after the first unsaved change.
const SAVE_MAX_DELAY_NS: u64 = 5_000_000_000;
/// What failed to be written is tried again this long after.
const RETRY_NS: u64 = 30_000_000_000;
/// Blocks of one task.
pub const TASK: usize = 32;
/// Tasks under way at once, and those of them that may be other than reads:
/// whoever waits for a file does not wait for a save.
pub const TASKS: usize = 32;
const WRITES: usize = 24;
/// Blocks written early before the drive is flushed, at the most.
const BATCH: usize = 8192;
/// Items cleared in one step, and steps between looking after requests.
const CLEARED: usize = 8;
const CLEARED_AT_ONCE: usize = 16;
/// The drive is told of runs of so many free blocks and more: 32 KiB.
const TRIMMED: u64 = 8;
/// Two requests are made in the same moment if the clock did not move
/// between them. Then one is a nanosecond later. (A clock that was set back
/// by more is believed.)
const SAME_MOMENT: i64 = 1_000_000_000;

/// The number of what clears, which no connection has, and its one job.
const CLEARING: u64 = u64::MAX;
const CLEARING_JOB: Key = (CLEARING, 0);

/// What the disk is to do. Tasks under way together may be done in any
/// order.
#[derive(Clone)]
pub enum Task {
    /// Reads so many blocks from this one on.
    Read(u64, usize),
    /// Writes blocks from this one on.
    Write(u64, Vec<Rc<Page>>),
    /// Makes what was written and answered durable.
    Flush,
    /// So many blocks from this one on hold nothing any more.
    Discard(u64, u64),
}

/// Where blocks go that leave memory, to be had again sooner than from the
/// disk, if they are still there.
pub trait Reserve {
    fn put(&mut self, block: u64, sum: u32, page: &Page);
    /// Gives a block back, if it is there with this checksum.
    fn get(&mut self, block: u64, sum: u32) -> Option<Rc<Page>>;
}

/// What the service is to say in its log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// What changed could not be saved; it is tried again.
    NotSaved(FsError),
    /// It is saved after all.
    Saved,
    /// Something that no rule allows was found. The home is not written any
    /// more, and the disk keeps what the last save left.
    Wrong,
    /// Something that was removed cannot be cleared: its room is lost until
    /// the next start.
    NotCleared(FsError),
}

/// Why a request waits.
enum Until {
    /// So many blocks are still to come.
    Read(usize),
    /// Others have their turn.
    Turn,
    /// Less waits to be written.
    Written,
    /// What was removed left its room.
    Room,
    /// A save is on the disk.
    Saved(u64),
}

/// A request that waits, or a part of one.
struct Job {
    waiting: Waiting,
    /// When it is made, for the files it changes.
    now: i64,
    until: Until,
    /// It found no room, and waited for some once.
    sought_room: bool,
}

/// The number of whoever made a request, and which of its attempts it is.
type Key = (u64, u32);

/// A block that someone waits for.
#[derive(Default)]
struct Read {
    /// Who, for what, and whether that was so before the disk was asked:
    /// what it gives then may be older than what is wanted since.
    wanted: Vec<(Key, Wanted, bool)>,
    is_asked: bool,
    /// The disk failed to give it once.
    has_failed: bool,
}

/// What a task under way is for.
enum Purpose {
    Read(u64, usize),
    /// A step of the save.
    Save,
    /// Blocks written early, or the flush after them.
    Early,
    EarlyFlush,
    Trim(u64, u64),
}

/// A save under way, or what a start has to do before anything else is
/// written.
struct Save {
    /// The generation it is of; 0 for what a start does.
    generation: u64,
    steps: Vec<Step>,
    /// The next step to give out.
    next: usize,
    /// Tasks under way, and whether a flush is among them: nothing goes out
    /// with it.
    under_way: usize,
    is_flushing: bool,
    failure: Option<FsError>,
    /// Not before then, after it failed.
    not_before: u64,
}

/// Blocks written before their save.
#[derive(Default)]
struct Early {
    /// To be given out, and given out already.
    queue: VecDeque<(u64, Rc<Page>)>,
    blocks: Vec<u64>,
    under_way: usize,
    failure: Option<FsError>,
    is_flushing: bool,
    /// None begins before then, after some failed.
    not_before: u64,
}

impl Early {
    fn is_idle(&self) -> bool {
        self.queue.is_empty() && self.blocks.is_empty() && self.under_way == 0
    }
}

/// A home at work.
pub struct Volume {
    home: Home,
    cover: Option<Cover>,
    reserve: Option<Box<dyn Reserve>>,
    /// It is kept on a disk.
    is_kept: bool,
    /// Blocks in memory besides those that wait to be written.
    cache: usize,
    /// The time, in nanoseconds of UTC since 1970, and when the last request
    /// was made.
    clock: fn() -> i64,
    last: i64,

    jobs: BTreeMap<Key, Job>,
    /// Whose request is made now, and how many attempts it had.
    current: Key,
    ready: VecDeque<u64>,
    reads: BTreeMap<u64, Read>,
    /// Those of them that the disk is to be asked for.
    to_read: BTreeSet<u64>,

    tasks: BTreeMap<u64, Purpose>,
    writes: usize,
    next_task: u64,

    /// When the first and the latest unsaved change in `/home` was made.
    dirty: Option<(u64, u64)>,
    /// Someone waits for a save.
    is_asked: bool,
    save: Option<Save>,
    /// The generation that is on the disk.
    saved: u64,
    /// The home cannot be changed, and whoever waited for that knows.
    is_over: bool,
    /// How many saves failed, and whether the last thing written did.
    failures: u64,
    is_failing: bool,
    early: Early,
    /// The save after which there is no more room to be had.
    room_after: Option<u64>,
    /// The save after which the disk has no other lock than the home's.
    locked_after: u64,

    /// What is cleared comes after this object on the list; `None` if
    /// nothing is left.
    clearing: Option<u64>,
    /// Objects that are open, and how often: they are not cleared.
    held: BTreeMap<u64, u32>,
    trims: VecDeque<(u64, u64)>,
    trims_under_way: usize,
    notices: Vec<Notice>,
}

impl Volume {
    /// A home that was opened or made, and what is to be done before
    /// anything else is written to its disk. `cache` blocks stay in memory
    /// besides those that wait to be written.
    pub fn new(mut home: Home, cover: Option<Cover>, steps: Vec<Step>, cache: usize, clock: fn() -> i64) -> Volume {
        home.set_cache(cache);
        home.set_trim(TRIMMED);
        let generation = home.generation();
        let save =
            Save { generation: 0, steps, next: 0, under_way: 0, is_flushing: false, failure: None, not_before: 0 };
        let mut volume = Volume::with(home, cover, cache, clock);
        volume.save = Some(save).filter(|save| !save.steps.is_empty());
        volume.saved = generation - 1;
        volume.is_kept = true;
        volume
    }

    /// A home in memory alone.
    pub fn in_memory(home: Home, clock: fn() -> i64) -> Volume {
        Volume::with(home, None, 0, clock)
    }

    fn with(home: Home, cover: Option<Cover>, cache: usize, clock: fn() -> i64) -> Volume {
        let is_read_only = home.is_read_only();
        Volume {
            home,
            cover,
            reserve: None,
            is_kept: false,
            cache,
            clock,
            last: 0,
            jobs: BTreeMap::new(),
            current: (0, 0),
            ready: VecDeque::new(),
            reads: BTreeMap::new(),
            to_read: BTreeSet::new(),
            tasks: BTreeMap::new(),
            writes: 0,
            next_task: 1,
            dirty: None,
            is_asked: false,
            save: None,
            saved: 0,
            is_over: is_read_only,
            failures: 0,
            is_failing: false,
            early: Early::default(),
            room_after: None,
            locked_after: 0,
            clearing: (!is_read_only).then_some(0),
            held: BTreeMap::new(),
            trims: VecDeque::new(),
            trims_under_way: 0,
            notices: Vec::new(),
        }
    }

    /// Has blocks that leave memory put here.
    pub fn set_reserve(&mut self, reserve: Box<dyn Reserve>) {
        self.home.keep_left();
        self.reserve = Some(reserve);
    }

    /// The home itself, to ask about it.
    pub fn home(&self) -> &Home {
        &self.home
    }

    /// Whether it is kept on a disk, and can be changed.
    pub fn is_kept(&self) -> bool {
        self.is_kept
    }

    pub fn is_read_only(&self) -> bool {
        self.home.is_read_only()
    }

    /// Whether the disk did not take what was written last.
    pub fn is_failing(&self) -> bool {
        self.is_failing
    }

    /// Encrypts what goes to the blocks from `first` on, if the home is
    /// encrypted.
    pub fn hide(&self, first: u64, bytes: &mut [u8]) {
        let Some(cover) = &self.cover else { return };
        for (block, page) in (first..).zip(bytes.as_chunks_mut::<BLOCK>().0) {
            cover.hide(block, page);
        }
    }

    /// What there is to say in the log.
    pub fn take_notices(&mut self) -> Vec<Notice> {
        core::mem::take(&mut self.notices)
    }

    // Requests.

    /// What is attempted next is a request of `id`, from its first attempt
    /// on.
    pub fn begin(&mut self, id: u64) {
        self.current = (id, 0);
    }

    /// The request of `id` was answered, or given up.
    pub fn end(&mut self, id: u64) {
        while let Some((&key, _)) = self.jobs.range((id, 0)..=(id, u32::MAX)).next() {
            self.jobs.remove(&key);
        }
        self.ready.retain(|ready| *ready != id);
    }

    /// The next that has a request to be run again.
    pub fn ready(&mut self) -> Option<u64> {
        self.ready.pop_front()
    }

    /// The wait of `key` is over.
    fn make_ready(ready: &mut VecDeque<u64>, (id, _): Key) {
        // What clears goes on with the rest of the work.
        if id != CLEARING {
            ready.push_back(id);
        }
    }

    fn next_key(&mut self) -> Key {
        let key = self.current;
        self.current.1 += 1;
        key
    }

    /// A moment that no other request is made in.
    fn moment(&mut self) -> i64 {
        let now = (self.clock)();
        self.last = if (now..now.saturating_add(SAME_MOMENT)).contains(&self.last) { self.last + 1 } else { now };
        self.last
    }

    fn job(&mut self, key: Key) -> Job {
        self.jobs.remove(&key).unwrap_or_else(|| Job {
            waiting: Waiting::default(),
            now: self.moment(),
            until: Until::Turn,
            sought_room: false,
        })
    }

    /// Makes a part of a request that is one step: all that `work` does, or
    /// nothing. It waits for the blocks that are missing, and once for room
    /// that is about to be free. Run again, the request makes the attempts
    /// before it again too.
    pub fn attempt<T>(&mut self, work: impl FnMut(&mut Operation) -> Attempt<T>) -> Attempt<T> {
        let key = self.next_key();
        self.attempt_as(key, work)
    }

    fn attempt_as<T>(&mut self, key: Key, mut work: impl FnMut(&mut Operation) -> Attempt<T>) -> Attempt<T> {
        let mut job = self.job(key);
        let done = loop {
            let done = self.home.attempt(&mut job.waiting, job.now, &mut work);
            if !matches!(done, Err(Stop::Wait)) || !self.look_in_reserve(&mut job) {
                break done;
            }
        };
        self.fill_reserve();
        match done {
            Err(Stop::Wait) => {
                let wanted = job.waiting.wanted().to_vec();
                if wanted.is_empty() {
                    return Err(FsError::Io.into());
                }
                job.until = Until::Read(wanted.len());
                for wanted in wanted {
                    let block = wanted.block();
                    let read = self.reads.entry(block).or_default();
                    read.wanted.push((key, wanted, !read.is_asked));
                    if !read.is_asked {
                        self.to_read.insert(block);
                    }
                }
            }
            Err(Stop::Failed(FsError::NoSpace)) if !job.sought_room && self.is_room_to_come(key) => {
                job.sought_room = true;
                job.until = Until::Room;
            }
            done => return done,
        }
        self.jobs.insert(key, job);
        Err(Stop::Wait)
    }

    /// Whether the reserve had something that a request waits for.
    fn look_in_reserve(&mut self, job: &mut Job) -> bool {
        let Some(reserve) = &mut self.reserve else { return false };
        let mut has_some = false;
        for wanted in job.waiting.wanted().to_vec() {
            if let Some(page) = reserve.get(wanted.block(), wanted.sum())
                && wanted.is(&page)
            {
                self.home.arrived(&mut job.waiting, wanted, Some(page));
                has_some = true;
            }
        }
        has_some
    }

    fn fill_reserve(&mut self) {
        let Some(reserve) = &mut self.reserve else { return };
        for (block, sum, page) in self.home.take_left() {
            reserve.put(block, sum, &page);
        }
    }

    fn wait(&mut self, key: Key, until: Until) {
        if matches!(until, Until::Turn) {
            Volume::make_ready(&mut self.ready, key);
        }
        let job = self.job(key);
        self.jobs.insert(key, Job { until, ..job });
    }

    /// Lets others have their turn before a long request goes on.
    pub fn yield_turn(&mut self) {
        let key = self.next_key();
        self.wait(key, Until::Turn);
    }

    /// Whether a request may change something now, or has to wait since too
    /// much waits to be written.
    pub fn may_change(&mut self) -> Attempt<()> {
        let key = self.next_key();
        self.jobs.remove(&key);
        if self.home.is_read_only() {
            return Err(FsError::ReadOnly.into());
        }
        if !self.is_crowded() {
            return Ok(());
        }
        if self.is_failing {
            return Err(FsError::Io.into());
        }
        self.wait(key, Until::Written);
        Err(Stop::Wait)
    }

    /// Whether so much waits to be written that no more is taken.
    fn is_crowded(&self) -> bool {
        self.is_kept && self.home.stuck() >= self.cache / 2
    }

    /// Whether what was removed leaves room that no one can have yet. What
    /// clears that waits for saves alone.
    fn is_room_to_come(&self, (id, _): Key) -> bool {
        self.clearing.is_some() && id != CLEARING || self.is_kept && self.home.held() > 0
    }

    /// Something in `/home` changed: it is saved soon.
    pub fn changed(&mut self, now: u64) {
        let first = self.dirty.map_or(now, |(first, _)| first);
        self.dirty = Some((first, now));
    }

    /// Asks for what changed in `/home` to be saved now: the save that has
    /// it ([`is_saved`](Self::is_saved)), and how many failed before.
    pub fn ask_save(&mut self) -> (u64, u64) {
        let is_dirty = self.is_kept && self.dirty.is_some() && !self.home.is_read_only();
        self.is_asked |= is_dirty;
        // One that failed is tried again at once.
        self.save.iter_mut().for_each(|save| save.not_before = 0);
        let under_way = self.save.as_ref().map_or(self.saved, |save| save.generation);
        (if is_dirty { self.home.generation() } else { under_way }, self.failures)
    }

    /// Whether a save is on the disk, or has to be waited for. It failed if
    /// more than so many failed: it is tried again, but no one waits.
    pub fn is_saved(&mut self, save: (u64, u64)) -> Attempt<()> {
        let key = self.next_key();
        self.jobs.remove(&key);
        match self.outcome(save) {
            Some(outcome) => Ok(outcome?),
            None => {
                self.wait(key, Until::Saved(save.0));
                Err(Stop::Wait)
            }
        }
    }

    /// The same for whoever looks again by themselves; `None` while the save
    /// is to be waited for.
    pub fn outcome(&self, (generation, failures): (u64, u64)) -> Option<Result<(), FsError>> {
        if self.saved >= generation {
            return Some(Ok(()));
        }
        (self.failures != failures || self.home.is_read_only()).then_some(Err(FsError::Io))
    }

    /// Has the home's key, which it is encrypted with, locked in `lock` from
    /// now on: the save after which no other lock opens the home, as
    /// [`ask_save`](Self::ask_save) says one. That is the next but one, as
    /// each writes one of the two superblocks, and both are made at once.
    /// After the first of them, either lock opens it.
    pub fn set_lock(&mut self, lock: Lock) -> (u64, u64) {
        self.home.set_lock(lock);
        self.locked_after = self.home.generation() + 1;
        self.save.iter_mut().for_each(|save| save.not_before = 0);
        (self.locked_after, self.failures)
    }

    /// An object is open: it is not cleared, though no name leads to it.
    pub fn hold(&mut self, object: u64) {
        *self.held.entry(object).or_default() += 1;
    }

    /// Something that had it open closed it: whether that was the last.
    pub fn release(&mut self, object: u64) -> bool {
        let Some(count) = self.held.get_mut(&object) else { return false };
        *count -= 1;
        if *count > 0 {
            return false;
        }
        self.held.remove(&object);
        // It may have been passed over.
        if !self.home.is_read_only() {
            self.clearing = Some(0);
        }
        true
    }

    pub fn is_held(&self, object: u64) -> bool {
        self.held.contains_key(&object)
    }

    /// Those whose wait is over are ready.
    fn wake(&mut self, is_over: impl Fn(&Until) -> bool) {
        for (key, job) in &mut self.jobs {
            if is_over(&job.until) && !matches!(job.until, Until::Turn) {
                job.until = Until::Turn;
                Volume::make_ready(&mut self.ready, *key);
            }
        }
    }

    // What goes on beside them.

    /// Goes on with what no request asked for, at `now` (on a clock that
    /// never goes back): whether there is more of it to do at once.
    pub fn work(&mut self, now: u64) -> bool {
        if self.clearing.is_none() && self.home.take_to_clear() {
            self.clearing = Some(0);
        }
        let has_more = self.clear();
        self.look_for_room();
        if self.is_kept {
            // A save goes first: early writes that begin again and again
            // would keep it waiting.
            self.begin_save(now);
            self.begin_early(now);
        }
        self.look_if_wrong();
        has_more
    }

    /// Clears some of what was removed: whether more is left, and can go on
    /// at once.
    fn clear(&mut self) -> bool {
        for _ in 0..CLEARED_AT_ONCE {
            let Some(after) = self.clearing else { return false };
            if self.home.is_read_only() {
                self.clearing = None;
                return false;
            }
            let is_waiting = self.jobs.get(&CLEARING_JOB).is_some_and(|job| !matches!(job.until, Until::Turn));
            if is_waiting || self.is_crowded() {
                return false;
            }
            let (held, mut at) = (core::mem::take(&mut self.held), after);
            let done = self.attempt_as(CLEARING_JOB, |operation| {
                at = after;
                while let Some(object) = operation.to_clear(at)? {
                    at = object;
                    if !held.contains_key(&object) {
                        return Ok(Some(operation.clear(object, CLEARED)?));
                    }
                }
                Ok(None)
            });
            self.held = held;
            self.clearing = match done {
                Ok(Some(true)) => Some(at),
                // The rest of it is next.
                Ok(Some(false)) => Some(at - 1),
                // Clearing puts more on the list, also before what it has
                // passed.
                Ok(None) if self.home.take_to_clear() => Some(0),
                Ok(None) => None,
                Err(Stop::Wait) => return false,
                Err(Stop::Failed(error)) => {
                    self.notices.push(Notice::NotCleared(error));
                    Some(at)
                }
            };
        }
        self.clearing.is_some()
    }

    /// Goes on for those who wait for room: once what was removed is
    /// cleared, the next two saves make it free.
    fn look_for_room(&mut self) {
        let is_waiting = |(key, job): (&Key, &Job)| matches!(job.until, Until::Room).then_some(key.0 == CLEARING);
        let mut waiting = self.jobs.iter().filter_map(is_waiting).peekable();
        if waiting.peek().is_none() {
            self.room_after = None;
            return;
        }
        // Clearing itself may need room before it can go on.
        let is_clearing_waiting = waiting.any(|is_clearing| is_clearing);
        if self.clearing.is_some() && !is_clearing_waiting && !self.is_failing {
            return;
        }
        let after = *self.room_after.get_or_insert(self.home.generation() + 1);
        let is_trimmed = self.trims.is_empty() && self.trims_under_way == 0;
        let is_made = !self.is_kept || self.saved >= after && is_trimmed;
        if !is_made && !self.is_failing && !self.home.is_read_only() {
            return;
        }
        self.room_after = None;
        if is_clearing_waiting {
            self.jobs.entry(CLEARING_JOB).and_modify(|job| job.until = Until::Turn);
        } else {
            self.wake(|until| matches!(until, Until::Room));
        }
    }

    /// Has contents written before their save, if many wait.
    fn begin_early(&mut self, now: u64) {
        let many = self.home.unwritten() >= (self.cache / 4).max(1);
        if many && self.save.is_none() && self.early.is_idle() && now >= self.early.not_before {
            // As far as half of those that began it.
            let count = (self.home.unwritten() - self.cache / 8).clamp(1, BATCH);
            self.early.queue = self.home.early(count).into();
        }
    }

    /// When the next save is due, for what changed in `/home`.
    fn due(&self) -> u64 {
        self.dirty.map_or(u64::MAX, |(first, last)| {
            last.saturating_add(SAVE_QUIET_NS).min(first.saturating_add(SAVE_MAX_DELAY_NS))
        })
    }

    /// Whether a save is wanted now.
    fn is_save_wanted(&self, now: u64) -> bool {
        // Those who wait for room need two, for what the one before the
        // last had.
        let for_room = self.room_after.is_some_and(|after| self.saved < after);
        // What waits to be written and is not contents leaves memory by a
        // save alone.
        let for_memory = self.is_crowded();
        let for_lock = self.saved < self.locked_after;
        self.is_asked || for_room || for_memory || for_lock || now >= self.due()
    }

    fn begin_save(&mut self, now: u64) {
        if self.save.is_some() || !self.early.is_idle() || !self.is_save_wanted(now) || self.home.is_read_only() {
            return;
        }
        let generation = self.home.generation();
        match self.home.seal((self.clock)()) {
            Some(steps) => {
                self.save = Some(Save {
                    generation,
                    steps,
                    next: 0,
                    under_way: 0,
                    is_flushing: false,
                    failure: None,
                    not_before: 0,
                });
                (self.dirty, self.is_asked) = (None, false);
            }
            None => self.look_if_wrong(),
        }
    }

    /// If the home cannot be written any more, no one waits for that.
    fn look_if_wrong(&mut self) {
        if self.home.is_read_only() && !core::mem::replace(&mut self.is_over, true) {
            self.notices.push(Notice::Wrong);
            (self.dirty, self.is_asked, self.room_after, self.clearing) = (None, false, None, None);
            self.wake(|until| !matches!(until, Until::Read(_)));
        }
    }

    /// When [`work`](Self::work) has something to do next, if nothing else
    /// happens.
    pub fn deadline(&self) -> u64 {
        if !self.is_kept || self.home.is_read_only() {
            return u64::MAX;
        }
        match &self.save {
            Some(save) if save.under_way == 0 && save.not_before > 0 => save.not_before,
            Some(_) => u64::MAX,
            None if self.early.is_idle() => self.due(),
            None => u64::MAX,
        }
    }

    // The disk.

    /// What the disk is to do next, and the number to tell how it ended by;
    /// `None` if that is nothing now, or enough is under way.
    pub fn next_task(&mut self, now: u64) -> Option<(u64, Task)> {
        if self.tasks.len() >= TASKS {
            return None;
        }
        let (task, purpose) = match self.next_read() {
            Some(read) => read,
            None if self.writes >= WRITES => return None,
            None => self.next_step(now).or_else(|| self.next_early()).or_else(|| self.next_trim())?,
        };
        self.writes += usize::from(!matches!(purpose, Purpose::Read(..)));
        let id = self.next_task;
        self.next_task += 1;
        self.tasks.insert(id, purpose);
        Some((id, task))
    }

    fn next_read(&mut self) -> Option<(Task, Purpose)> {
        let first = self.to_read.pop_first()?;
        let mut count = 1;
        // One that failed is asked for alone.
        let may_join = |read: Option<&mut Read>| read.is_some_and(|read| !read.has_failed);
        if may_join(self.reads.get_mut(&first)) {
            while count < TASK
                && self.to_read.contains(&(first + count as u64))
                && may_join(self.reads.get_mut(&(first + count as u64)))
            {
                self.to_read.remove(&(first + count as u64));
                count += 1;
            }
        }
        for block in first..first + count as u64 {
            if let Some(read) = self.reads.get_mut(&block) {
                read.is_asked = true;
                read.wanted.iter_mut().for_each(|(_, _, was_before)| *was_before = true);
            }
        }
        Some((Task::Read(first, count), Purpose::Read(first, count)))
    }

    /// The next step of the save under way, if it can be given out.
    fn next_step(&mut self, now: u64) -> Option<(Task, Purpose)> {
        let save = self.save.as_mut()?;
        if save.failure.is_some() || save.is_flushing || now < save.not_before {
            return None;
        }
        let task = match save.steps.get(save.next)? {
            Step::Flush if save.under_way > 0 => return None,
            Step::Flush => {
                save.next += 1;
                save.is_flushing = true;
                Task::Flush
            }
            Step::Write(first, page) => {
                let (first, mut pages) = (*first, Vec::from([page.clone()]));
                save.next += 1;
                while pages.len() < TASK
                    && let Some(Step::Write(block, page)) = save.steps.get(save.next)
                    && *block == first + pages.len() as u64
                {
                    pages.push(page.clone());
                    save.next += 1;
                }
                Task::Write(first, pages)
            }
        };
        save.under_way += 1;
        Some((task, Purpose::Save))
    }

    fn next_early(&mut self) -> Option<(Task, Purpose)> {
        let early = &mut self.early;
        if let Some((first, page)) = early.queue.pop_front() {
            let mut pages = Vec::from([page]);
            while pages.len() < TASK && early.queue.front().is_some_and(|(at, _)| *at == first + pages.len() as u64) {
                pages.extend(early.queue.pop_front().map(|(_, page)| page));
            }
            early.blocks.extend(first..first + pages.len() as u64);
            early.under_way += 1;
            return Some((Task::Write(first, pages), Purpose::Early));
        }
        if early.blocks.is_empty() || early.under_way > 0 {
            return None;
        }
        early.under_way += 1;
        early.is_flushing = true;
        Some((Task::Flush, Purpose::EarlyFlush))
    }

    fn next_trim(&mut self) -> Option<(Task, Purpose)> {
        let (start, count) = self.trims.pop_front()?;
        self.trims_under_way += 1;
        Some((Task::Discard(start, count), Purpose::Trim(start, count)))
    }

    /// A task has ended: with what was read, if it was a read. False if none
    /// has this number.
    pub fn done(&mut self, id: u64, result: Result<&[u8], FsError>, now: u64) -> bool {
        let Some(purpose) = self.tasks.remove(&id) else { return false };
        self.writes -= usize::from(!matches!(purpose, Purpose::Read(..)));
        match purpose {
            Purpose::Read(first, count) => self.was_read(first, count, result),
            Purpose::Save => self.did_step(result.err(), now),
            Purpose::Early | Purpose::EarlyFlush => self.wrote_early(result.err(), now),
            Purpose::Trim(start, count) => {
                self.trims_under_way -= 1;
                // A drive that cannot use it is not told again.
                if result.is_err() {
                    self.home.set_trim(u64::MAX);
                }
                self.home.trimmed(start, count);
            }
        }
        true
    }

    /// The disk gave blocks, or did not.
    fn was_read(&mut self, first: u64, count: usize, result: Result<&[u8], FsError>) {
        let mut pages = result.ok().filter(|bytes| bytes.len() == count * BLOCK).map(|bytes| bytes.chunks(BLOCK));
        for block in first..first + count as u64 {
            let mut page = pages.as_mut().and_then(Iterator::next).and_then(crate::home::page);
            if let (Some(page), Some(cover)) = (&mut page, &self.cover) {
                cover.show(block, Rc::make_mut(page));
            }
            let Some(mut read) = self.reads.remove(&block) else { continue };
            read.is_asked = false;
            // It is asked twice: a drive that had to be started again fails
            // what it was asked, and not what it is asked then.
            if page.is_none() && !read.has_failed {
                read.has_failed = true;
                self.to_read.insert(block);
                self.reads.insert(block, read);
                continue;
            }
            // What was wanted only since may be newer than what was read.
            let is_late =
                |wanted: &Wanted, was_before: bool| !was_before && page.as_ref().is_some_and(|page| !wanted.is(page));
            let (late, others) = read.wanted.into_iter().partition(|(_, wanted, before)| is_late(wanted, *before));
            read.wanted = late;
            let others: Vec<(Key, Wanted, bool)> = others;
            for (key, wanted, _) in others {
                let Some(job) = self.jobs.get_mut(&key) else { continue };
                self.home.arrived(&mut job.waiting, wanted, page.clone());
                if let Until::Read(left) = &mut job.until {
                    *left -= 1;
                    if *left == 0 {
                        job.until = Until::Turn;
                        Volume::make_ready(&mut self.ready, key);
                    }
                }
            }
            if !read.wanted.is_empty() {
                read.has_failed = false;
                self.to_read.insert(block);
                self.reads.insert(block, read);
            }
        }
    }

    /// What was written failed, or did not.
    fn note(&mut self, error: Option<FsError>) {
        if self.is_failing != error.is_some() {
            self.notices.push(error.map_or(Notice::Saved, Notice::NotSaved));
        }
        self.is_failing = error.is_some();
    }

    fn did_step(&mut self, error: Option<FsError>, now: u64) {
        let Some(save) = &mut self.save else { return };
        save.under_way -= 1;
        save.is_flushing = false;
        save.failure = save.failure.or(error);
        if save.under_way > 0 {
            return;
        }
        if let Some(error) = save.failure.take() {
            // All of it again, in a while: a flush that failed may have lost
            // what was written before it.
            (save.next, save.not_before) = (0, now.saturating_add(RETRY_NS));
            self.failures += 1;
            self.note(Some(error));
            self.wake(|until| matches!(until, Until::Saved(_) | Until::Written | Until::Room));
            return;
        }
        if save.next < save.steps.len() {
            return;
        }
        let generation = save.generation;
        self.save = None;
        self.note(None);
        if generation > 0 {
            self.trims.extend(self.home.durable());
            self.fill_reserve();
            self.saved = generation;
            self.wake(|until| matches!(until, Until::Saved(wanted) if *wanted <= generation));
        }
        self.wake_writers();
    }

    fn wake_writers(&mut self) {
        if !self.is_crowded() {
            self.wake(|until| matches!(until, Until::Written));
        }
    }

    fn wrote_early(&mut self, error: Option<FsError>, now: u64) {
        let early = &mut self.early;
        early.under_way -= 1;
        early.failure = early.failure.or(error);
        if early.failure.is_some() {
            // The save has them all again.
            early.queue.clear();
            if early.under_way == 0 {
                let failure = early.failure;
                self.early = Early { not_before: now.saturating_add(RETRY_NS), ..Early::default() };
                self.note(failure);
            }
            return;
        }
        if core::mem::take(&mut early.is_flushing) {
            for block in core::mem::take(&mut early.blocks) {
                self.home.wrote(block);
            }
            self.home.trim_cache();
            self.fill_reserve();
            self.wake_writers();
        }
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/filesystem/volume/tests/mod.rs"]
mod tests;
