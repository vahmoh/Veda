// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Single cases, which tests at random seldom come to.

use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use std::format;

use proto::fs::{FsError, MAX_PATH};

use super::check::check;
use super::simulation::{SimulatedDisk, new_home, save, start};
use crate::home::contents::Run;
use crate::home::items::{HOME, NAME, RUN, SHARED, key};
use crate::home::space::GROUP;
use crate::home::superblock::Superblock;
use crate::home::{
    BLOCK, Details, Home, Kind, Operation, Pointer, ROOT, SECTORS, Step, Stop, Unopened, Waiting, checksum, node,
    read_block, set,
};
use crate::paths::MAX_NAME;
use crate::slots::{self, Ignored};

/// A request made of a home, to its end.
fn ask<T>(
    home: &mut Home,
    disk: &SimulatedDisk,
    work: impl Fn(&mut Operation) -> Result<T, Stop>,
) -> Result<T, FsError> {
    std::thread_local!(static NOW: core::cell::Cell<i64> = const { core::cell::Cell::new(1) });
    NOW.set(NOW.get() + 1);
    home.run(disk, NOW.get(), work)
}

/// The same, and if there is no room, again once what was let go is free.
fn ask_with_room<T>(
    home: &mut Home,
    disk: &mut SimulatedDisk,
    work: impl Fn(&mut Operation) -> Result<T, Stop>,
) -> Result<T, FsError> {
    match ask(home, disk, &work) {
        Err(FsError::NoSpace) => {
            save(home, disk);
            save(home, disk);
            ask(home, disk, work)
        }
        done => done,
    }
}

/// Makes a file with these contents.
fn make(home: &mut Home, disk: &SimulatedDisk, name: &str, bytes: &[u8]) -> u64 {
    ask(home, disk, |op| {
        let object = op.create(ROOT, name, Kind::File)?;
        op.write(object, 0, bytes)?;
        Ok(object)
    })
    .unwrap()
}

/// Makes a copy of a file, which shares its blocks.
fn copy(home: &mut Home, disk: &SimulatedDisk, original: u64, name: &str) -> u64 {
    ask(home, disk, |op| {
        let copy = op.create_unnamed()?;
        assert_eq!(op.share(original, copy, 0, 100)?, None);
        op.name(copy, ROOT, name)?;
        Ok(copy)
    })
    .unwrap()
}

/// Bytes that differ from block to block.
fn bytes(count: usize) -> Vec<u8> {
    super::Rng::new(count as u64).bytes(count)
}

fn read(home: &mut Home, disk: &SimulatedDisk, object: u64, at: u64, count: usize) -> Result<Vec<u8>, FsError> {
    ask(home, disk, |op| op.read(object, at, count))
}

/// Blocks that are free, or will be.
fn left(home: &Home) -> u64 {
    home.space.free() + home.space.held()
}

/// Clears all that no name leads to.
fn clear(home: &mut Home, disk: &SimulatedDisk) {
    while let Some(object) = ask(home, disk, |op| op.to_clear(0)).unwrap() {
        ask(home, disk, |op| op.clear(object, 10)).unwrap();
    }
}

#[test]
fn copies_share_their_blocks_until_one_changes() {
    let (mut home, mut disk) = new_home(4000);
    let before = left(&home);
    let contents = bytes(1100 * BLOCK);
    let original = make(&mut home, &disk, "original", &contents);
    let alone = left(&home);
    let copy = copy(&mut home, &disk, original, "copy");
    assert!(alone - left(&home) < 10, "a copy took {} blocks", alone - left(&home));
    assert_eq!(read(&mut home, &disk, copy, 0, 1 << 30).unwrap(), contents);
    save(&mut home, &mut disk);
    // A change takes a block for what changed, and leaves the original.
    let shared = left(&home);
    ask(&mut home, &disk, |op| op.write(copy, 50 * BLOCK as u64 + 7, b"changed")).unwrap();
    assert!((1..5).contains(&(shared - left(&home))));
    assert_eq!(read(&mut home, &disk, original, 0, contents.len()).unwrap(), contents);
    assert_eq!(read(&mut home, &disk, copy, 50 * BLOCK as u64, 20).unwrap()[7..14], *b"changed");
    check(&mut home, &disk).unwrap();
    // The blocks go with the last file that uses them.
    ask(&mut home, &disk, |op| op.unlink(ROOT, "original", false)).unwrap();
    clear(&mut home, &disk);
    assert_eq!(read(&mut home, &disk, copy, 0, 1000).unwrap(), contents[..1000]);
    ask(&mut home, &disk, |op| op.unlink(ROOT, "copy", false)).unwrap();
    clear(&mut home, &disk);
    assert_eq!(left(&home), before);
}

/// A file with two names, which nothing gives it yet, goes with the last.
#[test]
fn a_file_stays_until_its_last_name_goes() {
    let (mut home, disk) = new_home(1000);
    let before = left(&home);
    let file = make(&mut home, &disk, "one", &bytes(5000));
    ask(&mut home, &disk, |op| {
        let details = Details { links: 2, ..op.details(file)? };
        op.set_details(file, &details);
        let one = op.get(&key(ROOT, NAME, b"one"))?.unwrap();
        op.put(key(ROOT, NAME, b"two"), one);
        Ok(())
    })
    .unwrap();
    ask(&mut home, &disk, |op| op.unlink(ROOT, "one", false)).unwrap();
    assert_eq!(ask(&mut home, &disk, |op| op.details(file)).unwrap().links, 1);
    assert_eq!(read(&mut home, &disk, file, 0, 5000).unwrap(), bytes(5000));
    ask(&mut home, &disk, |op| op.unlink(ROOT, "two", false)).unwrap();
    assert_eq!(ask(&mut home, &disk, |op| op.details(file)), Err(FsError::NotFound));
    assert_eq!(left(&home), before);
}

#[test]
fn a_copy_in_pieces_is_begun_again_if_its_source_changes() {
    let (mut home, disk) = new_home(4000);
    let source = make(&mut home, &disk, "source", &bytes(100 * BLOCK));
    let copy = ask(&mut home, &disk, |op| op.create_unnamed()).unwrap();
    let next = ask(&mut home, &disk, |op| op.share(source, copy, 0, 1)).unwrap().unwrap();
    ask(&mut home, &disk, |op| op.write(source, 0, b"new")).unwrap();
    assert_eq!(ask(&mut home, &disk, |op| op.share(source, copy, next, 1)), Err(FsError::Busy));
    // What was begun is not gone on with from the start either.
    assert_eq!(ask(&mut home, &disk, |op| op.share(source, copy, 0, 1)), Err(FsError::Invalid));
    clear(&mut home, &disk);
    check(&mut home, &disk).unwrap();
}

