// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A new home, and one that is opened.
//!
//! Of the two commits that a disk may have, the newer is opened if it is
//! whole: if every node that it wrote can be read, and the maps of free
//! space, or else the whole tree, from which they are made again. If it is
//! not, a drive did not keep what it said it had, and the commit before it
//! is opened, for good: the newer never counts again, also if it could be
//! read the next time. If neither is whole, what can still be read is worth
//! having, and the home can be read alone.

use alloc::collections::BTreeSet;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::fmt;

use super::cache::Cache;
use super::commit::Step;
use super::contents::Run;
use super::files::{Details, Kind, ROOT};
use super::items::{DETAILS, HOME, RUN, key, split};
use super::maps::Maps;
use super::space::{GROUP, Space};
use super::superblock::{Known, Superblock, groups, guard, read_guard};
use super::{BLOCK, Home, Page, Pointer, Wanted, node, read_block, zeros};
use crate::slots::Disk;

/// Blocks in memory besides those not written yet, unless told otherwise
/// ([`Home::set_cache`]): 32 MiB.
const CACHE: usize = (32 << 20) / BLOCK;

/// A home that was opened.
pub struct Opened {
    pub home: Home,
    /// When the commit was made that it is as of, in nanoseconds of UTC
    /// since 1970.
    pub time: i64,
    /// What is to be done before anything else is written, as the steps of
    /// a commit are.
    pub steps: Vec<Step>,
    /// The disk had lost some of its last commit, and this is the one
    /// before. Or it may be: the disk did not give one of the superblocks.
    pub is_older: bool,
    /// The maps of free space could not be read, and were made again.
    pub has_new_maps: bool,
}

/// Why no home was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unopened {
    /// There is none: a new one may be made.
    Empty,
    /// There is one, or may be, that cannot be read. The disk is not to be
    /// written.
    Unreadable,
    /// There is one that only a newer version of Veda can read. The disk is
    /// not to be written.
    Newer,
}

impl fmt::Display for Unopened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Unopened::Empty => "holds no home",
            Unopened::Unreadable => "holds a home that cannot be read",
            Unopened::Newer => "holds a home of a newer version of Veda",
        })
    }
}

fn is_zeros(page: &Page) -> bool {
    page.iter().all(|&byte| byte == 0)
}

/// A superblock that was read.
struct Found {
    superblock: Superblock,
    known: Known,
    /// It is the one in the last block.
    is_last: bool,
}

impl Found {
    fn read(page: Option<&Rc<Page>>, blocks: u64, is_last: bool) -> Option<Found> {
        let (superblock, known) = Superblock::read(page?, blocks)?;
        Some(Found { superblock, known, is_last })
    }
}

impl Home {
    /// A new home for a disk of `blocks` blocks, with a number of its own
    /// (`id`, at random), and what is to be done before its first commit.
    /// `None` if the disk is too small or too large.
    pub fn format(blocks: u64, id: [u8; 16], now: i64) -> Option<(Home, Vec<Step>)> {
        Home::format_in_groups(blocks, GROUP, id, now)
    }

    /// The same, with a bitmap for each `group` blocks.
    pub(super) fn format_in_groups(blocks: u64, group: u32, id: [u8; 16], now: i64) -> Option<(Home, Vec<Step>)> {
        let maps = Maps::new(2, groups(blocks, group)?);
        let first = maps.at() + maps.len();
        if first > blocks / 2 {
            return None;
        }
        let nowhere = Pointer { block: 0, generation: 0, sum: 0 };
        let mut home = Home {
            blocks,
            id,
            generation: 1,
            root: nowhere,
            level: 0,
            next_object: ROOT + 1,
            space: Space::new(blocks, group),
            maps,
            cache: Cache::new(CACHE),
            unwritten: BTreeSet::new(),
            early: BTreeSet::new(),
            node_at: first,
            contents_at: first + (blocks - first) / 4,
            sealed: None,
            last_is_next: false,
            changed: false,
            guarded: false,
            read_only: false,
        };
        home.fixed().into_iter().for_each(|(start, count)| home.space.mark(start, count));
        home.root = home.make_node(0).ok()?;
        home.put(&key(ROOT, DETAILS, &[]), &Details::new(Kind::Directory, HOME, ROOT, now).bytes()).ok()?;
        home.changed = true;
        // Nothing is left that could be taken for a home: neither the
        // superblocks of one before, nor a header of the old format, which
        // are in the second block and the middle one.
        let mut steps: Vec<Step> =
            [0, 1, blocks / 2, blocks - 1].into_iter().map(|block| Step::Write(block, zeros())).collect();
        steps.push(Step::Flush);
        Some((home, steps))
    }

