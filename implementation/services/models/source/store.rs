// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The model disk: a few very large files that never change once they
//! are whole, kept on a disk of their own.
//!
//! Veda's files are in memory, and `/home` is saved as one snapshot of at
//! most a gigabyte (documentation/ARCHITECTURE.md): neither is a place
//! for a model of twenty. A model goes to a disk the models service has
//! to itself (the one whose serial number is `veda-models`), which holds
//! nothing else and needs no directories, no names that change and no
//! files that grow: so its format is the least that keeps such files
//! safely.
//!
//! **The layout.** The disk is counted in blocks of [`BLOCK`] bytes. Its
//! first blocks hold the index, twice ([`INDEX_BLOCKS`] blocks each);
//! the rest is data. A file is one run of blocks, given to it whole when
//! it is begun ([`Store::begin`]), as its size is known before its first
//! byte arrives.
//!
//! **The index** lists the files: each one's name, size and SHA-256 (as
//! the catalogue pins it), where its run is, how many of its bytes are on
//! the disk for good ([`File::done`]), and whether it is whole. It ends in
//! a CRC-32 of itself, and carries a count that grows by one each time it
//! is written. A change writes the copy that is not the current one and
//! then has the disk make it durable; whichever copy is whole and has the
//! higher count is the index. A power cut in the middle of a write leaves
//! the other copy, and so the disk as it was a moment before.
//!
//! **A file arrives in order** ([`Store::append`]), since it is fetched in
//! order, and its bytes are written as they come, to blocks that no index
//! says hold anything yet. Every so often its fetcher has the index say
//! how far it got ([`Store::checkpoint`]), so that a fetch which a power
//! cut or a restart ends goes on from there and not from the start; the
//! bytes before that point are read back and hashed again first, so the
//! file is checked whole whenever it was begun. Only [`Store::finish`]
//! marks a file whole, which its fetcher asks once the SHA-256 of all of
//! it is the one published.
//!
//! **Bounds.** Whatever the disk holds is read as untrusted: an index
//! that does not check, names a run outside the disk, or two files in
//! the same blocks, is no index ([`StoreError::Damaged`] of that copy),
//! and a disk with no index is an empty one.

use std::fmt;

/// The bytes of a block: what the store counts the disk in.
pub const BLOCK: usize = 4096;
/// The blocks of one copy of the index.
pub const INDEX_BLOCKS: u64 = 16;
/// The first block of data: after the index's two copies.
const DATA_START: u64 = 2 * INDEX_BLOCKS;
/// The most files a store holds, which one copy of the index has room for.
pub const MAX_FILES: usize = 128;
/// The most bytes of a file's name.
pub const MAX_NAME: usize = 96;

const MAGIC: [u8; 8] = *b"VedaMdl\0";
const VERSION: u32 = 1;
/// The index's fixed part: the magic, the version, the number of files,
/// and the count of how many times it has been written.
const HEADER: usize = 8 + 4 + 4 + 8;
const INDEX_BYTES: usize = INDEX_BLOCKS as usize * BLOCK;

// Every file's entry fits one copy of the index, with its CRC-32.
const _: () = assert!(HEADER + MAX_FILES * (2 + MAX_NAME + 8 + 8 + 8 + 8 + 32 + 1) + 4 <= INDEX_BYTES);