/// Only a file with no name takes what another has, and only another's.
#[test]
fn files_with_names_are_not_built_in_pieces() {
    let (mut home, disk) = new_home(1000);
    let (a, b) = (make(&mut home, &disk, "a", b"a"), make(&mut home, &disk, "b", b"b"));
    let unnamed = ask(&mut home, &disk, |op| op.create_unnamed()).unwrap();
    let invalid = Err(FsError::Invalid);
    assert_eq!(ask(&mut home, &disk, |op| op.share(a, b, 0, 1).map(|_| ())), invalid);
    assert_eq!(ask(&mut home, &disk, |op| op.share(unnamed, unnamed, 0, 1).map(|_| ())), invalid);
    assert_eq!(ask(&mut home, &disk, |op| op.name(a, ROOT, "c")), invalid);
    assert_eq!(ask(&mut home, &disk, |op| op.replace_with(a, b)), invalid);
    assert_eq!(ask(&mut home, &disk, |op| op.replace_with(unnamed, unnamed)), invalid);
    assert_eq!(ask(&mut home, &disk, |op| op.name(unnamed, ROOT, "a")), Err(FsError::Exists));
    // Once another has its contents, it is no more.
    assert_eq!(ask(&mut home, &disk, |op| op.replace_with(a, unnamed)), Ok(()));
    assert_eq!(ask(&mut home, &disk, |op| op.to_clear(0)), Ok(None));
    assert_eq!(ask(&mut home, &disk, |op| op.name(unnamed, ROOT, "c")), Err(FsError::NotFound));
}

/// As many files as can be counted may use a block, and no more.
#[test]
fn a_block_has_no_more_users_than_can_be_counted() {
    let (mut home, mut disk) = new_home(1000);
    let file = make(&mut home, &disk, "file", &bytes(BLOCK));
    save(&mut home, &mut disk);
    let record = key(HOME, SHARED, &place_of(&disk, &bytes(BLOCK), 0).to_be_bytes());
    // Of a block with fewer than two there is no record.
    let few = [(0, Err(FsError::Io)), (1, Err(FsError::Io))];
    for (users, copied) in few.into_iter().chain([(u32::MAX, Err(FsError::NoSpace)), (u32::MAX - 1, Ok(None))]) {
        let made = ask(&mut home, &disk, |op| {
            op.put(record.clone(), [1, users].map(u32::to_le_bytes).concat());
            let copy = op.create_unnamed()?;
            op.share(file, copy, 0, 10)
        });
        assert_eq!(made, copied);
    }
}

#[test]
fn what_was_never_written_reads_as_zeros_and_takes_no_room() {
    let (mut home, disk) = new_home(1000);
    let far = 1 << 40;
    let file = make(&mut home, &disk, "file", &bytes(5000));
    ask(&mut home, &disk, |op| op.write(file, far + 100, b"end")).unwrap();
    let details = ask(&mut home, &disk, |op| op.details(file)).unwrap();
    assert_eq!((details.size, details.blocks), (far + 103, 3));
    // Past what was the end, inside the hole, and up to the end.
    assert_eq!(read(&mut home, &disk, file, 4990, 20).unwrap(), [&bytes(5000)[4990..], &[0; 10]].concat());
    assert_eq!(read(&mut home, &disk, file, far / 2, 5000).unwrap(), vec![0; 5000]);
    assert_eq!(read(&mut home, &disk, file, far + 98, 50).unwrap(), b"\0\0end");
    assert_eq!(read(&mut home, &disk, file, u64::MAX, 50).unwrap(), b"");
    // Cut short in a block and made longer, it has zeros there.
    for size in [4992, 9000] {
        assert_eq!(ask(&mut home, &disk, |op| op.resize(file, size, 100)), Ok(true));
    }
    assert_eq!(read(&mut home, &disk, file, 4990, 20).unwrap(), [&bytes(5000)[4990..4992], &[0; 18]].concat());
    // No file is longer than numbers go.
    assert_eq!(ask(&mut home, &disk, |op| op.write(file, u64::MAX, b"end")), Err(FsError::NoSpace));
    assert_eq!(ask(&mut home, &disk, |op| op.write(file, 1 << 62, b"end")), Err(FsError::NoSpace));
    assert_eq!(ask(&mut home, &disk, |op| op.resize(file, u64::MAX, 1)), Err(FsError::NoSpace));
    check(&mut home, &disk).unwrap();
}

#[test]
fn names_that_cannot_be_are_refused() {
    let (mut home, disk) = new_home(1000);
    let file = make(&mut home, &disk, "file", b"");
    let long = "n".repeat(MAX_NAME + 1);
    for name in ["", ".", "..", "a/b", "a\0b", &long] {
        let made = ask(&mut home, &disk, |op| op.create(ROOT, name, Kind::File));
        assert_eq!(made, Err(FsError::Invalid), "{name:?}");
        let moved = ask(&mut home, &disk, |op| op.rename((ROOT, "file"), (ROOT, name), true, false));
        assert_eq!(moved, Err(FsError::Invalid), "{name:?}");
    }
    let longest = &long[1..];
    ask(&mut home, &disk, |op| op.rename((ROOT, "file"), (ROOT, longest), true, false)).unwrap();
    assert_eq!(ask(&mut home, &disk, |op| op.find(&[longest])), Ok((file, Kind::File)));
}

/// A program that moves a directory into a new one again and again cannot
/// make paths that are longer than any may be, so that every file can be
/// named by its path. No directory is looked through for it.
#[test]
fn no_move_makes_a_path_too_long() {
    let (mut home, mut disk) = new_home(20_000);
    let top = ask(&mut home, &disk, |op| op.create(ROOT, "home", Kind::Directory)).unwrap();
    let directory = |op: &mut Operation, name| op.create(top, name, Kind::Directory);
    ask(&mut home, &disk, |op| directory(op, "t")).unwrap();
    let mut levels = 1;
    loop {
        let above = ask(&mut home, &disk, |op| directory(op, "n")).unwrap();
        match ask(&mut home, &disk, |op| op.rename((top, "t"), (above, "t"), false, false)) {
            Ok(()) => {}
            Err(error) => break assert_eq!(error, FsError::Invalid),
        }
        ask(&mut home, &disk, |op| op.rename((top, "n"), (top, "t"), false, false)).unwrap();
        levels += 1;
        if home.free() < 1000 {
            save(&mut home, &mut disk);
        }
    }
    // The whole path is `/home/t/t/...`, of an odd number of bytes.
    assert_eq!("/home".len() + 2 * levels, MAX_PATH - 1);
    let deepest = [vec!["home"], vec!["t"; levels]].concat();
    let (object, _) = ask(&mut home, &disk, |op| op.find(&deepest)).unwrap();
    // Neither is anything made below the last, nor can the first have a
    // name two bytes longer; one it can.
    assert_eq!(ask(&mut home, &disk, |op| op.create(object, "x", Kind::File)), Err(FsError::Invalid));
    let rename = |op: &mut Operation, name| op.rename((top, "t"), (top, name), false, false);
    assert_eq!(ask(&mut home, &disk, |op| rename(op, "ttt")), Err(FsError::Invalid));
    assert_eq!(ask(&mut home, &disk, |op| rename(op, "tt")), Ok(()));
    // The same for what it holds, moved to a directory with a longer name.
    let (first, _) = ask(&mut home, &disk, |op| op.find(&["home", "tt"])).unwrap();
    for (name, moved) in [("xyz", Err(FsError::Invalid)), ("xy", Ok(()))] {
        let other = ask(&mut home, &disk, |op| directory(op, name)).unwrap();
        assert_eq!(ask(&mut home, &disk, |op| op.rename((first, "t"), (other, "t"), false, false)), moved, "{name}");
    }
}