    /// Opens the home on a disk of `blocks` blocks.
    pub fn open(disk: &dyn Disk, blocks: u64) -> Result<Opened, Unopened> {
        let (first, second) = (read_block(disk, 0), read_block(disk, 1));
        let guard_says = second.as_ref().and_then(|page| read_guard(page));
        // The guard comes last in the first commit: where it would be there
        // are zeros until one was finished, as on a new disk.
        let is_new = second.as_ref().is_some_and(|page| is_zeros(page));
        let mut found: Vec<Found> = Found::read(first.as_ref(), blocks, false).into_iter().collect();
        // The partition may have grown since: the home is as large as it was.
        let own = found.first().map(|found| found.superblock.blocks).or(guard_says).unwrap_or(blocks);
        let last = own.checked_sub(1).and_then(|block| read_block(disk, block));
        found.extend(Found::read(last.as_ref(), blocks, true));
        found.sort_by_key(|found| core::cmp::Reverse(found.superblock.generation));
        let Some(newest) = found.first() else {
            // What the disk did not give may be anything.
            let is_empty = is_new && first.is_some() && last.is_some();
            return Err(if is_empty { Unopened::Empty } else { Unopened::Unreadable });
        };
        if newest.known == Known::None {
            return Err(Unopened::Newer);
        }
        let (generation, newest_known) = (newest.superblock.generation, newest.known);
        let is_older = |opened: &Found| opened.superblock.generation != generation || first.is_none() || last.is_none();
        // One of a home of another size has no business here.
        found.retain(|found| found.known != Known::None && found.superblock.blocks == own);
        let whole = found.iter().find_map(|found| {
            Home::load_whole(disk, &found.superblock).map(|(home, has_new_maps)| (found, home, has_new_maps))
        });
        let Some((opened, mut home, has_new_maps)) = whole else {
            if generation == 1 && is_new {
                return Err(Unopened::Empty);
            }
            let damaged = found.iter().find_map(|found| Some((found, Home::load_damaged(disk, &found.superblock)?)));
            let (opened, home) = damaged.ok_or(Unopened::Unreadable)?;
            let (time, is_older) = (opened.superblock.time, is_older(opened));
            return Ok(Opened { home, time, steps: Vec::new(), is_older, has_new_maps: false });
        };
        let time = opened.superblock.time;
        home.generation = generation + 1;
        home.last_is_next = !opened.is_last;
        home.guarded = true;
        home.read_only = newest_known != Known::All || opened.known != Known::All;
        let mut steps = Vec::new();
        if !home.read_only {
            // If the drive's power stayed on, what was found may be in its
            // cache alone, and what the commit before it has is free now.
            steps.push(Step::Flush);
            // From the guard on older versions leave the disk alone,
            // whatever else they find.
            if guard_says.is_none() {
                steps.extend([Step::Write(1, guard(own)), Step::Flush]);
            }
            let middle = own / 2;
            if !read_block(disk, middle).is_some_and(|page| is_zeros(&page)) {
                steps.extend([Step::Write(middle, zeros()), Step::Flush]);
            }
            // New maps are saved, and so is a superblock in place of the
            // other, unless that is of the commit before: one that was
            // passed over must not count at the next start, if it can be
            // read then, as what it alone has is written over from now on.
            let is_before = |other: &Found| other.superblock.generation < opened.superblock.generation;
            if has_new_maps || !found.iter().any(is_before) {
                steps.extend(home.seal(time).unwrap_or_default());
                home.durable();
            }
        }
        Ok(Opened { home, time, steps, is_older: is_older(opened), has_new_maps })
    }

    /// How many blocks may stay in memory besides those not written yet.
    pub fn set_cache(&mut self, blocks: usize) {
        self.cache.set_limit(blocks);
    }

