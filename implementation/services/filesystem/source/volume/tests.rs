// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Programs that ask a home at work for things, many at once, on a disk
//! that does what it is told in any order, that fails, and whose power
//! goes. Each request has to be as if it were made alone, none waits for
//! ever, and what someone was told is saved is there after a power cut.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::Cell;
use core::ops::Range;
use core::sync::atomic::{AtomicU64, Ordering};
use std::format;

use encryption::{KEY, Key, LOCK, Lock};
use proto::fs::FsError;

use super::{Notice, RETRY_NS, Reserve, SAVE_MAX_DELAY_NS, SAVE_QUIET_NS, TASKS, Task, Volume, WRITES};
use crate::home::tests::check::check;
use crate::home::tests::each_seed;
use crate::home::tests::model::Tree;
use crate::home::tests::requests::{
    Answer, Contents, Request, State, any_request, difference, new_tree, object, state_of_home, state_of_tree, tree_of,
};
use crate::home::tests::simulation::{Rng, SimulatedDisk};
use crate::home::{Attempt, BLOCK, Cover, Covered, Home, Kind, Page, ROOT, Step, Stop, Unopened};

mod password;

const MS: u64 = 1_000_000;

std::thread_local! {
    static CLOCK: Cell<i64> = const { Cell::new(0) };
}

/// The time of day. It goes on by itself, and is set back now and then.
fn clock() -> i64 {
    CLOCK.replace(CLOCK.get() + 1)
}

/// A new home, which is encrypted if there is a key.
fn format(blocks: u64, id: u8, key: Option<&Key>) -> (Home, Vec<Step>) {
    let (mut home, steps) = Home::format(blocks, [id; 16], 0).unwrap();
    if key.is_some() {
        home.set_lock(Lock::from_bytes(&[id; LOCK]));
    }
    (home, steps)
}

/// Keeps some of the blocks that leave memory, and mixes up others.
struct Shelf {
    pages: BTreeMap<u64, (u32, Rc<Page>)>,
    given: Rc<Cell<u64>>,
}

impl Reserve for Shelf {
    fn put(&mut self, block: u64, sum: u32, page: &Page) {
        if block.is_multiple_of(3) {
            let mut page = *page;
            // Some come to harm there.
            page[0] ^= u8::from(block.is_multiple_of(7));
            self.pages.insert(block, (sum, Rc::new(page)));
        }
    }

    fn get(&mut self, block: u64, sum: u32) -> Option<Rc<Page>> {
        let (kept, page) = self.pages.get(&block)?;
        self.given.set(self.given.get() + 1);
        (*kept == sum).then(|| page.clone())
    }
}

/// What a program asks for.
#[derive(Debug, Clone)]
enum Asked {
    Request(Request),
    /// Waits for the save that has all there is, which it is once it asked.
    Sync(Option<((u64, u64), usize)>),
}

/// What happens to the disk besides.
#[derive(Debug, Clone, Copy, Default)]
struct Trouble {
    /// Tasks of a hundred that fail.
    fails: u64,
    /// Whether the power goes now and then.
    cuts: bool,
}

/// How often things happened.
#[derive(Debug, Default)]
struct Counts {
    waited: AtomicU64,
    refused: AtomicU64,
    syncs: AtomicU64,
    failed_syncs: AtomicU64,
    locks: AtomicU64,
    failed_locks: AtomicU64,
    cuts: AtomicU64,
    /// Those that left the home with two locks.
    mixed: AtomicU64,
    went_back: AtomicU64,
    discards: AtomicU64,
    early: AtomicU64,
    from_shelf: AtomicU64,
}

fn count(counter: &AtomicU64) {
    counter.fetch_add(1, Ordering::Relaxed);
}

type Outcome<T = ()> = Result<T, String>;

macro_rules! ensure {
    ($rule:expr, $($said:tt)*) => {
        if !$rule {
            return Err(format!($($said)*));
        }
    };
}

/// A task that the disk was given.
struct Given {
    id: u64,
    task: Task,
    /// What a flush is about.
    about: BTreeMap<u64, Rc<Page>>,
}

struct World<'a> {
    rng: Rng,
    counts: &'a Counts,
    trouble: Trouble,
    /// Whether the disk ever failed.
    has_failed: bool,
    blocks: u64,
    /// What the home is encrypted with, if it is.
    key: Option<Key>,
    /// The locks that may open what is on the disk: the last is the home's.
    /// So many of them go with the save that a start begins with.
    locks: Vec<Lock>,
    before_start: usize,
    /// The save that puts the last of them in both superblocks, as whoever
    /// changes it waits for that.
    change: Option<(u64, u64)>,
    cache: usize,
    volume: Volume,
    disk: SimulatedDisk,
    given: Vec<Given>,
    /// What should be there, and what was after each change, from the last
    /// that is known to be saved on.
    tree: Tree,
    states: BTreeMap<usize, State>,
    changes: usize,
    programs: BTreeMap<u64, Asked>,
    next_program: u64,
    now: u64,
    from_shelf: Rc<Cell<u64>>,
}

/// The state without its times: a request is made when it is asked for, and
/// the tree makes it when it is done.
fn untimed(mut state: State) -> State {
    state.values_mut().for_each(|(time, _)| *time = 0);
    state
}

