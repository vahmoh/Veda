// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The password of an encrypted home is changed, and the power goes at every
//! write of that. What counts is what the loader then finds: which of the
//! two passwords gives it the key, and whether the home is whole.

use alloc::collections::BTreeSet;

use encryption::{Locks, RANDOM, Refused};

use super::*;

const BLOCKS: u64 = 300;
/// The password before, and the new one.
const PASSWORDS: [&str; 2] = ["correct horse battery", "staple 42!"];
/// Which of the two open the home.
type Opens = [bool; 2];

/// A home whose password is changed.
struct Person {
    key: Key,
    /// Its lock before, and the new one.
    locks: [Lock; 2],
    /// What came of the passwords for the locks that the loader found: each
    /// try takes its time.
    tried: Vec<(Locks, Opens)>,
}

impl Person {
    fn new() -> Person {
        let key = Key::new(&core::array::from_fn::<u8, KEY, _>(|i| i as u8));
        let before = Lock::new(&key, PASSWORDS[0], &[1; RANDOM]).unwrap();
        let new = crate::password::change(&before, PASSWORDS[0], PASSWORDS[1], &[2; RANDOM]).unwrap();
        Person { key, locks: [before, new], tried: Vec::new() }
    }

    /// Which of the passwords the loader takes for the home on a disk.
    fn opens(&mut self, disk: &SimulatedDisk) -> Opens {
        let [first, last] = [0, BLOCKS - 1].map(|block| disk.page(block));
        let locks = Locks::read(Some(&first), Some(&last)).expect("no lock is left");
        if let Some((_, opens)) = self.tried.iter().find(|(tried, _)| *tried == locks) {
            return *opens;
        }
        let opens = PASSWORDS.map(|password| match locks.open(password) {
            Ok(key) => key.bytes() == self.key.bytes(),
            Err(refused) => {
                assert_eq!(refused, Refused::WrongPassword);
                false
            }
        });
        self.tried.push((locks, opens));
        opens
    }

    /// Opens the home on a disk, as is done once the loader has the key: it
    /// is whole, with the file that was saved, and any other all or not at
    /// all. Gives what is to be done to the disk, and as it goes there.
    fn start(&self, disk: &SimulatedDisk) -> Vec<Step> {
        let mut opened = Home::open_with(disk, BLOCKS, Some(&self.key)).unwrap();
        let covered = Covered { disk, cover: opened.cover.as_ref() };
        check(&mut opened.home, &covered).unwrap();
        let state = state_of_home(&mut opened.home, &covered, false).unwrap();
        assert!(state.contains_key("/kept"));
        for (path, (_, contents)) in state.iter().filter(|(path, _)| !path.is_empty()) {
            assert!(contents.as_ref().is_some_and(|contents| **contents == SMALL.bytes()), "{path} is not whole");
        }
        for step in &mut opened.steps {
            if let (Step::Write(block, page), Some(cover)) = (step, &opened.cover) {
                cover.hide(*block, Rc::make_mut(page));
            }
        }
        opened.steps
    }

    /// The power goes now, whatever a disk has made of its writes by then,
    /// and once more at any moment of the start after it. One of the
    /// passwords opens the home every time, and after that start only one.
    /// If the change `is_done` that is the new one, each time. Gives which
    /// of them did.
    fn cut(&mut self, disk: &SimulatedDisk, is_done: bool) -> BTreeSet<Opens> {
        let mut all = BTreeSet::new();
        let mut look = |person: &mut Person, disk: &SimulatedDisk| {
            let opens = person.opens(disk);
            assert!(opens[1] || opens[0] && !is_done, "{opens:?} open the home");
            assert!(!(is_done && opens[0]), "the password before opens the home");
            all.insert(opens);
            opens
        };
        for mut disk in disk.cuts() {
            let before = look(self, &disk);
            for step in self.start(&disk) {
                disk.apply(&step).unwrap();
                for disk in disk.cuts() {
                    look(self, &disk);
                    self.start(&disk);
                }
            }
            let after = look(self, &disk);
            assert!(after[0] != after[1], "both passwords open the home after a start");
            assert!(before[0] == before[1] || before == after, "a start brings a password back");
        }
        all
    }