/// Changes are noticed, and nothing else is taken for one.
#[test]
fn only_a_change_asks_for_a_save() {
    let (mut home, mut disk) = new_home(1000);
    assert!(!home.is_changed());
    let unnamed = ask(&mut home, &disk, |op| op.create_unnamed()).unwrap();
    assert!(home.is_changed());
    save(&mut home, &mut disk);
    ask(&mut home, &disk, |op| op.list(ROOT, "", 10)).unwrap();
    assert_eq!(ask(&mut home, &disk, |op| op.write(ROOT, 0, b"x")), Err(FsError::IsDir));
    assert_eq!(ask(&mut home, &disk, |op| op.unlink(ROOT, "none", false)), Err(FsError::NotFound));
    assert!(!home.is_changed());
    // Clearing, which no program asked for, is a change too.
    ask(&mut home, &disk, |op| op.clear(unnamed, 10)).unwrap();
    assert!(home.is_changed());
}

/// Contents written before their save are not written again, and may leave
/// memory: but only once the home is told that they are on the disk.
#[test]
fn contents_can_be_written_before_their_save() {
    let (mut home, mut disk) = new_home(4000);
    home.set_cache(10);
    let contents = bytes(500 * BLOCK);
    let file = make(&mut home, &disk, "film", &contents);
    assert_eq!(home.unwritten(), 500);
    let early = home.early(400);
    early.iter().for_each(|(block, page)| disk.write(*block, page).unwrap());
    disk.apply(&Step::Flush).unwrap();
    early.iter().for_each(|(block, _)| home.wrote(*block));
    assert_eq!((early.len(), home.unwritten()), (400, 100));
    let steps = home.seal(1).unwrap();
    let writes = steps.iter().filter(|step| matches!(step, Step::Write(..))).count();
    assert!((100..115).contains(&writes), "{writes} writes");
    steps.iter().for_each(|step| disk.apply(step).unwrap());
    // While a save is under way there is not another.
    assert!(home.seal(2).is_none());
    home.durable();
    disk.reads.set(0);
    for reads in [490, 980] {
        assert_eq!(read(&mut home, &disk, file, 0, contents.len()).unwrap(), contents);
        assert!(disk.reads.get() >= reads, "{} blocks were read", disk.reads.get());
    }
    // These the drive loses, as a flush fails. The home was not told that
    // it has them, so they go with the save.
    let file = make(&mut home, &disk, "other", &bytes(501 * BLOCK));
    let early = home.early(400);
    save(&mut home, &mut disk);
    let mut again = Home::open(&disk, 4000).unwrap().home;
    assert_eq!(read(&mut again, &disk, file, 0, 501 * BLOCK).unwrap(), bytes(501 * BLOCK));
    // Told late, it does not take what is there by then for written, and
    // keeps it in memory.
    ask(&mut home, &disk, |op| op.unlink(ROOT, "other", false)).unwrap();
    clear(&mut home, &disk);
    save(&mut home, &mut disk);
    save(&mut home, &mut disk);
    home.contents_at = early[0].0;
    let file = make(&mut home, &disk, "new", &bytes(400 * BLOCK));
    early.iter().for_each(|(block, _)| home.wrote(*block));
    disk.reads.set(0);
    for _ in 0..2 {
        assert_eq!(read(&mut home, &disk, file, 0, 400 * BLOCK).unwrap(), bytes(400 * BLOCK));
    }
    assert!(disk.reads.get() < 10, "{} blocks were read", disk.reads.get());
    // What goes before it was written is not written for what has its
    // blocks by then, which may be a node that still changes.
    ask(&mut home, &disk, |op| op.unlink(ROOT, "new", false)).unwrap();
    clear(&mut home, &disk);
    assert_eq!((home.unwritten(), home.early(10).len()), (0, 0));
}

/// The service starts again while the drive's power stays on: what it finds
/// may be in the drive's cache alone. The power goes later, and that is
/// lost: what the save before it has was not written over yet.
#[test]
fn a_start_makes_sure_of_what_it_finds() {
    let (mut home, mut disk) = new_home(1000);
    let (old, new) = (bytes(40 * BLOCK), bytes(41 * BLOCK));
    let file = make(&mut home, &disk, "file", &old);
    save(&mut home, &mut disk);
    save(&mut home, &mut disk);
    ask(&mut home, &disk, |op| op.replace(file, &new)).unwrap();
    let superblock = if home.last_is_next { 999 } else { 0 };
    let steps = home.seal(1).unwrap();
    steps[..steps.len() - 1].iter().for_each(|step| disk.apply(step).unwrap());
    let found = start(&mut disk, 1000);
    assert_eq!(found.time, 1);
    let mut home = found.home;
    home.contents_at = place_of(&disk, &old, 0);
    make(&mut home, &disk, "other", &bytes(42 * BLOCK));
    home.early(1000).iter().for_each(|(block, page)| disk.write(*block, page).unwrap());
    let cut = disk.cut_without(superblock);
    let mut found = Home::open(&cut, 1000).unwrap();
    assert_eq!(read(&mut found.home, &cut, file, 0, 1 << 20).unwrap(), if found.time == 1 { new } else { old });
}

/// Something of the last save cannot be read at a start, and can be at the
/// next. By then the save before it was opened and gone on from, and what
/// the last one has was written over. It does not count again.
#[test]
fn a_save_that_was_passed_over_does_not_come_back() {
    for is_node in [true, false] {
        let (mut home, mut disk) = new_home(1000);
        let (old, new) = (bytes(40 * BLOCK), bytes(41 * BLOCK));
        let file = make(&mut home, &disk, "file", &old);
        save(&mut home, &mut disk);
        ask(&mut home, &disk, |op| op.replace(file, &new)).unwrap();
        let superblock = if home.last_is_next { 999 } else { 0 };
        save(&mut home, &mut disk);
        disk.failing.insert(if is_node { home.root.block } else { superblock });
        let found = start(&mut disk, 1000);
        assert!(found.is_older && !found.home.is_read_only());
        let mut home = found.home;
        home.contents_at = place_of(&disk, &new, 0);
        make(&mut home, &disk, "other", &bytes(42 * BLOCK));
        home.early(1000).iter().for_each(|(block, page)| disk.write(*block, page).unwrap());
        disk.failing.clear();
        let mut found = Home::open(&disk, 1000).unwrap();
        assert!(!found.is_older);
        assert_eq!(read(&mut found.home, &disk, file, 0, 1 << 20).unwrap(), old);
        check(&mut found.home, &disk).unwrap();
    }
}

/// What is known to be missing is asked for at once: a request waits for the
/// disk about as often as the tree has levels.
#[test]
fn a_request_waits_a_few_times_at_most() {
    let (mut home, mut disk) = new_home(4000);
    let files: Vec<u64> = (0..400).map(|i| make(&mut home, &disk, &format!("file{i:03}"), &bytes(500))).collect();
    let film = make(&mut home, &disk, "film", &bytes(12 * BLOCK));
    save(&mut home, &mut disk);
    let waits = |work: &dyn Fn(&mut Operation) -> Result<(), Stop>| {
        let mut home = Home::open(&disk, 4000).unwrap().home;
        assert!(home.level > 0);
        let (mut waiting, mut waits) = (Waiting::default(), 0);
        while home.attempt(&mut waiting, 1_000 + waits, work) == Err(Stop::Wait) {
            waits += 1;
            for wanted in waiting.wanted().to_vec() {
                home.arrived(&mut waiting, wanted, read_block(&disk, wanted.block()));
            }
        }
        waits
    };
    // The root, the leaf with its details, that with its runs, its blocks.
    assert!(waits(&|op| op.read(film, 0, 12 * BLOCK).map(|_| ())) <= 4);
    // The names, one leaf after another, and all the details.
    assert!(waits(&|op| op.list(ROOT, "", 60).map(|_| ())) <= 6);
    assert!(waits(&|op| op.write(files[7], 0, b"new")) <= 4);
}