impl World<'_> {
    fn new(seed: u64, trouble: Trouble, counts: &Counts) -> World<'_> {
        let mut rng = Rng::new(seed);
        // One in four has little room.
        let blocks = if seed.is_multiple_of(4) { 700 } else { 3000 };
        let cache = if rng.chance(50) { 64 } else { 1000 };
        let key = rng.chance(50).then(|| Key::new(&[seed as u8; KEY]));
        let (home, steps) = format(blocks, seed as u8, key.as_ref());
        let cover = key.as_ref().map(|key| Cover::new(key, blocks));
        let locks = home.lock().copied().into_iter().collect();
        let volume = Volume::new(home, cover, steps, cache, clock);
        let tree = new_tree();
        let states = [(0, untimed(state_of_tree(&tree)))].into();
        let from_shelf = Rc::default();
        let mut world = World {
            rng,
            counts,
            trouble,
            has_failed: false,
            blocks,
            key,
            locks,
            before_start: 0,
            change: None,
            cache,
            volume,
            disk: SimulatedDisk::default(),
            given: Vec::new(),
            tree,
            states,
            changes: 0,
            programs: BTreeMap::new(),
            next_program: 1,
            now: 0,
            from_shelf,
        };
        world.set_shelf();
        world
    }

    fn set_shelf(&mut self) {
        if self.rng.chance(50) {
            self.volume.set_reserve(Box::new(Shelf { pages: BTreeMap::new(), given: self.from_shelf.clone() }));
        }
    }

    /// Runs what a program asked for: whether it is answered.
    fn run(&mut self, id: u64) -> Outcome {
        let Some(mut asked) = self.programs.remove(&id) else { return Ok(()) };
        self.volume.begin(id);
        let is_answered = match &mut asked {
            Asked::Request(request) => self.request(request)?,
            Asked::Sync(token) => self.sync(token)?,
        };
        if is_answered {
            self.volume.end(id);
        } else {
            count(&self.counts.waited);
            self.programs.insert(id, asked);
        }
        Ok(())
    }

    fn request(&mut self, request: &Request) -> Outcome<bool> {
        let changes = !matches!(request, Request::Read(..) | Request::List(..));
        if changes {
            match self.volume.may_change() {
                Ok(()) => {}
                Err(Stop::Wait) => return Ok(false),
                Err(Stop::Failed(error)) => {
                    ensure!(self.has_failed, "nothing may be changed: {error}");
                    return Ok(true);
                }
            }
        }
        let answer = match self.volume.attempt(|operation| request.of_home(operation, &[])) {
            Ok(answer) => Ok(answer),
            Err(Stop::Wait) => return Ok(false),
            Err(Stop::Failed(FsError::NoSpace)) => {
                count(&self.counts.refused);
                let free = self.volume.home().free();
                ensure!(free < 200 || self.has_failed, "no space for {request:?}, with {free} blocks free");
                return Ok(true);
            }
            // A block was asked for twice, and the disk failed twice.
            Err(Stop::Failed(FsError::Io)) if self.has_failed => return Ok(true),
            Err(Stop::Failed(error)) => Err(error),
        };
        let expected = request.of_tree(&mut self.tree, &[]);
        ensure!(answer == expected || is_same_list(&answer, &expected), "{request:?}: {answer:?}, not {expected:?}");
        if changes && answer.is_ok() {
            self.volume.changed(self.now);
            self.changes += 1;
            self.states.insert(self.changes, untimed(state_of_tree(&self.tree)));
        }
        Ok(true)
    }

    fn sync(&mut self, token: &mut Option<((u64, u64), usize)>) -> Outcome<bool> {
        let (asked, changes) = *token.get_or_insert_with(|| (self.volume.ask_save(), self.changes));
        match self.volume.is_saved(asked) {
            Ok(()) => {
                count(&self.counts.syncs);
                // What was there before is of no interest any more.
                self.states = self.states.split_off(&changes);
                Ok(true)
            }
            Err(Stop::Wait) => Ok(false),
            Err(Stop::Failed(error)) => {
                count(&self.counts.failed_syncs);
                ensure!(self.has_failed, "a save failed: {error}");
                Ok(true)
            }
        }
    }

    /// Gives the disk what it is to do.
    fn give(&mut self) -> Outcome {
        while let Some((id, task)) = self.volume.next_task(self.now) {
            let mut about = BTreeMap::new();
            match &task {
                Task::Flush => {
                    let is_write = |given: &Given| matches!(given.task, Task::Write(..));
                    ensure!(!self.given.iter().any(is_write), "a flush does not wait for a write before it");
                    about = self.disk.begin_flush();
                }
                Task::Discard(..) => count(&self.counts.discards),
                Task::Write(..) => {
                    let is_flush = |given: &Given| matches!(given.task, Task::Flush);
                    ensure!(!self.given.iter().any(is_flush), "a write does not wait for the flush before it");
                    if self.volume.save.is_none() {
                        count(&self.counts.early);
                    }
                }
                Task::Read(..) => {}
            }
            if let Some((first, end)) = written(&task) {
                let is_same = |(from, to): (u64, u64)| from < end && first < to;
                let has_two = self.given.iter().filter_map(|given| written(&given.task)).any(is_same);
                ensure!(!has_two, "two tasks change blocks {first} to {end} at once");
            }
            self.given.push(Given { id, task, about });
        }
        ensure!(self.given.len() <= TASKS, "{} tasks at once", self.given.len());
        Ok(())
    }

    /// Writes a page as the service does: encrypted, if the home is.
    fn put(&mut self, block: u64, page: &Page) -> Outcome {
        let mut page = *page;
        self.volume.hide(block, &mut page);
        self.disk.write(block, &Rc::new(page))
    }

    /// One of the tasks ends, whichever it is.
    fn end_one(&mut self) -> Outcome {
        if self.given.is_empty() {
            return Ok(());
        }
        let given = self.given.swap_remove(self.rng.below(self.given.len() as u64) as usize);
        let fails = self.rng.chance(self.trouble.fails);
        self.has_failed |= fails;
        let mut bytes = Vec::new();
        match given.task {
            Task::Read(first, count) => {
                bytes = (first..first + count as u64).flat_map(|block| self.disk.page(block)).collect();
            }
            // If it fails, some may be written nevertheless.
            Task::Write(first, pages) => {
                for (block, page) in (first..).zip(&pages) {
                    if !fails || self.rng.chance(50) {
                        self.put(block, page)?;
                    }
                }
            }
            Task::Flush => {
                let lost = self.rng.next();
                self.disk.end_flush(given.about, |block| fails && lost >> (block % 64) & 1 == 1);
            }
            Task::Discard(first, count) if !fails => self.disk.discard(first, count),
            Task::Discard(..) => {}
        }
        let result = if fails { Err(FsError::Io) } else { Ok(&bytes[..]) };
        ensure!(self.volume.done(given.id, result, self.now), "the volume does not know its own task");
        Ok(())
    }

    /// What a start finds if the power goes now: the home is whole, and
    /// holds what it held at some time since the last save that is known.
    fn start_after_cut(&mut self) -> Outcome<Start> {
        count(&self.counts.cuts);
        let mut disk = self.disk.clone();
        for given in &self.given {
            match &given.task {
                Task::Write(first, pages) => {
                    for (block, page) in (*first..).zip(pages) {
                        if self.rng.chance(50) {
                            let mut page = **page;
                            self.volume.hide(block, &mut page);
                            disk.write(block, &Rc::new(page))?;
                        }
                    }
                }
                Task::Flush if self.rng.chance(30) => disk.end_flush(given.about.clone(), |_| false),
                Task::Discard(first, count) if self.rng.chance(50) => disk.discard(*first, *count),
                _ => {}
            }
        }
        let percent = self.rng.below(101);
        let disk = disk.cut(&mut self.rng, percent);
        let (mut home, steps) = match Home::open_with(&disk, self.blocks, self.key.as_ref()) {
            Ok(opened) => (opened.home, opened.steps),
            Err(Unopened::Empty) => format(self.blocks, 7, self.key.as_ref()),
            Err(error) => return Err(format!("the disk {error}")),
        };
        let cover = self.key.as_ref().map(|key| Cover::new(key, self.blocks));
        let covered = Covered { disk: &disk, cover: cover.as_ref() };
        let is_new = home.generation() == 1;
        if !is_new {
            check(&mut home, &covered)?;
        }
        let state = match is_new {
            true => untimed(state_of_tree(&new_tree())),
            false => untimed(state_of_home(&mut home, &covered, false)?),
        };
        let Some(found) = self.states.values().position(|kept| *kept == state) else {
            let last = self.states.values().next_back().ok_or("no state")?;
            let difference = difference(&state, last, false);
            return Err(format!("it holds none of {} states: {difference:?}", self.states.len()));
        };
        if found + 1 < self.states.len() {
            count(&self.counts.went_back);
        }
        let mut locks: Vec<Lock> = home.lock().copied().into_iter().collect();
        if !is_new && !locks.is_empty() {
            let found = [0, self.blocks - 1].map(|block| encryption::lock_in(&disk.page(block)));
            let found: Vec<Lock> = found.into_iter().flatten().collect();
            ensure!(found.contains(&locks[0]), "the lock of the home that opens is on the disk no more");
            ensure!(found.iter().all(|lock| self.locks.contains(lock)), "a lock from before opens the home");
            if let Some(other) = found.into_iter().find(|lock| *lock != locks[0]) {
                count(&self.counts.mixed);
                locks.insert(0, other);
            }
        }
        Ok(Start { disk, home, cover, steps, state, locks })
    }

    /// The power goes, and Veda starts again.
    fn cut(&mut self) -> Outcome {
        let start = self.start_after_cut()?;
        self.given.clear();
        self.disk = start.disk;
        (self.tree, self.states, self.changes) = (tree_of(&start.state), [(0, start.state)].into(), 0);
        (self.before_start, self.locks, self.change) = (start.locks.len().saturating_sub(1), start.locks, None);
        self.programs.clear();
        self.volume = Volume::new(start.home, start.cover, start.steps, self.cache, clock);
        self.set_shelf();
        Ok(())
    }

    /// Has the home's key locked anew, if it is encrypted and no such change
    /// is under way.
    fn change_lock(&mut self) {
        if self.key.is_some() && self.change.is_none() {
            let lock = Lock::from_bytes(&self.rng.bytes(LOCK).try_into().unwrap());
            self.locks.push(lock);
            self.change = Some(self.volume.set_lock(lock));
        }
    }

    /// Looks whether such a change is done, as the service does after
    /// everything else: no lock from before is on the disk any more.
    fn follow_change(&mut self) -> Outcome {
        // The save that a start began with has no number.
        if self.volume.save.as_ref().is_none_or(|save| save.generation > 0) {
            self.locks.drain(..core::mem::take(&mut self.before_start));
        }
        match self.change.and_then(|save| self.volume.outcome(save)) {
            None => return Ok(()),
            Some(Ok(())) => {
                count(&self.counts.locks);
                self.locks.drain(..self.locks.len() - 1);
            }
            Some(Err(error)) => {
                count(&self.counts.failed_locks);
                ensure!(self.has_failed, "the home was not locked anew: {error}");
            }
        }
        self.change = None;
        Ok(())
    }

    fn step(&mut self) -> Outcome {
        self.now += self.rng.below(40) * MS;
        match self.rng.below(200) {
            0 => CLOCK.set(CLOCK.get() - self.rng.below(50) as i64),
            1 => CLOCK.set(CLOCK.get() + 1_000_000_000_000),
            2 if self.trouble.cuts => return self.cut(),
            3 | 4 => self.change_lock(),
            _ => {}
        }
        if self.programs.len() < 8 && self.rng.chance(40) {
            let id = self.next_program;
            self.next_program += 1;
            let asked = match self.rng.chance(5) {
                true => Asked::Sync(None),
                false => Asked::Request(any_request(&mut self.rng, "n", &state_of_tree(&self.tree))),
            };
            self.programs.insert(id, asked);
            self.run(id)?;
        } else {
            self.end_one()?;
        }
        while let Some(id) = self.volume.ready() {
            self.run(id)?;
        }
        self.volume.work(self.now);
        let stuck = self.volume.home().stuck();
        // Each request that is made when there is room for it adds its own.
        ensure!(stuck <= self.cache / 2 + 100, "{stuck} blocks wait to be written");
        self.give()?;
        self.follow_change()
    }

    /// Everything that was asked for is done, and then nothing goes on.
    fn finish(&mut self) -> Outcome {
        for _ in 0..100_000 {
            let mut has_more = self.volume.work(self.now);
            self.give()?;
            self.follow_change()?;
            while let Some(id) = self.volume.ready() {
                has_more = true;
                self.run(id)?;
            }
            if !self.given.is_empty() {
                self.end_one()?;
            } else if !has_more {
                match self.volume.deadline() {
                    u64::MAX if self.change.is_some() => return Err("a new lock is never saved".into()),
                    u64::MAX if self.programs.is_empty() => return self.compare(),
                    u64::MAX => return Err(format!("these wait for ever: {:?}", self.programs)),
                    deadline => self.now = self.now.max(deadline),
                }
            }
        }
        Err("it does not come to rest".into())
    }

    fn compare(&mut self) -> Outcome {
        self.counts.from_shelf.fetch_add(self.from_shelf.take(), Ordering::Relaxed);
        let cover = self.key.as_ref().map(|key| Cover::new(key, self.blocks));
        let disk = Covered { disk: &self.disk, cover: cover.as_ref() };
        check(&mut self.volume.home, &disk)?;
        let is = untimed(state_of_home(&mut self.volume.home, &disk, false)?);
        match difference(&is, &untimed(state_of_tree(&self.tree)), false) {
            Some(difference) => Err(difference),
            None => Ok(()),
        }
    }
}