/// A disk, in blocks of [`BLOCK`] bytes.
pub trait Disk {
    /// How many whole blocks it has.
    fn blocks(&self) -> u64;
    /// Reads the blocks from `block` on that fill `buf` (whole blocks).
    fn read(&mut self, block: u64, buf: &mut [u8]) -> Result<(), String>;
    /// Writes `data` (whole blocks) from `block` on.
    fn write(&mut self, block: u64, data: &[u8]) -> Result<(), String>;
    /// Makes what was written durable.
    fn flush(&mut self) -> Result<(), String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// The disk failed (in its driver's words).
    Disk(String),
    /// The disk is too small to keep anything.
    TooSmall,
    /// No run of free blocks is long enough: the bytes asked for, and the
    /// longest run free.
    Full { needs: u64, free: u64 },
    /// The store holds as many files as it can.
    TooMany,
    /// A file of that name is there, and is another file.
    Exists,
    /// No file of that name.
    NotFound,
    /// The name is empty, too long, or not plain text.
    Name,
    /// More bytes than the file was begun with, or fewer at its end.
    Size,
    /// The file is whole: nothing is added to it.
    Whole,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Disk(why) => write!(f, "the model disk failed: {why}"),
            StoreError::TooSmall => f.write_str("the model disk is too small"),
            StoreError::Full { needs, free } => {
                write!(
                    f,
                    "the model disk has no room: {} MiB are needed, {} MiB are free in one piece",
                    needs >> 20,
                    free >> 20
                )
            }
            StoreError::TooMany => f.write_str("the model disk holds as many files as it can"),
            StoreError::Exists => f.write_str("another file of that name is on the model disk"),
            StoreError::NotFound => f.write_str("no such file on the model disk"),
            StoreError::Name => f.write_str("not a name a file on the model disk can have"),
            StoreError::Size => f.write_str("the file is not the size it was begun with"),
            StoreError::Whole => f.write_str("the file is whole already"),
        }
    }
}

fn disk(why: String) -> StoreError {
    StoreError::Disk(why)
}

/// A file of the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub name: String,
    /// The bytes it has when whole.
    pub size: u64,
    pub sha256: [u8; 32],
    /// The bytes of it the index says are on the disk: all of them for a
    /// whole file, whole blocks of them for one that is arriving.
    pub done: u64,
    /// It is whole, and was checked.
    pub whole: bool,
    /// Its run: the first block, and how many.
    start: u64,
    blocks: u64,
}

/// A file that is arriving: what has been taken of it since the index
/// last said how far it got.
struct Arriving {
    name: String,
    /// The bytes taken, of which those before the last whole block are
    /// on the disk.
    taken: u64,
    /// The bytes after the last whole block.
    tail: Vec<u8>,
}

/// The files on a model disk.
pub struct Store<D: Disk> {
    disk: D,
    files: Vec<File>,
    /// How many times the index has been written.
    generation: u64,
    arriving: Vec<Arriving>,
}

/// The blocks `bytes` bytes take.
fn blocks_of(bytes: u64) -> u64 {
    bytes.div_ceil(BLOCK as u64)
}

fn is_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_NAME && name.bytes().all(|b| b.is_ascii_graphic() && b != b'/')
}

/// Reads numbers and bytes from an index, none past its end.
struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.bytes.split_at_checked(n)?;
        self.bytes = rest;
        Some(head)
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2)?.try_into().ok().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4)?.try_into().ok().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.take(8)?.try_into().ok().map(u64::from_le_bytes)
    }
}

/// The files and the count one copy of the index holds, if it is a whole
/// index of a disk with `blocks` blocks.
fn decode(copy: &[u8], blocks: u64) -> Option<(Vec<File>, u64)> {
    let (body, crc) = copy.split_at_checked(INDEX_BYTES - 4)?;
    if crc32fast::hash(body) != u32::from_le_bytes(crc.try_into().ok()?) {
        return None;
    }
    let mut r = Reader { bytes: body };
    if r.take(8)? != MAGIC || r.u32()? != VERSION {
        return None;
    }
    let count = r.u32()? as usize;
    let generation = r.u64()?;
    if count > MAX_FILES {
        return None;
    }
    let mut files: Vec<File> = Vec::with_capacity(count);
    for _ in 0..count {
        let len = usize::from(r.u16()?);
        let name = core::str::from_utf8(r.take(len)?).ok()?;
        let (start, run, size, done) = (r.u64()?, r.u64()?, r.u64()?, r.u64()?);
        let sha256: [u8; 32] = r.take(32)?.try_into().ok()?;
        let whole = match r.take(1)? {
            [0] => false,
            [1] => true,
            _ => return None,
        };
        let within = start >= DATA_START && start.checked_add(run).is_some_and(|end| end <= blocks);
        // A whole file has all its bytes; one arriving, whole blocks of them.
        let arrived = if whole { done == size } else { done <= size && done.is_multiple_of(BLOCK as u64) };
        if !is_name(name) || !within || run != blocks_of(size) || !arrived || files.iter().any(|f| f.name == name) {
            return None;
        }
        files.push(File { name: name.into(), size, sha256, done, whole, start, blocks: run });
    }
    // No two files in the same blocks.
    let mut runs: Vec<(u64, u64)> = files.iter().map(|f| (f.start, f.blocks)).collect();
    runs.sort_unstable();
    if runs.windows(2).any(|pair| pair[0].0 + pair[0].1 > pair[1].0) {
        return None;
    }
    Some((files, generation))
}

