// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Files' contents.
//!
//! Up to 1,000 bytes are kept in the tree itself. More are in blocks of
//! their own: an item of the tree for each run of them says which blocks of
//! the file they are, where they lie, and what their checksums are. Where
//! no run is, the file reads as zeros.
//!
//! Contents are never written over. What changes goes to new blocks, and
//! the old are let go. So copies can share blocks: a record says how many
//! files use those that more than one does, and a file that changes only
//! leaves the others theirs.
//!
//! Contents are items of an object of their own, so that a file can be
//! given others whole in one step, however large the old ones are.

use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;

use proto::fs::FsError;

use super::files::Details;
use super::items::{CLEAR, DETAILS, HOME, RUN, SHARED, SMALL, key};
use super::operation::Operation;
use super::{Attempt, BLOCK, Home, Page, Stop, array, checksum, page, u32_at, u64_at, zeros};
use crate::is_program;

/// The most bytes of contents that are kept in the tree.
const MOST_SMALL: u64 = 1000;
/// The most bytes of a file, of which disks have room for no more than a
/// small part.
pub const MOST_BYTES: u64 = 1 << 62;
/// The most blocks of a run.
const MOST_RUN: u64 = 32;
/// Bytes in a block, and in a checksum.
const BYTES: u64 = BLOCK as u64;
const SUM: usize = 4;

/// Blocks of a file that follow one another on the disk too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// The first of them, in the file and on the disk.
    pub first: u64,
    pub start: u64,
    /// Their CRC-32s, one after another.
    sums: Vec<u8>,
}

impl Run {
    /// What an item of contents says, which must be of blocks that `home`
    /// can use.
    pub fn read(home: &Home, rest: &[u8], value: &[u8]) -> Result<Run, FsError> {
        let sums = value.get(8..).unwrap_or_default();
        if rest.len() != 8 || sums.is_empty() || sums.len() % SUM != 0 || sums.len() > SUM * MOST_RUN as usize {
            return Err(FsError::Io);
        }
        let run = Run { first: u64::from_be_bytes(array(rest, 0)), start: u64_at(value, 0), sums: sums.to_vec() };
        let is_good = run.first <= MOST_BYTES / BYTES && home.is_usable(run.start, run.count());
        if is_good { Ok(run) } else { Err(FsError::Io) }
    }

    fn value(&self) -> Vec<u8> {
        let mut value = self.start.to_le_bytes().to_vec();
        value.extend(&self.sums);
        value
    }

    /// How many blocks it is.
    pub fn count(&self) -> u64 {
        (self.sums.len() / SUM) as u64
    }

    /// The block of the file after it.
    fn end(&self) -> u64 {
        self.first + self.count()
    }

    /// Its part from block `from` of the file up to block `to`.
    fn part(&self, from: u64, to: u64) -> Run {
        let (skip, end) = (from - self.first, to - self.first);
        let sums = self.sums[SUM * skip as usize..SUM * end as usize].to_vec();
        Run { first: from, start: self.start + skip, sums }
    }
}