/// What a start finds after the power went.
struct Start {
    disk: SimulatedDisk,
    home: Home,
    cover: Option<Cover>,
    steps: Vec<Step>,
    state: State,
    /// Those that open it: the last is the home's.
    locks: Vec<Lock>,
}

/// The blocks that a task changes.
fn written(task: &Task) -> Option<(u64, u64)> {
    match task {
        Task::Write(first, pages) => Some((*first, first + pages.len() as u64)),
        Task::Discard(first, count) => Some((*first, first + count)),
        Task::Read(..) | Task::Flush => None,
    }
}

/// Whether both are the names of a directory, but for the times.
fn is_same_list(is: &Result<Answer, FsError>, expected: &Result<Answer, FsError>) -> bool {
    let (Ok(Answer::Entries(is)), Ok(Answer::Entries(expected))) = (is, expected) else { return false };
    let untimed = |entries: &[(String, bool, u64, bool, i64)]| -> Vec<_> {
        entries.iter().map(|(name, a, b, c, _)| (name.clone(), *a, *b, *c)).collect()
    };
    untimed(is) == untimed(expected)
}

fn live(seed: u64, trouble: Trouble, counts: &Counts) -> Outcome {
    let mut world = World::new(seed, trouble, counts);
    for _ in 0..1200 {
        world.step()?;
    }
    // From here on nothing fails, so that it can come to rest.
    world.trouble.fails = 0;
    world.finish()
}

