// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What programs ask of the files that can be changed, in memory and on a
//! disk that answers in any order.

use alloc::boxed::Box;
use core::cell::Cell;
use core::sync::atomic::{AtomicU32, Ordering};
use std::format;
use std::vec;

use super::*;
use crate::home::Home;
use crate::home::tests::{Rng, SimulatedDisk, each_seed};
use crate::paths;
use crate::samples::Samples;
use crate::setup::{NoDisk, Setup};
use crate::volume::Task;

const MS: u64 = 1_000_000;
/// Local time is so far ahead of UTC.
const AHEAD: i64 = 3_600_000_000_000;

std::thread_local! {
    static CLOCK: Cell<i64> = const { Cell::new(1_000) };
    static MEMORY: Cell<u64> = const { Cell::new(1 << 30) };
}

fn clock() -> i64 {
    CLOCK.replace(CLOCK.get() + 1)
}

fn memory() -> u64 {
    MEMORY.get()
}

type Request<'a> = Box<dyn FnMut(&mut Files, &mut Option<Progress>) -> Attempt<()> + 'a>;

/// The files, and the disks of their volumes.
struct World {
    files: Files,
    disks: Vec<Option<SimulatedDisk>>,
    rng: Rng,
    given: Vec<(usize, u64, Task)>,
    ready: BTreeSet<u64>,
    next: u64,
    now: u64,
    /// How often a request waited.
    waits: usize,
}

/// A volume that is ready for a session, and its disk if it has one.
fn volume(blocks: u64, is_on_disk: bool) -> (Volume, Option<SimulatedDisk>) {
    let (mut home, steps) = Home::format(blocks, [1; 16], 0).unwrap();
    let samples = Samples::new([]);
    if is_on_disk {
        let disk = SimulatedDisk::default();
        Setup::new(&mut home, &disk, 0).prepare(&samples).unwrap();
        return (Volume::new(home, None, steps, 64, clock), Some(disk));
    }
    Setup::new(&mut home, &NoDisk, 0).prepare(&samples).unwrap();
    (Volume::in_memory(home, clock), None)
}

impl World {
    fn new(is_on_disk: bool) -> World {
        let (volume, disk) = volume(20_000, is_on_disk);
        World::of(Files::new(volume, None, clock, memory), vec![disk])
    }

    fn of(files: Files, disks: Vec<Option<SimulatedDisk>>) -> World {
        let (rng, given) = (Rng::new(1), Vec::new());
        World { files, disks, rng, given, ready: BTreeSet::new(), next: 1, now: 0, waits: 0 }
    }

    /// A moment passes: the disks do some of what they were given.
    fn turn(&mut self) {
        self.now += MS;
        for (index, disk) in self.disks.iter_mut().enumerate() {
            let volume = &mut self.files.volumes()[index];
            let more = core::iter::from_fn(|| volume.work(self.now).then_some(())).take(100_000).count();
            assert!(more < 100_000, "what goes on beside the requests never ends");
            while let Some((id, task)) = volume.next_task(self.now) {
                assert!(disk.is_some(), "a volume in memory asks for a disk");
                self.given.push((index, id, task));
            }
        }
        for _ in 0..self.rng.below(4) {
            if self.given.is_empty() {
                break;
            }
            let (index, id, task) = self.given.swap_remove(self.rng.below(self.given.len() as u64) as usize);
            let disk = self.disks[index].as_mut().unwrap();
            let mut bytes = Vec::new();
            match task {
                Task::Read(first, count) => {
                    bytes = (first..first + count as u64).flat_map(|block| disk.page(block)).collect();
                }
                Task::Write(first, pages) => {
                    (first..).zip(&pages).for_each(|(block, page)| disk.write(block, page).unwrap());
                }
                Task::Flush => {
                    let about = disk.begin_flush();
                    disk.end_flush(about, |_| false);
                }
                Task::Discard(first, count) => disk.discard(first, count),
            }
            assert!(self.files.volumes()[index].done(id, Ok(&bytes), self.now));
        }
        for volume in self.files.volumes() {
            self.ready.extend(core::iter::from_fn(|| volume.ready()));
            assert_eq!(volume.take_notices(), []);
        }
    }

    /// Makes a request alone, as often as it has to wait.
    fn ask<T>(&mut self, mut request: impl FnMut(&mut Files) -> Attempt<T>) -> Result<T, FsError> {
        let id = self.next;
        self.next += 1;
        loop {
            self.files.begin(id, self.now, AHEAD);
            match request(&mut self.files) {
                Err(Stop::Wait) => {}
                done => {
                    self.files.end(id);
                    return done.map_err(|stop| match stop {
                        Stop::Failed(error) => error,
                        Stop::Wait => unreachable!(),
                    });
                }
            }
            self.waits += 1;
            let since = self.now;
            while !self.ready.remove(&id) {
                self.turn();
                assert!(self.now < since + 100_000 * MS, "a request waits for ever");
            }
        }
    }

    /// Lets everything finish that no request waits for.
    fn settle(&mut self) {
        for _ in 0..20_000 {
            self.turn();
        }
        assert!(self.given.is_empty());
    }

