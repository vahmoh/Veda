// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! For the tests: whether a home keeps every rule of its format.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use std::format;

use crate::home::contents::Run;
use crate::home::files::{Details, Kind, ROOT};
use crate::home::items::{CLEAR, DETAILS, HOME, Item, NAME, RUN, SHARED, SMALL, split};
use crate::home::{BLOCK, Home, Page, Pointer, Stop, Waiting, Wanted, node, read_block, u32_at, u64_at};
use crate::slots::Disk;

macro_rules! ensure {
    ($rule:expr, $($said:tt)*) => {
        if !$rule {
            return Err(format!($($said)*));
        }
    };
}

/// A node, from memory or the disk.
fn read(home: &mut Home, disk: &dyn Disk, pointer: Pointer, level: u8) -> Result<Rc<Page>, String> {
    let mut waiting = Waiting::default();
    loop {
        match home.block(&mut waiting, Wanted::node(pointer, level)) {
            Ok(page) => return Ok(page),
            Err(Stop::Failed(error)) => return Err(format!("the node in {} cannot be read: {error}", pointer.block)),
            Err(Stop::Wait) => {
                for wanted in waiting.wanted().to_vec() {
                    home.arrived(&mut waiting, wanted, read_block(disk, wanted.block()));
                }
            }
        }
    }
}

/// Every node of a home's tree, and every item in the order of their keys,
/// each of which has to be where it is looked for.
pub fn gather(home: &mut Home, disk: &dyn Disk) -> Result<(Vec<u64>, Vec<Item>), String> {
    let (mut nodes, mut items) = (Vec::new(), Vec::new());
    let root = (home.root, home.level);
    gather_below(home, disk, root, &mut nodes, &mut items)?;
    ensure!(items.is_sorted_by(|(a, _), (b, _)| a < b), "keys are out of order");
    for (key, value) in &items {
        let found = home.run(disk, 0, |operation| operation.get(key));
        ensure!(found.as_ref() == Ok(&Some(value.clone())), "{key:?} is not where it is looked for: {found:?}");
    }
    Ok((nodes, items))
}

fn gather_below(
    home: &mut Home,
    disk: &dyn Disk,
    (pointer, level): (Pointer, u8),
    nodes: &mut Vec<u64>,
    items: &mut Vec<Item>,
) -> Result<(), String> {
    let page = read(home, disk, pointer, level)?;
    nodes.push(pointer.block);
    ensure!(node::count(&page) > 0 || home.level == 0, "the node in {} is empty", pointer.block);
    for i in 0..node::count(&page) {
        if level > 0 {
            gather_below(home, disk, (node::pointer(&page, i), level - 1), nodes, items)?;
        } else {
            items.push((node::key(&page, i).to_vec(), node::value(&page, i).to_vec()));
        }
    }
    Ok(())
}

fn number(rest: &[u8]) -> Result<u64, String> {
    Ok(u64::from_be_bytes(rest.try_into().map_err(|_| "a key's number is not eight bytes")?))
}

/// Contents, as their items have them.
#[derive(Default)]
struct Contents {
    small: Option<u64>,
    runs: Vec<Run>,
}

