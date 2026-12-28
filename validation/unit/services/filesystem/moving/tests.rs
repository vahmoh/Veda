// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Old homes moved, with the power cut at every step.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::string::ToString;
use core::cell::RefCell;
use std::format;

use super::*;
use crate::home::tests::each_seed;
use crate::home::tests::simulation::{Rng, SimulatedDisk};
use crate::slots::tests::{damage, save as save_old};
use crate::slots::{Disk, SECTOR};
use crate::snapshot::tests::Record;

/// A sample of three blocks.
const SONG: &[u8] = &{
    let mut song = [0; 10_000];
    let mut at = 0;
    while at < song.len() {
        song[at] = (at % 251) as u8;
        at += 1;
    }
    song
};
/// Where the tests are, local time is two hours ahead.
const MOMENT: Moment = Moment { now: 9000, ahead: 7_200_000_000_000 };

/// A disk that notes what is done to it.
struct Noting {
    disk: RefCell<SimulatedDisk>,
    steps: RefCell<Vec<Step>>,
}

impl Noting {
    fn new(disk: SimulatedDisk) -> Noting {
        Noting { disk: RefCell::new(disk), steps: RefCell::default() }
    }

    fn apply(&self, step: Step) -> Result<(), FsError> {
        self.disk.borrow_mut().apply(&step).unwrap();
        self.steps.borrow_mut().push(step);
        Ok(())
    }
}

impl Disk for Noting {
    fn read(&self, lba: u64, count: usize) -> Result<Vec<u8>, FsError> {
        self.disk.borrow().read(lba, count)
    }

    fn write(&self, lba: u64, data: Vec<u8>) -> Result<(), FsError> {
        let first = lba / (BLOCK / SECTOR) as u64;
        assert!(lba.is_multiple_of((BLOCK / SECTOR) as u64) && data.len().is_multiple_of(BLOCK));
        let pages = data.as_chunks::<BLOCK>().0.iter().map(|page| Rc::new(*page));
        (first..).zip(pages).try_for_each(|(block, page)| self.apply(Step::Write(block, page)))
    }

    fn flush(&self) -> Result<(), FsError> {
        self.apply(Step::Flush)
    }
}

fn samples() -> Samples {
    Samples::new([("samples/Music/song.qoa", SONG), ("samples/new.txt", b"new"), ("bin/init", b"init")])
}

fn start(disk: &Noting, sectors: u64) -> (Result<Ready, Unusable>, Vec<(u64, Ignored)>) {
    let mut ignored = Vec::new();
    let ready = open(disk, sectors, None, ([7; 16], MOMENT), &samples(), &mut |slot, why| ignored.push((slot, why)));
    if let Ok(ready) = &ready {
        Home::put_steps(disk, &ready.steps).unwrap();
    }
    (ready, ignored)
}

/// Every path in `/home`, with its time, and what a file holds.
type Contents = BTreeMap<String, (i64, Option<Vec<u8>>)>;

fn contents(home: &mut Home, disk: &dyn Disk) -> Contents {
    let mut home = Setup::new(home, disk, 0);
    let mut contents = Contents::new();
    let mut to_list = Vec::from([(HOME.to_string(), home.find(&[HOME]).unwrap().unwrap().0)]);
    let time = |home: &mut Setup, object| home.run(|operation| operation.details(object)).unwrap().modified;
    let first = to_list[0].1;
    contents.insert(HOME.into(), (time(&mut home, first), None));
    while let Some((path, directory)) = to_list.pop() {
        for entry in home.run(|operation| operation.list(directory, "", 1000)).unwrap() {
            let below = format!("{path}/{}", entry.name);
            let time = time(&mut home, entry.object);
            if entry.kind == Kind::Directory {
                contents.insert(below.clone(), (time, None));
                to_list.push((below, entry.object));
            } else {
                let bytes = home.run(|operation| operation.read(entry.object, 0, 1 << 24)).unwrap();
                contents.insert(below, (time, Some(bytes)));
            }
        }
    }
    contents
}

