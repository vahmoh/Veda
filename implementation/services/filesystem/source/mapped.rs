// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Files that programs map without writing them (`file::pages`): memory
//! whose pages are read as they are first touched, so that a large file
//! costs what is used of it.
//!
//! All who map a file share its memory, and what is written into the file
//! shows in it, as programs count on that read a file through a mapping and
//! write it with `pwrite` (SQLite does if asked to, and LMDB). Memory is
//! made larger than the file, so that one that grows keeps it; what is past
//! the file's end is zeros. When a file is given other contents, whole, or
//! another file takes its name, who has the memory keeps what the file had.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use abi::PagerRequest;
use proto::fs::FsError;
use runtime::object::{Pager, Resource, Vmo};

use filesystem::home::{Attempt, Stop};
use filesystem::walk::Node;

use crate::{Fs, MAPPED, Now, Target};

/// What is read around a page that is touched: whoever reads one is likely
/// to read its neighbours.
const AROUND: u64 = 128 << 10;
/// Requests for pages that are read at the same time.
const READS: usize = 32;
/// The least memory made for a file. Only pages that are used take any.
const LEAST: u64 = 1 << 20;

/// The memory of files that are mapped.
#[derive(Default)]
pub struct Mapped {
    /// `None` if the kernel gives none.
    pager: Option<Pager>,
    /// The files that have memory in use, by its keys, and its size.
    files: BTreeMap<u64, (Node, u64)>,
    /// The same by file: a file's latest memory has the highest key.
    keys: BTreeSet<(Node, u64)>,
    next_key: u64,
    /// What is being read, by the numbers of its requests.
    reads: BTreeMap<u64, PagerRequest>,
    next_read: u64,
}

impl Mapped {
    pub fn new() -> Mapped {
        let resource = runtime::env::take_handle(abi::startup::role::PAGER_RESOURCE).map(Resource::from_handle);
        Mapped { pager: resource.and_then(|resource| Pager::create(&resource).ok()), ..Mapped::default() }
    }

    /// What to listen to, while more can be read.
    pub fn pager(&self) -> Option<&Pager> {
        self.pager.as_ref().filter(|_| self.reads.len() < READS)
    }

    /// The memory a file has: the keys, the latest last, and the sizes.
    fn of(&self, node: Node) -> impl DoubleEndedIterator<Item = (u64, u64)> {
        self.keys.range((node, 0)..=(node, u64::MAX)).map(|&(_, key)| (key, self.files.get(&key).map_or(0, |of| of.1)))
    }
}

impl Fs {
    /// Memory of a file's bytes, up to `end` at least: `NoSpace` if there
    /// can be none.
    pub fn map(&mut self, node: Node, end: u64) -> Attempt<Vmo> {
        let size = self.files.stat(node)?.size.max(end);
        let mapped = &mut self.mapped;
        let pager = mapped.pager.as_ref().ok_or(FsError::NoSpace)?;
        if let Some((key, has)) = mapped.of(node).next_back()
            && has >= size
            && let Ok(memory) = pager.open_vmo(key)
        {
            return Ok(memory);
        }
        let size = size.checked_next_power_of_two().ok_or(FsError::NoSpace)?.max(LEAST);
        let key = mapped.next_key;
        let memory = pager.create_vmo(size as usize, key).map_err(|_| FsError::NoSpace)?;
        mapped.next_key += 1;
        self.follow(key, node, size);
        Ok(memory)
    }

    /// The memory of this key, `size` bytes, has the contents of a file,
    /// until no one uses it.
    fn follow(&mut self, key: u64, node: Node, size: u64) {
        self.files.map(node);
        self.mapped.files.insert(key, (node, size));
        self.mapped.keys.insert((node, key));
    }

    /// The memory of this key has a file's contents no more: its size, if
    /// it did.
    fn unfollow(&mut self, key: u64) -> Option<u64> {
        let (node, size) = self.mapped.files.remove(&key)?;
        self.mapped.keys.remove(&(node, key));
        if self.files.unmap(node) {
            self.locks.forget(Target::File(node).id());
        }
        Some(size)
    }

    /// These bytes were written into a file at `at`: they are in its memory
    /// too.
    pub fn show_written(&self, node: Node, at: u64, bytes: &[u8]) {
        let Some(pager) = &self.mapped.pager else { return };
        for (key, size) in self.mapped.of(node).filter(|(_, size)| *size > at) {
            let count = (size - at).min(bytes.len() as u64) as usize;
            // (It fails if no one uses the memory any more.)
            let _ = pager.update(key, at, &bytes[..count]);
        }
    }

    /// A file ends at `end` now: what its memory has past that is zeros, as
    /// it is in the file once that is longer.
    pub fn show_end(&self, node: Node, end: u64) {
        let Some(pager) = &self.mapped.pager else { return };
        for (key, size) in self.mapped.of(node).filter(|(_, size)| *size > end) {
            let _ = pager.clear(key, end, size - end);
        }
    }

    /// The memory of files that were given other contents, whole, keeps what
    /// they had.
    pub fn keep_replaced(&mut self) {
        for (node, kept) in self.files.take_kept() {
            let memory: Vec<u64> = self.mapped.of(node).map(|(key, _)| key).collect();
            for key in memory {
                if let Some(size) = self.unfollow(key) {
                    self.follow(key, kept, size);
                }
            }
            self.release(Target::File(kept));
        }
    }

    /// Takes in which pages are wanted, and what is no longer used.
    pub fn hear_pager(&mut self) {
        let mut requests = [PagerRequest::default(); READS];
        let free = READS.saturating_sub(self.mapped.reads.len());
        let Some(pager) = &self.mapped.pager else { return };
        let count = pager.take(&mut requests[..free]).unwrap_or(0);
        for request in &requests[..count] {
            if request.len > 0 {
                let id = MAPPED | self.mapped.next_read;
                self.mapped.next_read += 1;
                self.mapped.reads.insert(id, *request);
                self.woken.push(id);
            } else {
                self.unfollow(request.key);
            }
        }
    }

    /// Reads pages that are wanted, as far as they are there.
    pub fn read_pages(&mut self, id: u64, now: Now) {
        let Some(&PagerRequest { key, offset, len }) = self.mapped.reads.get(&id) else { return };
        let file = self.mapped.files.get(&key).copied();
        let read = file.map(|(node, size)| {
            let (start, wanted) = (offset / AROUND * AROUND, offset + len);
            let end = wanted.next_multiple_of(AROUND).min(size);
            self.files.begin(id, now.at, now.ahead);
            let mut bytes = self.files.read(node, start, end.saturating_sub(start) as usize)?;
            // What is wanted past the file's end is zeros, and so is the
            // rest of its last page.
            let there = (start + bytes.len() as u64).next_multiple_of(abi::PAGE_SIZE as u64);
            bytes.resize((there.max(wanted) - start) as usize, 0);
            Ok((start, bytes))
        });
        if matches!(read, Some(Err(Stop::Wait))) {
            return;
        }
        self.files.end(id);
        self.mapped.reads.remove(&id);
        let Some(pager) = &self.mapped.pager else { return };
        let is_there = match read.unwrap_or(Err(Stop::Failed(FsError::Io))) {
            Ok((start, bytes)) => pager.supply(key, start, &bytes).is_ok(),
            Err(_) => false,
        };
        if !is_there {
            // Whoever waits for them fails. (No one does once no one uses
            // the memory any more.)
            let _ = pager.fail(key, offset, len);
        }
    }
}
