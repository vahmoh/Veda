// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! When memory runs out ([`abi::memory_class`]): the kernel ends the most
//! expendable process, of its class the one that holds the most, rather
//! than the process whose access found no page, which carries on; and a
//! process moves only towards the most expendable class. Before it ends
//! any, it takes back discardable memory (`vmo_flags::DISCARDABLE`), the
//! oldest first, which until then counts as free. A large object's memory
//! is free as soon as the object is gone. And whatever a program takes, the
//! system's services go on. What a process made is counted as long as it is
//! there, whoever has it ([`abi::MadeInfo`]).

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use abi::{Error, map_flags, memory_class, process_state, vmo_flags, vmo_info_flags};
use ipc::Bytes;
use proto::fs::open_flags;
use runtime::object::{Channel, Event, Process, Vmo};
use runtime::time::Duration;
use runtime::vm;

use crate::posix::start_copy_with;
use crate::{TestResult, check, vfs_client};

const MIB: usize = 1 << 20;
const PAGE: usize = abi::PAGE_SIZE;
/// What the memory copy fills memory down to, in MiB: enough for the
/// system's services to carry on meanwhile, which never touch so much.
const LEFT_MIB: usize = 32;
/// What the expendable copy holds, in MiB.
const HELD_MIB: usize = 48;

fn s<E: core::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// Memory programs may still take, beyond the kernel's reserve.
pub(crate) fn left() -> usize {
    runtime::object::system_info().map_or(0, |i| i.free_memory as usize)
}

/// Touches `len` bytes of new private memory, writing to each page a byte
/// of its own (`seed` and its number). Returns where it is.
fn touch(len: usize, seed: u8) -> Result<usize, Error> {
    let at = vm::allocate(None, len, 0, map_flags::READ | map_flags::WRITE)?;
    for (i, page) in (at..at + len).step_by(PAGE).enumerate() {
        // SAFETY: our fresh, writable memory.
        unsafe { core::ptr::write_volatile(page as *mut u8, seed.wrapping_add(i as u8)) };
    }
    Ok(at)
}

/// Whether the memory [`touch`] wrote still holds what it wrote.
fn intact(at: usize, len: usize, seed: u8) -> bool {
    (at..at + len).step_by(PAGE).enumerate().all(|(i, page)| {
        // SAFETY: memory `touch` mapped and wrote, mapped still.
        unsafe { core::ptr::read_volatile(page as *const u8) == seed.wrapping_add(i as u8) }
    })
}