/// What of an old home there has to be in the new one. Only the list of the
/// samples that it was given is new. The times are in UTC now, but for one
/// that is not known.
fn expected(records: &[Record]) -> Contents {
    let mut contents = Contents::new();
    let utc = |time: &i64| if *time == 0 { 0 } else { time - MOMENT.ahead };
    for record in records {
        match record {
            Record::Known(_) => {}
            Record::Directory(path, time) => {
                contents.insert(path.clone(), (utc(time), None));
            }
            Record::File(path, time, bytes) => {
                contents.insert(path.clone(), (utc(time), Some(bytes.clone())));
            }
            Record::Sample(path, time, _) => {
                contents.insert(path.clone(), (utc(time), Some(SONG.to_vec())));
            }
        }
    }
    contents
}

fn assert_moved(home: &mut Home, disk: &dyn Disk, records: &[Record], about: &str) {
    let mut found = contents(home, disk);
    let list = found.remove("home/.private/vfs/samples").expect(about);
    assert_eq!(list.1.unwrap(), b"samples/Music/song.qoa\n", "{about}");
    found.remove("home/.private/vfs").expect(about);
    // (Its time changed as the list came.)
    let mut expected = expected(records);
    for contents in [&mut found, &mut expected] {
        contents.remove("home/.private");
    }
    let mut differing: Vec<&String> = found.keys().chain(expected.keys()).collect();
    differing.retain(|path| found.get(*path) != expected.get(*path));
    assert_eq!(differing, [] as [&String; 0], "{about}");
}

/// An old home at random, of so many bytes at the most.
fn any_home(rng: &mut Rng, most: usize) -> Vec<Record> {
    let time = |rng: &mut Rng| rng.below(1 << 60) as i64;
    let mut records = Vec::from([Record::Known("samples/Music/song.qoa".into())]);
    let mut directories = Vec::new();
    for path in ["home", "home/user", "home/user/Music"] {
        records.push(Record::Directory(path.into(), time(rng)));
        directories.push(path.to_string());
    }
    records.push(Record::Sample("home/user/Music/song.qoa".into(), time(rng), "samples/Music/song.qoa".into()));
    let mut left = most;
    for i in 0..rng.below(60) {
        let path = format!("{}/{i}", directories[rng.below(directories.len() as u64) as usize]);
        if rng.chance(25) {
            records.push(Record::Directory(path.clone(), time(rng)));
            directories.push(path);
        } else if rng.chance(10) {
            records.push(Record::Sample(path, time(rng), "samples/Music/song.qoa".into()));
        } else {
            let limit = if rng.chance(15) { 300_000 } else { 6_000 };
            let size = rng.below(limit) as usize;
            if size < left {
                left -= size;
                records.push(Record::File(path, time(rng), rng.bytes(size)));
            }
        }
    }
    records
}

/// Whether the disk is as version 0.2 and this one have to find it.
fn assert_new(disk: &SimulatedDisk, sectors: u64) {
    assert_eq!(Home::is_guarded(disk), Some(true));
    assert_eq!(slots::find(disk, sectors), (Vec::new(), Vec::from([(0, Ignored::Damaged)])));
}