/// A large file takes few items of the tree, however small the pieces that
/// it is written in.
#[test]
fn runs_of_blocks_are_filled_up() {
    // (All in one group: a run ends where a group does.)
    let (mut home, disk) = (Home::format(4000, [1; 16], 0).unwrap().0, SimulatedDisk::default());
    let file = make(&mut home, &disk, "film", b"");
    let piece = bytes(5 * BLOCK);
    for i in 0..64 {
        ask(&mut home, &disk, |op| op.write(file, i * piece.len() as u64, &piece)).unwrap();
    }
    let runs = ask(&mut home, &disk, |op| {
        let contents = op.details(file)?.contents;
        let (mut runs, mut after) = (0, Vec::new());
        while let Some((rest, _)) = op.next_of(contents, RUN, &after, false)? {
            (runs, after) = (runs + 1, rest);
        }
        Ok(runs)
    });
    assert_eq!(runs, Ok(5 * 64 / 32));
    check(&mut home, &disk).unwrap();
}

/// Files that are written one after another lie one after another, also
/// where there is room before them.
#[test]
fn contents_lie_next_to_those_written_before() {
    let (mut home, mut disk) = new_home(4000);
    let [first, second, third] = [5, 4, 3].map(|blocks| bytes(blocks * BLOCK));
    make(&mut home, &disk, "first", &first);
    make(&mut home, &disk, "second", &second);
    save(&mut home, &mut disk);
    ask(&mut home, &disk, |op| op.unlink(ROOT, "first", false)).unwrap();
    save(&mut home, &mut disk);
    save(&mut home, &mut disk);
    make(&mut home, &disk, "third", &third);
    save(&mut home, &mut disk);
    assert_eq!(place_of(&disk, &third, 0), place_of(&disk, &second, 3) + 1);
}

/// Takes all blocks but so many, for nothing.
fn fill(home: &mut Home, but: u64) {
    while home.space.free() > but {
        home.space.take(0, home.space.free() - but).unwrap();
    }
}

/// A full disk takes no more, and what is on it can still be taken out:
/// there is room that only this may use.
#[test]
fn a_full_disk_can_be_emptied() {
    let (mut home, mut disk) = new_home(1000);
    let files = ["open", "cut"].map(|name| make(&mut home, &disk, name, &bytes(150 * BLOCK)));
    make(&mut home, &disk, "small", b"small");
    save(&mut home, &mut disk);
    let no_room = Err(FsError::NoSpace);
    let create = |op: &mut Operation| op.create(ROOT, "new", Kind::Directory).map(|_| ());
    let write = |op: &mut Operation| op.write(files[1], 0, b"new");
    let rename = |from, to| move |op: &mut Operation| op.rename((ROOT, from), (ROOT, to), false, false);
    fill(&mut home, 100);
    assert_eq!(home.free(), 0);
    assert_eq!((ask(&mut home, &disk, create), ask(&mut home, &disk, write)), (no_room, no_room));
    assert_eq!(ask(&mut home, &disk, rename("cut", "moved")), Ok(()));
    fill(&mut home, 50);
    assert_eq!(ask(&mut home, &disk, rename("moved", "cut")), no_room);
    assert_eq!(ask(&mut home, &disk, |op| op.resize(files[1], 5000, 2)), Ok(false));
    // What takes little goes at once, and the rest is cleared after it.
    assert_eq!(ask(&mut home, &disk, |op| op.unlink(ROOT, "small", false)), Ok(()));
    assert_eq!(ask(&mut home, &disk, |op| op.to_clear(0)), Ok(None));
    assert_eq!(ask(&mut home, &disk, |op| op.unlink(ROOT, "open", true)), Ok(()));
    assert_eq!(ask(&mut home, &disk, |op| op.clear(files[0], 1)), Ok(false));
}

/// To cut a file short inside a block takes a block, and gives none back
/// while a copy has it. A full disk allows that as long as there is room to
/// remove files after it.
#[test]
fn files_cut_short_leave_room_for_removals() {
    let (mut home, mut disk) = new_home(1000);
    let original = make(&mut home, &disk, "original", &bytes(2 * BLOCK));
    let name = |i: usize| format!("copy{i}");
    let copies: Vec<u64> = (0..150).map(|i| copy(&mut home, &disk, original, &name(i))).collect();
    save(&mut home, &mut disk);
    save(&mut home, &mut disk);
    fill(&mut home, 130);
    let mut cut = |size| {
        let is_cut = |&&copy: &&u64| ask_with_room(&mut home, &mut disk, |op| op.resize(copy, size, 1)).is_ok();
        copies.iter().take_while(is_cut).count()
    };
    let inside = cut(2 * BLOCK as u64 - 1);
    assert!((20..100).contains(&inside), "{inside} were cut short");
    // At the end of a block, or whole, it takes none.
    assert_eq!((cut(BLOCK as u64), cut(0)), (150, 150));
    for i in 0..150 {
        assert_eq!(ask_with_room(&mut home, &mut disk, |op| op.unlink(ROOT, &name(i), false)), Ok(()), "copy {i}");
    }
}

/// Copies that were changed here and there leave a record for each block of
/// the original. To remove that takes more room at once than a full disk
/// has, so that it goes piece by piece.
#[test]
fn a_file_with_many_records_can_be_removed_from_a_full_disk() {
    let (mut home, mut disk) = new_home(4000);
    let film = make(&mut home, &disk, "film", &bytes(512 * BLOCK));
    let copies = ["one", "two"].map(|name| copy(&mut home, &disk, film, name));
    for block in (0..512).step_by(2) {
        ask(&mut home, &disk, |op| op.write(copies[0], block * BLOCK as u64, &[1; BLOCK])).unwrap();
    }
    save(&mut home, &mut disk);
    save(&mut home, &mut disk);
    fill(&mut home, 512);
    assert_eq!((home.at_once(3), home.at_once(100)), (3, 8));
    fill(&mut home, 511);
    assert_eq!(home.at_once(100), 1);
    // Half of what anything but a removal leaves.
    fill(&mut home, 32);
    while !ask_with_room(&mut home, &mut disk, |op| op.resize(film, 256 * BLOCK as u64, 100)).unwrap() {}
    for name in ["film", "one", "two"] {
        let before = left(&home);
        assert_eq!(ask_with_room(&mut home, &mut disk, |op| op.unlink(ROOT, name, false)), Ok(()), "{name}");
        while let Some(object) = ask(&mut home, &disk, |op| op.to_clear(0)).unwrap() {
            ask_with_room(&mut home, &mut disk, |op| op.clear(object, 100)).unwrap();
        }
        save(&mut home, &mut disk);
        save(&mut home, &mut disk);
        assert!(name == "film" || left(&home) > before + 200);
    }
}