#[test]
fn many_at_once_are_served_as_if_each_were_alone() {
    let counts = Counts::default();
    let troubles = [
        Trouble::default(),
        Trouble { fails: 4, cuts: false },
        Trouble { fails: 0, cuts: true },
        Trouble { fails: 4, cuts: true },
    ];
    for (i, trouble) in troubles.into_iter().enumerate() {
        let failures = each_seed(1..61, |seed| live(seed + 1000 * i as u64, trouble, &counts));
        assert!(failures.is_empty(), "{trouble:?}: {failures:#?}");
    }
    std::println!("{counts:?}");
    // Each of these did happen.
    let Counts { waited, refused, syncs, failed_syncs, locks, failed_locks, cuts, mixed, .. } = counts;
    let Counts { went_back, discards, early, from_shelf, .. } = counts;
    let counters = [
        waited,
        refused,
        syncs,
        failed_syncs,
        locks,
        failed_locks,
        cuts,
        mixed,
        went_back,
        discards,
        early,
        from_shelf,
    ];
    for (i, counter) in counters.into_iter().enumerate() {
        assert!(counter.into_inner() > 20, "too few of kind {i}");
    }
}

/// The key of an encrypted home is locked anew again and again, and the
/// power may go after each single step of that, whatever else is going on.
/// The home is whole every time, and opens with the lock before or the new
/// one, and once the change is done with that alone.
#[test]
fn a_home_is_whole_whenever_the_power_goes_as_it_is_locked_anew() {
    let counts = Counts::default();
    let look = |seed: u64| {
        let mut world = World::new(seed, Trouble { fails: 2 * (seed % 2), cuts: true }, &counts);
        if world.key.is_none() {
            return Ok(());
        }
        for _ in 0..300 {
            world.step()?;
            world.change_lock();
            world.start_after_cut()?;
        }
        world.trouble.fails = 0;
        world.finish()
    };
    let failures = each_seed(5000..5080, look);
    assert!(failures.is_empty(), "{failures:#?}");
    std::println!("{counts:?}");
    // Each of these did happen.
    assert!([counts.locks, counts.failed_locks, counts.mixed].into_iter().all(|count| count.into_inner() > 20));
}