/// Wherever the power goes, the next start has all of the home: the old one,
/// which it moves, or the new one.
#[test]
fn old_homes_are_moved_whole_wherever_the_power_goes() {
    let failures = each_seed(0..24, |seed| {
        let mut rng = Rng::new(seed);
        let sectors = 6_000 + rng.below(3_000);
        let slot = rng.below(2);
        let mut disk = SimulatedDisk::default();
        let records = any_home(&mut rng, 1_000_000);
        // What was there before, which must not come back.
        if rng.chance(70) {
            save_old(&mut disk, sectors, 1 - slot, 7, &any_home(&mut rng, 1_000_000));
        }
        save_old(&mut disk, sectors, slot, 8, &records);
        let before = disk.clone();
        let noting = Noting::new(disk);
        let (ready, ignored) = start(&noting, sectors);
        let mut ready = ready.map_err(|why| format!("seed {seed}: {why:?}")).unwrap();
        assert_eq!(ignored, []);
        assert!(matches!(ready.found, Found::Moved(count) if count == records.len() as u64 - 1));
        assert_moved(&mut ready.home, &noting, &records, &format!("seed {seed}"));
        assert_new(&noting.disk.borrow(), sectors);
        // The next start finds it as it is.
        let (again, _) = start(&noting, sectors);
        let mut again = again.map_err(|why| format!("seed {seed}: {why:?}")).unwrap();
        assert_eq!(again.found, Found::Whole);
        assert_moved(&mut again.home, &noting, &records, &format!("seed {seed}, again"));

        // It never waits in memory whole.
        let steps = noting.steps.into_inner();
        let most = steps.split(|step| matches!(step, Step::Flush)).map(<[Step]>::len).max().unwrap();
        assert!(most < 3 * UNSAVED, "seed {seed}: {most} blocks at once");
        // The power goes after each step that says something, or during it.
        let mut disk = before;
        for (i, step) in steps.iter().enumerate() {
            disk.apply(step).unwrap();
            let is_telling = matches!(step, Step::Flush) || i + 12 > steps.len();
            if is_telling || rng.chance(4) {
                let percent = [0, 50, 100][rng.below(3) as usize];
                let cut = Noting::new(disk.cut(&mut rng, percent));
                let about = format!("seed {seed}, step {i} of {}", steps.len());
                let (ready, _) = start(&cut, sectors);
                let mut ready = ready.map_err(|why| format!("{about}: {why:?}")).unwrap();
                assert_moved(&mut ready.home, &cut, &records, &about);
                assert_new(&cut.disk.borrow(), sectors);
            }
        }
        Ok(())
    });
    assert_eq!(failures, [] as [String; 0]);
}

/// If the newest is damaged, the one before is moved. If neither can be read,
/// the disk stays as it is.
#[test]
fn what_cannot_be_read_is_left_alone() {
    const SECTORS: u64 = 8_000;
    let mut rng = Rng::new(3);
    let (older, newer) = (any_home(&mut rng, 100_000), any_home(&mut rng, 100_000));
    let mut disk = SimulatedDisk::default();
    save_old(&mut disk, SECTORS, 1, 1, &older);
    save_old(&mut disk, SECTORS, 0, 2, &newer);
    damage(&mut disk, 9);
    let noting = Noting::new(disk.clone());
    let (ready, ignored) = start(&noting, SECTORS);
    assert_moved(&mut ready.unwrap_or_else(|why| panic!("{why:?}")).home, &noting, &older, "the older");
    assert!(matches!(ignored[..], [(0, Ignored::Damaged | Ignored::Unrestored(_))]));

    let unreadable = Err(Unusable::Unopened(Unopened::Unreadable));
    let assert_left = |disk: SimulatedDisk| {
        let noting = Noting::new(disk);
        let (ready, ignored) = start(&noting, SECTORS);
        assert!(ready.map(|_| ()) == unreadable && noting.steps.borrow().is_empty());
        ignored
    };
    // The newest is whole, but the disk does not give it, or its header; the
    // older is damaged.
    let mut both = disk.clone();
    damage(&mut both, SECTORS / 2 + 1);
    assert_eq!(assert_left(both.clone()).len(), 2);
    let mut failing = disk.clone();
    failing.failing.insert(SECTORS / 16);
    assert!(assert_left(failing).contains(&(1, Ignored::Unread)));
    // Not even a header is there to read, or the guard's place.
    let mut nothing = disk;
    nothing.failing.extend([1, SECTORS / 16]);
    assert_eq!(assert_left(nothing), []);
}