    // What programs ask for, by path.

    fn open(&mut self, path: &str, flags: u32) -> Result<(Node, Stat), FsError> {
        self.ask(|files| {
            let at = go(files, path, flags & open_flags::EXCLUSIVE == 0)?;
            files.open(&at, flags)
        })
    }

    fn resize(&mut self, file: Node, size: u64) -> Result<(), FsError> {
        self.ask(|files| if files.resize(file, size)? == size { Ok(()) } else { files.go_on_later() })
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), FsError> {
        let mut progress = None;
        self.ask(|files| write_whole(files, path, bytes, &mut progress))
    }

    fn read(&mut self, path: &str) -> Result<Vec<u8>, FsError> {
        self.ask(|files| read_whole(files, path))
    }

    fn stat(&mut self, path: &str) -> Result<Stat, FsError> {
        self.ask(|files| {
            let at = go(files, path, false)?;
            files.stat_at(&at)
        })
    }

    fn make_directory(&mut self, path: &str) -> Result<(), FsError> {
        self.ask(|files| {
            let at = go(files, path, false)?;
            files.make_directory(&at)
        })
    }

    fn make_link(&mut self, path: &str, target: &str) -> Result<(), FsError> {
        self.ask(|files| {
            let at = go(files, path, false)?;
            files.make_link(&at, target)
        })
    }

    fn bind(&mut self, path: &str, id: u64) -> Result<(), FsError> {
        self.ask(|files| {
            let at = go(files, path, false)?;
            files.bind(&at, id)
        })
    }

    fn remove(&mut self, path: &str) -> Result<(), FsError> {
        self.ask(|files| {
            let at = go(files, path, false)?;
            files.remove(&at)
        })
    }

    fn link(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        self.ask(|files| {
            let (from, to) = (go(files, from, false)?, go(files, to, false)?);
            files.link(&from, &to)
        })
    }

    fn rename(&mut self, from: &str, to: &str, replaces: bool) -> Result<(), FsError> {
        self.ask(|files| {
            let (from, to) = (go(files, from, false)?, go(files, to, false)?);
            files.rename(&from, &to, replaces)
        })
    }

    fn copy(&mut self, from: &str, to: &str) -> Result<(), FsError> {
        let mut progress = None;
        self.ask(|files| copy(files, from, to, &mut progress))
    }

    fn sync(&mut self) -> Result<(), FsError> {
        let mut progress = None;
        self.ask(|files| files.sync(&mut progress))
    }

    /// The names in a directory, in pages of `most`, with what they are.
    fn names(&mut self, path: &str, most: usize) -> Vec<String> {
        let (mut all, mut after) = (Vec::new(), String::new());
        loop {
            let (entries, are_last) = self
                .ask(|files| {
                    let at = go(files, path, true)?;
                    let Place::Object { node, .. } = at.place else { return Err(FsError::NotDir.into()) };
                    files.list(node, &after, most)
                })
                .unwrap();
            after = entries.last().map_or(after, |entry| entry.name.clone());
            all.extend(entries.iter().map(|entry| {
                let is = [(entry.is_dir, "/"), (entry.socket, "="), (entry.symlink, "@")];
                format!("{}{}", entry.name, is.iter().find(|(is, _)| *is).map_or("", |(_, mark)| mark))
            }));
            if are_last {
                return all;
            }
        }
    }

    /// Whether something waits to be saved.
    fn is_to_be_saved(&self) -> bool {
        self.files.home().deadline() != u64::MAX
    }
}

fn go(files: &mut Files, path: &str, follows: bool) -> Attempt<Walked> {
    files.walk(&paths::components(path)?, follows, &|_, _| Ok(()))
}

fn write_whole(files: &mut Files, path: &str, bytes: &[u8], progress: &mut Option<Progress>) -> Attempt<()> {
    let at = go(files, path, true)?;
    let mut source = |_: &mut Files, at: u64, count| Ok(bytes[at as usize..at as usize + count].to_vec());
    files.write_whole(&at, bytes.len() as u64, &mut source, progress)
}

fn copy(files: &mut Files, from: &str, to: &str, progress: &mut Option<Progress>) -> Attempt<()> {
    let (from, to) = (go(files, from, true)?, go(files, to, true)?);
    files.copy(&from, &to, progress)
}

fn read_whole(files: &mut Files, path: &str) -> Attempt<Vec<u8>> {
    match go(files, path, true)?.place {
        Place::Object { node, kind: Kind::File, .. } => files.read(node, 0, usize::MAX >> 1),
        Place::Free { .. } => Err(FsError::NotFound.into()),
        _ => Err(FsError::Invalid.into()),
    }
}

/// Runs a test on files in memory, and on a disk.
fn on_both(test: impl Fn(&mut World)) {
    for is_on_disk in [false, true] {
        test(&mut World::new(is_on_disk));
    }
}

const CREATE: u32 = open_flags::WRITE | open_flags::CREATE;