/// A home at work alone, on a disk that does all it is told at once.
struct Quiet {
    volume: Volume,
    disk: SimulatedDisk,
    now: u64,
    fails: bool,
    /// When the last superblock was written.
    saved_at: u64,
    /// How often the drive was told of blocks that hold nothing any more,
    /// and whether it can use that.
    discards: usize,
    can_discard: bool,
    /// The block that the disk takes its time to read, and the task, with
    /// what was read.
    slow: Option<u64>,
    late: Option<(u64, Vec<u8>)>,
}

impl Quiet {
    fn new(blocks: u64, cache: usize) -> Quiet {
        Quiet::with_key(blocks, cache, None)
    }

    /// One that is encrypted if there is a key.
    fn with_key(blocks: u64, cache: usize, key: Option<&Key>) -> Quiet {
        let (home, steps) = format(blocks, 1, key);
        let volume = Volume::new(home, key.map(|key| Cover::new(key, blocks)), steps, cache, clock);
        let mut quiet = Quiet::at_work(volume);
        quiet.go_on();
        quiet
    }

    fn at_work(volume: Volume) -> Quiet {
        Quiet {
            volume,
            disk: SimulatedDisk::default(),
            now: 0,
            fails: false,
            saved_at: 0,
            discards: 0,
            can_discard: true,
            slow: None,
            late: None,
        }
    }

    /// Starts again, with nothing in memory.
    fn start_again(&mut self, cache: usize, key: Option<&Key>) {
        let opened = Home::open_with(&self.disk, self.volume.home().blocks(), key).unwrap();
        self.volume = Volume::new(opened.home, opened.cover, opened.steps, cache, clock);
        self.go_on();
    }

    /// Does what is to be done now, and lets no time pass.
    fn go_on(&mut self) {
        while let (has_more, Some((id, task))) = (self.volume.work(self.now), self.volume.next_task(self.now)) {
            let done = match &task {
                _ if self.fails => Err(FsError::Io),
                Task::Read(first, count) => self.read_blocks(*first..first + *count as u64),
                Task::Write(first, pages) => {
                    if *first == 0 || *first == self.volume.home().blocks() - 1 {
                        self.saved_at = self.now;
                    }
                    for (block, page) in (*first..).zip(pages) {
                        let mut page = **page;
                        self.volume.hide(block, &mut page);
                        self.disk.write(block, &Rc::new(page)).unwrap();
                    }
                    Ok(Vec::new())
                }
                Task::Flush => {
                    self.disk.end_flush(self.disk.begin_flush(), |_| false);
                    Ok(Vec::new())
                }
                Task::Discard(first, count) => {
                    self.discards += 1;
                    if self.can_discard {
                        self.disk.discard(*first, *count);
                    }
                    self.can_discard.then(Vec::new).ok_or(FsError::Io)
                }
            };
            _ = has_more;
            match (task, self.slow) {
                (Task::Read(first, count), Some(slow)) if (first..first + count as u64).contains(&slow) => {
                    assert!(self.late.replace((id, done.unwrap())).is_none(), "it is read twice at once");
                }
                _ => assert!(self.volume.done(id, done.as_deref().map_err(|error| *error), self.now)),
            }
        }
        while self.volume.work(self.now) {}
    }

    /// What the disk answers. One of them that cannot be read fails them
    /// all.
    fn read_blocks(&self, blocks: Range<u64>) -> Result<Vec<u8>, FsError> {
        let mut once = self.disk.failing_once.borrow_mut();
        let failed = blocks.clone().filter(|block| once.remove(block)).count();
        if failed > 0 || blocks.clone().any(|block| self.disk.failing.contains(&block)) {
            return Err(FsError::Io);
        }
        Ok(blocks.flat_map(|block| self.disk.page(block)).collect())
    }

    /// The block that has this piece of a file.
    fn block_of(&self, piece: &[u8]) -> Option<u64> {
        (0..self.volume.home().blocks()).find(|block| self.disk.page(*block)[..] == *piece)
    }

    /// Makes a request to its end.
    fn ask<T>(&mut self, mut work: impl FnMut(&mut Volume) -> Attempt<T>) -> Result<T, FsError> {
        for _ in 0..1000 {
            self.volume.begin(1);
            match work(&mut self.volume) {
                Ok(done) => {
                    self.volume.end(1);
                    return Ok(done);
                }
                Err(Stop::Failed(error)) => {
                    self.volume.end(1);
                    return Err(error);
                }
                Err(Stop::Wait) => self.go_on(),
            }
            assert_eq!(self.volume.ready(), Some(1), "it waits for ever");
        }
        panic!("it is never done");
    }

