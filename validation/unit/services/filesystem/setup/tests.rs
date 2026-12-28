// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `filesystem::setup`.

use super::*;
use alloc::vec;

const SONG: &[u8] = b"a song";
const PHOTO: &[u8] = b"a photo";

fn samples(files: &[(&'static str, &'static [u8])]) -> Samples {
    Samples::new(files.iter().copied())
}

fn new_home() -> Home {
    Home::format(1000, [1; 16], 0).unwrap().0
}

fn names(home: &mut Setup, path: &[&str]) -> Vec<String> {
    let directory = home.find(path).unwrap().unwrap().0;
    let entries = home.run(|operation| operation.list(directory, "", 100)).unwrap();
    entries.into_iter().map(|entry| entry.name).collect()
}

#[test]
fn a_new_home_gets_what_every_home_has() {
    let mut home = new_home();
    let mut home = Setup::new(&mut home, &NoDisk, 0);
    let samples = samples(&[("samples/Music/song.qoa", SONG), ("bin/init", b"init")]);
    let made = home.prepare(&samples).unwrap();
    assert!(made.is_new && made.has_changed && made.moved.is_empty());
    assert_eq!(names(&mut home, &[]), ["home", "tmp"]);
    assert_eq!(names(&mut home, &["home"]), [".private", "packages", "user"]);
    assert_eq!(names(&mut home, &["tmp"]), [".private"]);
    assert_eq!(names(&mut home, &["home", "user"]), ["Desktop", "Documents", "Music", "Pictures", "Videos"]);
    assert_eq!(home.read(&["home", "user", "Music", "song.qoa"]).unwrap(), SONG);
    // The next start changes nothing.
    let again = home.prepare(&samples).unwrap();
    assert!(!again.is_new && !again.has_changed);
}

/// A sample that was deleted stays deleted, one that was changed stays
/// changed, and one that is new comes.
#[test]
fn samples_come_once() {
    let mut home = new_home();
    let mut home = Setup::new(&mut home, &NoDisk, 0);
    home.prepare(&samples(&[("samples/a", SONG), ("samples/b", SONG)])).unwrap();
    let user = home.find(&["home", "user"]).unwrap().unwrap().0;
    home.run(|operation| operation.unlink(user, "a", false)).unwrap();
    home.write(&["home", "user", "b"], b"mine").unwrap();
    home.write(&["home", "user", "d"], b"mine too").unwrap();
    let later = samples(&[("samples/a", SONG), ("samples/b", SONG), ("samples/c", PHOTO), ("samples/d", PHOTO)]);
    assert!(home.prepare(&later).unwrap().has_changed);
    assert_eq!(home.find(&["home", "user", "a"]), Ok(None));
    for (name, contents) in [("b", &b"mine"[..]), ("c", PHOTO), ("d", b"mine too")] {
        assert_eq!(home.read(&["home", "user", name]).unwrap(), contents);
    }
    // Without its list, or the first account's home, it gets none.
    for path in [&["home", "user"][..], &["home", ".private"]] {
        let (name, above) = path.split_last().unwrap();
        let above = home.find(above).unwrap().unwrap().0;
        home.run(|operation| operation.detach(above, name)).unwrap();
        home.prepare(&samples(&[("samples/e", SONG)])).unwrap();
        assert_eq!(home.find(&["home", "user", "e"]), Ok(None));
    }
}

#[test]
fn nothing_but_the_home_outlives_a_start() {
    let mut home = new_home();
    let mut home = Setup::new(&mut home, &NoDisk, 0);
    home.prepare(&samples(&[])).unwrap();
    home.write(&["tmp", "a", "b"], b"x").unwrap();
    (0..120).for_each(|i| _ = home.write(&[&std::format!("other {i}")], b"x").unwrap());
    home.write(&["home", "alice", "x"], b"x").unwrap();
    assert!(!home.prepare(&samples(&[])).unwrap().has_changed);
    assert_eq!(names(&mut home, &[]), ["home", "tmp"]);
    assert_eq!(names(&mut home, &["tmp"]), [".private"]);
    assert_eq!(home.read(&["home", "alice", "x"]).unwrap(), b"x");
}

/// A file larger than what is written at once.
#[test]
fn large_files_are_written_whole() {
    let mut home = new_home();
    let mut home = Setup::new(&mut home, &NoDisk, 0);
    let contents: Vec<u8> = (0..600_000u32).flat_map(u32::to_le_bytes).collect();
    let object = home.write(&["home", "large"], &contents).unwrap();
    assert!(home.run(|operation| operation.read(object, 0, contents.len() + 1)).unwrap() == contents);
    home.write(&["home", "large"], b"small").unwrap();
    assert_eq!(home.read(&["home", "large"]).unwrap(), b"small");
}

/// A start needs little, which there is on a full disk. A sample that
/// there is no room for comes later, and no part of it before.
#[test]
fn a_full_disk_starts() {
    const LARGE: &[u8] = &[7; 3 * PIECE];
    let mut home = Home::format(2000, [1; 16], 0).unwrap().0;
    let mut home = Setup::new(&mut home, &NoDisk, 0);
    // (One that never had a sample gets none later.)
    home.prepare(&samples(&[("samples/a", SONG)])).unwrap();
    home.write(&["tmp", "a", "b"], b"x").unwrap();
    // Full to the last block that a file may have.
    for size in [50_000, 5000] {
        let mut count = 0;
        let full = loop {
            count += 1;
            if let Err(error) = home.write(&["home", "user", &std::format!("{size} {count}")], &vec![1; size]) {
                break error;
            }
        };
        assert_eq!(full, FsError::NoSpace);
    }
    let later = samples(&[("samples/large", LARGE), ("samples/song", SONG)]);
    assert!(home.home.free() < 10);
    assert!(home.prepare(&later).is_ok());
    assert_eq!(names(&mut home, &["tmp"]), [".private"]);
    assert_eq!(home.find(&["home", "user", "large"]), Ok(None));
    // Once someone made room, it comes.
    for count in 1..100 {
        home.remove(&["home", "user", &std::format!("50000 {count}")]).unwrap();
    }
    while let Some(object) = home.run(|operation| operation.to_clear(0)).unwrap() {
        while !home.run(|operation| operation.clear(object, 100)).unwrap() {}
    }
    (0..3).for_each(|_| _ = home.home.seal(0).map(|_| home.home.durable()));
    assert!(home.prepare(&later).unwrap().has_changed);
    assert!(home.read(&["home", "user", "large"]).unwrap() == LARGE[..PIECE]);
    assert_eq!(home.read(&["home", "user", "song"]).unwrap(), SONG);
}