#[test]
fn files_open_as_asked() {
    on_both(|world| {
        assert_eq!(world.open("/tmp/new", open_flags::READ), Err(FsError::NotFound));
        assert_eq!(world.open("/tmp/no/new", CREATE), Err(FsError::NotFound));
        let (new, stat) = world.open("/tmp/new", CREATE).unwrap();
        assert_eq!((stat.size, stat.inode, stat.device, stat.links), (0, new.object, device::RAM, 1));
        world.ask(|files| files.write(new, 0, false, b"contents")).unwrap();
        // Others that open it have the same file.
        let (same, stat) = world.open("/tmp/new", CREATE).unwrap();
        assert_eq!((same, stat.size), (new, 8));
        assert_eq!(world.open("/tmp/new", CREATE | open_flags::EXCLUSIVE), Err(FsError::Exists));
        let (_, stat) = world.open("/tmp/new", open_flags::WRITE | open_flags::TRUNCATE).unwrap();
        assert_eq!(stat.size, 0);
        assert_eq!(world.open("/tmp", open_flags::READ), Err(FsError::IsDir));
        world.bind("/tmp/socket", 5).unwrap();
        assert_eq!(world.open("/tmp/socket", CREATE), Err(FsError::IsSocket));
        assert_eq!(world.open("/tmp/socket", CREATE | open_flags::EXCLUSIVE), Err(FsError::Exists));
        // A link that leads nowhere has its file made, and none if it is to
        // be new.
        world.make_link("/tmp/link", "made").unwrap();
        assert_eq!(world.open("/tmp/link", CREATE | open_flags::EXCLUSIVE), Err(FsError::Exists));
        assert_eq!(world.open("/tmp/link", open_flags::READ), Err(FsError::NotFound));
        world.open("/tmp/link", CREATE).unwrap();
        assert_eq!(world.names("/tmp", 2), [".private/", "link@", "made", "new", "socket="]);
    });
}

/// An open file stays until the last that has it open closes it.
#[test]
fn an_open_file_outlives_its_name() {
    on_both(|world| {
        world.write("/tmp/file", b"contents").unwrap();
        let (file, _) = world.open("/tmp/file", open_flags::READ).unwrap();
        let (again, _) = world.open("/tmp/file", open_flags::READ).unwrap();
        world.remove("/tmp/file").unwrap();
        assert_eq!(world.read("/tmp/file"), Err(FsError::NotFound));
        assert!(!world.files.release(again));
        world.settle();
        assert_eq!(world.ask(|files| files.read(file, 0, 100)).unwrap(), b"contents");
        assert_eq!(world.ask(|files| files.stat(file)).unwrap().links, 0);
        assert!(world.files.release(file));
        world.settle();
        assert!(world.ask(|files| files.read(file, 0, 100)).is_err());
    });
}

/// Writes go where they are told to, those that append to the end.
#[test]
fn writes_say_where_they_went() {
    on_both(|world| {
        let (file, _) = world.open("/tmp/file", CREATE).unwrap();
        assert_eq!(world.ask(|files| files.write(file, 2, false, b"cd")), Ok(2));
        assert_eq!(world.ask(|files| files.write(file, 0, true, b"ef")), Ok(4));
        assert_eq!(world.read("/tmp/file").unwrap(), b"\0\0cdef");
        world.resize(file, 3).unwrap();
        assert_eq!(world.read("/tmp/file").unwrap(), b"\0\0c");
        assert_eq!(world.ask(|files| files.write(file, u64::MAX, false, b"x")), Err(FsError::NoSpace));
    });
}

/// A file with contents in many places is cut in many steps, each of which
/// says how long it leaves the file.
#[test]
fn long_files_are_cut_in_turns() {
    let mut world = World::new(true);
    let (file, _) = world.open("/home/user/file", CREATE).unwrap();
    for piece in 0..2 * RUNS as u64 {
        world.ask(|files| files.write(file, piece * 3 * BLOCK as u64, false, b"x")).unwrap();
    }
    let mut turns = Vec::new();
    let cut = world.ask(|files| {
        let now = files.resize(file, 1)?;
        turns.push(now);
        assert_eq!(files.stat(file)?.size, now);
        if now == 1 { Ok(()) } else { files.go_on_later() }
    });
    assert_eq!(cut, Ok(()));
    assert!(turns.len() > 1 && turns.is_sorted_by(|before, after| before > after), "{turns:?}");
    assert_eq!(world.read("/home/user/file").unwrap(), b"x");
}

