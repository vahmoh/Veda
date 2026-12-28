// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `filesystem::shared_memory`.

use super::*;
use alloc::format;
use core::sync::atomic::{AtomicU64, Ordering};

/// A clock that moves on a nanosecond every time it is read.
fn clock() -> u64 {
    static NOW: AtomicU64 = AtomicU64::new(1_000);
    NOW.fetch_add(1, Ordering::Relaxed)
}

/// Memory in pages, as a VMO holds it, which counts what was written
/// to it.
#[derive(Default)]
struct Pages {
    bytes: Vec<u8>,
    written: usize,
}

impl Memory for Pages {
    fn reserve(&mut self, len: u64) -> Result<(), FsError> {
        let len = (len as usize).next_multiple_of(4096);
        if len > self.bytes.len() {
            self.bytes.resize(len, 0);
        }
        Ok(())
    }

    fn read(&self, offset: u64, buf: &mut [u8]) -> Result<(), FsError> {
        let at = offset as usize;
        buf.copy_from_slice(self.bytes.get(at..at + buf.len()).ok_or(FsError::Io)?);
        Ok(())
    }

    fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), FsError> {
        let at = offset as usize;
        self.bytes.get_mut(at..at + data.len()).ok_or(FsError::Io)?.copy_from_slice(data);
        self.written += data.len();
        Ok(())
    }
}

const RW: u32 = open_flags::READ | open_flags::WRITE;
const CREATE: u32 = RW | open_flags::CREATE;

fn memory() -> Result<Pages, FsError> {
    Ok(Pages::default())
}

/// Opens (or makes) `/dev/shm/<name>`, held as an open file holds it.
fn open(shm: &mut Shm<Pages>, name: &str, flags: u32) -> Result<Id, FsError> {
    let id = shm.open(&[name], flags, memory)?;
    shm.hold(id);
    Ok(id)
}

fn names(shm: &Shm<Pages>) -> Vec<String> {
    shm.entries_after("").map(|e| e.name).collect()
}

#[test]
fn objects_are_made_written_and_read() {
    let mut shm = Shm::new(clock);
    assert_eq!(shm.stat(None).unwrap().size, 0);
    let id = open(&mut shm, "data", CREATE).unwrap();
    let st = shm.stat(Some(id)).unwrap();
    assert_eq!((st.size, st.is_dir, st.inode, st.device), (0, false, id, device::SHM));
    assert_eq!(shm.write(id, 0, false, b"hello").unwrap(), 0);
    assert_eq!(shm.write(id, 5, false, b" world").unwrap(), 5);
    assert_eq!(shm.read(id, 0, 100).unwrap(), b"hello world");
    assert_eq!(shm.read(id, 6, 3).unwrap(), b"wor");
    assert_eq!(shm.read(id, 50, 3).unwrap(), b"");
    // Appending writes at the end, whatever the offset.
    assert_eq!(shm.write(id, 0, true, b"!").unwrap(), 11);
    assert_eq!(shm.size(id).unwrap(), 12);
    // The directory lists it, with its size and inode.
    let dir = shm.stat(None).unwrap();
    assert!(dir.is_dir && dir.size == 1 && dir.inode == DIR);
    let e = shm.entries_after("").next().unwrap();
    assert_eq!((e.name.as_str(), e.size, e.inode, e.is_dir), ("data", 12, id, false));
    // Opened again by its name, it is the same object.
    assert_eq!(open(&mut shm, "data", RW), Ok(id));
}

#[test]
fn paths_and_flags_are_as_for_files() {
    let mut shm = Shm::new(clock);
    assert_eq!(shm.open(&["none"], RW, memory), Err(FsError::NotFound));
    let id = open(&mut shm, "x", CREATE | open_flags::EXCLUSIVE).unwrap();
    assert_eq!(shm.open(&["x"], CREATE | open_flags::EXCLUSIVE, memory), Err(FsError::Exists));
    assert_eq!(shm.open(&[], RW, memory), Err(FsError::IsDir));
    // There are no directories in it.
    assert_eq!(shm.open(&["x", "y"], CREATE, memory), Err(FsError::NotDir));
    assert_eq!(shm.open(&["none", "y"], CREATE, memory), Err(FsError::NotFound));
    assert_eq!(shm.find(&["x"]), Ok(Some(id)));
    assert_eq!(shm.find(&[]), Ok(None));
    assert_eq!(shm.find(&["x", "y"]), Err(FsError::NotDir));
    // Truncating on opening empties it.
    shm.write(id, 0, false, b"contents").unwrap();
    open(&mut shm, "x", RW | open_flags::TRUNCATE).unwrap();
    assert_eq!(shm.size(id).unwrap(), 0);
}

