// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Disks made to do harm: what is on them is changed, and every checksum is
//! right again. Whatever is asked of such a home ends, and never in a
//! panic, which would end the file system and with it Veda.

use alloc::collections::BTreeSet;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

use super::histories::{Broken, Counts, History, Outcome};
use super::requests::{State, state_of_tree};
use super::simulation::SimulatedDisk;
use super::{Rng, each_seed};
use crate::home::superblock::Superblock;
use crate::home::{BLOCK, Home, Page, Pointer, ROOT, checksum, node, set, u16_at};

/// Where a block's checksum is.
struct Link {
    block: u64,
    /// The block that has it, and where in it.
    from: u64,
    at: Place,
}

enum Place {
    /// The value of this item, a node of this level and generation being
    /// where it is.
    Item(usize, u8, u64),
    Byte(usize),
}

/// Ways to change each home.
const FORGED: usize = 40;
/// The places of the numbers that this needs, of a superblock and a table.
const ROOT_SUM: usize = 80;
const TABLES: usize = 1024;
const SUPERBLOCK_SUM: usize = 8;

/// The checksums that lead to the nodes from `pointer` down, each after
/// those in its own block.
fn links(disk: &SimulatedDisk, pointer: Pointer, level: u8, all: &mut Vec<Link>) {
    let page = disk.page(pointer.block);
    for i in (0..node::count(&page)).filter(|_| level > 0) {
        let below = node::pointer(&page, i);
        links(disk, below, level - 1, all);
        all.push(Link { block: below.block, from: pointer.block, at: Place::Item(i, level, pointer.generation) });
    }
}

/// A number that code may stumble over.
fn number(rng: &mut Rng, blocks: u64) -> u64 {
    match rng.below(9) {
        0 => 0,
        1 => 1,
        2 => u64::MAX,
        3 => 1 << 62,
        4 => blocks - 1,
        5 => blocks / 2,
        6 => rng.next(),
        _ => rng.below(blocks),
    }
}

/// Changes something in a block.
fn change(page: &mut Page, rng: &mut Rng, blocks: u64) {
    let is_node = page[0] < 3 && usize::from(u16_at(page, 2)) < 700 && usize::from(u16_at(page, 4)) > 24;
    let number = number(rng, blocks).to_le_bytes();
    let count = [1, 2, 4, 8][rng.below(4) as usize];
    // In the head, among the places of items, or in an item.
    let at = match rng.below(10) {
        0 => rng.below(24),
        1 => rng.below(200),
        _ if is_node => {
            let low = u64::from(u16_at(page, 4)).min(BLOCK as u64 - 9);
            low + rng.below(BLOCK as u64 - 8 - low)
        }
        _ => rng.below(BLOCK as u64 - 8),
    };
    // Numbers in keys have their high bytes first.
    let mut bytes = number[..count].to_vec();
    if rng.chance(30) {
        bytes.reverse();
    }
    set(page, at as usize, &bytes);
}

/// Changes some of a home, and makes its checksums right.
fn forge(disk: &mut SimulatedDisk, blocks: u64, rng: &mut Rng) {
    let superblocks =
        [0, blocks - 1].map(|block| Superblock::read(&disk.page(block), blocks).map(|(is, _)| (block, is)));
    let (at, superblock) = superblocks.into_iter().flatten().max_by_key(|(_, is)| is.generation).unwrap();
    let mut all = Vec::new();
    for (t, table) in superblock.tables.iter().enumerate().filter(|(_, table)| table.place > 0) {
        let block = superblock.maps_at + 2 * t as u64 + u64::from(table.place) - 1;
        let page = disk.page(block);
        let bitmaps = superblock.maps_at + 2 * superblock.tables.len() as u64;
        for g in 0..blocks.div_ceil(superblock.group.into()) {
            let place = u16_at(&page, 8 * g as usize + 6);
            if place > 0 {
                let at = Place::Byte(8 * g as usize);
                all.push(Link { block: bitmaps + 2 * g + u64::from(place) - 1, from: block, at });
            }
        }
        all.push(Link { block, from: at, at: Place::Byte(TABLES + 8 * t) });
    }
    links(disk, superblock.root, superblock.level, &mut all);
    all.push(Link { block: superblock.root.block, from: at, at: Place::Byte(ROOT_SUM) });

    let targets: Vec<u64> = all.iter().map(|link| link.block).chain([at]).collect();
    for _ in 0..1 + rng.below(3) {
        let block = targets[rng.below(targets.len() as u64) as usize];
        let mut page = disk.page(block);
        change(&mut page, rng, blocks);
        disk.lose(block, page);
    }
    for link in all {
        let sum = checksum(&disk.page(link.block)).to_le_bytes();
        let mut page = disk.page(link.from);
        match link.at {
            Place::Byte(at) => set(&mut page, at, &sum),
            Place::Item(i, level, generation) => {
                if node::is_valid(&page, level, generation, link.from) && i < node::count(&page) {
                    set(node::value_mut(&mut page, i), 16, &sum);
                }
            }
        }
        disk.lose(link.from, page);
    }
    let mut page = disk.page(at);
    set(&mut page, SUPERBLOCK_SUM, &[0; 4]);
    let sum = checksum(&page).to_le_bytes();
    set(&mut page, SUPERBLOCK_SUM, &sum);
    disk.lose(at, page);
}