fn encode(files: &[File], generation: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(INDEX_BYTES);
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(files.len() as u32).to_le_bytes());
    out.extend_from_slice(&generation.to_le_bytes());
    for file in files {
        out.extend_from_slice(&(file.name.len() as u16).to_le_bytes());
        out.extend_from_slice(file.name.as_bytes());
        for number in [file.start, file.blocks, file.size, file.done] {
            out.extend_from_slice(&number.to_le_bytes());
        }
        out.extend_from_slice(&file.sha256);
        out.push(u8::from(file.whole));
    }
    out.resize(INDEX_BYTES - 4, 0);
    let crc = crc32fast::hash(&out);
    out.extend_from_slice(&crc.to_le_bytes());
    out
}

impl<D: Disk> Store<D> {
    /// The store on `disk`: its files as the newer whole copy of the
    /// index lists them, or none where the disk has no index (a new
    /// disk, which the first change makes a store of).
    pub fn open(mut disk: D) -> Result<Store<D>, StoreError> {
        let blocks = disk.blocks();
        if blocks <= DATA_START {
            return Err(StoreError::TooSmall);
        }
        let mut newest: Option<(Vec<File>, u64)> = None;
        let mut copy = vec![0u8; INDEX_BYTES];
        for slot in 0..2 {
            // A copy that cannot be read is no copy; the other may be.
            if disk.read(slot * INDEX_BLOCKS, &mut copy).is_err() {
                continue;
            }
            if let Some(found) = decode(&copy, blocks)
                && newest.as_ref().is_none_or(|(_, generation)| found.1 > *generation)
            {
                newest = Some(found);
            }
        }
        let (files, generation) = newest.unwrap_or_default();
        Ok(Store { disk, files, generation, arriving: Vec::new() })
    }

    pub fn files(&self) -> &[File] {
        &self.files
    }

    pub fn file(&self, name: &str) -> Option<&File> {
        self.files.iter().find(|f| f.name == name)
    }

    /// The bytes the disk has for files.
    pub fn capacity(&self) -> u64 {
        (self.disk.blocks() - DATA_START) * BLOCK as u64
    }

    /// The runs of free blocks, in the disk's order: each one's first
    /// block and length.
    fn gaps(&self) -> Vec<(u64, u64)> {
        let mut runs: Vec<(u64, u64)> = self.files.iter().map(|f| (f.start, f.blocks)).collect();
        runs.sort_unstable();
        let mut gaps = Vec::new();
        let mut at = DATA_START;
        for (start, blocks) in runs {
            if start > at {
                gaps.push((at, start - at));
            }
            at = start + blocks;
        }
        if self.disk.blocks() > at {
            gaps.push((at, self.disk.blocks() - at));
        }
        gaps
    }

    /// The bytes free, and the bytes of the longest run of them: the
    /// largest file that can be begun.
    pub fn free(&self) -> (u64, u64) {
        let gaps = self.gaps();
        let all: u64 = gaps.iter().map(|g| g.1).sum();
        let longest = gaps.iter().map(|g| g.1).max().unwrap_or(0);
        (all * BLOCK as u64, longest * BLOCK as u64)
    }