#[test]
fn sockets_have_names_like_files() {
    on_both(|world| {
        world.make_directory("/tmp/a").unwrap();
        world.write("/tmp/a/file", b"x").unwrap();
        for (path, id) in [("/tmp/a/s1", 1), ("/tmp/a/early", 2), ("/tmp/a/z", 3)] {
            world.bind(path, id).unwrap();
            assert_eq!(world.bind(path, 9), Err(FsError::Exists));
        }
        assert_eq!(world.bind("/tmp/a/file", 9), Err(FsError::Exists));
        assert_eq!(world.bind("/tmp/b/s", 9), Err(FsError::NotFound));
        for most in 1..6 {
            assert_eq!(world.names("/tmp/a", most), ["early=", "file", "s1=", "z="], "{most}");
        }
        let stat = world.stat("/tmp/a/s1").unwrap();
        assert_eq!((stat.socket, stat.links, stat.mode, stat.owner), (true, 1, 0o755, 1000));
        assert_ne!(stat.inode, world.stat("/tmp/a/z").unwrap().inode);
        assert_eq!(world.stat("/tmp/a").unwrap().size, 4);
        // What is said of one is kept with it.
        let changes = Attributes { mode: Some(0o600), owner: None, group: Some(7) };
        let set = |files: &mut Files| {
            let at = go(files, "/tmp/a/s1", true)?;
            files.set_attributes_at(&at, changes)?;
            files.set_modified_at(&at, 5_000 + AHEAD as u64)
        };
        world.ask(set).unwrap();
        let stat = world.stat("/tmp/a/s1").unwrap();
        assert_eq!((stat.mode, stat.owner, stat.group, stat.modified), (0o600, 1000, 7, 5_000 + AHEAD as u64));

        // A file takes the place of a socket, and a socket that of a file.
        assert_eq!(world.rename("/tmp/a/file", "/tmp/a/z", false), Err(FsError::Exists));
        assert_eq!(world.rename("/tmp/a", "/tmp/a/z", true), Err(FsError::NotDir));
        world.rename("/tmp/a/file", "/tmp/a/z", true).unwrap();
        assert_eq!(world.files.take_unlinked(), [3]);
        assert_eq!(world.rename("/tmp/a/s1", "/tmp/a/z", false), Err(FsError::Exists));
        assert_eq!(world.rename("/tmp/a/s1", "/tmp/.private", true), Err(FsError::IsDir));
        world.rename("/tmp/a/s1", "/tmp/a/z", true).unwrap();
        assert_eq!(world.names("/tmp/a", 9), ["early=", "z="]);
        assert_eq!(world.stat("/tmp/a/z").unwrap().mode, 0o600);
        world.rename("/tmp/a/early", "/tmp/a/z", true).unwrap();
        assert_eq!(world.files.take_unlinked(), [1]);
        assert_eq!(world.rename("/tmp/a/early", "/tmp/a/y", true), Err(FsError::NotFound));

        // A directory that has one is not empty, and takes it with it.
        assert_eq!(world.remove("/tmp/a"), Err(FsError::NotEmpty));
        world.make_directory("/tmp/b").unwrap();
        assert_eq!(world.rename("/tmp/b", "/tmp/a", true), Err(FsError::NotEmpty));
        world.rename("/tmp/a", "/tmp/b", true).unwrap();
        assert_eq!(world.names("/tmp/b", 9), ["z="]);
        assert_eq!(world.link("/tmp/b/z", "/tmp/b/y"), Err(FsError::Denied));
        world.remove("/tmp/b/z").unwrap();
        assert_eq!(world.files.take_unlinked(), [2]);
        world.remove("/tmp/b").unwrap();
        assert!(world.files.sockets.is_empty());
    });
}

/// Times are kept in UTC, and told in local time. One that is not known
/// stays so.
#[test]
fn times_are_told_in_local_time() {
    on_both(|world| {
        world.write("/home/user/file", b"x").unwrap();
        let now = CLOCK.get() as u64 + AHEAD as u64;
        let stat = world.stat("/home/user/file").unwrap();
        for time in [stat.modified, stat.changed, stat.created] {
            assert!((now - 100_000..=now).contains(&time), "{time} and {now}");
        }
        let set = |time| {
            move |files: &mut Files| {
                let at = go(files, "/home/user/file", true)?;
                files.set_modified_at(&at, time)
            }
        };
        world.ask(set(AHEAD as u64 + 77)).unwrap();
        assert_eq!(world.stat("/home/user/file").unwrap().modified, AHEAD as u64 + 77);
        // The file itself holds UTC: seen from another place it is another
        // time.
        world.files.begin(world.next, world.now, 0);
        assert_eq!(world.files.local(77), 77);
        assert_eq!(world.files.local(-5), 0);
        world.ask(set(0)).unwrap();
        assert!(world.stat("/home/user/file").unwrap().modified >= now);
    });
}

/// A read of more than stays in memory comes to its end, though what came for
/// it leaves memory as others go on.
#[test]
fn a_long_read_has_its_end_among_others() {
    let mut world = World::new(true);
    let bytes = vec![5; 300 * BLOCK];
    world.write("/home/user/file", &bytes).unwrap();
    world.sync().unwrap();
    world.settle();
    let (id, mut turns) = (1_000, 0);
    let read = loop {
        world.files.begin(id, world.now, AHEAD);
        match read_whole(&mut world.files, "/home/user/file") {
            Err(Stop::Wait) => {}
            done => break done.map_err(|_| "it failed").unwrap(),
        }
        while !world.ready.remove(&id) {
            world.turn();
            world.stat("/home/user").unwrap();
            turns += 1;
            assert!(turns < 200, "it goes on for ever");
        }
    };
    assert_eq!(read, bytes);
}

