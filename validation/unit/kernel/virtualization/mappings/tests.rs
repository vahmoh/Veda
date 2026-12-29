// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `kernel::virtualization::mappings`.

use std::collections::{BTreeMap, BTreeSet};
use std::vec;

use super::*;

const PAGE: u64 = 4096;

/// A random number generator for the tests (xorshift64).
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }
}

/// Where `count` pages are, from page `first` on.
fn pages(first: u64, count: u64) -> Range<u64> {
    first * PAGE..(first + count) * PAGE
}

/// Units that do as they are told, which was to forget what was unmapped if
/// `expected`.
fn forget(expected: bool) -> impl FnOnce(bool) -> bool {
    move |unmapped| {
        assert_eq!(unmapped, expected);
        true
    }
}

/// Units one of which fails, told to forget what was unmapped.
fn fail(unmapped: bool) -> bool {
    assert!(unmapped);
    false
}

#[test]
fn whole_mappings_are_unmapped() {
    let mut mappings = Mappings::new();
    for (range, name) in [(pages(0, 4), "ram"), (pages(4, 1), "rom"), (pages(8, 2), "buffer")] {
        assert_eq!(mappings.make_room(&range, |_| unreachable!()), Ok(vec![]));
        mappings.map(range, name);
    }
    assert_eq!(mappings.commit(forget(false)), [""; 0]);
    // Whatever overlaps a mapping has no room.
    for range in [pages(0, 4), pages(3, 1), pages(4, 9), pages(6, 3), pages(9, 1), pages(9, 9)] {
        assert_eq!(mappings.make_room(&range, |_| unreachable!()), Err(Error::AlreadyExists), "{range:?}");
    }
    // Nor is a part of one unmapped, or what is beside it.
    assert_eq!(mappings.unmap(pages(5, 3)), Err(Error::NotFound));
    assert_eq!(mappings.unmap(pages(1, 3)), Err(Error::NotFound));
    assert_eq!(mappings.unmap(pages(4, 5)), Err(Error::InvalidArgs));
    assert!(mappings.iter().eq([(pages(0, 4), &"ram"), (pages(4, 1), &"rom"), (pages(8, 2), &"buffer")]));
    // Several at once are.
    assert_eq!(mappings.unmap(pages(0, 8)), Ok(vec![pages(0, 4), pages(4, 1)]));
    assert_eq!(mappings.commit(forget(true)), ["ram", "rom"]);
    assert!(mappings.iter().eq([(pages(8, 2), &"buffer")]));
}

#[test]
fn what_is_unmapped_is_held_until_every_unit_forgets_it() {
    let mut mappings = Mappings::new();
    mappings.map(pages(0, 4), "first");
    mappings.map(pages(8, 1), "second");
    assert_eq!(mappings.unmap(pages(0, 4)), Ok(vec![pages(0, 4)]));
    assert_eq!(mappings.commit(fail), [""; 0]);
    // It is no mapping any more, but nothing else goes in its place.
    assert_eq!(mappings.unmap(pages(0, 4)), Err(Error::NotFound));
    assert_eq!(mappings.make_room(&pages(3, 2), fail), Err(Error::Busy));
    // What is unmapped after it is held with it.
    assert_eq!(mappings.unmap(pages(8, 1)), Ok(vec![pages(8, 1)]));
    assert_eq!(mappings.commit(fail), [""; 0]);
    // The units are told again though something was only mapped, and then all
    // of it goes.
    assert_eq!(mappings.make_room(&pages(4, 4), |_| unreachable!()), Ok(vec![]));
    mappings.map(pages(4, 4), "third");
    assert_eq!(mappings.commit(forget(true)), ["first", "second"]);
    // That was all: its place is free, and the units need not be told.
    assert_eq!(mappings.make_room(&pages(0, 4), |_| unreachable!()), Ok(vec![]));
    assert_eq!(mappings.commit(forget(false)), [""; 0]);
}

#[test]
fn room_is_made_once_the_units_forget_what_was_there() {
    let mut mappings = Mappings::new();
    mappings.map(pages(0, 4), "first");
    mappings.map(pages(8, 1), "second");
    assert_eq!(mappings.unmap(pages(0, 9)), Ok(vec![pages(0, 4), pages(8, 1)]));
    assert_eq!(mappings.commit(fail), [""; 0]);
    assert_eq!(mappings.make_room(&pages(2, 1), forget(true)), Ok(vec!["first", "second"]));
    mappings.map(pages(2, 1), "third");
    assert_eq!(mappings.commit(forget(false)), [""; 0]);
}

#[test]
fn what_could_not_be_mapped_whole_is_held_too() {
    let mut mappings = Mappings::new();
    mappings.hold(pages(0, 4), "first");
    assert_eq!(mappings.iter().count(), 0);
    assert_eq!(mappings.commit(fail), [""; 0]);
    assert_eq!(mappings.make_room(&pages(0, 1), fail), Err(Error::Busy));
    assert_eq!(mappings.commit(forget(true)), ["first"]);
}

/// Whatever is mapped and unmapped, and whichever commands a unit fails to
/// do, it never leads a device to what went, nor to anything but what is
/// mapped at an address.
#[test]
fn no_unit_remembers_what_went() {
    for seed in 1..=64 {
        let mut rng = Rng(seed);
        let mut mappings = Mappings::new();
        // What the tables lead to, page by page, and what the unit remembers.
        let mut tables = BTreeMap::new();
        let mut unit = BTreeMap::new();
        // The mappings that have not gone, by number.
        let mut kept = BTreeSet::new();
        for number in 0..2000u64 {
            let range = pages(rng.below(24), 1 + rng.below(4));
            let fails = rng.below(3) == 0;
            let unit_forgets = |unit: &mut BTreeMap<u64, u64>, unmapped: bool| {
                if fails {
                    return false;
                }
                if unmapped {
                    unit.clear();
                }
                true
            };
            if rng.below(2) == 0 {
                if let Ok(gone) = mappings.make_room(&range, |unmapped| unit_forgets(&mut unit, unmapped)) {
                    kept.retain(|number| !gone.contains(number));
                    kept.insert(number);
                    tables.extend(range.clone().step_by(PAGE as usize).map(|page| (page, number)));
                    mappings.map(range, number);
                }
            } else if let Ok(unmapped) = mappings.unmap(range) {
                for page in unmapped.into_iter().flat_map(|range| range.step_by(PAGE as usize)) {
                    tables.remove(&page);
                }
            }
            // The devices go on meanwhile.
            for _ in 0..4 {
                let page = rng.below(28) * PAGE;
                if let Some(&number) = tables.get(&page) {
                    unit.entry(page).or_insert(number);
                }
            }
            let gone = mappings.commit(|unmapped| unit_forgets(&mut unit, unmapped));
            kept.retain(|number| !gone.contains(number));
            for (page, remembered) in &unit {
                assert!(kept.contains(remembered), "seed {seed}: page {page:#x} of what went is reached");
                assert!(tables.get(page).is_none_or(|now| now == remembered), "seed {seed}: {page:#x} is another's");
            }
        }
        // Nothing is held for good.
        let gone = mappings.commit(|_| true);
        kept.retain(|number| !gone.contains(number));
        assert!(kept.iter().copied().eq(mappings.iter().map(|(_, &number)| number).collect::<BTreeSet<_>>()));
    }
}