    fn write(&mut self, name: &str, contents: Contents) -> Result<(), FsError> {
        let path = format!("/{name}");
        let request = Request::Replace(path, contents);
        self.ask(|volume| {
            volume.may_change()?;
            volume.attempt(|operation| request.of_home(operation, &[]))
        })?;
        self.volume.changed(self.now);
        Ok(())
    }

    fn read(&mut self, name: &str) -> Result<Vec<u8>, FsError> {
        self.ask(|volume| read(volume, name, 0))
    }

    fn remove(&mut self, name: &str) {
        self.ask(|volume| {
            let is_open = |volume: &Volume, object| volume.is_held(object);
            let object = volume.attempt(|operation| object(operation, &format!("/{name}")))?;
            let is_open = is_open(volume, object);
            volume.attempt(|operation| operation.unlink(ROOT, name, is_open))
        })
        .unwrap();
        self.volume.changed(self.now);
    }

    fn sync(&mut self) -> Result<(), FsError> {
        let asked = self.volume.ask_save();
        self.ask(|volume| volume.is_saved(asked))
    }
}

/// A file from a block of it on.
fn read(volume: &mut Volume, name: &str, from: usize) -> Attempt<Vec<u8>> {
    volume.attempt(|operation| {
        let object = object(operation, &format!("/{name}"))?;
        operation.read(object, (from * BLOCK) as u64, 1 << 24)
    })
}

const SMALL: Contents = Contents { seed: 3, size: 5000 };

/// Half a second after the last change, and at the latest five seconds after
/// the first.
#[test]
fn what_changed_is_saved_soon() {
    let mut home = Quiet::new(3000, 1000);
    home.now = MS;
    home.write("a", SMALL).unwrap();
    assert_eq!(home.volume.deadline(), MS + SAVE_QUIET_NS);
    home.now = home.volume.deadline() - 1;
    home.go_on();
    assert_eq!(home.saved_at, 0);
    home.now += 1;
    home.go_on();
    assert_eq!((home.saved_at, home.volume.deadline()), (home.now, u64::MAX));
    // One that writes all the time.
    let first = home.now + 100 * MS;
    let mut saves = Vec::new();
    for _ in 0..120 {
        home.now += 100 * MS;
        home.write("a", SMALL).unwrap();
        home.go_on();
        if home.saved_at == home.now {
            saves.push((home.now - first) / MS);
        }
    }
    assert_eq!(saves, [SAVE_MAX_DELAY_NS / MS, 2 * SAVE_MAX_DELAY_NS / MS + 100]);
    // What no one needs saved is not.
    home.now += SAVE_MAX_DELAY_NS;
    home.go_on();
    let request = Request::Create("/tmp".into(), true);
    home.ask(|volume| volume.attempt(|operation| request.of_home(operation, &[]))).unwrap();
    assert_eq!(home.volume.deadline(), u64::MAX);
    assert_eq!((home.sync(), home.volume.saved + 1), (Ok(()), home.volume.home().generation()));
}

#[test]
fn a_save_that_fails_is_tried_again() {
    let mut home = Quiet::new(3000, 1000);
    home.write("a", SMALL).unwrap();
    home.fails = true;
    assert_eq!(home.sync(), Err(FsError::Io));
    assert_eq!(home.volume.take_notices(), [Notice::NotSaved(FsError::Io)]);
    assert_eq!(home.volume.deadline(), home.now + RETRY_NS);
    // Nothing is written before then, unless someone asks for it. It is
    // said once that it fails.
    home.now += RETRY_NS - 1;
    home.go_on();
    assert_eq!(home.volume.failures, 1);
    assert_eq!((home.sync(), home.volume.failures), (Err(FsError::Io), 2));
    home.now += RETRY_NS;
    home.go_on();
    assert_eq!((home.volume.failures, home.volume.take_notices()), (3, Vec::new()));
    // What is written stays in memory as long as there is room for it. Then
    // it fails, and no one waits for a disk that may never work again.
    let large = Contents { seed: 5, size: 100 * BLOCK };
    let written = (0..100).take_while(|i| home.write(&format!("b{i}"), large).is_ok()).count();
    assert!((1..10).contains(&written), "{written} files");
    assert_eq!(home.write("c", large), Err(FsError::Io));
    // Then the disk works again.
    home.fails = false;
    home.now += RETRY_NS;
    home.go_on();
    assert_eq!((home.saved_at, home.volume.take_notices()), (home.now, Vec::from([Notice::Saved])));
    assert_eq!((home.write("c", large), home.sync()), (Ok(()), Ok(())));
}

/// The disk is given no more at once than there is memory for, and writes
/// leave some of that to reads.
#[test]
fn reads_do_not_wait_for_a_long_save() {
    let mut home = Quiet::new(10_000, 8000);
    let large = Contents { seed: 5, size: 1500 * BLOCK };
    home.write("a", large).unwrap();
    home.sync().unwrap();
    home.start_again(8000, None);
    home.write("b", large).unwrap();
    home.volume.ask_save();
    while home.volume.work(home.now) {}
    let writes = core::iter::from_fn(|| home.volume.next_task(home.now)).count();
    assert_eq!(writes, WRITES);
    let mut reads = Vec::new();
    while reads.len() < TASKS - WRITES {
        for (id, first, count) in core::mem::take(&mut reads) {
            let bytes = home.read_blocks(first..first + count).unwrap();
            assert!(home.volume.done(id, Ok(&bytes), home.now));
        }
        home.volume.begin(7);
        assert_eq!(read(&mut home.volume, "a", 0), Err(Stop::Wait));
        while let Some((id, task)) = home.volume.next_task(home.now) {
            let Task::Read(first, count) = task else { panic!("one more write") };
            reads.push((id, first, count as u64));
        }
        assert!((1..=TASKS - WRITES).contains(&reads.len()), "{} reads beside the writes", reads.len());
    }
}