/// Long contents are written in turns, and nobody sees a part of them.
#[test]
fn long_contents_take_their_place_at_once() {
    on_both(|world| {
        let room = |world: &mut World| world.files.volumes()[0].home().free() + world.files.volumes()[0].home().held();
        world.settle();
        let before = room(world);
        let (old, new) = (vec![1; 3 * PIECE + 5], vec![2; 2 * PIECE + 9]);
        world.write("/home/user/file", &old).unwrap();
        assert!(world.waits > 3, "others have no turn");
        let mut progress = None;
        for _ in 0..2 {
            // (A request that others go on after, as another makes it.)
            world.files.begin(1_000, world.now, AHEAD);
            while let Err(Stop::Wait) = write_whole(&mut world.files, "/home/user/file", &new, &mut progress) {
                if matches!(progress, Some(Progress::Writing { done, .. }) if done > PIECE as u64) {
                    break;
                }
                while !world.ready.remove(&1_000) {
                    world.turn();
                }
                world.files.begin(1_000, world.now, AHEAD);
            }
            assert_eq!(world.read("/home/user/file").unwrap(), old);
            // Given up, it leaves nothing.
            world.files.end(1_000);
            world.files.abandon(progress.take());
            world.ready.clear();
        }
        world.write("/home/user/file", &new).unwrap();
        assert_eq!(world.read("/home/user/file").unwrap(), new);
        world.remove("/home/user/file").unwrap();
        world.sync().unwrap();
        world.settle();
        world.sync().unwrap();
        world.settle();
        let lost = before.saturating_sub(room(world));
        assert!(lost < 20, "{lost} blocks were lost");
    });
}

/// Memory that has a file's contents keeps them when the file is given
/// others, whole, and they go with the last of it. What is written into the
/// file is written into the same contents.
#[test]
fn who_maps_a_file_keeps_its_contents() {
    on_both(|world| {
        let room = |world: &mut World| world.files.volumes()[0].home().free() + world.files.volumes()[0].home().held();
        world.settle();
        let before = room(world);
        for (old, new) in [(100, 2 * PIECE + 9), (3 * PIECE + 5, 60), (9, 0), (0, 10)] {
            let (old, new) = (vec![1; old], vec![2; new]);
            world.write("/home/user/file", &old).unwrap();
            let (node, _) = world.open("/home/user/file", open_flags::READ).unwrap();
            world.files.map(node);
            world.files.map(node);
            assert!(!world.files.release(node));
            // The same file, written into: there is nothing to keep.
            world.ask(|files| files.write(node, 0, false, b"")).unwrap();
            assert_eq!(world.files.take_kept(), []);

            world.write("/home/user/file", &new).unwrap();
            assert_eq!(world.read("/home/user/file").unwrap(), new);
            let kept = world.files.take_kept();
            let &[(of, kept)] = &kept[..] else { panic!("kept: {kept:?}") };
            assert_eq!((of, world.stat("/home/user/file").unwrap().inode), (node, node.object));
            // The memory has the old contents, and no hold on the new.
            world.files.map(kept);
            world.files.release(kept);
            assert!(!world.files.unmap(node));
            assert!(world.files.unmap(node));
            world.settle();
            assert_eq!(world.ask(|files| files.read(kept, 0, usize::MAX >> 1)).unwrap(), old);
            // The next contents are not its concern.
            world.write("/home/user/file", b"others").unwrap();
            assert_eq!(world.files.take_kept(), []);
            assert_eq!(world.ask(|files| files.read(kept, 0, usize::MAX >> 1)).unwrap(), old);
            assert!(world.files.unmap(kept));
            world.settle();
            assert_eq!(world.ask(|files| files.stat(kept)).err(), Some(FsError::NotFound));
        }
        world.remove("/home/user/file").unwrap();
        world.sync().unwrap();
        world.settle();
        world.sync().unwrap();
        world.settle();
        let lost = before.saturating_sub(room(world));
        assert!(lost < 20, "{lost} blocks were lost");
    });
}