    /// Writes the index, to the copy that is not the current one, and has
    /// the disk make it durable.
    fn commit(&mut self) -> Result<(), StoreError> {
        let generation = self.generation + 1;
        let copy = encode(&self.files, generation);
        self.disk.write((generation % 2) * INDEX_BLOCKS, &copy).map_err(disk)?;
        self.disk.flush().map_err(disk)?;
        self.generation = generation;
        Ok(())
    }

    /// Begins the file `name` of `size` bytes, published with `sha256`,
    /// or goes on with it if it was begun and is not whole: its bytes
    /// arrive from [`File::done`] on. A whole file of that name, size and
    /// SHA-256 is left as it is.
    pub fn begin(&mut self, name: &str, size: u64, sha256: &[u8; 32]) -> Result<&File, StoreError> {
        if !is_name(name) {
            return Err(StoreError::Name);
        }
        if let Some(at) = self.files.iter().position(|f| f.name == name) {
            let file = &self.files[at];
            if file.size != size || file.sha256 != *sha256 {
                return Err(StoreError::Exists);
            }
            if !file.whole && !self.arriving.iter().any(|a| a.name == name) {
                self.arriving.push(Arriving { name: name.into(), taken: file.done, tail: Vec::new() });
            }
            return Ok(&self.files[at]);
        }
        if self.files.len() >= MAX_FILES {
            return Err(StoreError::TooMany);
        }
        let blocks = blocks_of(size).max(1);
        let gaps = self.gaps();
        let Some(&(start, _)) = gaps.iter().find(|gap| gap.1 >= blocks) else {
            let longest = gaps.iter().map(|g| g.1).max().unwrap_or(0);
            return Err(StoreError::Full { needs: size, free: longest * BLOCK as u64 });
        };
        // Its run is exactly its size in blocks; an empty file has none.
        let blocks = blocks_of(size);
        self.files.push(File { name: name.into(), size, sha256: *sha256, done: 0, whole: false, start, blocks });
        if let Err(e) = self.commit() {
            self.files.pop();
            return Err(e);
        }
        self.arriving.push(Arriving { name: name.into(), taken: 0, tail: Vec::new() });
        Ok(&self.files[self.files.len() - 1])
    }

    /// The bytes taken of the arriving file `name`: where its next bytes
    /// go.
    pub fn taken(&self, name: &str) -> Option<u64> {
        self.arriving.iter().find(|a| a.name == name).map(|a| a.taken)
    }

    /// Takes `data` as the next bytes of the arriving file `name`. Whole
    /// blocks go to the disk now; the index is told nothing yet.
    pub fn append(&mut self, name: &str, data: &[u8]) -> Result<(), StoreError> {
        let file = self.files.iter().find(|f| f.name == name).ok_or(StoreError::NotFound)?;
        if file.whole {
            return Err(StoreError::Whole);
        }
        let (start, size) = (file.start, file.size);
        let arriving = self.arriving.iter_mut().find(|a| a.name == name).ok_or(StoreError::NotFound)?;
        if arriving.taken.checked_add(data.len() as u64).is_none_or(|end| end > size) {
            return Err(StoreError::Size);
        }
        let mut data = data;
        // The block the tail is in.
        let mut block = start + (arriving.taken - arriving.tail.len() as u64) / BLOCK as u64;
        if !arriving.tail.is_empty() {
            let fill = (BLOCK - arriving.tail.len()).min(data.len());
            arriving.tail.extend_from_slice(&data[..fill]);
            arriving.taken += fill as u64;
            data = &data[fill..];
            if arriving.tail.len() < BLOCK {
                return Ok(());
            }
            self.disk.write(block, &arriving.tail).map_err(disk)?;
            arriving.tail.clear();
            block += 1;
        }
        let whole = data.len() / BLOCK * BLOCK;
        if whole > 0 {
            self.disk.write(block, &data[..whole]).map_err(disk)?;
        }
        arriving.tail.extend_from_slice(&data[whole..]);
        arriving.taken += data.len() as u64;
        Ok(())
    }