/// To remove or replace a large file is one small step. Its blocks come
/// free in pieces, after it.
#[test]
fn a_large_file_is_cleared_in_pieces() {
    let (mut home, mut disk) = new_home(8000);
    let before = left(&home);
    let pieces = |home: &mut Home, disk: &SimulatedDisk| {
        let object = ask(home, disk, |op| op.to_clear(0)).unwrap().expect("it is on the list to clear");
        (1..).find(|_| ask(home, disk, |op| op.clear(object, 10)).unwrap()).unwrap()
    };
    for name in ["film", "other"] {
        let film = make(&mut home, &disk, name, &bytes(40 * 32 * BLOCK));
        save(&mut home, &mut disk);
        ask(&mut home, &disk, |op| op.replace(film, b"short")).unwrap();
        assert!(before - left(&home) > 1000, "it was cleared at once");
        assert_eq!(read(&mut home, &disk, film, 0, 100).unwrap(), b"short");
        check(&mut home, &disk).unwrap();
        assert!(pieces(&mut home, &disk) >= 4);
        ask(&mut home, &disk, |op| op.write(film, 0, &bytes(40 * 32 * BLOCK))).unwrap();
        ask(&mut home, &disk, |op| op.unlink(ROOT, name, false)).unwrap();
        check(&mut home, &disk).unwrap();
        // The file itself, and then its contents.
        assert!(pieces(&mut home, &disk) == 1 && pieces(&mut home, &disk) >= 4);
        assert_eq!((ask(&mut home, &disk, |op| op.to_clear(0)), left(&home)), (Ok(None), before));
        save(&mut home, &mut disk);
        save(&mut home, &mut disk);
    }
}

/// What programs see of times: each of the three changes with what it is of.
#[test]
fn times_change_with_what_they_are_of() {
    let (mut home, disk) = new_home(1000);
    let at = |home: &mut Home, now, work: &dyn Fn(&mut Operation) -> Result<u64, Stop>| {
        let object = home.run(&disk, now, work).unwrap();
        let details = home.run(&disk, now, |op| op.details(object)).unwrap();
        (object, [details.created, details.modified, details.changed])
    };
    let (file, times) = at(&mut home, 10, &|op| op.create(ROOT, "file", Kind::File));
    assert_eq!(times, [10, 10, 10]);
    assert_eq!(at(&mut home, 20, &|op| op.write(file, 0, b"new").map(|()| file)).1, [10, 20, 20]);
    let moved = |op: &mut Operation| op.rename((ROOT, "file"), (ROOT, "moved"), false, false).map(|()| file);
    assert_eq!(at(&mut home, 30, &moved).1, [10, 20, 30]);
    assert_eq!(at(&mut home, 40, &|op| op.set_modified(file, 5).map(|()| file)).1, [10, 5, 40]);
    assert_eq!(at(&mut home, 50, &|op| op.unlink(ROOT, "moved", true).map(|()| file)).1, [10, 5, 50]);
    assert_eq!(at(&mut home, 60, &|_| Ok(ROOT)).1, [0, 50, 50]);
}

/// A file is a program by how it begins, however it came to begin so.
#[test]
fn a_file_is_a_program_by_how_it_begins() {
    for size in [500, 3 * BLOCK] {
        let (mut home, disk) = new_home(1000);
        let mut contents = bytes(size);
        contents[..4].copy_from_slice(b"#!/x");
        let file = make(&mut home, &disk, "file", &contents);
        let mut is_program_after = |work: &dyn Fn(&mut Operation) -> Result<(), Stop>| {
            ask(&mut home, &disk, work).unwrap();
            ask(&mut home, &disk, |op| op.details(file)).unwrap().is_program
        };
        assert!(is_program_after(&|_| Ok(())));
        assert!(!is_program_after(&|op| op.write(file, 1, b"text")));
        assert!(is_program_after(&|op| op.write(file, 1, b"!")));
        assert!(is_program_after(&|op| op.resize(file, 2, 10).map(|_| ())));
        assert!(!is_program_after(&|op| op.resize(file, 1, 10).map(|_| ())));
        assert!(!is_program_after(&|op| op.resize(file, size as u64, 10).map(|_| ())));
        assert!(is_program_after(&|op| op.replace(file, &contents)));
        assert!(!is_program_after(&|op| op.resize(file, 0, 10).map(|_| ())));
    }
}

/// A home of 75 GB, whose maps take two tables: a start and a save go by
/// what is used, not by how large the disk is.
#[test]
fn a_large_home_reads_and_writes_little() {
    let blocks = 600 * u64::from(GROUP) - 5;
    let (mut home, steps) = Home::format(blocks, [1; 16], 0).unwrap();
    let mut disk = SimulatedDisk::default();
    steps.iter().for_each(|step| disk.apply(step).unwrap());
    save(&mut home, &mut disk);
    let mut files = Vec::new();
    for i in 0..5 {
        // Here and there on the disk, the last in the second table's part.
        home.contents_at = blocks / 5 * (i + 1) - 1000;
        home.node_at = home.contents_at + 500;
        files.push(make(&mut home, &disk, &format!("file{i}"), &bytes(20 * BLOCK)));
        save(&mut home, &mut disk);
    }
    disk.reads.set(0);
    let found = Home::open(&disk, blocks).unwrap();
    assert!(!found.has_new_maps && !found.is_older && matches!(found.steps[..], [Step::Flush]));
    assert!(disk.reads.get() < 250, "opening it read {} blocks", disk.reads.get());
    let mut home = found.home;
    for &file in &files {
        assert_eq!(read(&mut home, &disk, file, 0, 20 * BLOCK).unwrap(), bytes(20 * BLOCK));
    }
    ask(&mut home, &disk, |op| op.write(files[0], 0, b"small")).unwrap();
    let steps = home.seal(1).unwrap();
    assert!(steps.len() < 16, "{} steps for a small change", steps.len());
    check(&mut home, &disk).unwrap();
}

/// A partition can be made larger: the home in it stays as large as it was,
/// and is found with either superblock gone.
#[test]
fn a_home_is_found_in_a_partition_that_grew() {
    let (mut home, mut disk) = new_home(1000);
    make(&mut home, &disk, "file", b"contents");
    save(&mut home, &mut disk);
    for damaged in [None, Some(0), Some(999)] {
        let mut disk = disk.clone();
        if let Some(block) = damaged {
            disk.lose(block, [7; BLOCK]);
        }
        let mut found = Home::open(&disk, 5000).unwrap();
        assert_eq!(found.home.blocks, 1000);
        assert!(!found.home.is_read_only() && check(&mut found.home, &disk).is_ok());
    }
    // One that shrank does not hold it any more.
    assert_eq!(Home::open(&disk, 900).map(|_| ()), Err(Unopened::Unreadable));
}

/// Changes a number in both superblocks, whose checksums stay right.
fn change_superblocks(disk: &mut SimulatedDisk, blocks: u64, at: usize, value: &[u8]) {
    for block in [0, blocks - 1] {
        let mut page = disk.page(block);
        set(&mut page, at, value);
        set(&mut page, 8, &[0; 4]);
        let sum = checksum(&page);
        set(&mut page, 8, &sum.to_le_bytes());
        disk.lose(block, page);
    }
}

#[test]
fn the_home_of_a_newer_version_is_left_alone() {
    let (mut home, mut disk) = new_home(1000);
    let file = make(&mut home, &disk, "file", b"contents");
    save(&mut home, &mut disk);
    // What has to be known to read it.
    let mut newer = disk.clone();
    change_superblocks(&mut newer, 1000, 12, &[0, 1]);
    assert_eq!(Home::open(&newer, 1000).map(|_| ()), Err(Unopened::Newer));
    // What has to be known to write it.
    change_superblocks(&mut disk, 1000, 14, &[1, 0]);
    let found = Home::open(&disk, 1000).unwrap();
    let mut home = found.home;
    assert!(home.is_read_only() && found.steps.is_empty());
    assert_eq!(read(&mut home, &disk, file, 0, 100).unwrap(), b"contents");
    assert_eq!(ask(&mut home, &disk, |op| op.create(ROOT, "new", Kind::File)), Err(FsError::ReadOnly));
    assert_eq!(ask(&mut home, &disk, |op| op.create(ROOT, "file", Kind::File)), Err(FsError::Exists));
    assert!(home.seal(1).is_none());
}