/// A copy shares its contents, and one of a file that changes all the time
/// comes to an end too.
#[test]
fn copies_are_whole() {
    on_both(|world| {
        let bytes = vec![7; 3 * PIECE + 1];
        world.write("/home/user/file", &bytes).unwrap();
        let free = |world: &mut World| world.files.volumes()[0].home().free();
        let before = free(world);
        world.copy("/home/user/file", "/tmp/copy").unwrap();
        assert!(before - free(world) < 100, "a copy takes room");
        assert_eq!(world.read("/tmp/copy").unwrap(), bytes);
        assert_eq!(world.copy("/home/user/file", "/tmp/copy"), Err(FsError::Exists));
        assert_eq!(world.copy("/home/user/none", "/tmp/other"), Err(FsError::NotFound));
        assert_eq!(world.copy("/home/user", "/tmp/other"), Err(FsError::IsDir));

        // One with many runs, which changes at every turn.
        let (file, _) = world.open("/tmp/runs", CREATE).unwrap();
        for piece in 0..3 * RUNS as u64 {
            world.ask(|files| files.write(file, piece * 2 * BLOCK as u64, false, b"x")).unwrap();
        }
        let (id, mut progress, mut turns) = (2_000, None, 0);
        loop {
            world.files.begin(id, world.now, AHEAD);
            match copy(&mut world.files, "/tmp/runs", "/tmp/copied", &mut progress) {
                Err(Stop::Wait) => {}
                done => break done.map_err(|_| "it failed").unwrap(),
            }
            turns += 1;
            assert!(turns < 1_000, "it goes on for ever");
            while !world.ready.remove(&id) {
                world.turn();
            }
            let at = turns % 7 * BLOCK as u64 * 2 + 1;
            world.ask(|files| files.write(file, at, false, b"y")).unwrap();
        }
        world.files.end(id);
        let (is, size) = (world.read("/tmp/copied").unwrap(), world.stat("/tmp/runs").unwrap().size);
        assert_eq!(is.len() as u64, size);
        assert!(is.iter().step_by(2 * BLOCK).all(|byte| *byte == b'x'));
    });
}

/// A copy is of the file that its name led to as it began, whatever has that
/// name since.
#[test]
fn a_copy_is_of_one_file() {
    on_both(|world| {
        for (name, byte) in [("one", b"1"), ("other", b"2")] {
            let (file, _) = world.open(&format!("/tmp/{name}"), CREATE).unwrap();
            for piece in 0..3 * RUNS as u64 {
                world.ask(|files| files.write(file, piece * 2 * BLOCK as u64, false, byte)).unwrap();
            }
        }
        let (id, mut progress, mut turns) = (2_000, None, 0);
        loop {
            world.files.begin(id, world.now, AHEAD);
            match copy(&mut world.files, "/tmp/one", "/tmp/copied", &mut progress) {
                Err(Stop::Wait) => {}
                done => break done.map_err(|_| "it failed").unwrap(),
            }
            turns += 1;
            while !world.ready.remove(&id) {
                world.turn();
            }
            if progress.is_some() && world.stat("/tmp/other").is_ok() {
                let replaces = |files: &mut Files| {
                    let (from, to) = (go(files, "/tmp/other", false)?, go(files, "/tmp/one", false)?);
                    files.rename(&from, &to, true)
                };
                world.ask(replaces).unwrap();
            }
        }
        world.files.end(id);
        assert!(turns > 1 && world.stat("/tmp/other").is_err());
        let copied = world.read("/tmp/copied").unwrap();
        assert!(copied.iter().step_by(2 * BLOCK).all(|byte| *byte == b'1'));
    });
}

/// What changed in `/home` is saved soon. What changed elsewhere is not
/// worth it, until it is there too.
#[test]
fn changes_in_home_alone_are_saved() {
    let mut world = World::new(true);
    let is_saved = |world: &mut World, what: &str, expected: bool| {
        assert_eq!(world.is_to_be_saved(), expected, "{what}");
        world.sync().unwrap();
        assert!(!world.is_to_be_saved(), "{what}, after a save");
    };
    world.settle();
    world.write("/tmp/file", b"x").unwrap();
    world.make_directory("/tmp/directory").unwrap();
    is_saved(&mut world, "files in /tmp", false);
    world.write("/home/user/file", b"x").unwrap();
    is_saved(&mut world, "a file in /home", true);

    // Open files, by where they were opened.
    let (temporary, _) = world.open("/tmp/directory/open", CREATE).unwrap();
    let (kept, _) = world.open("/home/user/file", open_flags::WRITE).unwrap();
    is_saved(&mut world, "opened files", false);
    world.ask(|files| files.write(temporary, 0, false, b"y")).unwrap();
    world.resize(temporary, 5).unwrap();
    world.ask(|files| files.set_modified(temporary, 5)).unwrap();
    is_saved(&mut world, "an open file of /tmp", false);
    world.ask(|files| files.write(kept, 0, false, b"y")).unwrap();
    is_saved(&mut world, "an open file of /home", true);
    for (path, expected) in [("/tmp/file", false), ("/home/user/file", true)] {
        world.open(path, open_flags::WRITE | open_flags::TRUNCATE).unwrap();
        is_saved(&mut world, "a file emptied as it is opened", expected);
    }

    // It moves into /home with its directory, open as it is.
    world.rename("/tmp/directory", "/home/user/directory", false).unwrap();
    is_saved(&mut world, "a move into /home", true);
    world.ask(|files| files.write(temporary, 0, false, b"z")).unwrap();
    is_saved(&mut world, "what moved there", true);
    let (moved, _) = world.open("/tmp/moved", CREATE).unwrap();
    world.rename("/tmp/moved", "/home/user/moved", false).unwrap();
    is_saved(&mut world, "a file that moves there", true);
    world.ask(|files| files.write(moved, 0, false, b"z")).unwrap();
    is_saved(&mut world, "an open file that moved there", true);

    // One gets a second name there, and is changed by its first.
    let (linked, _) = world.open("/tmp/file", open_flags::WRITE).unwrap();
    world.link("/tmp/file", "/home/user/linked").unwrap();
    is_saved(&mut world, "a second name", true);
    world.ask(|files| files.write(linked, 0, false, b"z")).unwrap();
    is_saved(&mut world, "an open file with a name there", true);
    world.write("/tmp/file", b"w").unwrap();
    is_saved(&mut world, "by its name in /tmp", true);
    world.remove("/home/user/linked").unwrap();
    is_saved(&mut world, "a file removed", true);
    world.write("/tmp/file", b"v").unwrap();
    is_saved(&mut world, "a file in /tmp again", false);
}

