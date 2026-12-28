// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `models::store`.

use super::*;

/// A disk in memory, which can be made to fail, and which keeps what
/// was written apart from what was made durable: a power cut loses
/// the first.
#[derive(Clone)]
struct Memory {
    durable: Vec<u8>,
    written: Vec<u8>,
    /// Writes still to succeed before every one fails.
    writes_left: Option<usize>,
    flushes: usize,
}

impl Memory {
    fn new(blocks: usize) -> Memory {
        Memory { durable: vec![0; blocks * BLOCK], written: vec![0; blocks * BLOCK], writes_left: None, flushes: 0 }
    }

    /// The disk as a power cut leaves it: without what was written
    /// and not made durable.
    fn cut(self) -> Memory {
        Memory { written: self.durable.clone(), writes_left: None, ..self }
    }
}

impl Disk for Memory {
    fn blocks(&self) -> u64 {
        (self.written.len() / BLOCK) as u64
    }

    fn read(&mut self, block: u64, buf: &mut [u8]) -> Result<(), String> {
        assert!(buf.len().is_multiple_of(BLOCK) && !buf.is_empty());
        let at = block as usize * BLOCK;
        let from = self.written.get(at..at + buf.len()).ok_or("beyond the end")?;
        buf.copy_from_slice(from);
        Ok(())
    }

    fn write(&mut self, block: u64, data: &[u8]) -> Result<(), String> {
        assert!(data.len().is_multiple_of(BLOCK) && !data.is_empty());
        if let Some(left) = &mut self.writes_left {
            if *left == 0 {
                return Err("the disk is gone".into());
            }
            *left -= 1;
        }
        let at = block as usize * BLOCK;
        self.written.get_mut(at..at + data.len()).ok_or("beyond the end")?.copy_from_slice(data);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), String> {
        self.durable = self.written.clone();
        self.flushes += 1;
        Ok(())
    }
}

fn open(disk: Memory) -> Store<Memory> {
    Store::open(disk).unwrap_or_else(|e| panic!("{e}"))
}

fn bytes(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
}

fn whole(store: &mut Store<Memory>, name: &str, data: &[u8], sha: u8) {
    store.begin(name, data.len() as u64, &[sha; 32]).unwrap_or_else(|e| panic!("{e}"));
    for piece in data.chunks(5000) {
        store.append(name, piece).unwrap_or_else(|e| panic!("{e}"));
    }
    store.finish(name).unwrap_or_else(|e| panic!("{e}"));
}

fn contents(store: &mut Store<Memory>, name: &str) -> Vec<u8> {
    let size = store.file(name).map_or(0, |f| f.done) as usize;
    let mut out = vec![0u8; size];
    let mut at = 0;
    while at < size {
        let n = store.read(name, at as u64, &mut out[at..(at + 7001).min(size)]).unwrap_or_else(|e| panic!("{e}"));
        assert!(n > 0);
        at += n;
    }
    out
}

#[test]
fn a_new_disk_is_an_empty_store() {
    let store = open(Memory::new(100));
    assert!(store.files().is_empty());
    assert_eq!(store.capacity(), (100 - 32) * BLOCK as u64);
    assert_eq!(store.free(), (store.capacity(), store.capacity()));
    assert_eq!(Store::open(Memory::new(32)).err(), Some(StoreError::TooSmall));
}

#[test]
fn files_are_kept_whole_and_found_again() {
    let mut store = open(Memory::new(200));
    let (a, b) = (bytes(3 * BLOCK + 17, 1), bytes(BLOCK, 2));
    whole(&mut store, "a.gguf", &a, 7);
    whole(&mut store, "b.gguf", &b, 8);
    assert_eq!(contents(&mut store, "a.gguf"), a);
    // The disk is opened anew, as after a restart.
    let mut store = open(store.into_disk().cut());
    assert_eq!(store.files().len(), 2);
    let file = store.file("a.gguf").cloned().unwrap_or_else(|| panic!("a.gguf is gone"));
    assert!(file.whole && file.done == a.len() as u64 && file.sha256 == [7; 32]);
    assert_eq!(contents(&mut store, "a.gguf"), a);
    assert_eq!(contents(&mut store, "b.gguf"), b);
    // A read in the middle, and past the end.
    let mut buf = [0u8; 100];
    assert_eq!(store.read("a.gguf", BLOCK as u64 - 3, &mut buf), Ok(100));
    assert_eq!(buf[..], a[BLOCK - 3..BLOCK + 97]);
    assert_eq!(store.read("a.gguf", a.len() as u64 - 5, &mut buf), Ok(5));
    assert_eq!(store.read("a.gguf", a.len() as u64 + 5, &mut buf), Ok(0));
    assert_eq!(store.read("c.gguf", 0, &mut buf), Err(StoreError::NotFound));
    assert_eq!(store.free().0, store.capacity() - 5 * BLOCK as u64);
}

