// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Histories of homes, at random: changes, saves during which the power is
//! cut, steps that fail, disks that did not keep what they said they had,
//! damage, and a disk filled and emptied. After each, what is there has to
//! be what was there at one moment.
//!
//! The rules that make it so are broken on purpose too, to see that these
//! tests notice.

use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use std::format;

use proto::fs::FsError;

use super::check::check;
use super::requests::{
    self, Contents, Request, State, difference, new_tree, read_whole, replace_in_tree, resize_in_tree, set_time,
    state_of_home, state_of_tree, tree_of, write_in_tree,
};
use super::simulation::SimulatedDisk;
use super::{Rng, each_seed};
use crate::home::superblock::{Superblock, read_guard};
use crate::home::{BLOCK, Home, Operation, ROOT, Step, Stop, Unopened};
use crate::tree::{self, Data, MAX_NAME, NodeId, Tree, components};

/// Blocks in a group, so that small homes have several.
const GROUP: u32 = 256;

/// A rule of saving, broken on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Broken {
    Nothing,
    /// The superblock is written before what it leads to is durable.
    NoFirstFlush,
    /// Blocks that the last save uses are written over.
    ReusesAtOnce,
    /// Blocks that the save before the last uses are written over.
    KeepsOneSave,
    /// Every save writes the same superblock.
    OneSuperblock,
    /// A start does not flush what it found.
    NoFlushAtStart,
    /// A start leaves a commit there that it passed over.
    KeepsPassedOver,
}

/// How often things happened.
#[derive(Debug, Default)]
pub struct Counts {
    histories: AtomicU64,
    requests: AtomicU64,
    refused: AtomicU64,
    commits: AtomicU64,
    most_levels: AtomicU64,
    cuts: AtomicU64,
    crashes: AtomicU64,
    restarts: AtomicU64,
    failures: AtomicU64,
    lies: AtomicU64,
    failed_reads: AtomicU64,
    went_back: AtomicU64,
    lost_contents: AtomicU64,
    new_maps: AtomicU64,
    read_only: AtomicU64,
    unreadable: AtomicU64,
    gone_on: AtomicU64,
    damaged: AtomicU64,
    done_in_pieces: AtomicU64,
}

fn count(counter: &AtomicU64) {
    counter.fetch_add(1, Ordering::Relaxed);
}

/// Work that is done in pieces, others being served in between.
#[derive(Debug)]
enum Work {
    /// Copies a file, whose object and node this is, to a path.
    Copy { from: (u64, NodeId), copy: u64, at: u64, to: String },
    /// Writes a file whole, first to one with no name.
    Write { unnamed: u64, at: usize, contents: Contents, to: String },
    /// Cuts a file short.
    Cut { file: (u64, NodeId), size: u64 },
}

pub struct History<'a> {
    pub rng: Rng,
    broken: Broken,
    counts: &'a Counts,
    pub home: Home,
    pub disk: SimulatedDisk,
    /// What is in the home, as today's service would have it.
    pub tree: Tree,
    pub now: i64,
    /// What was there at each commit, by when it was made.
    commits: BTreeMap<i64, State>,
    /// Files that are open: their objects, and their nodes in the tree.
    open: Vec<(u64, NodeId)>,
    works: Vec<Work>,
    /// Blocks written before their commit, of which the home was not told.
    early: Vec<u64>,
    /// What every name begins with: in some homes it is long, so that their
    /// trees have more levels.
    names: String,
}

pub type Outcome<T = ()> = Result<T, String>;

macro_rules! ensure {
    ($rule:expr, $($said:tt)*) => {
        if !$rule {
            return Err(format!($($said)*));
        }
    };
}

/// Whether an older version of Veda leaves a disk alone, once what opening
/// its home asks for is done: the guard is there, and nothing in the middle
/// block that it would take for its own.
fn is_guarded(disk: &SimulatedDisk, steps: &[Step], blocks: u64) -> Outcome {
    let mut disk = disk.clone();
    for step in steps {
        disk.apply(step)?;
    }
    ensure!(read_guard(&disk.page(1)) == Some(blocks), "there is no guard");
    ensure!(disk.page(blocks / 2) == [0; BLOCK], "the middle block is not zeros");
    Ok(())
}

fn told<T>(what: &str, result: Result<T, FsError>) -> Outcome<T> {
    result.map_err(|error| format!("{what}: {error}"))
}