    /// Does what the home wants done, a block at a time, and has the power
    /// go before and after each. The change is done with the save that is
    /// given, if there is one. Gives which passwords opened the home.
    fn save(&mut self, home: &mut Quiet, change: Option<(u64, u64)>) -> BTreeSet<Opens> {
        let is_done = |home: &Quiet| change.is_none_or(|save| home.volume.outcome(save) == Some(Ok(())));
        let mut all = self.cut(&home.disk, is_done(home));
        while let (_, Some((id, task))) = (home.volume.work(home.now), home.volume.next_task(home.now)) {
            match task {
                Task::Write(first, pages) => {
                    for (block, page) in (first..).zip(pages) {
                        let mut page = *page;
                        home.volume.hide(block, &mut page);
                        home.disk.write(block, &Rc::new(page)).unwrap();
                        all.append(&mut self.cut(&home.disk, is_done(home)));
                    }
                }
                Task::Flush => home.disk.apply(&Step::Flush).unwrap(),
                Task::Read(..) | Task::Discard(..) => panic!("nothing but a save was asked for"),
            }
            assert!(home.volume.done(id, Ok(&[]), home.now));
            all.append(&mut self.cut(&home.disk, is_done(home)));
        }
        assert!(is_done(home), "the change is never done");
        all
    }
}

/// A home with a file in it, which `lock` opens, all of it saved.
fn home_with(key: &Key, lock: Lock) -> Quiet {
    let mut home = Quiet::with_key(BLOCKS, 1000, Some(key));
    home.write("kept", SMALL).unwrap();
    let save = home.volume.set_lock(lock);
    home.go_on();
    assert_eq!((home.volume.outcome(save), locks_on(&home.disk)), (Some(Ok(())), [Some(lock); 2]));
    home
}

/// The locks in the first and in the last superblock.
fn locks_on(disk: &SimulatedDisk) -> [Option<Lock>; 2] {
    [0, BLOCKS - 1].map(|block| encryption::lock_in(&disk.page(block)))
}

/// Whether the first or the last superblock is written next, whether
/// anything else waits to be saved, and whether something changes while the
/// new lock goes to the disk.
#[test]
fn one_of_the_passwords_opens_the_home_whenever_the_power_goes() {
    let mut person = Person::new();
    let (before, both, new) = ([true, false], [true, true], [false, true]);
    for (is_odd, has_more) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut home = home_with(&person.key, person.locks[0]);
        if is_odd {
            home.write("kept", SMALL).unwrap();
            home.sync().unwrap();
        }
        if has_more {
            home.write("more", SMALL).unwrap();
        }
        let change = home.volume.set_lock(person.locks[1]);
        assert_eq!(home.volume.outcome(change), None);
        if has_more {
            home.write("still more", SMALL).unwrap();
        }
        // The password before opens it at first, then both do, and then the
        // new one alone.
        assert_eq!(person.save(&mut home, Some(change)), [before, both, new].into());
        // And so it stays.
        home.write("later", SMALL).unwrap();
        home.volume.ask_save();
        assert_eq!(person.save(&mut home, None), [new].into());
    }
}

/// Whoever changes the password hears that the disk did not take it. As
/// soon as the disk does, the change is done nevertheless.
#[test]
fn a_change_that_the_disk_does_not_take_is_tried_again() {
    let [before, new] = [1, 2].map(|byte| Lock::from_bytes(&[byte; LOCK]));
    let mut home = home_with(&Key::new(&[7; KEY]), before);
    let change = home.volume.set_lock(new);
    home.fails = true;
    home.go_on();
    assert_eq!((home.volume.outcome(change), locks_on(&home.disk)), (Some(Err(FsError::Io)), [Some(before); 2]));
    home.fails = false;
    home.now += RETRY_NS;
    home.go_on();
    assert_eq!((home.volume.outcome(change), locks_on(&home.disk)), (Some(Ok(())), [Some(new); 2]));
    // Nothing more is to be done.
    assert_eq!(home.volume.deadline(), u64::MAX);
}

/// A save that failed before is tried again at once, and not after a while,
/// as someone waits for the new lock.
#[test]
fn a_change_does_not_wait_for_a_save_that_failed() {
    let [before, new] = [1, 2].map(|byte| Lock::from_bytes(&[byte; LOCK]));
    let mut home = home_with(&Key::new(&[7; KEY]), before);
    home.write("more", SMALL).unwrap();
    home.fails = true;
    assert_eq!(home.sync(), Err(FsError::Io));
    home.fails = false;
    home.go_on();
    assert!(home.volume.deadline() > home.now);
    let change = home.volume.set_lock(new);
    home.go_on();
    assert_eq!((home.volume.outcome(change), locks_on(&home.disk)), (Some(Ok(())), [Some(new); 2]));
}
