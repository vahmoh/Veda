// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Files that programs map without writing them (`file::pages`): memory
//! whose pages are read as they are first touched, so that a large file
//! costs what is used of it.
//!
//! All who map a file as it is share its memory. Once it changes, who maps
//! it then gets another; what was read before stays as it was for those who
//! have it, and what is read later is as the file is then (POSIX leaves
//! open which it is).

use alloc::collections::BTreeMap;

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

/// The memory of files that are mapped.
#[derive(Default)]
pub struct Mapped {
    /// `None` if the kernel gives none: files are copied then.
    pager: Option<Pager>,
    /// The files that have memory in use, by its keys, and its size.
    files: BTreeMap<u64, (Node, u64)>,
    /// The key of each file's latest, and the file's size and when it changed
    /// as that was made.
    latest: BTreeMap<Node, (u64, (u64, u64))>,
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
}

impl Fs {
    /// Memory of a file's bytes, if there can be any.
    pub fn map(&mut self, node: Node) -> Attempt<Option<Vmo>> {
        let stat = self.files.stat(node)?;
        let state = (stat.size, stat.changed);
        let mapped = &mut self.mapped;
        let Some(pager) = &mapped.pager else { return Ok(None) };
        if let Some((key, _)) = mapped.latest.get(&node).filter(|(_, was)| *was == state)
            && let Ok(memory) = pager.open_vmo(*key)
        {
            return Ok(Some(memory));
        }
        let size = stat.size.next_multiple_of(abi::PAGE_SIZE as u64);
        let Ok(memory) = pager.create_vmo(size as usize, mapped.next_key) else { return Ok(None) };
        mapped.files.insert(mapped.next_key, (node, size));
        mapped.latest.insert(node, (mapped.next_key, state));
        mapped.next_key += 1;
        // Until no one uses the memory.
        self.files.hold(node);
        Ok(Some(memory))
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
            } else if let Some((node, _)) = self.mapped.files.remove(&request.key) {
                if self.mapped.latest.get(&node).is_some_and(|(key, _)| *key == request.key) {
                    self.mapped.latest.remove(&node);
                }
                self.release(Target::File(node));
            }
        }
    }

    /// Reads pages that are wanted, as far as they are there.
    pub fn read_pages(&mut self, id: u64, now: Now) {
        let Some(&PagerRequest { key, offset, len }) = self.mapped.reads.get(&id) else { return };
        let file = self.mapped.files.get(&key).copied();
        let read = file.map(|(node, size)| {
            let start = offset / AROUND * AROUND;
            let end = (offset + len).next_multiple_of(AROUND).min(size);
            let count = end.saturating_sub(start) as usize;
            self.files.begin(id, now.at, now.ahead);
            let mut bytes = self.files.read(node, start, count)?;
            // What is past the end is zeros.
            bytes.resize(count, 0);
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