impl Operation<'_> {
    // Runs.

    /// The last run of contents that begins at block `first` or before it.
    fn run_at(&mut self, contents: u64, first: u64) -> Attempt<Option<Run>> {
        match self.last_of(contents, RUN, &first.to_be_bytes())? {
            Some((rest, value)) => Ok(Some(Run::read(self.home, &rest, &value)?)),
            None => Ok(None),
        }
    }

    /// The first run of contents that begins at block `first` or after it.
    fn run_from(&mut self, contents: u64, first: u64) -> Attempt<Option<Run>> {
        match self.next_of(contents, RUN, &first.to_be_bytes(), true)? {
            Some((rest, value)) => Ok(Some(Run::read(self.home, &rest, &value)?)),
            None => Ok(None),
        }
    }

    fn put_run(&mut self, contents: u64, run: &Run) {
        self.put(key(contents, RUN, &run.first.to_be_bytes()), run.value());
    }

    /// Block `block` of a file, which is in `run`.
    fn page(&mut self, run: &Run, block: u64) -> Attempt<Rc<Page>> {
        let i = block - run.first;
        self.contents_block(run.start + i, u32_at(&run.sums, SUM * i as usize))
    }

    /// Block `block` of contents, or zeros where there is none.
    fn page_at(&mut self, contents: u64, block: u64) -> Attempt<Rc<Page>> {
        match self.run_at(contents, block)?.filter(|run| block < run.end()) {
            Some(run) => self.page(&run, block),
            None => Ok(zeros()),
        }
    }

    /// Takes blocks `from..to` out of contents: how many there were.
    fn cut(&mut self, contents: u64, from: u64, to: u64) -> Attempt<u64> {
        let mut gone = 0;
        let mut at = self.run_at(contents, from)?.map_or(from, |run| run.first);
        while let Some(run) = self.run_from(contents, at)?.filter(|run| run.first < to) {
            at = run.end();
            let (first, end) = (run.first.max(from), run.end().min(to));
            if first >= end {
                continue;
            }
            if run.first < first {
                self.put_run(contents, &run.part(run.first, first));
            } else {
                self.remove(key(contents, RUN, &first.to_be_bytes()));
            }
            if end < run.end() {
                self.put_run(contents, &run.part(end, run.end()));
            }
            self.release(run.start + (first - run.first), end - first)?;
            gone += end - first;
        }
        Ok(gone)
    }

    /// Puts blocks into contents from block `first` on, where there are
    /// none.
    fn fill(&mut self, contents: u64, first: u64, pages: &[Rc<Page>]) -> Attempt<()> {
        let mut at = first;
        let mut left = pages;
        while !left.is_empty() {
            // On from where the file goes on before them, if there is room.
            // The run there is filled up first.
            let before = match at.checked_sub(1) {
                Some(before) => self.run_at(contents, before)?.filter(|run| run.end() == at),
                None => None,
            };
            let near = before.as_ref().map_or(self.contents_at, |run| run.start + run.count());
            let before = before.filter(|run| run.count() < MOST_RUN);
            let most = MOST_RUN - before.as_ref().map_or(0, Run::count);
            let (start, count) = self.take(near, most.min(left.len() as u64))?;
            let mut run = match before {
                Some(run) if near == start => run,
                _ => Run { first: at, start, sums: Vec::new() },
            };
            let (pages, rest) = left.split_at(count as usize);
            for (block, page) in (start..).zip(pages) {
                let sum = checksum(&page[..]);
                run.sums.extend(sum.to_le_bytes());
                self.pages.insert(block, (page.clone(), sum));
            }
            self.put_run(contents, &run);
            at += count;
            left = rest;
        }
        Ok(())
    }

    // Sharing.

    /// One file less uses these blocks. Those that none does are let go.
    pub(super) fn release(&mut self, start: u64, count: u64) -> Attempt<()> {
        self.recount(start, count, |users| users.checked_sub(1))
    }

    /// Gives blocks as many users as `change` makes of those they have, one
    /// part after another: a record tells of those with two or more.
    fn recount(&mut self, start: u64, count: u64, change: impl Fn(u32) -> Option<u32>) -> Attempt<()> {
        let end = start + count;
        let mut at = start;
        while at < end {
            // The part from here on that has the same users.
            let (part_end, users) = match self.shared_at(at)? {
                Some((first, first_end, users)) => {
                    self.remove(key(HOME, SHARED, &first.to_be_bytes()));
                    let part_end = first_end.min(end);
                    self.set_shared(first, at, users);
                    self.set_shared(part_end, first_end, users);
                    (part_end, users)
                }
                None => (self.shared_after(at)?.map_or(end, |next| next.min(end)), 1),
            };
            match change(users).ok_or(FsError::NoSpace)? {
                0 => {
                    for block in at..part_end {
                        self.pages.remove(&block);
                    }
                    self.freed.push((at, part_end - at));
                }
                users => self.set_shared(at, part_end, users),
            }
            at = part_end;
        }
        Ok(())
    }

    /// Records that `users` files use the blocks `start..end`.
    fn set_shared(&mut self, start: u64, end: u64, users: u32) {
        if start < end && users > 1 {
            let mut value = ((end - start) as u32).to_le_bytes().to_vec();
            value.extend(users.to_le_bytes());
            self.put(key(HOME, SHARED, &start.to_be_bytes()), value);
        }
    }

    /// The record that has this block: its first block, the one after its
    /// last, and how many files use them.
    fn shared_at(&mut self, block: u64) -> Attempt<Option<(u64, u64, u32)>> {
        let Some((rest, value)) = self.last_of(HOME, SHARED, &block.to_be_bytes())? else { return Ok(None) };
        if rest.len() != 8 || value.len() != 8 {
            return Err(FsError::Io.into());
        }
        let (start, count) = (u64::from_be_bytes(array(&rest, 0)), u64::from(u32_at(&value, 0)));
        let users = u32_at(&value, 4);
        if users < 2 {
            return Err(FsError::Io.into());
        }
        Ok((block < start + count).then_some((start, start + count, users)))
    }

    /// The first block after this one that a record has.
    fn shared_after(&mut self, block: u64) -> Attempt<Option<u64>> {
        let next = self.next_of(HOME, SHARED, &block.to_be_bytes(), false)?;
        Ok(next.filter(|(rest, _)| rest.len() == 8).map(|(rest, _)| u64::from_be_bytes(array(&rest, 0))))
    }

    // Contents in the tree.

    fn small(&mut self, details: &Details) -> Attempt<Vec<u8>> {
        let bytes = self.get(&key(details.contents, SMALL, &[]))?.unwrap_or_default();
        if bytes.len() as u64 == details.size { Ok(bytes) } else { Err(FsError::Io.into()) }
    }

    fn set_small(&mut self, details: &mut Details, bytes: Vec<u8>) {
        details.size = bytes.len() as u64;
        details.is_program = is_program(&bytes);
        let key = key(details.contents, SMALL, &[]);
        if bytes.is_empty() { self.remove(key) } else { self.put(key, bytes) }
    }

    /// Moves contents from the tree to a block.
    fn move_out(&mut self, details: &mut Details) -> Attempt<()> {
        let bytes = self.small(details)?;
        if !bytes.is_empty() {
            let mut page = zeros();
            Rc::make_mut(&mut page)[..bytes.len()].copy_from_slice(&bytes);
            self.remove(key(details.contents, SMALL, &[]));
            self.fill(details.contents, 0, &[page])?;
            details.blocks = 1;
        }
        details.is_small = false;
        Ok(())
    }

    /// Empties a file. Many blocks go on the list to clear, and it gets
    /// contents of another number.
    fn empty(&mut self, details: &mut Details) -> Attempt<()> {
        if !self.clear_few(details.contents)? {
            self.put(key(HOME, CLEAR, &details.contents.to_be_bytes()), Vec::new());
            details.contents = self.new_object();
        }
        (details.is_small, details.is_program) = (true, false);
        (details.size, details.blocks) = (0, 0);
        Ok(())
    }

    // What is asked for.

    /// Whether contents of so many blocks have room.
    pub fn has_room(&self, blocks: u64) -> Attempt<()> {
        if blocks > self.home.free() { Err(FsError::NoSpace.into()) } else { Ok(()) }
    }

    /// Up to `count` bytes of a file from `offset` on; fewer at its end.
    pub fn read(&mut self, object: u64, offset: u64, count: usize) -> Attempt<Vec<u8>> {
        let details = self.file(object)?;
        self.read_from(&details, offset, count)
    }

    /// The same of what these are the details of.
    pub(super) fn read_from(&mut self, details: &Details, offset: u64, count: usize) -> Attempt<Vec<u8>> {
        let start = offset.min(details.size);
        let end = offset.saturating_add(count as u64).min(details.size);
        if details.is_small {
            return Ok(self.small(details)?[start as usize..end as usize].to_vec());
        }
        let mut bytes = vec![0; (end - start) as usize];
        let mut is_waiting = false;
        let mut run: Option<Run> = None;
        let mut at = start;
        while at < end {
            let (block, skip) = (at / BYTES, (at % BYTES) as usize);
            let count = (BLOCK - skip).min((end - at) as usize);
            if !run.as_ref().is_some_and(|run| (run.first..run.end()).contains(&block)) {
                run = self.run_at(details.contents, block)?.filter(|run| block < run.end());
            }
            match run.as_ref().map(|run| self.page(run, block)) {
                Some(Ok(page)) => {
                    bytes[(at - start) as usize..][..count].copy_from_slice(&page[skip..skip + count]);
                }
                // All that is missing is asked for at once.
                Some(Err(Stop::Wait)) => is_waiting = true,
                Some(Err(error)) => return Err(error),
                None => {}
            }
            at += count as u64;
        }
        if is_waiting { Err(Stop::Wait) } else { Ok(bytes) }
    }

    /// Writes bytes into a file from `offset` on. Past its end, it becomes
    /// longer.
    pub fn write(&mut self, object: u64, offset: u64, bytes: &[u8]) -> Attempt<()> {
        let mut details = self.file(object)?;
        self.write_into(&mut details, offset, bytes)?;
        self.set_details(object, &details);
        Ok(())
    }

    /// The same to what these are the details of, which change with it.
    pub(super) fn write_into(&mut self, details: &mut Details, offset: u64, bytes: &[u8]) -> Attempt<()> {
        let end = offset.checked_add(bytes.len() as u64).filter(|&end| end <= MOST_BYTES).ok_or(FsError::NoSpace)?;
        (details.modified, details.changed) = (self.now, self.now);
        let size = details.size.max(end);
        if bytes.is_empty() {
            // Nothing is written, so the file is no longer either.
        } else if details.is_small && size <= MOST_SMALL {
            let mut all = self.small(details)?;
            all.resize(size as usize, 0);
            all[offset as usize..end as usize].copy_from_slice(bytes);
            self.set_small(details, all);
        } else {
            if details.is_small {
                self.move_out(details)?;
            }
            let first = offset / BYTES;
            let pages = self.pages_with(details.contents, offset, bytes)?;
            if first == 0 {
                details.is_program = is_program(&pages[0][..]);
            }
            let gone = self.cut(details.contents, first, first + pages.len() as u64)?;
            self.fill(details.contents, first, &pages)?;
            details.blocks = details.blocks.saturating_sub(gone) + pages.len() as u64;
            details.size = size;
        }
        Ok(())
    }

    /// The blocks that `bytes` go to, written into contents from `offset`
    /// on, as they are then.
    fn pages_with(&mut self, contents: u64, offset: u64, bytes: &[u8]) -> Attempt<Vec<Rc<Page>>> {
        let mut pages = Vec::new();
        let mut at = offset;
        let mut left = bytes;
        while !left.is_empty() {
            let skip = (at % BYTES) as usize;
            let (these, rest) = left.split_at(left.len().min(BLOCK - skip));
            pages.push(match page(these) {
                Some(whole) => whole,
                None => {
                    let mut page = self.page_at(contents, at / BYTES)?;
                    Rc::make_mut(&mut page)[skip..skip + these.len()].copy_from_slice(these);
                    page
                }
            });
            at += these.len() as u64;
            left = rest;
        }
        Ok(pages)
    }

    /// Makes a file `size` bytes long: cut short, or filled out with zeros.
    /// Of a large file up to `most` runs go at a time, from its end, and it
    /// is as long as what is left of it until the last; whether that is
    /// done.
    pub fn resize(&mut self, object: u64, size: u64, most: usize) -> Attempt<bool> {
        let mut details = self.file(object)?;
        if size > MOST_BYTES {
            return Err(FsError::NoSpace.into());
        }
        (details.modified, details.changed) = (self.now, self.now);
        let mut is_done = true;
        if size < details.size {
            self.leaves = 0;
        }
        if size == 0 {
            self.empty(&mut details)?;
        } else if details.is_small && size <= MOST_SMALL {
            let mut bytes = self.small(&details)?;
            bytes.resize(size as usize, 0);
            self.set_small(&mut details, bytes);
        } else if details.is_small {
            self.move_out(&mut details)?;
        } else if size < details.size {
            let end = size.div_ceil(BYTES);
            let mut left = self.home.at_once(most);
            while let Some(run) = self.run_at(details.contents, u64::MAX)?.filter(|run| run.end() > end) {
                if left == 0 {
                    is_done = false;
                    details.size = details.size.min(run.end() * BYTES);
                    break;
                }
                let gone = self.cut(details.contents, run.first.max(end), run.end())?;
                details.blocks = details.blocks.saturating_sub(gone);
                left -= 1;
            }
            if is_done && !size.is_multiple_of(BYTES) {
                // What is past a file's end in its last block is zeros.
                self.wipe_after(&mut details, end - 1, (size % BYTES) as usize)?;
            }
        }
        if is_done {
            details.size = size;
        }
        self.set_details(object, &details);
        Ok(is_done)
    }

    /// Makes what is after the first `kept` bytes of a file's block zeros.
    fn wipe_after(&mut self, details: &mut Details, block: u64, kept: usize) -> Attempt<()> {
        let Some(run) = self.run_at(details.contents, block)?.filter(|run| block < run.end()) else { return Ok(()) };
        // It takes a block, and gives none back while a copy has the old.
        self.may_use_reserve();
        let mut page = self.page(&run, block)?;
        Rc::make_mut(&mut page)[kept..].fill(0);
        if block == 0 {
            details.is_program = is_program(&page[..]);
        }
        self.cut(details.contents, block, block + 1)?;
        self.fill(details.contents, block, &[page])
    }

    /// Gives a file other contents, whole.
    pub fn replace(&mut self, object: u64, bytes: &[u8]) -> Attempt<()> {
        let mut details = self.file(object)?;
        self.empty(&mut details)?;
        (details.modified, details.changed) = (self.now, self.now);
        self.set_details(object, &details);
        self.write(object, 0, bytes)
    }

    /// Gives a file the contents of one that has no name yet
    /// ([`create_unnamed`](Self::create_unnamed)), which is no more then:
    /// so contents that were written in pieces come in one step.
    pub fn replace_with(&mut self, object: u64, unnamed: u64) -> Attempt<()> {
        self.exchange(object, unnamed)?;
        let mut details = self.unnamed(unnamed)?;
        self.empty(&mut details)?;
        self.remove(key(unnamed, DETAILS, &[]));
        self.remove(key(HOME, CLEAR, &unnamed.to_be_bytes()));
        Ok(())
    }

    /// Gives a file the contents of one that has no name yet, which has the
    /// file's then, for those who are to keep them.
    pub fn exchange(&mut self, object: u64, unnamed: u64) -> Attempt<()> {
        let (details, other) = (self.file(object)?, self.unnamed(unnamed)?);
        if object == unnamed {
            return Err(FsError::Invalid.into());
        }
        let with_contents_of = |of: &Details, details: &Details| Details {
            contents: of.contents,
            is_small: of.is_small,
            is_program: of.is_program,
            size: of.size,
            blocks: of.blocks,
            modified: self.now,
            changed: self.now,
            ..details.clone()
        };
        let (given, kept) = (with_contents_of(&other, &details), with_contents_of(&details, &other));
        self.set_details(object, &given);
        self.set_details(unnamed, &kept);
        Ok(())
    }

    /// Gives a file that has no name yet the contents of another, up to
    /// `most` runs at a time from block `at` of the file on: they share the
    /// blocks until either changes. The block to go on from, or `None` once
    /// it has them all. `Busy` if the other has changed since block 0: then
    /// the copy is begun again.
    pub fn share(&mut self, from: u64, unnamed: u64, at: u64, most: usize) -> Attempt<Option<u64>> {
        let (source, mut copy) = (self.file(from)?, self.unnamed(unnamed)?);
        if from == unnamed || at == 0 && (copy.size, copy.blocks) != (0, 0) {
            return Err(FsError::Invalid.into());
        }
        if at == 0 {
            // No one looks at these before it has a name.
            (copy.size, copy.changed) = (source.size, source.changed);
            (copy.is_small, copy.is_program, copy.mode) = (source.is_small, source.is_program, source.mode);
        } else if (copy.size, copy.changed) != (source.size, source.changed) {
            return Err(FsError::Busy.into());
        }
        if source.is_small {
            let bytes = self.small(&source)?;
            self.set_small(&mut copy, bytes);
        }
        let mut next = Some(at);
        for _ in 0..most {
            let Some(at) = next else { break };
            let run = self.run_from(source.contents, at)?;
            next = run.as_ref().map(Run::end);
            if let Some(run) = run {
                self.recount(run.start, run.count(), |users| users.checked_add(1))?;
                self.put_run(copy.contents, &run);
                copy.blocks += run.count();
            }
        }
        self.set_details(unnamed, &copy);
        Ok(next)
    }
}