/// Uses a home as programs do and the service, whatever it answers.
/// `state` is what it held before it was changed.
fn use_it(history: &mut History, state: &State) {
    // Everything that can be come to is listed, and some of it read: names
    // may lead round in circles, and sizes be any number.
    let (mut objects, mut seen) = (Vec::from([ROOT]), BTreeSet::new());
    while let Some(object) = objects.pop() {
        if !seen.insert(object) {
            continue;
        }
        let entries = history.run(|operation| operation.list(object, "", 1000)).unwrap_or_default();
        objects.extend(entries.iter().map(|entry| entry.object));
        if let Ok(details) = history.run(|operation| operation.details(object)) {
            for at in [0, details.size / 2, details.size.saturating_sub(9_000)] {
                let bytes = history.run(|operation| operation.read(object, at, 48 << 10)).unwrap_or_default();
                assert!(bytes.len() <= 48 << 10);
            }
        }
    }
    for _ in 0..60 {
        let request = history.any_request(state);
        let _ = history.run(|operation| request.of_home(operation, &[]));
        if history.rng.chance(40) {
            let (mut after, mut left) = (0, 1000);
            while let Ok(Some(object)) = history.run(|operation| operation.to_clear(after)) {
                let _ = history.run(|operation| operation.clear(object, 3));
                assert!(object > after && left > 0, "the list to clear has no end");
                (after, left) = (object, left - 1);
            }
        }
        if history.rng.chance(20)
            && let Some(steps) = history.home.seal(history.now)
        {
            for step in &steps {
                let _ = history.disk.apply(step);
            }
            history.home.durable();
        }
    }
}

/// One home, from its seed, changed in many ways: how many of those could
/// be opened.
pub fn live(seed: u64) -> Outcome<usize> {
    let counts = Counts::default();
    let mut history = History::new(seed, Broken::Nothing, &counts);
    for _ in 0..3 {
        for _ in 0..40 {
            history.step()?;
        }
        history.save()?;
    }
    let good = history.disk.clone();
    let state = state_of_tree(&history.tree);
    let blocks = history.home.blocks;
    let mut opened = 0;
    for _ in 0..FORGED {
        history.disk = good.clone();
        forge(&mut history.disk, blocks, &mut history.rng);
        let Ok(found) = Home::open(&history.disk, blocks) else { continue };
        opened += 1;
        for step in &found.steps {
            history.disk.apply(step)?;
        }
        history.home = found.home;
        use_it(&mut history, &state);
        let _ = Home::open(&history.disk, blocks);
    }
    Ok(opened)
}

#[test]
fn a_disk_made_to_do_harm_does_none() {
    let opened = AtomicUsize::new(0);
    let failures = each_seed(1..101, |seed| live(seed).map(|some| _ = opened.fetch_add(some, Ordering::Relaxed)));
    assert!(failures.is_empty(), "{failures:#?}");
    // Most are good enough to be opened, or this would test little.
    let opened = opened.into_inner();
    assert!(opened > 100 * FORGED / 2, "{opened} were opened");
}