#[test]
fn what_an_object_loses_reads_as_zeros() {
    let mut shm = Shm::new(clock);
    let id = open(&mut shm, "x", CREATE).unwrap();
    shm.write(id, 0, false, b"0123456789").unwrap();
    shm.truncate(id, 4).unwrap();
    assert_eq!(shm.read(id, 0, 100).unwrap(), b"0123");
    shm.truncate(id, 8).unwrap();
    assert_eq!(shm.read(id, 0, 100).unwrap(), b"0123\0\0\0\0");
    // Growing it writes nothing.
    let written = shm.objects[&id].memory.written;
    shm.truncate(id, 1 << 20).unwrap();
    assert_eq!(shm.objects[&id].memory.written, written);
    assert_eq!(shm.size(id).unwrap(), 1 << 20);
    assert!(shm.read(id, 8, 1 << 20).unwrap().iter().all(|&b| b == 0));
}

#[test]
fn objects_grow_to_the_largest_file_alone() {
    let mut shm = Shm::new(clock);
    let id = open(&mut shm, "x", CREATE).unwrap();
    assert_eq!(shm.truncate(id, MAX_SIZE + 1), Err(FsError::NoSpace));
    assert_eq!(shm.write(id, MAX_SIZE, false, b"x"), Err(FsError::NoSpace));
    assert_eq!(shm.write(id, u64::MAX, false, b"x"), Err(FsError::NoSpace));
    assert_eq!(shm.size(id).unwrap(), 0);
}

#[test]
fn mapping_reaches_past_the_size() {
    let mut shm = Shm::new(clock);
    let id = open(&mut shm, "sem", CREATE).unwrap();
    shm.write(id, 0, false, &[7; 32]).unwrap();
    // A page mapped, to hold 32 bytes.
    assert_eq!(shm.memory(id, 4096).unwrap().bytes.len(), 4096);
    assert_eq!(shm.size(id).unwrap(), 32);
    assert_eq!(shm.memory(id, 4 << 30).err(), Some(FsError::NoSpace));
}

#[test]
fn objects_live_while_named_or_open() {
    let mut shm = Shm::new(clock);
    let id = open(&mut shm, "x", CREATE).unwrap();
    shm.write(id, 0, false, b"still here").unwrap();
    shm.unlink(&["x"]).unwrap();
    assert_eq!(shm.find(&["x"]), Err(FsError::NotFound));
    assert!(names(&shm).is_empty());
    // Open, it is there for what has it.
    assert_eq!(shm.read(id, 0, 100).unwrap(), b"still here");
    shm.release(id);
    assert_eq!(shm.read(id, 0, 100), Err(FsError::BadFd));
    // A name keeps a closed object.
    let id = open(&mut shm, "y", CREATE).unwrap();
    shm.write(id, 0, false, b"kept").unwrap();
    shm.release(id);
    let again = open(&mut shm, "y", RW).unwrap();
    assert_eq!((again, shm.read(id, 0, 100).unwrap()), (id, b"kept".to_vec()));
    assert_eq!(shm.unlink(&[]), Err(FsError::Denied));
    assert_eq!(shm.unlink(&["none"]), Err(FsError::NotFound));
}