/// Says what rule a home breaks, if it breaks one; or else how many nodes
/// its tree has.
pub fn check(home: &mut Home, disk: &dyn Disk) -> Result<usize, String> {
    let (nodes, items) = gather(home, disk)?;
    let mut objects: BTreeMap<u64, Details> = BTreeMap::new();
    let mut names = Vec::new();
    let mut to_clear = BTreeSet::new();
    let mut shared: Vec<(u64, u64, u32)> = Vec::new();
    let mut contents: BTreeMap<u64, Contents> = BTreeMap::new();
    for (key, value) in &items {
        let (object, kind, rest) = split(key).ok_or("a key is too short")?;
        ensure!(object < home.next_object, "object {object} has a number that is still to come");
        match (object, kind) {
            (HOME, CLEAR) => _ = to_clear.insert(number(rest)?),
            (HOME, SHARED) => shared.push((number(rest)?, u32_at(value, 0).into(), u32_at(value, 4))),
            (HOME, _) => return Err(format!("the home has an item of kind {kind}")),
            (_, DETAILS) => _ = objects.insert(object, Details::read(value).map_err(|error| error.to_string())?),
            (_, NAME) => names.push((object, rest.len() as u32, u64_at(value, 0), value[8])),
            (_, SMALL) => contents.entry(object).or_default().small = Some(value.len() as u64),
            (_, RUN) => {
                let run = Run::read(home, rest, value).map_err(|error| error.to_string())?;
                contents.entry(object).or_default().runs.push(run);
            }
            _ => return Err(format!("object {object} has an item of kind {kind}")),
        }
    }

    // How many files use each block, by their runs and by the records.
    let mut users: BTreeMap<u64, u32> = BTreeMap::new();
    for run in contents.values().flat_map(|contents| &contents.runs) {
        for block in run.start..run.start + run.count() {
            *users.entry(block).or_default() += 1;
        }
    }
    let mut recorded: BTreeMap<u64, u32> = BTreeMap::new();
    for (start, count, users) in shared {
        ensure!(count > 0 && users > 1, "a record of {count} blocks with {users} users");
        for block in start..start + count {
            ensure!(recorded.insert(block, users).is_none(), "two records have block {block}");
        }
    }
    for (block, count) in &users {
        let said = recorded.remove(block).unwrap_or(1);
        ensure!(said == *count, "block {block} has {count} users, not {said}");
    }
    ensure!(recorded.is_empty(), "records tell of blocks not in use: {recorded:?}");

    // Every object has as many names as it says, and is to be cleared if it
    // has none.
    let mut links: BTreeMap<u64, u32> = [(ROOT, 1)].into();
    let mut sizes: BTreeMap<u64, u64> = BTreeMap::new();
    for (directory, length, object, kind) in names {
        let details = objects.get(&object).ok_or_else(|| format!("a name leads to {object}, which is not there"))?;
        ensure!(details.kind as u8 == kind, "a name gives {object} another kind");
        if to_clear.contains(&directory) {
            // It may have no details any more. Its names count to the last.
            *links.entry(object).or_default() += 1;
            continue;
        }
        let above = objects.get(&directory).filter(|details| details.kind == Kind::Directory);
        let above = above.ok_or_else(|| format!("{directory} is no directory, and has names"))?;
        if details.kind == Kind::Directory {
            ensure!(details.parent == directory, "{object} says it is in {}, not in {directory}", details.parent);
            ensure!(details.name == length, "directory {object} has another name's length");
        }
        ensure!(above.below > length + details.below, "{directory} does not know how long the paths in it are");
        *links.entry(object).or_default() += 1;
        *sizes.entry(directory).or_default() += 1;
    }
    let mut owners: BTreeSet<u64> = BTreeSet::new();
    for (&object, details) in &objects {
        let links = links.get(&object).copied().unwrap_or(0);
        ensure!(details.links == links, "{object} has {links} names, not {}", details.links);
        ensure!((links == 0) == to_clear.contains(&object), "{object} has {links} names, and is to be cleared or not");
        if details.kind == Kind::Directory {
            let size = sizes.get(&object).copied().unwrap_or(0);
            ensure!(details.size == size || links == 0, "directory {object} has {size} names, not {}", details.size);
            ensure!(details.contents == HOME, "directory {object} has contents");
            // Every directory is below the root.
            let (mut at, mut steps) = (object, 0);
            while links > 0 && at != ROOT && !to_clear.contains(&at) {
                at = objects.get(&at).ok_or("a directory's own is not there")?.parent;
                steps += 1;
                ensure!(steps < 1000, "directory {object} is below itself");
            }
            continue;
        }
        ensure!(owners.insert(details.contents), "two files have contents {}", details.contents);
        ensure!(!objects.contains_key(&details.contents), "contents {} have details", details.contents);
        let nothing = Contents::default();
        let Contents { small, runs } = contents.get(&details.contents).unwrap_or(&nothing);
        // (Those of an object that is being cleared may be gone.)
        if details.is_small {
            let size = small.unwrap_or(0);
            ensure!(runs.is_empty(), "{object} is small, and has blocks");
            ensure!(details.size == size || links == 0, "{object} has {size} bytes, not {}", details.size);
        } else {
            let blocks: u64 = runs.iter().map(Run::count).sum();
            ensure!(small.is_none(), "{object} is not small, and has contents in the tree");
            ensure!(details.blocks == blocks || links == 0, "{object} has {blocks} blocks, not {}", details.blocks);
            let end = details.size.div_ceil(BLOCK as u64);
            ensure!(runs.is_sorted_by(|a, b| a.first + a.count() <= b.first), "the runs of {object} overlap");
            ensure!(runs.last().is_none_or(|run| run.first + run.count() <= end), "{object} has blocks past its end");
        }
    }
    for object in contents.keys() {
        ensure!(owners.contains(object) != to_clear.contains(object), "contents {object} are no file's");
    }

    // The maps say what the tree does.
    let mut used = std::vec![false; home.blocks as usize];
    let fixed = home.fixed().into_iter().flat_map(|(start, count)| start..start + count);
    for block in fixed.chain(nodes.iter().copied()).chain(users.keys().copied()) {
        ensure!(!core::mem::replace(&mut used[block as usize], true), "block {block} is used twice");
    }
    let mut free = 0;
    let group = u64::from(home.space.size());
    for (g, used) in used.chunks(group as usize).enumerate() {
        let (page, said) = home.space.bitmap(g);
        free += u64::from(said);
        for (i, used) in used.iter().enumerate() {
            let block = g as u64 * group + i as u64;
            ensure!((page[i / 8] >> (i % 8) & 1 == 1) == *used, "the maps have block {block} wrong: in use is {used}");
        }
    }
    ensure!(free == used.iter().filter(|used| !**used).count() as u64, "the maps count {free} free blocks");
    ensure!(free == home.space.free() + home.space.held(), "in memory there are not {free} free blocks");
    if let Some(block) = home.cache.unwritten().find(|&block| !used[block as usize]) {
        return Err(format!("block {block} waits to be written, and is not in use"));
    }
    Ok(nodes.len())
}