/// Version 0.2.0 found a header in the guard that no save of its own wrote,
/// so that it takes the disk for one with a home that it cannot read, which
/// it never writes. (How it read headers is what [`slots::find`] does.)
#[test]
fn an_older_version_leaves_the_disk_alone() {
    let (_, disk) = new_home(1000);
    let sectors = 1000 * SECTORS as u64;
    let unreadable = (Vec::new(), Vec::from([(0, Ignored::Damaged)]));
    assert_eq!(slots::find(&disk, sectors), unreadable);
    // Without the guard it would take the disk for a new one, or for a home
    // of its own if there still were the start of one. So a home that is
    // opened sees to both.
    let mut unguarded = disk;
    unguarded.lose(1, [0; BLOCK]);
    unguarded.lose(500, [7; BLOCK]);
    assert_eq!(slots::find(&unguarded, sectors), (Vec::new(), Vec::new()));
    start(&mut unguarded, 1000);
    assert!(unguarded.page(500) == [0; BLOCK]);
    assert_eq!(slots::find(&unguarded, sectors), unreadable);
}

/// What was on a disk before is not taken for a home, however far the new
/// one's first save came.
#[test]
fn a_new_home_replaces_what_was_there() {
    assert!(Home::format(200, [1; 16], 0).is_none(), "a home of 800 KiB");
    // With both superblocks and the guard.
    let (mut home, mut disk) = new_home(1000);
    make(&mut home, &disk, "old", b"old");
    save(&mut home, &mut disk);
    let (mut home, steps) = Home::format_beside(0..0, 1000, 256, [2; 16], 4).unwrap();
    steps.iter().for_each(|step| disk.apply(step).unwrap());
    assert_eq!(Home::open(&disk, 1000).map(|_| ()), Err(Unopened::Empty));
    let steps = home.seal(5).unwrap();
    let superblock = steps.iter().find(|step| matches!(step, Step::Write(0, _))).unwrap();
    // A drive wrote the superblock, and lost what it leads to: nothing was
    // ever saved, unless the guard says so.
    let mut cut = disk.clone();
    cut.apply(superblock).unwrap();
    assert_eq!(Home::open(&cut, 1000).map(|_| ()), Err(Unopened::Empty));
    cut.apply(steps.iter().find(|step| matches!(step, Step::Write(1, _))).unwrap()).unwrap();
    assert_eq!(Home::open(&cut, 1000).map(|_| ()), Err(Unopened::Unreadable));
    steps.iter().for_each(|step| disk.apply(step).unwrap());
    assert_eq!(Home::open(&disk, 1000).map(|found| found.time), Ok(5));
}

/// A home whose superblocks and guard are all damaged is not taken for a new
/// disk, which would be written.
#[test]
fn a_ruined_disk_is_not_an_empty_one() {
    let (mut home, mut disk) = new_home(1000);
    save(&mut home, &mut disk);
    save(&mut home, &mut disk);
    for block in [0, 1, 999] {
        disk.lose(block, [1; BLOCK]);
    }
    assert_eq!(Home::open(&disk, 1000).map(|_| ()), Err(Unopened::Unreadable));
    assert_eq!(Home::open(&SimulatedDisk::default(), 1000).map(|_| ()), Err(Unopened::Empty));
}

/// A block that cannot be read is not taken for an empty one, and is tried
/// again by the next request.
#[test]
fn a_failed_read_is_no_answer() {
    let (mut home, mut disk) = new_home(1000);
    let file = make(&mut home, &disk, "file", &bytes(3 * BLOCK));
    save(&mut home, &mut disk);
    for block in [0, 1, 999] {
        let mut failing = SimulatedDisk::default();
        failing.failing.insert(block);
        assert_eq!(Home::open(&failing, 1000).map(|_| ()), Err(Unopened::Unreadable), "block {block}");
    }
    // A drive that had to be started again fails what it was asked, and
    // then goes on.
    disk.failing_once = RefCell::new(disk.kept.keys().copied().collect());
    let found = Home::open(&disk, 1000).unwrap();
    assert!(!found.is_older && !found.has_new_maps && !found.home.is_read_only());
    let mut home = found.home;
    disk.failing = disk.kept.keys().copied().collect();
    assert_eq!(read(&mut home, &disk, file, 0, 100), Err(FsError::Io));
    disk.failing.clear();
    assert_eq!(read(&mut home, &disk, file, 0, 100).unwrap(), bytes(3 * BLOCK)[..100]);
}

#[test]
fn the_homes_own_blocks_are_never_given_away() {
    let (mut home, mut disk) = new_home(1000);
    let first = home.maps.at() + home.maps.len();
    for (start, count, is_usable) in [
        (first, 498 - first, true),
        (first - 1, 2, false),
        (0, 1, false),
        (1, 1, false),
        (499, 2, false),
        (500, 1, false),
        (501, 498, true),
        (501, 499, false),
        (999, 1, false),
        (1000, 1, false),
        (u64::MAX, 2, false),
        (600, 0, false),
    ] {
        assert_eq!(home.is_usable(start, count), is_usable, "{count} blocks from {start} on");
    }
    // Maps that say one is free are wrong, though they are as they were
    // written.
    assert!(home.space.give(500, 1, home.generation));
    save(&mut home, &mut disk);
    let mut found = Home::open(&disk, 1000).unwrap();
    assert!(found.has_new_maps && found.home.space.is_marked(500, 1));
    check(&mut found.home, &disk).unwrap();
}

/// Maps that are made again are all written again, also where nothing is in
/// use any more.
#[test]
fn maps_that_are_made_again_are_saved_whole() {
    let (mut home, mut disk) = new_home(1000);
    // In the third of its four groups, which then is empty.
    home.contents_at = 600;
    make(&mut home, &disk, "file", &bytes(20 * BLOCK));
    save(&mut home, &mut disk);
    ask(&mut home, &disk, |op| op.unlink(ROOT, "file", false)).unwrap();
    save(&mut home, &mut disk);
    save(&mut home, &mut disk);
    for place in 0..2 {
        disk.lose(home.maps.at() + 2 + 4 + place, [1; BLOCK]);
    }
    for has_new_maps in [true, false] {
        assert_eq!(start(&mut disk, 1000).has_new_maps, has_new_maps);
    }
}

/// What was read for a request may be out of date when it comes: the block
/// is another file's by then, whose contents are not on the disk yet.
#[test]
fn what_comes_late_replaces_nothing_newer() {
    let (mut home, mut disk) = new_home(1000);
    let old = make(&mut home, &disk, "old", &bytes(BLOCK));
    save(&mut home, &mut disk);
    let block = place_of(&disk, &bytes(BLOCK), 0);
    let mut home = start(&mut disk, 1000).home;
    // The request gets as far as to want the block.
    let mut waiting = Waiting::default();
    let wanted = loop {
        assert_eq!(home.attempt(&mut waiting, -1, |op| op.read(old, 0, 10)), Err(Stop::Wait));
        let wanted = waiting.wanted()[0];
        if wanted.block() == block {
            break wanted;
        }
        home.arrived(&mut waiting, wanted, read_block(&disk, wanted.block()));
    };
    let page = read_block(&disk, block);
    ask(&mut home, &disk, |op| op.unlink(ROOT, "old", false)).unwrap();
    save(&mut home, &mut disk);
    save(&mut home, &mut disk);
    home.contents_at = block;
    let new = make(&mut home, &disk, "new", &bytes(2 * BLOCK));
    home.arrived(&mut waiting, wanted, page);
    assert_eq!(home.attempt(&mut waiting, -2, |op| op.read(old, 0, 10)), Err(FsError::NotFound.into()));
    for _ in 0..2 {
        assert_eq!(read(&mut home, &disk, new, 0, 2 * BLOCK).unwrap(), bytes(2 * BLOCK));
        save(&mut home, &mut disk);
        home = start(&mut disk, 1000).home;
    }
    assert_eq!(place_of(&disk, &bytes(2 * BLOCK), 0), block);
}