#[test]
fn a_fetch_goes_on_after_a_power_cut_from_where_the_index_says() {
    let data = bytes(10 * BLOCK + 100, 3);
    let mut store = open(Memory::new(200));
    store.begin("m.gguf", data.len() as u64, &[1; 32]).unwrap_or_else(|e| panic!("{e}"));
    store.append("m.gguf", &data[..4 * BLOCK + 10]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(store.checkpoint("m.gguf"), Ok(4 * BLOCK as u64));
    // More arrives, and the power is cut before the index hears.
    store.append("m.gguf", &data[4 * BLOCK + 10..7 * BLOCK]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(store.taken("m.gguf"), Some(7 * BLOCK as u64));
    let mut store = open(store.into_disk().cut());
    let file = store.file("m.gguf").cloned().unwrap_or_else(|| panic!("m.gguf is gone"));
    assert_eq!((file.done, file.whole), (4 * BLOCK as u64, false));
    assert_eq!(contents(&mut store, "m.gguf"), data[..4 * BLOCK]);
    // It is not arriving until it is begun again, with the same pin.
    assert_eq!(store.append("m.gguf", &data[4 * BLOCK..]), Err(StoreError::NotFound));
    assert_eq!(store.begin("m.gguf", data.len() as u64, &[2; 32]).err(), Some(StoreError::Exists));
    assert_eq!(store.begin("m.gguf", data.len() as u64, &[1; 32]).map(|f| f.done), Ok(4 * BLOCK as u64));
    assert_eq!(store.finish("m.gguf"), Err(StoreError::Size));
    store.append("m.gguf", &data[4 * BLOCK..]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(store.append("m.gguf", &[0]), Err(StoreError::Size));
    assert_eq!(store.finish("m.gguf"), Ok(()));
    assert_eq!(store.append("m.gguf", &[0]), Err(StoreError::Whole));
    let mut store = open(store.into_disk().cut());
    assert_eq!(contents(&mut store, "m.gguf"), data);
    // A whole file begun again is left as it is.
    assert_eq!(store.begin("m.gguf", data.len() as u64, &[1; 32]).map(|f| f.whole), Ok(true));
}

#[test]
fn a_torn_index_leaves_the_disk_as_it_was() {
    let mut store = open(Memory::new(200));
    whole(&mut store, "a.gguf", &bytes(2 * BLOCK, 1), 1);
    let before = store.files().to_vec();
    // The next write of the index is cut short: half of it lands.
    let mut disk = store.into_disk();
    let generation = open(disk.clone()).generation;
    let slot = ((generation + 1) % 2) as usize * INDEX_BYTES;
    let torn = encode(&[], generation + 1);
    disk.written[slot..slot + INDEX_BYTES / 2].copy_from_slice(&torn[..INDEX_BYTES / 2]);
    disk.durable = disk.written.clone();
    let store = open(disk);
    assert_eq!(store.files(), &before[..]);
    // A disk whose two copies are both damaged is an empty store.
    let mut disk = store.into_disk();
    disk.written[..2 * INDEX_BYTES].fill(0xAA);
    assert!(open(disk).files().is_empty());
}

#[test]
fn an_index_that_lies_is_no_index() {
    let file = |name: &str, start: u64, size: u64| File {
        name: name.into(),
        size,
        sha256: [0; 32],
        done: size,
        whole: true,
        start,
        blocks: blocks_of(size),
    };
    let good = [file("a", 32, 5000), file("b", 34, 100)];
    assert_eq!(decode(&encode(&good, 3), 100).map(|(f, g)| (f.len(), g)), Some((2, 3)));
    // A run outside the disk, one in the index's own blocks, two in
    // the same blocks, the same name twice, a name that is no name.
    assert!(decode(&encode(&good, 3), 34).is_none());
    assert!(decode(&encode(&[file("a", 31, 100)], 1), 100).is_none());
    assert!(decode(&encode(&[file("a", 32, 5000), file("b", 33, 100)], 1), 100).is_none());
    assert!(decode(&encode(&[file("a", 32, 100), file("a", 40, 100)], 1), 100).is_none());
    assert!(decode(&encode(&[file("a/b", 32, 100)], 1), 100).is_none());
    // A file that says it is whole and is not, or the reverse.
    let mut half = file("a", 32, 5000);
    half.done = BLOCK as u64;
    assert!(decode(&encode(&[half.clone()], 1), 100).is_none());
    half.whole = false;
    assert!(decode(&encode(&[half.clone()], 1), 100).is_some());
    half.done = 5;
    assert!(decode(&encode(&[half], 1), 100).is_none());
    // One changed bit.
    let mut copy = encode(&good, 3);
    copy[40] ^= 1;
    assert!(decode(&copy, 100).is_none());
    assert!(decode(&[], 100).is_none());
}

#[test]
fn room_is_found_or_said_to_be_missing() {
    let mut store = open(Memory::new(32 + 10));
    whole(&mut store, "a", &bytes(4 * BLOCK, 1), 1);
    whole(&mut store, "b", &bytes(3 * BLOCK, 2), 2);
    assert_eq!(
        store.begin("c", 4 * BLOCK as u64, &[3; 32]).err(),
        Some(StoreError::Full { needs: 4 * BLOCK as u64, free: 3 * BLOCK as u64 })
    );
    // Removing the first makes a run of four at the start, which the
    // next file of four takes.
    assert_eq!(store.remove("a"), Ok(()));
    assert_eq!(store.remove("a"), Err(StoreError::NotFound));
    assert_eq!(store.free(), (7 * BLOCK as u64, 4 * BLOCK as u64));
    whole(&mut store, "c", &bytes(4 * BLOCK - 1, 3), 3);
    assert_eq!(contents(&mut store, "b"), bytes(3 * BLOCK, 2));
    assert_eq!(contents(&mut store, "c"), bytes(4 * BLOCK - 1, 3));
    for bad in ["", "a/b", "a b", &"n".repeat(MAX_NAME + 1)] {
        assert_eq!(store.begin(bad, 1, &[0; 32]).err(), Some(StoreError::Name), "{bad:?}");
    }
}

#[test]
fn a_disk_that_fails_changes_nothing_that_was_said() {
    let mut store = open(Memory::new(200));
    whole(&mut store, "a", &bytes(BLOCK, 1), 1);
    store.disk.writes_left = Some(0);
    assert!(matches!(store.begin("b", 10, &[2; 32]), Err(StoreError::Disk(_))));
    assert!(matches!(store.remove("a"), Err(StoreError::Disk(_))));
    assert_eq!(store.files().len(), 1);
    store.disk.writes_left = None;
    // And works again once the disk does.
    whole(&mut store, "b", &bytes(10, 2), 2);
    let mut store = open(store.into_disk().cut());
    assert_eq!(contents(&mut store, "a"), bytes(BLOCK, 1));
    assert_eq!(contents(&mut store, "b"), bytes(10, 2));
}

#[test]
fn a_paused_fetch_keeps_what_the_index_was_told() {
    let data = bytes(3 * BLOCK, 9);
    let mut store = open(Memory::new(100));
    store.begin("m", data.len() as u64, &[1; 32]).unwrap_or_else(|e| panic!("{e}"));
    store.append("m", &data[..BLOCK + 5]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(store.checkpoint("m"), Ok(BLOCK as u64));
    store.append("m", &data[BLOCK + 5..2 * BLOCK]).unwrap_or_else(|e| panic!("{e}"));
    store.pause("m");
    assert_eq!(store.taken("m"), None);
    assert_eq!(store.begin("m", data.len() as u64, &[1; 32]).map(|f| f.done), Ok(BLOCK as u64));
    assert_eq!(store.taken("m"), Some(BLOCK as u64));
    store.append("m", &data[BLOCK..]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(store.finish("m"), Ok(()));
    assert_eq!(contents(&mut store, "m"), data);
}