#[test]
fn links_are_names_of_one_object() {
    let mut shm = Shm::new(clock);
    // As sem_open publishes a semaphore: made under a name of its own,
    // linked to its name, which it then keeps alone.
    let id = open(&mut shm, "tmp-1", CREATE | open_flags::EXCLUSIVE).unwrap();
    shm.write(id, 0, false, b"semaphore").unwrap();
    shm.link(&["tmp-1"], &["sem.lock"]).unwrap();
    assert_eq!(shm.find(&["sem.lock"]), Ok(Some(id)));
    assert_eq!(shm.stat(Some(id)).unwrap().inode, id);
    shm.unlink(&["tmp-1"]).unwrap();
    shm.release(id);
    assert_eq!(names(&shm), ["sem.lock"]);
    assert_eq!(shm.read(id, 0, 100).unwrap(), b"semaphore");
    // A name taken is not given again.
    let other = open(&mut shm, "tmp-2", CREATE).unwrap();
    assert_eq!(shm.link(&["tmp-2"], &["sem.lock"]), Err(FsError::Exists));
    assert_eq!(shm.link(&["none"], &["z"]), Err(FsError::NotFound));
    assert_eq!(shm.link(&[], &["z"]), Err(FsError::IsDir));
    assert_eq!(shm.link(&["tmp-2"], &[]), Err(FsError::IsDir));
    // The last name goes, and the object with it.
    shm.unlink(&["sem.lock"]).unwrap();
    assert_eq!(shm.read(id, 0, 1), Err(FsError::BadFd));
    assert_eq!(shm.read(other, 0, 1), Ok(Vec::new()));
}

#[test]
fn renames_move_and_replace_names() {
    let mut shm = Shm::new(clock);
    let a = open(&mut shm, "a", CREATE).unwrap();
    let b = open(&mut shm, "b", CREATE).unwrap();
    shm.release(b);
    assert_eq!(shm.rename(&["a"], &["b"], false), Err(FsError::Exists));
    shm.rename(&["a"], &["c"], false).unwrap();
    assert_eq!(names(&shm), ["b", "c"]);
    // Replacing: `b` names `a`'s object, and its own goes, as nothing
    // has it open.
    shm.rename(&["c"], &["b"], true).unwrap();
    assert_eq!(names(&shm), ["b"]);
    assert_eq!(shm.find(&["b"]), Ok(Some(a)));
    assert_eq!(shm.size(b), Err(FsError::BadFd));
    // Two names of one object stay.
    shm.link(&["b"], &["d"]).unwrap();
    shm.rename(&["b"], &["d"], true).unwrap();
    assert_eq!(names(&shm), ["b", "d"]);
    assert_eq!(shm.rename(&["none"], &["e"], false), Err(FsError::NotFound));
    assert_eq!(shm.rename(&[], &["e"], false), Err(FsError::Denied));
    assert_eq!(shm.rename(&["b"], &[], true), Err(FsError::Denied));
}

#[test]
fn inodes_are_never_given_again() {
    let mut shm = Shm::new(clock);
    let first = open(&mut shm, "x", CREATE).unwrap();
    shm.unlink(&["x"]).unwrap();
    shm.release(first);
    let second = open(&mut shm, "x", CREATE).unwrap();
    assert!(second > first && first > DIR);
}

#[test]
fn objects_are_limited() {
    let mut shm = Shm::new(clock);
    for i in 0..MAX_OBJECTS {
        shm.open(&[format!("o{i}").as_str()], CREATE, memory).unwrap();
    }
    assert_eq!(shm.open(&["one more"], CREATE, memory), Err(FsError::NoSpace));
    assert_eq!(shm.link(&["o0"], &["another name"]), Err(FsError::NoSpace));
    shm.unlink(&["o0"]).unwrap();
    assert!(shm.open(&["one more"], CREATE, memory).is_ok());
}

#[test]
fn times_follow_changes() {
    let mut shm = Shm::new(clock);
    let before = shm.stat(None).unwrap().modified;
    let id = open(&mut shm, "x", CREATE).unwrap();
    let made = shm.stat(None).unwrap().modified;
    assert!(made > before);
    let t = shm.stat(Some(id)).unwrap().modified;
    shm.write(id, 0, false, b"x").unwrap();
    assert!(shm.stat(Some(id)).unwrap().modified > t);
    shm.set_modified(id, 5).unwrap();
    assert_eq!(shm.stat(Some(id)).unwrap().modified, 5);
    shm.unlink(&["x"]).unwrap();
    assert!(shm.stat(None).unwrap().modified > made);
    assert_eq!(shm.bytes(), 1);
}