/// Waits until `done`, looking every 50 ms, for `secs` at most.
pub(crate) fn until(secs: u64, what: &str, mut done: impl FnMut() -> bool) -> TestResult {
    let deadline = runtime::time::deadline_after(Duration::from_secs(secs));
    while !done() {
        if runtime::time::now_ns() >= deadline {
            return Err(format!("{what} not within {secs} s"));
        }
        runtime::time::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// The state of `p` (`abi::process_state`), or 0 if it cannot be read.
fn state(p: &Process) -> u32 {
    p.info().map_or(0, |i| i.state)
}

/// A large memory object that goes gives its memory back at once, as far as
/// programs can tell, though the kernel frees its frames a step at a time
/// (its `memory::freeing`): what is free is what it was before, and as much
/// is committed again and again, each time more than half of what there is.
/// Until the last of them is freed, the kernel keeps its record of them in
/// its heap: a page's entry in a B-tree, some 50 bytes for each 4 KiB, which
/// is about 12 MiB of an object of 800 MiB.
pub fn test_large_object_goes() -> TestResult {
    /// What the system's other programs may take or give back meanwhile
    /// (the shell starts again after `service restart`).
    const SLACK: usize = 16 * MIB;
    let before = left();
    if before < 256 * MIB {
        return Err(format!("only {} MiB left for programs to start with", before / MIB));
    }
    // No two of them fit in what is left.
    let size = (before / 3 * 2) & !(MIB - 1);
    // The kernel's record of the object's frames, which goes with them:
    // twice what it takes.
    let record = size / 32;
    for round in 1..=3 {
        let vmo = Vmo::create_committed(size)
            .map_err(|e| format!("{} MiB are not committed, the {round}. time: {e}", size / MIB))?;
        check(left() + size <= before + SLACK, "a committed object's memory is not free")?;
        drop(vmo);
        let after = left();
        if after + SLACK + record < before {
            return Err(format!(
                "a large object's memory is free as soon as it is gone: {} KiB were free before, {} KiB after the \
                 {round}. object of {} MiB went",
                before / 1024,
                after / 1024,
                size / MIB
            ));
        }
    }
    Ok(())
}

/// What a process made counts for as long as it is there, whoever has it: a
/// memory object once, by its size, however many handles it has and while
/// its last waits in a message that no one has read; and that message until
/// it is read, or gone unread with its channel. What others made counts
/// only with a message that carries it.
pub fn test_what_a_process_made() -> TestResult {
    let before = runtime::object::made().map_err(s)?;
    // Its memory, its unread messages, and others' memory in those.
    let since = || {
        let now = runtime::object::made().map_err(s)?;
        Ok::<_, String>((now.memory - before.memory, now.messages - before.messages, now.carried - before.carried))
    };
    let page = PAGE as u64;
    let ours = Vmo::create(3 * PAGE - 1).map_err(s)?;
    let second = ours.0.duplicate(None).map_err(s)?;
    check(ours.info().map_err(s)?.flags == vmo_info_flags::OWN, "a process's memory object is its own")?;
    check(since()? == (3 * page, 0, 0), "a memory object counts once, by its size")?;
    ours.set_size(4 * PAGE).map_err(s)?;
    check(since()? == (4 * page, 0, 0), "one that grew counts by the size it has now")?;
    let (end, other) = Channel::create().map_err(s)?;
    end.write(b"unread", alloc::vec![ours.into_handle()]).map_err(s)?;
    drop(second);
    let (memory, unread, carried) = since()?;
    check(memory == 4 * page && carried == 0, "one whose last handle waits in a message counts still, and once")?;
    check((6..page).contains(&unread), "a message counts until it is read")?;
    let message = other.read().map_err(s)?;
    check(since()? == (4 * page, 0, 0), "a message that was read counts no more")?;
    drop(message);
    check(since()? == (0, 0, 0), "a memory object that is gone counts no more")?;

    // The file system's: the copy of a file that it makes for who reads it.
    let files = vfs_client()?;
    let path = || String::from("/home/user/Documents/systest-made.txt");
    let fd = files.open(path(), open_flags::WRITE | open_flags::CREATE).map_err(s)?.map_err(s)?;
    files.write(fd, 0, Bytes(alloc::vec![7; 5 * PAGE])).map_err(s)?.map_err(s)?;
    files.close(fd).map_err(s)?.map_err(s)?;
    let copy = files.read_file(path()).map_err(s)?.map_err(s);
    files.remove(path()).map_err(s)?.map_err(s)?;
    let (theirs, _) = copy?;
    check(theirs.info().map_err(s)?.flags == 0, "another's memory object is not the process's own")?;
    check(since()? == (0, 0, 0), "another's memory object does not count")?;
    end.write(b"unread", alloc::vec![theirs.into_handle()]).map_err(s)?;
    let (memory, unread, carried) = since()?;
    check(memory == 0 && unread > 0 && carried == 5 * page, "one that an unread message carries counts")?;
    drop(other);
    check(since()? == (0, 0, 0), "a message gone unread counts no more, nor what it carried")
}

/// What a page of discardable memory holds that was written as its page
/// `page`, for the `time`th time.
fn block(page: usize, time: usize) -> [u8; PAGE] {
    let mut bytes = [0; PAGE];
    for (i, word) in bytes.as_chunks_mut().0.iter_mut().enumerate() {
        *word = (page << 20 | time << 10 | i).to_le_bytes();
    }
    bytes
}

/// Discardable memory is read and written by calls alone. A page that was
/// never written is not there. What a call writes of a page that is not
/// there is all the page holds.
pub fn test_discardable() -> TestResult {
    let vmo = Vmo::create_with(8 * PAGE, vmo_flags::DISCARDABLE).map_err(s)?;
    let mut page = [0xff; PAGE];
    check(vmo.read(0, &mut page) == Err(Error::NotFound), "a page never written is not there")?;
    vmo.write(PAGE, &block(1, 0)).map_err(s)?;
    vmo.read(PAGE, &mut page).map_err(s)?;
    check(page == block(1, 0), "a page that was written reads back")?;
    // The end of a page that is not there, then the start of one that is.
    vmo.write(PAGE - 2, b"over").map_err(s)?;
    let mut both = [0xff; 2 * PAGE];
    vmo.read(0, &mut both).map_err(s)?;
    check(both[..PAGE - 2].iter().all(|&b| b == 0), "the rest of a page written in part is zeros")?;
    check(both[PAGE - 2..PAGE + 2] == *b"over", "what was written across two pages")?;
    check(both[PAGE + 2..] == block(1, 0)[2..], "the rest of a page that was there stays")?;
    check(vmo.read(PAGE, &mut both) == Err(Error::NotFound), "a page that is there, then one that is not")?;

    let discardable = |size: usize, flags: usize| Vmo::create_with(size, vmo_flags::DISCARDABLE | flags).err();
    let refused = [
        (vmo.map(0, PAGE, map_flags::READ).err(), Error::AccessDenied, "a mapping"),
        (vmo.slice(0, PAGE).err(), Error::NotSupported, "a slice"),
        (vmo.phys_addr(0).err(), Error::NotSupported, "the address of a page"),
        (vmo.set_size(16 * PAGE).err(), Error::InvalidArgs, "growing it"),
        (vmo.write(8 * PAGE - 1, b"no").err(), Error::OutOfRange, "writing past the end"),
        (vmo.read(8 * PAGE, &mut page[..1]).err(), Error::OutOfRange, "reading past the end"),
        (discardable(PAGE, vmo_flags::COMMIT), Error::InvalidArgs, "pages from the start"),
        (discardable(PAGE, vmo_flags::WRITE_COMBINING), Error::InvalidArgs, "write-combining memory"),
        (discardable(0, 0), Error::InvalidArgs, "no size"),
    ];
    for (got, expected, what) in refused {
        check(got == Some(expected), &format!("discardable memory: {what} is refused: {got:?}"))?;
    }
    Ok(())
}

/// Discardable pages count as free memory, and as no one's. Where memory is
/// short they are taken back, those written longest ago first, and no more
/// than it takes; what stays reads back. No process is ended for memory
/// while there are any. They never keep the kernel from the large buffers
/// it needs.
pub fn test_taken_back() -> TestResult {
    let before = left();
    if before < 512 * MIB {
        return Err(format!("only {} MiB left for programs to start with", before / MIB));
    }
    let held = start_copy_with(&["hold", "16", "expendable"])?;
    let result = until(20, "the expendable copy holding its memory", || {
        held.info().is_ok_and(|i| i.memory_bytes as usize >= 16 * MIB)
    })
    .and_then(|()| oldest_first(&held))
    .and_then(|()| more_than_memory(&held));
    let _ = held.kill();
    result?;
    until(20, "the memory free again", || left() + 16 * MIB >= before)
}

/// Whether page `page` of `vmo` is there, as it was written the `time`th
/// time: an error if it is there otherwise.
fn there(vmo: &Vmo, page: usize, time: usize) -> Result<bool, String> {
    let mut bytes = [0; PAGE];
    match vmo.read(page * PAGE, &mut bytes) {
        Ok(()) if bytes == block(page, time) => Ok(true),
        Ok(()) => Err(format!("discardable page {page} is not what was written")),
        Err(Error::NotFound) => Ok(false),
        Err(e) => Err(format!("reading discardable page {page}: {e}")),
    }
}

/// Memory taken until half of the discardable pages have to go.
fn oldest_first(expendable: &Process) -> TestResult {
    const PAGES: usize = 256 * MIB / PAGE;
    /// The first pages, which are written twice, and so are the newest.
    const TWICE: usize = PAGES / 4;
    /// What the system's other programs may take or give back meanwhile.
    const SLACK: usize = 16 * MIB;
    let mine = || runtime::object::process_self_info().map(|i| i.memory_bytes as usize).map_err(s);
    let (before, counted) = (left(), mine()?);
    let vmo = Vmo::create_with(PAGES * PAGE, vmo_flags::DISCARDABLE).map_err(s)?;
    for (page, time) in (0..PAGES).map(|page| (page, 0)).chain((0..TWICE).map(|page| (page, 1))) {
        vmo.write(page * PAGE, &block(page, time)).map_err(|e| format!("writing page {page}: {e}"))?;
    }
    check(left() + SLACK >= before, "discardable pages count as free memory")?;
    check(mine()? < counted + MIB, "discardable pages are not counted as the writer's")?;
    // Newer ones, whose memory goes: they are free, and are taken first.
    let other = Vmo::create_with(PAGES / 2 * PAGE, vmo_flags::DISCARDABLE).map_err(s)?;
    for page in 0..PAGES / 2 {
        other.write(page * PAGE, &block(page, 0)).map_err(|e| format!("writing another page {page}: {e}"))?;
    }
    drop(other);
    let size = (left() - PAGES * PAGE / 2) & !(PAGE - 1);
    let flags = map_flags::READ | map_flags::WRITE | map_flags::COMMIT;
    let at = vm::allocate(None, size, 0, flags).map_err(|e| format!("{} MiB with pages to take: {e}", size / MIB))?;
    // What the kernel keeps of the memory it gave takes some too.
    let room = left();
    // As they were written, the oldest first.
    let pages = (TWICE..PAGES).map(|page| (page, 0)).chain((0..TWICE).map(|page| (page, 1)));
    let kept = pages.map(|(page, time)| there(&vmo, page, time)).collect::<Result<Vec<bool>, _>>();
    vm::unmap(None, at, size).map_err(s)?;
    let kept = kept?;
    let count = kept.iter().filter(|&&kept| kept).count();
    let what = format!("{count} of {PAGES} discardable pages are there with {} MiB free", room / MIB);
    check(count < PAGES * 3 / 4 && (count * PAGE).abs_diff(room) < SLACK, &what)?;
    // One in the way of the kernel's large buffers may go at any age.
    let younger = kept[PAGES - count..].iter().filter(|&&kept| !kept).count();
    check(younger < PAGES / 64, &format!("{younger} discardable pages went before older ones"))?;
    check(state(expendable) == process_state::RUNNING, "a process is ended with discardable pages to take back")
}

/// New memory shows nothing of what its frames held before: what no one
/// wrote of it is zeros.
fn nothing_shows() -> TestResult {
    let vmo = Vmo::create_with(PAGE, vmo_flags::DISCARDABLE).map_err(s)?;
    vmo.write(100, b"x").map_err(s)?;
    let mut page = [0xff; PAGE];
    vmo.read(0, &mut page).map_err(s)?;
    let written = page[100] == b'x' && page.iter().filter(|&&b| b != 0).count() == 1;
    check(written, "a discardable page written in part holds something else")?;
    crate::pagers::last_page()
}

/// More discardable pages than there is memory, then buffers of the
/// kernel's that need frames in a row.
fn more_than_memory(expendable: &Process) -> TestResult {
    /// The pages a call writes.
    const STEP: usize = 64;
    /// The kernel's buffers: messages, as many as a channel holds.
    const CHANNELS: usize = 24;
    const MESSAGES: usize = 64;
    let total = runtime::object::system_info().map_err(s)?.total_memory as usize;
    let pages = (total + 64 * MIB) / PAGE / STEP * STEP;
    let vmo = Vmo::create_with(pages * PAGE, vmo_flags::DISCARDABLE).map_err(s)?;
    let mut bytes = Vec::with_capacity(STEP * PAGE);
    for first in (0..pages).step_by(STEP) {
        bytes.clear();
        (first..first + STEP).for_each(|page| bytes.extend_from_slice(&block(page, 0)));
        vmo.write(first * PAGE, &bytes).map_err(|e| format!("writing page {first}: {e}"))?;
    }
    check(!there(&vmo, 0, 0)?, "the oldest page is there still, of more than there is memory")?;
    check(there(&vmo, pages - 1, 0)?, "the newest page has gone, of more than there is memory")?;
    check(state(expendable) == process_state::RUNNING, "a process is ended for discardable pages")?;
    // Every frame that is free held one of them.
    nothing_shows()?;

    // Every other page of the oldest is made new: the next to go are apart
    // from each other.
    let mut oldest = 0;
    while !there(&vmo, oldest, 0)? {
        oldest += STEP;
    }
    let renewed = oldest..(oldest + 256 * MIB / PAGE).min(pages);
    for page in renewed.clone().step_by(2) {
        vmo.write(page * PAGE, &block(page, 1)).map_err(|e| format!("writing page {page} again: {e}"))?;
    }
    let message: Vec<u8> = (0..abi::CHANNEL_MAX_BYTES).map(|i| (i % 253) as u8).collect();
    let mut channels = Vec::new();
    for _ in 0..CHANNELS {
        let (ours, theirs) = Channel::create().map_err(s)?;
        for n in 0..MESSAGES {
            ours.write(&message, Vec::new()).map_err(|e| format!("message {n} with pages to take back: {e}"))?;
        }
        channels.push((ours, theirs));
    }
    for page in renewed.end..pages {
        there(&vmo, page, 0)?;
    }
    for page in renewed {
        there(&vmo, page, usize::from((page - oldest).is_multiple_of(2)))?;
    }
    for (_, theirs) in &channels {
        for _ in 0..MESSAGES {
            check(theirs.read().map_err(s)?.bytes == message, "a message among pages that were taken back")?;
        }
    }
    check(state(expendable) == process_state::RUNNING, "a process is ended for the kernel's buffers")
}

/// The kernel finds the memory it needs in whatever pieces it is free. A
/// process that gives back every other page it holds leaves no two free
/// frames next to each other, and what the kernel keeps for processes takes
/// more than a frame at a time: the queue of a channel with many messages, the
/// bytes of a large one, the table of a process's handles. Made only of frames
/// in a row, the first of them that found none stopped the system.
pub fn test_memory_in_pieces() -> TestResult {
    const FLAGS: usize = map_flags::READ | map_flags::WRITE | map_flags::COMMIT;
    /// What is left free in the end, in pieces, beyond the kernel's reserve.
    const FREE: usize = 64 * MIB;
    /// What is given back in pieces: that, and as much as the reserve is at
    /// most, which may be in one piece before.
    const PIECES: usize = FREE + 64 * MIB;
    let before = left();
    if before < 512 * MIB {
        return Err(format!("only {} MiB left for programs to start with", before / MIB));
    }
    let most = (before - FREE) & !(PAGE - 1);
    let all = vm::allocate(None, most, 0, FLAGS).map_err(|e| format!("{} MiB: {e}", most / MIB))?;
    for page in (all..all + 2 * PIECES).step_by(2 * PAGE) {
        vm::decommit(None, page, PAGE).map_err(s)?;
    }
    // The kernel hands frames out in turn, from the last it gave: those
    // still next to each other go first, and pieces stay.
    let more = (left() - FREE) & !(PAGE - 1);
    let rest = vm::allocate(None, more, 0, FLAGS).map_err(|e| format!("{} MiB more: {e}", more / MIB))?;
    let result = kernel_buffers();
    vm::unmap(None, rest, more).map_err(s)?;
    vm::unmap(None, all, most).map_err(s)?;
    result
}

/// What the kernel keeps for processes that takes more than a frame.
fn kernel_buffers() -> TestResult {
    const MESSAGES: usize = 500;
    const HANDLES: usize = 5000;
    let (ours, theirs) = Channel::create().map_err(s)?;
    for n in 0..MESSAGES {
        ours.write(&n.to_le_bytes(), Vec::new()).map_err(|e| format!("message {n}: {e}"))?;
    }
    let mut events = Vec::with_capacity(HANDLES);
    for n in 0..HANDLES {
        events.push(Event::create().map_err(|e| format!("handle {n}: {e}"))?);
    }
    let large: Vec<u8> = (0..abi::CHANNEL_MAX_BYTES).map(|i| (i % 253) as u8).collect();
    ours.write(&large, Vec::new()).map_err(|e| format!("a message of {} KiB: {e}", large.len() / 1024))?;
    for n in 0..MESSAGES {
        check(theirs.read().map_err(s)?.bytes == n.to_le_bytes(), "each message is what was sent")?;
    }
    check(theirs.read().map_err(s)?.bytes == large, "the large message is what was sent")?;
    for event in &events {
        event.signal().map_err(s)?;
    }
    Ok(())
}

/// An application that takes all but a little of the memory, and a smaller
/// process that made itself expendable: when this process then touches
/// more memory than is left, the expendable one is ended, not this one, nor
/// the application that holds the most. When it touches more again, the
/// application holding the most goes, never this one, which holds less.
/// Each is ended for memory, and what this process wrote is intact.
pub fn test_memory_runs_out() -> TestResult {
    let me = runtime::object::process_self_info().map_err(s)?;
    check(
        me.memory_class as usize == memory_class::APPLICATION,
        "a program the kernel command line asked for is an application's memory class",
    )?;
    if left() < 256 * MIB {
        return Err(format!("only {} MiB left for programs to start with", left() / MIB));
    }
    let held_mib = HELD_MIB.to_string();
    let held = start_copy_with(&["hold", &held_mib, "expendable"])?;
    until(20, "the expendable copy holding its memory", || {
        held.info().is_ok_and(|i| {
            i.memory_bytes as usize >= HELD_MIB * MIB && i.memory_class as usize == memory_class::EXPENDABLE
        })
    })?;
    check(
        runtime::process::set_memory_class(Some(&held), memory_class::APPLICATION) == Err(Error::AccessDenied),
        "a process is not moved back from the expendable class",
    )?;
    check(
        runtime::process::set_memory_class(Some(&held), 3) == Err(Error::InvalidArgs),
        "an unknown class is refused",
    )?;
    let left_mib = LEFT_MIB.to_string();
    let filler = start_copy_with(&["fill", &left_mib])?;
    let result = (|| {
        until(60, "memory filled", || left() <= (LEFT_MIB + 16) * MIB && state(&filler) == process_state::RUNNING)?;
        check(state(&held) == process_state::RUNNING, "the expendable copy holds its memory still")?;
        // More than is left: the expendable copy makes room.
        let first = 2 * LEFT_MIB * MIB;
        let a = touch(first, 1).map_err(s)?;
        check(state(&held) == process_state::OUT_OF_MEMORY, "the expendable copy is ended for memory")?;
        check(state(&filler) == process_state::RUNNING, "the application holding the most is not, yet")?;
        check(intact(a, first, 1), "this process's memory holds what it wrote")?;
        // Again: the application holding the most goes, not this one.
        let second = left() + 64 * MIB;
        let b = touch(second, 2).map_err(s)?;
        check(state(&filler) == process_state::OUT_OF_MEMORY, "the application holding the most is ended")?;
        check(intact(a, first, 1) && intact(b, second, 2), "this process's memory holds what it wrote still")?;
        vm::unmap(None, a, first).map_err(s)?;
        vm::unmap(None, b, second).map_err(s)
    })();
    // Whatever failed, nothing is left holding the memory.
    let _ = filler.kill();
    let _ = held.kill();
    result
}

/// A process holds the memory of an object it fills with calls as it does
/// memory it has mapped: when memory runs out, the one that took it so goes,
/// not another application, which holds less.
pub fn test_unmapped_memory_counts() -> TestResult {
    if left() < 256 * MIB {
        return Err(format!("only {} MiB left for programs to start with", left() / MIB));
    }
    let held = start_copy_with(&["hold", &HELD_MIB.to_string()])?;
    until(20, "the copy holding its memory", || held.info().is_ok_and(|i| i.memory_bytes as usize >= HELD_MIB * MIB))?;
    let filler = start_copy_with(&["fill", &LEFT_MIB.to_string(), "unmapped"])?;
    let result = (|| {
        until(60, "memory filled", || left() <= (LEFT_MIB + 16) * MIB && state(&filler) == process_state::RUNNING)?;
        check(state(&held) == process_state::RUNNING, "the application that holds less is there")?;
        let bytes = 2 * LEFT_MIB * MIB;
        let at = touch(bytes, 1).map_err(s)?;
        check(state(&held) == process_state::RUNNING, "the application that holds less is not ended")?;
        check(state(&filler) == process_state::OUT_OF_MEMORY, "the one that filled an object is ended")?;
        vm::unmap(None, at, bytes).map_err(s)
    })();
    let _ = filler.kill();
    let _ = held.kill();
    result
}

/// The system's services go on while a program takes the last of the memory
/// again and again: a file in the home directory can be written to the disk
/// after, which the file system and the disk's driver both still have.
pub fn test_services_outlive_memory() -> TestResult {
    const FILE: &str = "/home/user/Documents/systest-memory.bin";
    const SAVED: usize = 64 * 1024;
    let fs = vfs_client()?;
    // A service that lost an answer fails the test rather than hangs it.
    fs.set_timeout(5_000_000_000);
    let save = |byte: u8| -> TestResult {
        let data = Vmo::create(SAVED).map_err(s)?;
        data.write(0, &[byte; SAVED]).map_err(s)?;
        fs.write_file(FILE.into(), data, SAVED as u64).map_err(s)?.map_err(s)?;
        fs.sync().map_err(s)?.map_err(s)
    };
    let end = runtime::time::deadline_after(Duration::from_secs(4));
    let mut saved = 0u32;
    while runtime::time::now_ns() < end {
        let squeezer = start_copy_with(&["squeeze"])?;
        while runtime::time::now_ns() < end && state(&squeezer) == process_state::RUNNING {
            // This process's own calls may fail for want of memory, as any
            // application's may.
            saved += u32::from(save(1).is_ok());
        }
        let _ = squeezer.kill();
        until(20, "the copy that takes the memory ending", || state(&squeezer) != process_state::RUNNING)?;
    }
    save(2).map_err(|e| format!("a file saved once there is memory again ({saved} times meanwhile): {e}"))?;
    let (data, len) = fs.read_file(FILE.into()).map_err(s)?.map_err(s)?;
    let mut last = [0u8; 1];
    data.read(SAVED - 1, &mut last).map_err(s)?;
    check(len == SAVED as u64 && last == [2], "the file holds what was saved last")?;
    fs.remove(FILE.into()).map_err(s)?.map_err(s)
}

/// `systest squeeze`: takes all the memory there is, by calls that are
/// refused more rather than by accesses that end someone, then lets the last
/// of it go and takes it again, until it is ended.
pub fn squeeze() -> i32 {
    // What is taken again and again: little, so that it is often.
    const LAST: usize = 4 * MIB;
    let all = left() + LAST;
    let (Ok(()), Ok(most)) = (runtime::process::set_memory_class(None, memory_class::EXPENDABLE), Vmo::create(all))
    else {
        return 2;
    };
    // A byte to a page: a call with more takes a page of its own meanwhile,
    // and so leaves one.
    let mut pages = (0..all).step_by(PAGE);
    while left() > LAST && pages.next().is_some_and(|at| most.write(at, &[1]).is_ok()) {}
    loop {
        let Ok(last) = Vmo::create(all) else { continue };
        let mut pages = (0..all).step_by(PAGE);
        let end = runtime::time::deadline_after(Duration::from_millis(5));
        while runtime::time::now_ns() < end {
            let _ = pages.next().is_some_and(|at| last.write(at, &[1]).is_ok());
        }
        drop(last);
        runtime::time::sleep(Duration::from_millis(1));
    }
}

/// `systest hold MIB [expendable]`: moves itself to the expendable class
/// if asked, touches MIB of memory, then waits to be ended.
pub fn hold() -> i32 {
    let args = runtime::env::args();
    let Some(mib) = args.get(2).and_then(|a| a.parse::<usize>().ok()) else { return 2 };
    if args.get(3).is_some_and(|a| a == "expendable")
        && runtime::process::set_memory_class(None, memory_class::EXPENDABLE).is_err()
    {
        return 3;
    }
    if touch(mib * MIB, 0).is_err() {
        return 4;
    }
    loop {
        runtime::time::sleep(Duration::from_secs(60));
    }
}

/// `systest fill MIB [unmapped]`: takes memory until only MIB is left to
/// programs, touching its own, or filling an object it does not map, then
/// waits to be ended.
pub fn fill() -> i32 {
    let args = runtime::env::args();
    let Some(mib) = args.get(2).and_then(|a| a.parse::<usize>().ok()) else { return 2 };
    let _object = match args.get(3).map(String::as_str) {
        Some("unmapped") => fill_object(mib * MIB),
        _ => {
            fill_private(mib * MIB);
            None
        }
    };
    loop {
        runtime::time::sleep(Duration::from_secs(60));
    }
}

/// Touches memory until only `target` bytes are left to programs: never
/// more than is left, so that its accesses end no one.
fn fill_private(target: usize) {
    const STEP: usize = 16 * MIB;
    loop {
        let spare = left().saturating_sub(target);
        if spare < PAGE {
            return;
        }
        // A little short of what is spare, as others take memory too.
        let step = spare.min(STEP);
        let len = (step - step / 8) & !(PAGE - 1);
        if len == 0 || touch(len, 0).is_err() {
            return;
        }
    }
}

/// An object filled until only `target` bytes are left to programs.
fn fill_object(target: usize) -> Option<Vmo> {
    let object = Vmo::create(left()).ok()?;
    let bytes = [1u8; PAGE];
    let mut at = 0;
    while left() > target && object.write(at, &bytes).is_ok() {
        at += PAGE;
    }
    Some(object)
}