/// A home that cannot be changed is shown where it belongs, with everything
/// else in memory.
#[test]
fn a_home_that_can_only_be_read_is_apart() {
    let (mut home, steps) = Home::format(1_000, [1; 16], 0).unwrap();
    let mut disk = SimulatedDisk::default();
    steps.iter().for_each(|step| disk.apply(step).unwrap());
    let mut setup = Setup::new(&mut home, &disk, 0);
    setup.write(&["home", "alice", "notes"], &[3; 9000]).unwrap();
    let directory = setup.find(&["home"]).unwrap().unwrap().0;
    let steps = home.seal(1).unwrap();
    steps.iter().for_each(|step| disk.apply(step).unwrap());
    home.only_read();
    let (first, _) = volume(1_000, false);
    let second = Volume::new(home, None, Vec::new(), 64, clock);
    let mut world = World::of(Files::new(first, Some((second, directory)), clock, memory), vec![None, Some(disk)]);

    assert_eq!(world.names("/", 9), ["home/", "tmp/"]);
    assert_eq!(world.names("/home", 9), ["alice/"]);
    assert_eq!(world.read("/home/alice/notes").unwrap(), [3; 9000]);
    let stat = world.stat("/home/alice/notes").unwrap();
    assert_eq!((stat.device, stat.read_only, stat.mode & 0o222), (device::HOME, true, 0));
    let (listed, _) = world.ask(|files| files.list(TOP, "", 9)).unwrap();
    assert_eq!((listed[0].inode, listed[0].size), (directory, 1));
    world.write("/tmp/file", b"x").unwrap();
    assert_eq!(world.write("/home/alice/new", b"x"), Err(FsError::ReadOnly));
    assert_eq!(world.open("/home/alice/notes", CREATE), Err(FsError::ReadOnly));
    assert_eq!(world.make_directory("/home/new"), Err(FsError::ReadOnly));
    assert_eq!(world.bind("/home/new", 3), Err(FsError::ReadOnly));
    assert_eq!(world.remove("/home/alice/notes"), Err(FsError::ReadOnly));
    assert_eq!(world.rename("/home/alice/notes", "/home/alice/new", true), Err(FsError::ReadOnly));
    assert_eq!(world.rename("/home/alice/notes", "/tmp/new", true), Err(FsError::CrossDevice));
    assert_eq!(world.link("/home/alice/notes", "/tmp/new"), Err(FsError::CrossDevice));
    world.copy("/home/alice/notes", "/tmp/copy").unwrap();
    assert_eq!(world.read("/tmp/copy").unwrap(), [3; 9000]);
    world.sync().unwrap();
}

/// Files in memory take no more than there is, and those on a disk no more
/// than it has.
#[test]
fn there_is_room_or_nothing_changes() {
    on_both(|world| {
        let at = |world: &mut World| world.ask(|files| go(files, "/tmp", true)).unwrap();
        let place = at(world);
        let (total, used) = world.files.space(&place);
        assert!(total > used, "{total} and {used}");
        let mut asked = 0;
        let mut source = |_: &mut Files, _, count| {
            asked += 1;
            Ok(vec![0; count])
        };
        let mut progress = None;
        let error = world.ask(|files| {
            let at = go(files, "/tmp/large", true)?;
            files.write_whole(&at, total - used + 1, &mut source, &mut progress)
        });
        assert_eq!((error, asked), (Err(FsError::NoSpace), 0));
        assert_eq!(world.stat("/tmp/large"), Err(FsError::NotFound));
    });
    // What was removed is free at once for whoever asks, though it takes
    // two saves until others can have it.
    let mut world = World::new(true);
    let used = |world: &mut World| {
        let place = world.ask(|files| go(files, "/home", true)).unwrap();
        world.files.space(&place).1
    };
    let before = used(&mut world);
    world.write("/home/user/large", &[1; 1 << 20]).unwrap();
    world.sync().unwrap();
    assert!(used(&mut world) >= before + (1 << 20));
    world.remove("/home/user/large").unwrap();
    world.settle();
    assert!(used(&mut world) < before + (1 << 17), "{} and {before}", used(&mut world));

    let mut world = World::new(false);
    MEMORY.set(100_000);
    let (file, _) = world.open("/tmp/file", CREATE).unwrap();
    assert_eq!(world.ask(|files| files.write(file, 0, false, &[1; 50_000])), Err(FsError::NoSpace));
    assert_eq!(world.write("/tmp/file", &[1; 50_000]), Err(FsError::NoSpace));
    MEMORY.set(1 << 30);
    world.write("/tmp/file", &[1; 50_000]).unwrap();
    // The names of sockets are in memory wherever they are.
    on_both(|world| {
        MEMORY.set(0);
        assert_eq!(world.bind("/home/user/socket", 1), Err(FsError::NoSpace));
        MEMORY.set(1 << 30);
        world.bind("/home/user/socket", 1).unwrap();
    });
}