/// Of a home made to do harm: two files with the same block, of which no
/// record tells. Once one of them lets it go it is another's, and the
/// second has lost it.
#[test]
fn a_block_that_was_given_to_another_is_an_error() {
    let (mut home, mut disk) = new_home(1000);
    let first = make(&mut home, &disk, "first", &bytes(BLOCK));
    let second = make(&mut home, &disk, "second", &bytes(BLOCK + 1));
    ask(&mut home, &disk, |op| {
        let run = |contents| key(contents, RUN, &[0; 8]);
        let (from, to) = (op.details(first)?.contents, op.details(second)?.contents);
        let value = op.get(&run(from))?.unwrap();
        op.put(run(to), value);
        Ok(())
    })
    .unwrap();
    save(&mut home, &mut disk);
    let block = place_of(&disk, &bytes(BLOCK), 0);
    ask(&mut home, &disk, |op| op.unlink(ROOT, "first", false)).unwrap();
    save(&mut home, &mut disk);
    save(&mut home, &mut disk);
    home.contents_at = block;
    let third = make(&mut home, &disk, "third", &bytes(BLOCK - 1));
    assert_eq!(read(&mut home, &disk, second, 0, 10), Err(FsError::Io));
    assert_eq!(read(&mut home, &disk, third, 0, BLOCK).unwrap(), bytes(BLOCK - 1));
}

/// Of a home made to do harm: two directories, each in the other. What is
/// above them is not looked for without end.
#[test]
fn directories_in_a_circle_are_an_error() {
    let (mut home, disk) = new_home(1000);
    let [a, b, _] =
        ["a", "b", "c"].map(|name| ask(&mut home, &disk, |op| op.create(ROOT, name, Kind::Directory)).unwrap());
    make(&mut home, &disk, "file", b"");
    ask(&mut home, &disk, |op| {
        for (directory, parent) in [(a, b), (b, a)] {
            let details = Details { parent, ..op.details(directory)? };
            op.set_details(directory, &details);
        }
        Ok(())
    })
    .unwrap();
    // Whether the one moved is above them is not to be found out, and any
    // path in them is too long.
    let mut moved = |name| ask(&mut home, &disk, |op| op.rename((ROOT, name), (a, name), false, false));
    assert_eq!((moved("c"), moved("file")), (Err(FsError::Io), Err(FsError::Invalid)));
}

/// Of a damaged directory, names that cannot be and those that lead nowhere
/// are passed over. The others are still given.
#[test]
fn a_damaged_directory_can_still_be_listed() {
    let (mut home, disk) = new_home(1000);
    make(&mut home, &disk, "b", b"");
    ask(&mut home, &disk, |op| {
        let good = op.get(&key(ROOT, NAME, b"b"))?.unwrap();
        for name in [&b"a/a"[..], b"a\xFF", b"e"] {
            op.put(key(ROOT, NAME, name), good.clone());
        }
        op.put(key(ROOT, NAME, b"c"), good[1..].to_vec());
        op.put(key(ROOT, NAME, b"d"), vec![9; good.len()]);
        Ok(())
    })
    .unwrap();
    for (after, most, names) in [("", 10, &["b", "e"][..]), ("", 1, &["b"]), ("b", 1, &["e"])] {
        let entries = ask(&mut home, &disk, |op| op.list(ROOT, after, most)).unwrap();
        assert!(entries.iter().map(|entry| &entry.name[..]).eq(names.iter().copied()), "{entries:?}");
    }
    // One made to have no end of them is not gone through to its end.
    ask(&mut home, &disk, |op| {
        (0..2000).for_each(|i| op.put(key(ROOT, NAME, format!("c/{i}").as_bytes()), Vec::new()));
        Ok(())
    })
    .unwrap();
    assert_eq!(ask(&mut home, &disk, |op| op.list(ROOT, "", 1)).unwrap().len(), 1);
    assert_eq!(ask(&mut home, &disk, |op| op.list(ROOT, "b", 1)), Err(FsError::Io));
    assert_eq!(ask(&mut home, &disk, |op| op.lookup(ROOT, "e")).unwrap().1, Kind::File);
}

/// What the tree says of blocks and sizes is looked at before it is used.
#[test]
fn numbers_that_cannot_be_are_errors() {
    let (home, _) = new_home(1000);
    let run = |first: u64, start: u64, sums: usize| {
        let value = [&start.to_le_bytes()[..], &vec![0; sums]].concat();
        Run::read(&home, &first.to_be_bytes(), &value).map(|run| run.count())
    };
    assert_eq!((run(0, 600, 4 * 32), run(1 << 50, 998, 4)), (Ok(32), Ok(1)));
    for (first, start, sums) in [
        (0, 600, 0),
        (0, 600, 5),
        (0, 600, 4 * 33),
        (0, 998, 8),
        (0, 499, 8),
        (0, 1, 4),
        (0, 1 << 40, 4),
        (0, u64::MAX, 4),
        ((1 << 50) + 1, 600, 4),
        (u64::MAX, 600, 4),
    ] {
        assert_eq!(run(first, start, sums), Err(FsError::Io), "{sums} bytes of sums, for {start} at {first}");
    }

    let file = Details { size: 7, blocks: 1, is_program: true, ..Details::new(Kind::File, 9, ROOT, -3) };
    let directory = Details { size: 7, name: 4, below: 5, ..Details::new(Kind::Directory, 0, ROOT, 3) };
    let link = Details { size: 7, mode: Some(0), ..Details::new(Kind::Link, 9, ROOT, 0) };
    for details in [file, directory, link] {
        let bytes = details.bytes();
        assert_eq!(Details::read(&bytes), Ok(details));
        assert_eq!(Details::read(&bytes[1..]), Err(FsError::Io));
    }
    let bytes = Details::new(Kind::File, 9, ROOT, 0).bytes();
    for (at, value) in [(0, 0), (0, 4), (23, 0x80), (31, 0x80)] {
        let mut bytes = bytes.clone();
        bytes[at] = value;
        assert_eq!(Details::read(&bytes), Err(FsError::Io), "{value} at {at}");
    }
}