/// A program that writes much more than there is memory for does not fill
/// it, and all of it gets there.
#[test]
fn no_one_writes_faster_than_the_disk() {
    let (blocks, cache) = (60_000, 1000);
    let mut home = Quiet::new(blocks, cache);
    let object = home.ask(|volume| volume.attempt(|operation| operation.create(ROOT, "a", Kind::File))).unwrap();
    let piece = |i: u64| Contents { seed: i, size: 256 * BLOCK }.bytes();
    let mut most = 0;
    for i in 0..160 {
        let bytes = piece(i);
        home.ask(|volume| {
            volume.may_change()?;
            volume.attempt(|operation| operation.write(object, i * bytes.len() as u64, &bytes))
        })
        .unwrap();
        home.volume.changed(home.now);
        most = most.max(home.volume.home().stuck());
        while home.volume.work(home.now) {}
    }
    assert!(most <= cache / 2 + 300, "{most} blocks in memory");
    for i in 0..160 {
        let bytes = home
            .ask(|volume| volume.attempt(|operation| operation.read(object, i * (256 * BLOCK) as u64, 256 * BLOCK)))
            .unwrap();
        assert!(bytes == piece(i), "piece {i}");
    }
}

/// What was removed is not free before the next two saves. Who finds no
/// room waits for them.
#[test]
fn room_comes_back_to_those_who_wait() {
    let mut home = Quiet::new(3000, 1000);
    let large = Contents { seed: 5, size: 1200 * BLOCK };
    for i in 0..6 {
        home.write("a", large).unwrap();
        home.write("b", large).unwrap();
        assert_eq!(home.write("c", large), Err(FsError::NoSpace), "{i}");
        home.remove("a");
        home.remove("b");
    }
    assert_eq!(home.volume.take_notices(), []);
}

/// A file that someone has open is there until it is closed, though it was
/// removed.
#[test]
fn what_is_open_is_not_cleared() {
    let mut home = Quiet::new(3000, 1000);
    home.sync().unwrap();
    let large = Contents { seed: 5, size: 500 * BLOCK };
    home.write("a", large).unwrap();
    home.sync().unwrap();
    let object = home.ask(|volume| volume.attempt(|operation| object(operation, "/a"))).unwrap();
    home.volume.hold(object);
    home.volume.hold(object);
    home.remove("a");
    let settle = |home: &mut Quiet| {
        for i in 0..3 {
            home.write("b", Contents { seed: i, size: 10 }).unwrap();
            home.sync().unwrap();
        }
        home.volume.home().free()
    };
    let before = settle(&mut home);
    let read = |home: &mut Quiet| home.ask(|volume| volume.attempt(|operation| operation.read(object, 0, 1 << 22)));
    assert_eq!(read(&mut home).unwrap().len(), large.size);
    assert!(!home.volume.release(object));
    assert_eq!(settle(&mut home), before);
    assert!(home.volume.release(object) && !home.volume.release(object));
    assert!(settle(&mut home) >= before + 500);
    assert_eq!(read(&mut home), Err(FsError::NotFound));
}

/// Without a disk there is nothing to wait for, and what is removed leaves
/// its room at once.
#[test]
fn a_home_in_memory_asks_nothing_of_a_disk() {
    let (home, _) = Home::format(3000, [1; 16], 0).unwrap();
    let volume = Volume::in_memory(home, clock);
    let mut home = Quiet { fails: true, ..Quiet::at_work(volume) };
    let large = Contents { seed: 5, size: 1200 * BLOCK };
    for _ in 0..6 {
        home.write("a", large).unwrap();
        home.write("b", large).unwrap();
        assert_eq!(home.write("c", large), Err(FsError::NoSpace));
        assert_eq!(home.sync(), Ok(()));
        home.remove("a");
        home.remove("b");
        home.go_on();
        let used = home.volume.home().stuck();
        assert!(used < 10, "{used} blocks stay in memory");
    }
    assert_eq!((home.volume.deadline(), home.volume.take_notices()), (u64::MAX, Vec::new()));
}

/// A drive that had to be started again fails all that it was asked, so a
/// read that fails is asked for once more, each block by itself. What cannot
/// be read then, or is damaged, is an error for those alone who need it.
#[test]
fn a_read_that_fails_is_asked_for_once_more() {
    let mut home = Quiet::new(3000, 1000);
    let [a, b] = [5, 6].map(|seed| Contents { seed, size: 100 * BLOCK });
    home.write("a", a).unwrap();
    home.write("b", b).unwrap();
    home.sync().unwrap();
    home.start_again(1000, None);
    home.disk.failing_once.borrow_mut().extend(0..3000);
    assert!(home.read("a") == Ok(a.bytes()));
    let block = home.block_of(&a.bytes()[50 * BLOCK..51 * BLOCK]).unwrap();
    let harms: [fn(&mut SimulatedDisk, u64); 2] =
        [|disk, block| _ = disk.failing.insert(block), |disk, block| disk.lose(block, [7; BLOCK])];
    for harm in harms {
        home.disk.failing.clear();
        harm(&mut home.disk, block);
        home.start_again(1000, None);
        // Two ask at once, so that the disk is asked for the blocks of both
        // together. One of them does not need this block.
        let mut ends = [None, None];
        while ends.contains(&None) {
            for (id, from) in [(0, 0), (1, 51)] {
                home.volume.begin(id);
                match read(&mut home.volume, "a", from) {
                    Err(Stop::Wait) => continue,
                    Err(Stop::Failed(error)) => ends[id as usize] = Some(Err(error)),
                    Ok(bytes) => ends[id as usize] = Some(Ok(bytes == a.bytes()[51 * BLOCK..])),
                }
                home.volume.end(id);
            }
            home.go_on();
            while home.volume.ready().is_some() {}
        }
        assert_eq!(ends, [Some(Err(FsError::Io)), Some(Ok(true))]);
        assert!(home.read("b") == Ok(b.bytes()));
    }
}