    /// The home that a superblock leads to, of which nothing is read yet.
    fn load(superblock: &Superblock) -> Option<Home> {
        let groups = groups(superblock.blocks, superblock.group)?;
        Some(Home {
            blocks: superblock.blocks,
            id: superblock.id,
            generation: superblock.generation,
            root: superblock.root,
            level: superblock.level,
            next_object: superblock.next_object,
            space: Space::new(superblock.blocks, superblock.group),
            maps: Maps::new(superblock.maps_at, groups),
            cache: Cache::new(CACHE),
            unwritten: BTreeSet::new(),
            early: BTreeSet::new(),
            node_at: superblock.root.block.saturating_add(1),
            contents_at: superblock.blocks / 3,
            sealed: None,
            last_is_next: false,
            changed: false,
            guarded: false,
            read_only: false,
        })
    }

    /// The same, if its commit is whole, and whether its maps of free space
    /// had to be made again.
    fn load_whole(disk: &dyn Disk, superblock: &Superblock) -> Option<(Home, bool)> {
        let mut home = Home::load(superblock)?;
        let wrote = |pointer: &Pointer| pointer.generation == superblock.generation;
        // No node is below two others: that could lead round and round.
        let mut seen = BTreeSet::new();
        if !home.walk(disk, &wrote, &mut |block, _| seen.insert(block)) {
            return None;
        }
        let mut space = Space::new(home.blocks, superblock.group);
        let is_read = home.maps.read(disk, &superblock.tables, &mut space);
        if is_read && home.fixed().into_iter().all(|(start, count)| space.is_marked(start, count)) {
            home.space = space;
            return Some((home, false));
        }
        home.map_again(disk)?;
        Some((home, true))
    }

    /// The same, if its root can be read at least, to be read alone.
    fn load_damaged(disk: &dyn Disk, superblock: &Superblock) -> Option<Home> {
        let mut home = Home::load(superblock)?;
        home.read_only = true;
        home.walk(disk, &|_| false, &mut |_, _| true).then_some(home)
    }

    /// Makes the maps of free space again from the tree, which has to be
    /// whole: what it uses is in use, and nothing else.
    fn map_again(&mut self, disk: &dyn Disk) -> Option<()> {
        let mut space = Space::new(self.blocks, self.space.size());
        self.fixed().into_iter().for_each(|(start, count)| space.mark(start, count));
        let is_whole = self.walk(disk, &|_| true, &mut |block, page| {
            space.mark(block, 1);
            let is_leaf = node::level(page) == 0;
            (0..node::count(page)).filter(|_| is_leaf).all(|i| match split(node::key(page, i)) {
                Some((_, RUN, rest)) => Run::read(self, rest, node::value(page, i)).is_ok_and(|run| {
                    space.mark(run.start, run.count());
                    true
                }),
                _ => true,
            })
        });
        if !is_whole {
            return None;
        }
        space.change_all();
        self.space = space;
        Some(())
    }

    /// Goes through the root and the nodes below it that `enter` lets it
    /// into, straight from the disk, and shows each to `see`. False as soon
    /// as one cannot be read, or `see` says so.
    fn walk(&self, disk: &dyn Disk, enter: &dyn Fn(&Pointer) -> bool, see: &mut dyn FnMut(u64, &Page) -> bool) -> bool {
        self.walk_below(disk, self.root, self.level, (&[], None), enter, see)
    }

    /// The same from `pointer` down, whose keys are from the first bound on
    /// and before the second.
    fn walk_below(
        &self,
        disk: &dyn Disk,
        pointer: Pointer,
        level: u8,
        (low, high): (&[u8], Option<&[u8]>),
        enter: &dyn Fn(&Pointer) -> bool,
        see: &mut dyn FnMut(u64, &Page) -> bool,
    ) -> bool {
        let read = || read_block(disk, pointer.block).filter(|page| Wanted::node(pointer, level).is(page));
        let Some(page) = self.is_usable(pointer.block, 1).then(read).flatten() else { return false };
        let count = node::count(&page);
        // As a search finds it ([`Home::leaf`]).
        let is_placed = (count > 0 || self.level == 0) && node::is_within(&page, low, high);
        if !is_placed || !see(pointer.block, &page) {
            return false;
        }
        level == 0
            || (0..count).all(|i| {
                let below = node::pointer(&page, i);
                let low = if i == 0 { low } else { node::key(&page, i) };
                let high = if i + 1 < count { Some(node::key(&page, i + 1)) } else { high };
                !enter(&below) || self.walk_below(disk, below, level - 1, (low, high), enter, see)
            })
    }
}