/// If an old home is lost before all of it was moved, what there is of the new
/// one is not taken for a home. One that the disk does not give now may come
/// back, so nothing is written then.
#[test]
fn a_part_of_a_home_is_no_home() {
    const SECTORS: u64 = 8_000;
    let records = any_home(&mut Rng::new(5), 500_000);
    let unreadable = Err(Unusable::Unopened(Unopened::Unreadable));
    for (slot, header) in [(0, 1), (1, SECTORS / 16)] {
        let mut disk = SimulatedDisk::default();
        save_old(&mut disk, SECTORS, slot, 1, &records);
        // Of the first of two there never was one.
        let mut damaged = disk.clone();
        damage(&mut damaged, header * 8 + 1);
        let damaged = Noting::new(damaged);
        assert!(start(&damaged, SECTORS).0.map(|_| ()) == unreadable && damaged.steps.borrow().is_empty());

        let noting = Noting::new(disk.clone());
        assert!(start(&noting, SECTORS).0.is_ok());
        let (mut parts, mut wholes) = (0, 0);
        for step in noting.steps.into_inner() {
            disk.apply(&step).unwrap();
            if !matches!(step, Step::Flush) || Home::is_guarded(&disk) == Some(true) {
                continue;
            }
            let mut lost = disk.clone();
            damage(&mut lost, header * 8 + 1);
            let lost = Noting::new(lost);
            match start(&lost, SECTORS).0 {
                Ok(mut ready) => {
                    assert_moved(&mut ready.home, &lost, &records, "whole");
                    wholes += 1;
                }
                Err(why) => {
                    assert!(Err(why) == unreadable && lost.steps.borrow().is_empty(), "{why:?}");
                    parts += 1;
                }
            }
            let mut unread = disk.clone();
            unread.failing.insert(header);
            let unread = Noting::new(unread);
            assert!(start(&unread, SECTORS).0.map(|_| ()) == unreadable && unread.steps.borrow().is_empty());
        }
        assert!(parts > 3 && wholes > 0, "{parts} parts and {wholes} wholes");
    }
}

/// The files that still have a sample's contents, of which an old home kept
/// none, take no more room than one of them.
#[test]
fn copies_of_a_sample_share_its_blocks() {
    const SECTORS: u64 = 4_000;
    let song = "samples/Music/song.qoa";
    let mut records = Vec::from([
        Record::Known(song.into()),
        Record::Directory("home".into(), 1),
        Record::Directory("home/user".into(), 2),
    ]);
    records.extend((0..300).map(|i| Record::Sample(format!("home/user/{i}"), i, song.into())));
    let mut disk = SimulatedDisk::default();
    save_old(&mut disk, SECTORS, 0, 1, &records);
    let noting = Noting::new(disk);
    let mut ready = start(&noting, SECTORS).0.unwrap_or_else(|why| panic!("{why:?}"));
    assert_eq!(ready.found, Found::Moved(302));
    assert_moved(&mut ready.home, &noting, &records, "moved");
}

/// An old home that a new one takes too much room beside stays as it is, and
/// can be read, if there is memory for it.
#[test]
fn a_home_too_large_to_move_can_be_read() {
    const SECTORS: u64 = 4_000;
    let mut records = Vec::from([
        Record::Known("samples/Music/song.qoa".into()),
        Record::Directory("home".into(), 1),
        Record::Directory("home/user".into(), 2),
    ]);
    records.extend((0..225).map(|i| Record::File(format!("home/user/{i}"), i, Vec::from([i as u8; 4_100]))));
    let mut disk = SimulatedDisk::default();
    save_old(&mut disk, SECTORS, 1, 1, &records);
    let noting = Noting::new(disk);
    let (ready, _) = start(&noting, SECTORS);
    let Err(Unusable::Full(old)) = ready.map(|_| ()) else { panic!("it was moved") };
    assert!(noting.steps.borrow().is_empty());
    let empty = || Home::format(2_000, [1; 16], 0).unwrap().0;
    let no_room = Err(Ignored::Unrestored(ReadError::Stopped(FsError::NoSpace)));
    assert_eq!(load(&noting, &old, &mut empty(), MOMENT, &samples(), || 0), no_room);
    let mut home = empty();
    load(&noting, &old, &mut home, MOMENT, &samples(), || 1).unwrap();
    assert_moved(&mut home, &NoDisk, &records, "in memory");
    assert!(home.is_read_only());
}

/// A new disk gets a home; one with something else on it does not.
#[test]
fn a_new_disk_gets_a_home() {
    let noting = Noting::new(SimulatedDisk::default());
    let ready = start(&noting, 8_000).0.unwrap_or_else(|why| panic!("{why:?}"));
    assert_eq!((ready.found, ready.home.blocks()), (Found::New, 1_000));
    assert_eq!(start(&noting, 800).0.map(|_| ()), Err(Unusable::Small));
    let mut disk = SimulatedDisk::default();
    disk.lose(1, *Box::new([5; BLOCK]));
    let noting = Noting::new(disk);
    assert_eq!(start(&noting, 8_000).0.map(|_| ()), Err(Unusable::Unopened(Unopened::Unreadable)));
    assert!(noting.steps.borrow().is_empty());
}