/// While the disk takes its time to read a block for someone, what it held
/// goes, and others write something else there. Who asks for that does not
/// get what was there before: the disk is asked again, once.
#[test]
fn a_read_that_a_save_overtook_is_asked_for_again() {
    for is_damaged in [false, true] {
        let mut home = Quiet::new(1000, 64);
        let before = Contents { seed: 5, size: BLOCK };
        home.write("a", before).unwrap();
        home.sync().unwrap();
        home.start_again(64, None);
        let block = home.block_of(&before.bytes()).unwrap();
        home.slow = Some(block);
        let ask = |home: &mut Quiet, id: u64, name: &str, from: usize| {
            home.volume.begin(id);
            read(&mut home.volume, name, from)
        };
        while home.late.is_none() {
            assert_eq!(ask(&mut home, 7, "a", 0), Err(Stop::Wait));
            home.go_on();
            assert_eq!(home.volume.ready(), home.late.is_none().then_some(7));
        }
        // The block becomes free, and is some file's again.
        home.remove("a");
        let mut files = 0..200;
        let (name, from) = files
            .find_map(|i| {
                let (name, new) = (format!("b{}", i % 20), Contents { seed: 100 + i, size: 10 * BLOCK });
                home.write(&name, new).unwrap();
                home.sync().unwrap();
                let held = home.disk.page(block);
                Some((name, new.bytes().chunks(BLOCK).position(|piece| *piece == held)?))
            })
            .unwrap();
        // Nothing of it is in memory any more.
        home.write("c", Contents { seed: 9, size: 100 * BLOCK }).unwrap();
        home.sync().unwrap();
        loop {
            assert_eq!(ask(&mut home, 8, &name, from), Err(Stop::Wait));
            home.go_on();
            match home.volume.ready() {
                Some(id) => assert_eq!(id, 8),
                None => break,
            }
        }
        let now = home.disk.page(block);
        if is_damaged {
            home.disk.lose(block, [7; BLOCK]);
        }
        // Now the disk gives what it had read.
        let (task, bytes) = home.late.take().unwrap();
        assert!(bytes == before.bytes());
        home.slow = None;
        assert!(home.volume.done(task, Ok(&bytes), home.now));
        assert_eq!((home.volume.ready(), ask(&mut home, 7, "a", 0)), (Some(7), Err(FsError::NotFound.into())));
        home.go_on();
        assert_eq!(home.volume.ready(), Some(8));
        match ask(&mut home, 8, &name, from) {
            Ok(bytes) => assert!(!is_damaged && bytes[..BLOCK] == now),
            Err(error) => assert!(is_damaged && error == FsError::Io.into(), "{error:?}"),
        }
    }
}

/// A drive that cannot use what it is told of free blocks is not told of
/// later ones, and their room comes back all the same.
#[test]
fn a_drive_without_discard_is_not_told_again() {
    let mut home = Quiet::new(3000, 1000);
    home.can_discard = false;
    let large = Contents { seed: 5, size: 1200 * BLOCK };
    let told = [2, 4].map(|rounds| {
        for _ in 0..rounds {
            home.write("a", large).unwrap();
            home.write("b", large).unwrap();
            home.remove("a");
            home.remove("b");
            home.sync().unwrap();
        }
        home.discards
    });
    assert!(told[0] > 0 && told[0] == told[1], "told {told:?} times");
}

/// Whoever has the disk without the key finds neither names nor contents,
/// and with it, all of them.
#[test]
fn an_encrypted_home_hides_what_it_holds() {
    let (name, contents) = ("a name to hide", Contents { seed: 5, size: 100 * BLOCK });
    for key in [None, Some(Key::new(&[7; KEY]))] {
        let mut home = Quiet::with_key(3000, 1000, key.as_ref());
        home.write(name, contents).unwrap();
        home.sync().unwrap();
        let has_name = |page: &Rc<Page>| page.windows(name.len()).any(|words| words == name.as_bytes());
        assert_eq!(home.disk.kept.values().any(has_name), key.is_none());
        let bytes = contents.bytes();
        assert!(bytes.chunks(BLOCK).all(|piece| home.block_of(piece).is_some() == key.is_none()));
        home.start_again(1000, key.as_ref());
        assert!(home.read(name) == Ok(bytes));
        if key.is_some() {
            assert_eq!(Home::open(&home.disk, 3000).err(), Some(Unopened::Locked));
            let other = Key::new(&[8; KEY]);
            assert_eq!(Home::open_with(&home.disk, 3000, Some(&other)).err(), Some(Unopened::Unreadable));
        }
    }
}