/// A file's contents that say whose they are: it is that long, and has
/// nothing else in it.
fn marked(mark: u64) -> Vec<u8> {
    vec![mark as u8 | 1; (mark % 5 * PIECE as u64 / 2 + mark % 7 * 900) as usize]
}

/// Programs write, copy, move and remove whole files at the same time, long
/// ones and short ones: whoever reads one has all of what someone wrote, and
/// what was given up leaves nothing.
#[test]
fn whole_files_stay_whole_among_others() {
    static READS: AtomicU32 = AtomicU32::new(0);
    static GIVEN_UP: AtomicU32 = AtomicU32::new(0);
    fn run(seed: u64) -> Result<(), String> {
        let mut world = World::new(seed.is_multiple_of(2));
        world.rng = Rng::new(seed);
        let paths = ["/home/user/a", "/home/user/b", "/tmp/a", "/tmp/b"];
        let mut programs: BTreeMap<u64, (Request, Option<Progress>)> = BTreeMap::new();
        let (mut begun, mut reads, mut given_up) = (0, 0, 0);
        let free = |world: &mut World| {
            let home = world.files.volumes()[0].home();
            home.free() + home.held()
        };
        world.settle();
        let at_first = free(&mut world);
        while begun < 60 || !programs.is_empty() {
            if begun < 60 && programs.len() < 5 {
                begun += 1;
                let mut path = || paths[world.rng.below(paths.len() as u64) as usize];
                let (from, to) = (path(), path());
                let mark = world.rng.below(1 << 20);
                let what = world.rng.below(10);
                let request: Request = match what {
                    0..4 => {
                        let bytes = marked(mark);
                        Box::new(move |files, progress| write_whole(files, to, &bytes, progress))
                    }
                    4..6 => Box::new(move |files, progress| copy(files, from, to, progress)),
                    6 => Box::new(move |files, _| {
                        let (from, to) = (go(files, from, false)?, go(files, to, false)?);
                        files.rename(&from, &to, true)
                    }),
                    7 => Box::new(move |files, _| {
                        let at = go(files, to, false)?;
                        files.remove(&at)
                    }),
                    8 => Box::new(move |files, progress| files.sync(progress)),
                    _ => {
                        reads += 1;
                        Box::new(move |files, _| {
                            let bytes = read_whole(files, to)?;
                            let is_whole = bytes.iter().all(|byte| *byte == bytes[0]);
                            assert!(is_whole, "{to} has parts of two files");
                            let sizes = |mark: u64| marked(mark).len();
                            assert!((0..35).any(|mark| sizes(mark) == bytes.len()), "{to} is {} long", bytes.len());
                            Ok(())
                        })
                    }
                };
                world.ready.insert(world.next);
                programs.insert(world.next, (request, None));
                world.next += 1;
            }
            world.turn();
            let ready: Vec<u64> = world.ready.iter().copied().collect();
            for id in ready {
                world.ready.remove(&id);
                let Some((request, progress)) = programs.get_mut(&id) else {
                    return Err(format!("{id} is ready after its end"));
                };
                world.files.begin(id, world.now, AHEAD);
                let is_given_up = match request(&mut world.files, progress) {
                    Err(Stop::Wait) => world.rng.chance(2),
                    Err(Stop::Failed(FsError::NotFound | FsError::Exists)) | Ok(()) => true,
                    Err(Stop::Failed(error)) => return Err(format!("a request failed: {error:?}")),
                };
                if is_given_up {
                    given_up += u32::from(progress.is_some());
                    let progress = progress.take();
                    world.files.abandon(progress);
                    world.files.end(id);
                    programs.remove(&id);
                }
            }
            // One that was given up may have been ready again.
            world.ready.retain(|id| programs.contains_key(id));
            if world.now > 1_000_000 * MS {
                return Err(format!("{} requests never end", programs.len()));
            }
        }
        for path in paths {
            let _ = world.remove(path);
        }
        world.sync().map_err(|error| format!("{error:?}"))?;
        world.settle();
        READS.fetch_add(reads, Ordering::Relaxed);
        GIVEN_UP.fetch_add(given_up, Ordering::Relaxed);
        // What was let go is free: nothing that has no name is left.
        let lost = at_first.saturating_sub(free(&mut world));
        if lost > 20 { Err(format!("{lost} blocks were lost")) } else { Ok(()) }
    }
    assert_eq!(each_seed(0..60, run), Vec::<String>::new());
    assert!(READS.load(Ordering::Relaxed) > 100 && GIVEN_UP.load(Ordering::Relaxed) > 100);
}