    /// Has the index say how far the arriving file `name` got: the whole
    /// blocks of it on the disk, made durable first.
    pub fn checkpoint(&mut self, name: &str) -> Result<u64, StoreError> {
        let arriving = self.arriving.iter().find(|a| a.name == name).ok_or(StoreError::NotFound)?;
        let done = arriving.taken - arriving.tail.len() as u64;
        let at = self.files.iter().position(|f| f.name == name).ok_or(StoreError::NotFound)?;
        if self.files[at].done == done {
            return Ok(done);
        }
        self.disk.flush().map_err(disk)?;
        let before = self.files[at].done;
        self.files[at].done = done;
        if let Err(e) = self.commit() {
            self.files[at].done = before;
            return Err(e);
        }
        Ok(done)
    }

    /// Marks the arriving file `name` whole: all its bytes have been
    /// taken, and whoever fetched it has checked them.
    pub fn finish(&mut self, name: &str) -> Result<(), StoreError> {
        let at = self.files.iter().position(|f| f.name == name).ok_or(StoreError::NotFound)?;
        if self.files[at].whole {
            return Ok(());
        }
        let which = self.arriving.iter().position(|a| a.name == name).ok_or(StoreError::NotFound)?;
        let (start, size) = (self.files[at].start, self.files[at].size);
        if self.arriving[which].taken != size {
            return Err(StoreError::Size);
        }
        let tail = &mut self.arriving[which].tail;
        if !tail.is_empty() {
            let block = start + (size - tail.len() as u64) / BLOCK as u64;
            tail.resize(BLOCK, 0);
            self.disk.write(block, tail).map_err(disk)?;
        }
        self.disk.flush().map_err(disk)?;
        let before = self.files[at].done;
        self.files[at].done = size;
        self.files[at].whole = true;
        if let Err(e) = self.commit() {
            self.files[at].done = before;
            self.files[at].whole = false;
            // The tail is on the disk, padded: as it was, for another try.
            let rest = (size % BLOCK as u64) as usize;
            self.arriving[which].tail.truncate(rest);
            return Err(e);
        }
        self.arriving.remove(which);
        Ok(())
    }

    /// Lets go of what was taken of the arriving file `name` since the
    /// index last said how far it got: its fetch stopped, and goes on
    /// from there another time.
    pub fn pause(&mut self, name: &str) {
        self.arriving.retain(|a| a.name != name);
    }

    /// Reads into `buf` the bytes of file `name` from `offset` on, of
    /// those the index says are on the disk; how many, which is fewer
    /// than `buf` holds only at their end.
    pub fn read(&mut self, name: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StoreError> {
        let file = self.files.iter().find(|f| f.name == name).ok_or(StoreError::NotFound)?;
        let len = usize::try_from(file.done.saturating_sub(offset)).unwrap_or(usize::MAX).min(buf.len());
        if len == 0 {
            return Ok(0);
        }
        let first = offset / BLOCK as u64;
        let skip = (offset % BLOCK as u64) as usize;
        let start = file.start + first;
        if skip == 0 && len.is_multiple_of(BLOCK) {
            self.disk.read(start, &mut buf[..len]).map_err(disk)?;
            return Ok(len);
        }
        let mut blocks = vec![0u8; (skip + len).div_ceil(BLOCK) * BLOCK];
        self.disk.read(start, &mut blocks).map_err(disk)?;
        buf[..len].copy_from_slice(&blocks[skip..skip + len]);
        Ok(len)
    }

    /// Removes file `name`, whole or not: its blocks are free again.
    pub fn remove(&mut self, name: &str) -> Result<(), StoreError> {
        let at = self.files.iter().position(|f| f.name == name).ok_or(StoreError::NotFound)?;
        let file = self.files.remove(at);
        if let Err(e) = self.commit() {
            self.files.insert(at, file);
            return Err(e);
        }
        self.arriving.retain(|a| a.name != name);
        Ok(())
    }

    /// The disk, for its tests.
    pub fn into_disk(self) -> D {
        self.disk
    }
}

#[cfg(test)]
mod tests {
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
}