impl History<'_> {
    pub fn new(seed: u64, broken: Broken, counts: &Counts) -> History<'_> {
        let mut rng = Rng::new(seed);
        // One in four has little room.
        let blocks = if seed.is_multiple_of(4) { 420 } else { 2400 };
        let (mut home, steps) = Home::format_in_groups(blocks, GROUP, [seed as u8; 16], 0).unwrap();
        home.set_cache(if rng.chance(50) { 30 } else { 100_000 });
        let mut disk = SimulatedDisk::default();
        steps.iter().for_each(|step| disk.apply(step).unwrap());
        let (commits, open, works, early) = (BTreeMap::new(), Vec::new(), Vec::new(), Vec::new());
        let names = "n".repeat(if rng.chance(30) { 230 } else { 1 });
        History { rng, broken, counts, home, disk, tree: new_tree(), now: 0, commits, open, works, early, names }
    }

    /// Runs an operation at the next moment.
    pub fn run<T>(&mut self, work: impl Fn(&mut Operation) -> Result<T, Stop>) -> Result<T, FsError> {
        self.now += 1;
        set_time(self.now);
        let done = self.home.run(&self.disk, self.now, work);
        if self.broken == Broken::ReusesAtOnce {
            self.home.space.release(u64::MAX);
        }
        done
    }

    // Changes.

    /// Makes a request of the home and of the tree.
    fn request(&mut self, request: &Request) -> Outcome {
        count(&self.counts.requests);
        let (objects, nodes): (Vec<u64>, Vec<NodeId>) = self.open.iter().copied().unzip();
        let answer = self.run(|operation| request.of_home(operation, &objects));
        if answer == Err(FsError::NoSpace) {
            count(&self.counts.refused);
            ensure!(self.home.free() < 200, "no space for {request:?}, with {} blocks free", self.home.free());
            return Ok(());
        }
        let expected = request.of_tree(&mut self.tree, &nodes);
        ensure!(answer == expected, "{request:?}: {answer:?}, not {expected:?}");
        Ok(())
    }

    /// A path of the state, at random: a file's, or a directory's.
    fn path(&mut self, state: &State, is_directory: bool) -> Option<String> {
        let paths: Vec<_> = state.iter().filter(|(_, (_, contents))| contents.is_none() == is_directory).collect();
        (!paths.is_empty()).then(|| paths[self.rng.below(paths.len() as u64) as usize].0.clone())
    }

    /// A path in a directory that is there, for a name that may be too.
    fn new_path(&mut self, state: &State) -> String {
        let directory = self.path(state, true).unwrap_or_default();
        // The longest have 255 bytes, with the number.
        let room = (MAX_NAME - self.names.len() - 2) / 4;
        let name = match self.rng.below(20) {
            0 => "long".repeat(self.rng.below(room as u64 + 1) as usize),
            1 => "é\u{1F33F}".to_string(),
            _ => String::new(),
        };
        format!("{directory}/{}{}{name}", self.names, self.rng.below(40))
    }

    fn contents(&mut self) -> Contents {
        let size = match self.rng.below(20) {
            0..=7 => self.rng.below(1_200),
            8..=14 => self.rng.below(20_000),
            15..=17 => self.rng.below(200_000),
            18 => 4096 * self.rng.below(5),
            _ => 0,
        };
        Contents { seed: self.rng.next(), size: size as usize }
    }

    /// A request at random, about what a home that holds this has.
    pub fn any_request(&mut self, state: &State) -> Request {
        let any = |history: &mut Self, state: &State| match history.rng.below(10) {
            0 => history.new_path(state),
            1 => history.path(state, true).unwrap_or_default() + "/none/n1",
            2 => history.path(state, false).unwrap_or_default() + "/n1",
            3 | 4 => history.path(state, true).unwrap_or_default(),
            _ => history.path(state, false).unwrap_or_default(),
        };
        let path = any(self, state);
        let new = self.new_path(state);
        let size = state.get(&path).and_then(|(_, contents)| contents.as_ref()).map_or(0, |bytes| bytes.len() as u64);
        match self.rng.below(100) {
            0..=19 => Request::Replace(new, self.contents()),
            20..=39 => {
                let at = if self.rng.chance(40) { size } else { self.rng.below(size + 9_000) };
                Request::Write(path, at, self.contents())
            }
            40..=47 => {
                let size = match self.rng.below(4) {
                    0 => 0,
                    1 => size + self.rng.below(20_000),
                    _ => self.rng.below(size + 1),
                };
                Request::Resize(path, size)
            }
            48..=61 if !path.is_empty() => Request::Remove(path),
            62..=69 if new.matches('/').count() < 6 => Request::Create(new, true),
            70..=72 => Request::Create(new, false),
            73..=83 if !path.is_empty() => Request::Rename(path, new, self.rng.chance(70)),
            84..=90 => Request::Copy(path, new),
            91 => Request::SetModified(path, self.rng.next() as i64 >> 2),
            92..=94 => Request::Read(path, self.rng.below(size + 100), self.rng.below(60_000) as usize),
            95..=97 => Request::Scatter(path, self.rng.below(9_000)),
            _ => Request::List(path, format!("{}{}", self.names, self.rng.below(40)), self.rng.below(30) as usize),
        }
    }

    /// One step of what goes on: a request, or a piece of something longer.
    pub fn step(&mut self) -> Outcome {
        let request = self.any_request(&state_of_tree(&self.tree));
        self.request(&request)?;
        if self.rng.chance(20) {
            self.open_or_close()?;
        }
        if self.rng.chance(10) && self.works.len() < 3 {
            self.begin_work()?;
        }
        if self.rng.chance(50) {
            self.work()?;
        }
        if self.rng.chance(60) {
            self.clear()?;
        }
        if self.rng.chance(20) {
            let most = 1 + self.rng.below(20) as usize;
            for (block, page) in self.home.early(most) {
                self.disk.write(block, &page)?;
                self.early.push(block);
            }
        }
        if self.rng.chance(10) {
            self.disk.apply(&Step::Flush)?;
            // (Some may have been let go since, or be another's by now.)
            self.early.drain(..).for_each(|block| self.home.wrote(block));
        }
        Ok(())
    }

    /// Opens a file, writes to one that is open, or reads and closes it:
    /// one whose name is gone is still there while it is open.
    fn open_or_close(&mut self) -> Outcome {
        let state = state_of_tree(&self.tree);
        if self.open.len() < 4
            && let Some(path) = self.path(&state, false)
        {
            let file = self.file(&path)?;
            if !self.open.contains(&file) {
                self.open.push(file);
            }
            return Ok(());
        }
        if self.open.is_empty() {
            return Ok(());
        }
        let i = self.rng.below(self.open.len() as u64) as usize;
        let (object, node) = self.open[i];
        let contents = self.contents();
        match self.run(|operation| operation.write(object, 100, &contents.bytes())) {
            Err(FsError::NoSpace) => {}
            written => {
                told("writing to an open file", written)?;
                told("writing to it in the tree", write_in_tree(&mut self.tree, node, 100, &contents.bytes()))?;
            }
        }
        if self.rng.chance(30) {
            let size = told("an open file", self.run(|operation| operation.details(object)))?.size;
            let bytes = told("reading an open file", read_whole(&mut self.home, &self.disk, object, size))?;
            let node_ = self.tree.node(node).ok_or("an open file is gone from the tree")?;
            ensure!(matches!(&node_.kind, tree::Kind::File(data) if data.bytes() == bytes), "an open file changed");
            self.open.remove(i);
            // The tree would now forget it, if it has no name: it is not
            // told, as nothing leads to it there.
        }
        Ok(())
    }

    /// A file's object, and its node.
    fn file(&mut self, path: &str) -> Outcome<(u64, NodeId)> {
        let object = told("finding a file", self.run(|operation| requests::object(operation, path)))?;
        let node = told("finding it in the tree", components(path).and_then(|names| self.tree.lookup(&names)))?;
        Ok((object, node))
    }

    fn begin_work(&mut self) -> Outcome {
        let state = state_of_tree(&self.tree);
        let Some(path) = self.path(&state, false) else { return Ok(()) };
        let to = self.new_path(&state);
        let file = self.file(&path)?;
        let size = state[&path].1.as_ref().map_or(0, |bytes| bytes.len() as u64);
        let work = match self.rng.below(3) {
            0 => Work::Cut { file, size: self.rng.below(size + 1) },
            kind => {
                let unnamed = match self.run(|operation| operation.create_unnamed()) {
                    Err(FsError::NoSpace) => return Ok(()),
                    unnamed => told("a file with no name", unnamed)?,
                };
                let contents = Contents { seed: self.rng.next(), size: self.rng.below(150_000) as usize };
                match kind {
                    1 => Work::Copy { from: file, copy: unnamed, at: 0, to },
                    _ => Work::Write { unnamed, at: 0, contents, to },
                }
            }
        };
        self.works.push(work);
        Ok(())
    }

    /// Does a piece of some work. Work that cannot go on is dropped.
    fn work(&mut self) -> Outcome {
        if self.works.is_empty() {
            return Ok(());
        }
        let i = self.rng.below(self.works.len() as u64) as usize;
        let work = self.works.swap_remove(i);
        if let Work::Copy { from: (_, node), .. } | Work::Cut { file: (_, node), .. } = &work
            && self.tree.node(*node).is_none()
        {
            // The file was removed, though much of it may be left to clear.
            return Ok(());
        }
        let most = 1 + self.rng.below(3) as usize;
        let next = match work {
            Work::Copy { from: (from, node), copy, at, to } => {
                let next = self.run(|operation| {
                    let next = operation.share(from, copy, at, most)?;
                    if next.is_none() {
                        let (directory, name) = requests::place(operation, &to)?;
                        operation.name(copy, directory, name)?;
                    }
                    Ok(next)
                });
                match next {
                    Ok(Some(at)) => Some(Work::Copy { from: (from, node), copy, at, to }),
                    Ok(None) => {
                        let tree::Kind::File(data) = &self.tree.node(node).ok_or("a copied file is gone")?.kind else {
                            return Err("a copied file is a directory".into());
                        };
                        let contents = tree::Kind::File(data.share());
                        let names = told("a copy's name", components(&to))?;
                        told("a copy in the tree", self.tree.create(&names, contents))?;
                        count(&self.counts.done_in_pieces);
                        None
                    }
                    // Its source changed, or the place for it is gone or
                    // taken, or there is no room.
                    Err(FsError::Busy | FsError::NotFound | FsError::NotDir | FsError::Exists | FsError::NoSpace) => {
                        None
                    }
                    Err(error) => return Err(format!("copying to {to}: {error}")),
                }
            }
            Work::Write { unnamed, at, contents, to } => {
                let bytes = contents.bytes();
                let end = bytes.len().min(at + 40_000);
                let is_last = end == bytes.len();
                let done = self.run(|operation| {
                    operation.write(unnamed, at as u64, &bytes[at..end])?;
                    if is_last {
                        let (directory, name) = requests::place(operation, &to)?;
                        match requests::there(operation, directory, name)? {
                            Some(object) => operation.replace_with(object, unnamed)?,
                            None => operation.name(unnamed, directory, name)?,
                        }
                    }
                    Ok(())
                });
                match done {
                    Ok(()) if is_last => {
                        told("writing it in the tree", replace_in_tree(&mut self.tree, &to, Data::owned(bytes)))?;
                        count(&self.counts.done_in_pieces);
                        None
                    }
                    Ok(()) => Some(Work::Write { unnamed, at: end, contents, to }),
                    Err(FsError::IsDir | FsError::NotFound | FsError::NotDir | FsError::NoSpace) => None,
                    Err(error) => return Err(format!("writing {to} in pieces: {error}")),
                }
            }
            Work::Cut { file: (object, node), size } => {
                let done = self.run(|operation| {
                    let before = operation.details(object)?.size;
                    let is_done = operation.resize(object, size, 1)?;
                    Ok((before, is_done, operation.details(object)?.size))
                });
                match done {
                    Ok((before, is_done, now)) => {
                        let good = if is_done { now == size } else { (size..=before).contains(&now) };
                        ensure!(good, "cut from {before} to {size} bytes, it has {now}");
                        told("cutting it in the tree", resize_in_tree(&mut self.tree, node, now as usize))?;
                        if is_done {
                            count(&self.counts.done_in_pieces)
                        };
                        (!is_done).then_some(Work::Cut { file: (object, node), size })
                    }
                    // It was removed while it was open, and is closed since.
                    Err(FsError::NotFound | FsError::NoSpace) => None,
                    Err(error) => return Err(format!("cutting a file short: {error}")),
                }
            }
        };
        self.works.extend(next);
        Ok(())
    }

    /// Clears a piece of what no name leads to, but for what is in use.
    pub fn clear(&mut self) -> Outcome {
        let most = 1 + self.rng.below(5) as usize;
        if let Some(object) = self.next_to_clear()? {
            match self.run(|operation| operation.clear(object, most)) {
                Ok(_) | Err(FsError::NoSpace) => {}
                Err(error) => return Err(format!("clearing {object}: {error}")),
            }
        }
        Ok(())
    }

    fn next_to_clear(&mut self) -> Outcome<Option<u64>> {
        let is_used = |history: &Self, object: u64| {
            let is_made = |work: &Work| match work {
                Work::Copy { copy: unnamed, .. } | Work::Write { unnamed, .. } => *unnamed == object,
                Work::Cut { .. } => false,
            };
            history.open.iter().any(|(open, _)| *open == object) || history.works.iter().any(is_made)
        };
        let mut after = 0;
        loop {
            let next = told("the list to clear", self.run(|operation| operation.to_clear(after)))?;
            match next {
                Some(object) if is_used(self, object) => after = object,
                next => return Ok(next),
            }
        }
    }

    // Saves, and what can go wrong with them.

    /// Seals what changed: the steps that save it, and when that was.
    pub fn seal(&mut self) -> Outcome<(i64, Vec<Step>)> {
        self.now += 1;
        if self.broken == Broken::OneSuperblock {
            self.home.last_is_next = false;
        }
        let mut steps = self.home.seal(self.now).ok_or("nothing can be saved")?;
        if self.broken == Broken::NoFirstFlush {
            let first = steps.iter().position(|step| matches!(step, Step::Flush)).ok_or("no flush")?;
            steps.remove(first);
        }
        self.commits.insert(self.now, state_of_tree(&self.tree));
        count(&self.counts.commits);
        self.counts.most_levels.fetch_max(u64::from(self.home.level) + 1, Ordering::Relaxed);
        Ok((self.now, steps))
    }

    pub fn durable(&mut self) {
        self.home.durable();
        if self.broken == Broken::KeepsOneSave {
            self.home.space.release(self.home.generation - 1);
        }
    }

    /// Saves, and nothing goes wrong.
    pub fn save(&mut self) -> Outcome {
        let (_, steps) = self.seal()?;
        for step in &steps {
            self.disk.apply(step)?;
        }
        self.durable();
        Ok(())
    }

    /// Changes and saves a number of times, and looks at what a power cut
    /// would leave in between. False if one left no home at all.
    fn change_and_save(&mut self) -> Outcome<bool> {
        // The last commit that is on the disk, what wrote it, and what was
        // there before.
        let mut durable = None;
        let mut last: Option<(Vec<Step>, SimulatedDisk)> = None;
        for _ in 0..4 + self.rng.below(6) {
            for _ in 0..1 + self.rng.below(30) {
                self.step()?;
            }
            let before = self.disk.clone();
            let (commit, steps) = self.seal()?;
            let superblock = steps.iter().rposition(|step| matches!(step, Step::Write(block, _) if *block != 1));
            let superblock = superblock.ok_or("no superblock")?;
            if self.rng.chance(20) {
                // One of them fails, and all are run again. If it is a
                // flush, what was in the drive's cache may be gone.
                count(&self.counts.failures);
                let done = self.rng.below(steps.len() as u64) as usize;
                steps[..done].iter().try_for_each(|step| self.disk.apply(step))?;
                let percent = self.rng.below(101);
                self.disk = self.disk.cut(&mut self.rng, percent);
                // (It may have come as far as to count already.)
                last = None;
            }
            // Now and then the power does go, and the next life goes on
            // from what is left.
            let dies = if self.rng.chance(25) { self.rng.below(steps.len() as u64 + 1) as usize } else { usize::MAX };
            for (i, step) in steps.iter().enumerate().take(dies) {
                // What a step spoils stays so until the new commit counts:
                // before its superblock a look now and then is enough.
                if i.is_multiple_of(4) || i + 1 >= superblock {
                    for percent in [0, 50, 90, 100] {
                        let image = self.disk.cut(&mut self.rng, percent);
                        let at = format!("the power cut before step {i} of {}", steps.len());
                        self.look_at(&image, durable).map_err(|error| format!("commit {commit}, {at}: {error}"))?;
                    }
                }
                if i.is_multiple_of(5)
                    && i <= superblock
                    && let Some((steps, before)) = &last
                {
                    self.lose_some(steps, before, durable)?;
                }
                self.disk.apply(step)?;
                // The flush after the superblock makes the commit count.
                if i == superblock + 1 {
                    durable = Some(commit);
                }
                // Meanwhile others change things, and may write some of it.
                if self.rng.chance(10) {
                    self.step()?;
                }
            }
            if dies <= steps.len() {
                durable = self.crash(durable)?;
                if durable.is_none() {
                    return Ok(false);
                }
                last = None;
                continue;
            }
            self.lose_some(&steps, &before, durable)?;
            last = Some((steps, before));
            self.durable();
            self.damage()?;
            check(&mut self.home, &self.disk).map_err(|error| format!("after commit {commit}: {error}"))?;
            let is = state_of_home(&mut self.home, &self.disk, false)?;
            if let Some(difference) = difference(&is, &state_of_tree(&self.tree), false) {
                return Err(format!("after commit {commit}: {difference}"));
            }
        }
        Ok(true)
    }

    /// The power goes, or the service alone starts again and the drive
    /// keeps its cache; and the home is opened again: the commit that is
    /// there then. `None` if there was none on the disk yet.
    fn crash(&mut self, durable: Option<i64>) -> Outcome<Option<i64>> {
        if self.rng.chance(60) {
            count(&self.counts.crashes);
            let percent = self.rng.below(101);
            self.disk = self.disk.cut(&mut self.rng, percent);
        } else {
            count(&self.counts.restarts);
        }
        let found = match Home::open(&self.disk, self.home.blocks) {
            Ok(found) => found,
            Err(Unopened::Empty) if durable.is_none() => return Ok(None),
            Err(error) => return Err(format!("after a crash the disk {error}")),
        };
        self.home = found.home;
        let commit = found.time;
        ensure!(Some(commit) >= durable, "after a crash it is {commit}, though {durable:?} was saved");
        ensure!(!found.is_older && !self.home.read_only, "after a crash {commit} was found damaged");
        for step in &self.steps_at_start(found.steps) {
            let image = self.disk.cut(&mut self.rng, 50);
            self.look_at(&image, durable).map_err(|error| format!("the power cut at a start: {error}"))?;
            self.disk.apply(step)?;
        }
        self.home.set_cache(if self.rng.chance(50) { 30 } else { 100_000 });
        self.tree = tree_of(&self.commits[&commit]);
        self.commits.split_off(&(commit + 1));
        self.open.clear();
        self.works.clear();
        self.early.clear();
        Ok(Some(commit))
    }

    /// What a start asks for, unless a rule is broken.
    fn steps_at_start(&self, mut steps: Vec<Step>) -> Vec<Step> {
        if self.broken == Broken::NoFlushAtStart {
            steps.remove(0);
        }
        if self.broken == Broken::KeepsPassedOver {
            steps.retain(|step| !matches!(step, Step::Write(block, _) if [0, self.home.blocks - 1].contains(block)));
        }
        steps
    }

    /// What a power cut left has to be a commit, whole, and none before the
    /// last that was on the disk.
    fn look_at(&mut self, image: &SimulatedDisk, durable: Option<i64>) -> Outcome {
        count(&self.counts.cuts);
        let found = match Home::open(image, self.home.blocks) {
            Ok(found) => found,
            Err(Unopened::Empty) if durable.is_none() => return Ok(()),
            Err(error) => return Err(format!("the disk {error}, though {durable:?} was saved")),
        };
        let mut home = found.home;
        let commit = found.time;
        ensure!(Some(commit) >= durable, "it is {commit}, though {durable:?} was saved");
        ensure!(!found.is_older && !home.read_only && !found.has_new_maps, "{commit} was found damaged");
        is_guarded(image, &found.steps, home.blocks)?;
        home.set_cache(if self.rng.chance(50) { 12 } else { 4_000 });
        self.is_whole(&mut home, image, commit)
    }

    /// Whether a home is this commit, with nothing missing.
    fn is_whole(&self, home: &mut Home, image: &SimulatedDisk, commit: i64) -> Outcome {
        check(home, image).map_err(|error| format!("{commit}: {error}"))?;
        let is = state_of_home(home, image, false)?;
        let should_be = self.commits.get(&commit).ok_or_else(|| format!("{commit} was never made"))?;
        difference(&is, should_be, false).map_or(Ok(()), |difference| Err(format!("{commit}: {difference}")))
    }

    /// Whether a home gives nothing but what this commit had.
    fn is_right(&self, home: &mut Home, image: &SimulatedDisk, commit: i64) -> Outcome {
        let is = state_of_home(home, image, true)?;
        let should_be = self.commits.get(&commit).ok_or_else(|| format!("{commit} was never made"))?;
        if is.len() < should_be.len() {
            count(&self.counts.lost_contents);
        }
        difference(&is, should_be, true).map_or(Ok(()), |difference| Err(format!("{commit}: {difference}")))
    }

    /// A drive said that the last commit was on it, and had lost some of
    /// what these steps wrote, or does not give it this once: the commit
    /// before it is whole, and nothing wrong is ever given out.
    fn lose_some(&mut self, steps: &[Step], before: &SimulatedDisk, last: Option<i64>) -> Outcome {
        for _ in 0..3 {
            // The power goes as the next commit may be under way.
            let percent = self.rng.below(101);
            let mut image = self.disk.cut(&mut self.rng, percent);
            let is_for_good = self.rng.chance(70);
            let mut has_lost = false;
            for step in steps {
                if let Step::Write(block, _) = step
                    && *block != 1
                    && self.rng.chance(8)
                {
                    // What was there before, or something else.
                    let old = if self.rng.chance(70) { before.page(*block) } else { [self.rng.next() as u8; BLOCK] };
                    if is_for_good {
                        image.lose(*block, old);
                    } else {
                        image.failing.insert(*block);
                    }
                    has_lost = true;
                }
            }
            if has_lost {
                count(if is_for_good { &self.counts.lies } else { &self.counts.failed_reads });
                self.look_at_lost(&image, last).map_err(|error| format!("{last:?} lost some: {error}"))?;
            }
        }
        Ok(())
    }

    fn look_at_lost(&mut self, image: &SimulatedDisk, last: Option<i64>) -> Outcome {
        let before = last.and_then(|last| self.commits.range(..last).next_back()).map(|(&commit, _)| commit);
        let found = match Home::open(image, self.home.blocks) {
            Ok(found) => found,
            Err(Unopened::Unreadable) if before.is_none() => {
                count(&self.counts.unreadable);
                return Ok(());
            }
            Err(error) => return Err(format!("the disk {error}")),
        };
        let mut home = found.home;
        if found.has_new_maps {
            count(&self.counts.new_maps);
        }
        // What the superblocks say, which may be lost too, or not given.
        let places = [0, home.blocks - 1];
        let is_given = |block: &u64| !image.failing.contains(block);
        let read = |block| Some(Superblock::read(&image.page(block), home.blocks)?.0);
        let newest = places.into_iter().filter(is_given).filter_map(read).max_by_key(|is| is.generation);
        let newest = newest.ok_or("a home was opened that no superblock leads to")?;
        let may_be_older = newest.time != found.time || !places.iter().all(is_given);
        ensure!(found.is_older == may_be_older, "it is {}, older: {}", found.time, found.is_older);
        if Some(found.time) == last {
            // Some files' contents may be missing.
            self.is_right(&mut home, image, found.time)?;
            if home.read_only {
                // The first commit has none before it that could be used.
                ensure!(before.is_none() && found.steps.is_empty(), "it can only be read");
                return Ok(());
            }
            // All else is there: a commit that lost any of it is not used.
            check(&mut home, image)?;
        } else {
            count(&self.counts.went_back);
            ensure!(Some(found.time) == before && !home.read_only, "it is {}, not {before:?}", found.time);
            self.is_whole(&mut home, image, found.time)?;
        }
        is_guarded(image, &found.steps, home.blocks)?;
        // The next commit, which a start may have made already, has a number
        // of its own.
        let is_superblock = |step: &Step| matches!(step, Step::Write(block, _) if places.contains(block));
        let next = home.generation - u64::from(found.steps.iter().any(is_superblock));
        ensure!(next > newest.generation, "generation {next} comes again");
        ensure!(!home.is_changed(), "what was opened is to be saved again");
        let has_all = Some(found.time) != last || !image.failing.is_empty();
        let steps = self.steps_at_start(found.steps);
        if self.rng.chance(20) { self.goes_on(home, image.clone(), &steps, (found.time, has_all)) } else { Ok(()) }
    }

    /// A home that was opened, whatever was lost, is changed and saved as
    /// any other. What is wrong with it is then right again. Until that is
    /// saved, a power cut leaves what was opened, which may have all
    /// (`has_all`), also if the disk gives again what it did not before.
    fn goes_on(
        &mut self,
        mut home: Home,
        mut disk: SimulatedDisk,
        steps: &[Step],
        (opened, has_all): (i64, bool),
    ) -> Outcome {
        count(&self.counts.gone_on);
        for step in steps {
            disk.apply(step)?;
        }
        for commit in 0..2 {
            // Anywhere, and so also where a commit is that was passed over.
            home.contents_at = self.rng.below(home.blocks);
            let contents = self.rng.bytes(if commit == 0 { 120_000 } else { 9_000 });
            self.now += 1;
            let name = format!("later{commit}");
            let made = home.run(&disk, self.now, |operation| {
                let object = operation.create(ROOT, &name, crate::home::Kind::File)?;
                operation.write(object, 0, &contents)
            });
            ensure!(matches!(made, Ok(()) | Err(FsError::NoSpace)), "a file could not be made later: {made:?}");
            if commit == 0 {
                for (block, page) in home.early(usize::MAX) {
                    disk.write(block, &page)?;
                }
                let image = disk.cut(&mut self.rng, 90);
                let found = Home::open(&image, home.blocks).map_err(|error| format!("cut, the disk {error}"))?;
                ensure!(found.time == opened, "{} was opened, and after a cut {}", opened, found.time);
                let mut again = found.home;
                let is_good = if has_all { Self::is_whole } else { Self::is_right };
                is_good(self, &mut again, &image, opened).map_err(|error| format!("cut, {error}"))?;
            }
            for step in home.seal(self.now).ok_or("nothing can be saved later")? {
                disk.apply(&step)?;
            }
            home.durable();
            check(&mut home, &disk).map_err(|error| format!("later: {error}"))?;
            let found = Home::open(&disk, home.blocks).map_err(|error| format!("later the disk {error}"))?;
            let is_good = !found.is_older && !found.has_new_maps && !found.home.read_only && found.steps.len() == 1;
            ensure!(found.time == self.now && is_good, "saved later, it was found damaged");
        }
        Ok(())
    }

    /// Damages some blocks: what can still be read is right.
    fn damage(&mut self) -> Outcome {
        let mut image = self.disk.clone();
        let blocks: Vec<u64> = image.kept.keys().copied().collect();
        for _ in 0..1 + self.rng.below(6) {
            let block = blocks[self.rng.below(blocks.len() as u64) as usize];
            let mut page = image.page(block);
            for _ in 0..1 + self.rng.below(4) {
                page[self.rng.below(BLOCK as u64) as usize] = self.rng.next() as u8;
            }
            image.lose(block, page);
        }
        count(&self.counts.damaged);
        match Home::open(&image, self.home.blocks) {
            Ok(mut found) => {
                if found.home.read_only {
                    count(&self.counts.read_only);
                }
                let right = self.is_right(&mut found.home, &image, found.time);
                right.map_err(|error| format!("a damaged disk: {error}"))
            }
            Err(Unopened::Unreadable) => Ok(()),
            Err(error) => Err(format!("a damaged disk {error}")),
        }
    }

    // A full disk.

    /// Runs an operation; when there is no room, again once what was let go
    /// is free.
    fn run_with_room<T>(&mut self, work: impl Fn(&mut Operation) -> Result<T, Stop>) -> Outcome<Result<T, FsError>> {
        let done = self.run(&work);
        if !matches!(done, Err(FsError::NoSpace)) {
            return Ok(done);
        }
        self.save()?;
        self.save()?;
        Ok(self.run(&work))
    }

    /// Fills the disk and empties it again: neither gets stuck, and no block
    /// is lost.
    fn fill_and_empty(&mut self, all: u64) -> Outcome {
        self.works.clear();
        self.open.clear();
        // A small disk, now and then, with files that are in the tree.
        let most = if all < 500 && self.rng.chance(50) { 900 } else { 60_000 };
        let mut files = 0;
        loop {
            let contents = Contents { seed: self.rng.next(), size: 1 + self.rng.below(most) as usize };
            let name = format!("fill{files}");
            let made = self.run_with_room(|operation| {
                let object = operation.create(ROOT, &name, crate::home::Kind::File)?;
                operation.write(object, 0, &contents.bytes())
            })?;
            match made {
                Ok(()) => files += 1,
                Err(FsError::NoSpace) => break,
                Err(error) => return Err(format!("filling the disk: {error}")),
            }
        }
        // What is there can still move, if in its place.
        if files > 0 {
            let moved = self.run_with_room(|op| op.rename((ROOT, "fill0"), (ROOT, "moved"), false, false))?;
            told("moving a file on a full disk", moved)?;
        }
        // Every directory, those inside others after them.
        let mut directories = Vec::from([(ROOT, ROOT, String::new())]);
        let mut i = 0;
        while let Some(&(_, directory, _)) = directories.get(i) {
            i += 1;
            let entries = told("emptying", self.run(|operation| operation.list(directory, "", usize::MAX)))?;
            let below = entries.into_iter().filter(|entry| entry.kind == crate::home::Kind::Directory);
            directories.extend(below.map(|entry| (directory, entry.object, entry.name)));
        }
        for (above, directory, name) in directories.into_iter().rev() {
            let entries = told("emptying", self.run(|operation| operation.list(directory, "", usize::MAX)))?;
            for entry in entries {
                if entry.kind == crate::home::Kind::File && self.rng.chance(30) {
                    // Cut short first, which may be refused.
                    let size = self.rng.below(entry.details.as_ref().map_or(0, |details| details.size) + 1);
                    let cut = self.run_with_room(|operation| operation.resize(entry.object, size, 100))?;
                    ensure!(matches!(cut, Ok(_) | Err(FsError::NoSpace)), "cutting a file short: {cut:?}");
                }
                told("removing a file", self.run_with_room(|op| op.unlink(directory, &entry.name, false))?)?;
            }
            if directory != ROOT {
                told("removing a directory", self.run_with_room(|op| op.unlink(above, &name, false))?)?;
            }
            if self.rng.chance(30) {
                self.clear_all()?;
            }
        }
        self.clear_all()?;
        for _ in 0..3 {
            self.save()?;
        }
        let nodes = check(&mut self.home, &self.disk)?;
        // Only the root is left, in one node.
        let left = self.home.space.free() + self.home.space.held();
        ensure!(nodes == 1 && left == all, "emptied, {left} blocks of {all} are free, with {nodes} nodes");
        Ok(())
    }

    fn clear_all(&mut self) -> Outcome {
        while let Some(object) = self.next_to_clear()? {
            told("clearing on a full disk", self.run_with_room(|operation| operation.clear(object, 40))?)?;
        }
        Ok(())
    }
}

/// One history, from its seed.
pub fn live(seed: u64, broken: Broken, counts: &Counts) -> Outcome {
    let mut history = History::new(seed, broken, counts);
    let all = history.home.space.free();
    if history.change_and_save()? {
        history.fill_and_empty(all)?;
    }
    count(&counts.histories);
    Ok(())
}

#[test]
fn a_power_cut_leaves_the_last_save_whole() {
    let counts = Counts::default();
    let failures = each_seed(1..121, |seed| live(seed, Broken::Nothing, &counts));
    assert!(failures.is_empty(), "{failures:#?}");
    let most_levels = counts.most_levels.into_inner();
    assert!(most_levels > 2, "{most_levels} levels");
}

/// No rule of saving is there for nothing: with any broken, these tests
/// notice.
#[test]
fn a_broken_rule_is_noticed() {
    use Broken::*;
    for broken in [NoFirstFlush, ReusesAtOnce, KeepsOneSave, OneSuperblock, NoFlushAtStart, KeepsPassedOver] {
        let counts = Counts::default();
        let failures = each_seed(1..201, |seed| live(seed, broken, &counts));
        assert!(!failures.is_empty(), "{broken:?} was not, in {counts:?}");
    }
}