/// Nodes that lead to the same nodes again and again are not gone through
/// for ever, though each is as it was written.
#[test]
fn a_tree_that_leads_round_is_noticed() {
    // How many items its nodes have, from the leaf up, and how many levels
    // are of the commit before. A node with a single one may be anywhere,
    // as far as its keys tell.
    for (items, older) in [([100; 4], 3), ([100, 1, 1, 100], 1)] {
        let (mut home, mut disk) = new_home(1000);
        let (mut superblock, _) = Superblock::read(&disk.page(0), 1000).unwrap();
        let mut pointer = None::<Pointer>;
        for (level, items) in (0..).zip(items) {
            let (block, generation) = (600 + u64::from(level), superblock.generation + u64::from(level >= older));
            let mut page = [0; BLOCK];
            node::clear(&mut page, level, generation, block);
            for i in 0..items {
                let key: &[u8] = if level > 0 && i == 0 { &[] } else { &[i] };
                let value = pointer.map(|pointer| pointer.bytes().to_vec()).unwrap_or_default();
                assert!(node::push(&mut page, key, &value));
            }
            assert!(node::is_valid(&page, level, generation, block));
            disk.lose(block, page);
            pointer = Some(Pointer { block, generation, sum: checksum(&page) });
        }
        (superblock.root, superblock.level) = (pointer.unwrap(), 3);
        superblock.generation += 1;
        disk.lose(999, *superblock.page());
        // Its maps cannot be read, so that all of it has to be.
        for block in [2, 3] {
            disk.lose(block, [1; BLOCK]);
        }
        disk.reads.set(0);
        let found = Home::open(&disk, 1000).unwrap();
        assert!(found.is_older && found.has_new_maps);
        assert!(disk.reads.get() < 100, "{} blocks were read", disk.reads.get());
        // A search finds it out as well.
        (home.root, home.level) = (superblock.root, superblock.level);
        assert_eq!(ask(&mut home, &disk, |op| op.get(&[50])), Err(FsError::Io));
    }
}

/// The block on the disk that has block `block` of a file.
fn place_of(disk: &SimulatedDisk, contents: &[u8], block: usize) -> u64 {
    let wanted = &contents[BLOCK * block..][..BLOCK];
    *disk.kept.iter().find(|(_, page)| page[..] == *wanted).unwrap().0
}

#[test]
fn a_damaged_block_harms_its_file_alone() {
    let (mut home, mut disk) = new_home(1000);
    let contents = bytes(5 * BLOCK);
    let file = make(&mut home, &disk, "file", &contents);
    let other = make(&mut home, &disk, "other", &bytes(BLOCK));
    save(&mut home, &mut disk);
    disk.lose(place_of(&disk, &contents, 2), [1; BLOCK]);
    let mut home = start(&mut disk, 1000).home;
    let block = BLOCK as u64;
    assert_eq!(read(&mut home, &disk, file, 0, 2 * BLOCK).unwrap(), contents[..2 * BLOCK]);
    assert_eq!(read(&mut home, &disk, file, 2 * block, 1), Err(FsError::Io));
    assert_eq!(read(&mut home, &disk, file, 3 * block, 2 * BLOCK).unwrap(), contents[3 * BLOCK..]);
    assert_eq!(read(&mut home, &disk, other, 0, BLOCK).unwrap(), bytes(BLOCK));
    // Part of the block cannot be changed, as the rest is lost; all of it
    // can.
    assert_eq!(ask(&mut home, &disk, |op| op.write(file, 2 * block + 5, b"new")), Err(FsError::Io));
    ask(&mut home, &disk, |op| op.write(file, 2 * block, &contents[2 * BLOCK..3 * BLOCK])).unwrap();
    assert_eq!(read(&mut home, &disk, file, 0, contents.len()).unwrap(), contents);
    check(&mut home, &disk).unwrap();
}

/// Once something is found wrong as changes are made, what is in memory may
/// be wrong too. It is not saved, and the disk keeps what it has.
#[test]
fn a_home_that_is_found_wrong_writes_no_more() {
    let (mut home, mut disk) = new_home(1000);
    let contents = bytes(3 * BLOCK);
    let file = make(&mut home, &disk, "file", &contents);
    save(&mut home, &mut disk);
    // Its maps say that a block of the file is free.
    assert!(home.space.give(place_of(&disk, &contents, 1), 1, home.generation));
    save(&mut home, &mut disk);
    let mut home = Home::open(&disk, 1000).unwrap().home;
    assert_eq!(ask(&mut home, &disk, |op| op.unlink(ROOT, "file", false)), Err(FsError::Io));
    assert!(home.is_read_only() && home.seal(1).is_none() && home.early(10).is_empty());
    assert_eq!(ask(&mut home, &disk, |op| op.create(ROOT, "new", Kind::File)), Err(FsError::ReadOnly));
    let mut home = Home::open(&disk, 1000).unwrap().home;
    assert_eq!(read(&mut home, &disk, file, 0, contents.len()).unwrap(), contents);
}

/// A directory that was removed, and that someone still has open, takes no
/// new names: nothing would ever clear what they lead to.
#[test]
fn a_removed_directory_takes_no_names() {
    let (mut home, disk) = new_home(1000);
    let before = left(&home);
    let directory = ask(&mut home, &disk, |op| op.create(ROOT, "directory", Kind::Directory)).unwrap();
    make(&mut home, &disk, "file", &bytes(5000));
    let unnamed = ask(&mut home, &disk, |op| op.create_unnamed()).unwrap();
    ask(&mut home, &disk, |op| op.unlink(ROOT, "directory", true)).unwrap();
    assert_eq!(ask(&mut home, &disk, |op| op.list(directory, "", 10)), Ok(Vec::new()));
    let gone = Err(FsError::NotFound);
    assert_eq!(ask(&mut home, &disk, |op| op.create(directory, "new", Kind::File).map(|_| ())), gone);
    assert_eq!(ask(&mut home, &disk, |op| op.name(unnamed, directory, "new")), gone);
    assert_eq!(ask(&mut home, &disk, |op| op.rename((ROOT, "file"), (directory, "new"), true, false)), gone);
    ask(&mut home, &disk, |op| op.unlink(ROOT, "file", false)).unwrap();
    clear(&mut home, &disk);
    assert_eq!(left(&home), before);
    check(&mut home, &disk).unwrap();
}

/// Of a tree that is damaged, the rest can still be read, and nothing is
/// written.
#[test]
fn a_damaged_tree_can_still_be_read() {
    let (mut home, mut disk) = new_home(4000);
    let name = |i: usize| format!("file{i:03}");
    let files: Vec<u64> =
        (0..300).map(|i| make(&mut home, &disk, &name(i), format!("contents {i}").as_bytes())).collect();
    save(&mut home, &mut disk);
    // This changes the first of the leaves with files' details. Both commits
    // have those at the end.
    ask(&mut home, &disk, |op| op.write(files[0], 0, b"C")).unwrap();
    save(&mut home, &mut disk);
    let (superblock, _) = Superblock::read(&disk.page(0), 4000).unwrap();
    let root = disk.page(superblock.root.block);
    let count = node::count(&root);
    assert!(superblock.level == 1 && count > 10);
    disk.lose(node::pointer(&root, count - 3).block, [1; BLOCK]);
    disk.lose(superblock.maps_at, [1; BLOCK]);
    disk.lose(superblock.maps_at + 1, [1; BLOCK]);
    let found = Home::open(&disk, 4000).unwrap();
    let mut home = found.home;
    assert!(home.is_read_only() && found.steps.is_empty());
    let entries = ask(&mut home, &disk, |op| op.list(ROOT, "", 1000)).unwrap();
    assert!(entries.iter().map(|entry| entry.name.clone()).eq((0..300).map(name)));
    let lost = entries.iter().filter(|entry| entry.details.is_none()).count();
    assert!((1..100).contains(&lost), "{lost} files are lost");
    assert_eq!(ask(&mut home, &disk, |op| op.unlink(ROOT, "file000", false)), Err(FsError::ReadOnly));
    assert!(home.seal(1).is_none());
}
