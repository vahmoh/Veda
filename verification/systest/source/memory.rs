// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! When memory runs out ([`abi::memory_class`]): the kernel ends the most
//! expendable process, of its class the one that holds the most, rather
//! than the process whose access found no page, which carries on; and a
//! process moves only towards the most expendable class. Before it ends
//! any, it takes back discardable memory (`vmo_flags::DISCARDABLE`), the
//! oldest first, which until then counts as free. And a large object's
//! memory is free as soon as the object is gone.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use abi::{Error, map_flags, memory_class, process_state, vmo_flags};
use runtime::object::{Channel, Process, Vmo};
use runtime::time::Duration;
use runtime::vm;

use crate::posix::start_copy_with;
use crate::{TestResult, check};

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

/// `systest fill MIB`: touches memory until only MIB is left to programs,
/// then waits to be ended. It never touches more than is left, so that its
/// own accesses end no one.
pub fn fill() -> i32 {
    const STEP: usize = 16 * MIB;
    let Some(mib) = runtime::env::args().get(2).and_then(|a| a.parse::<usize>().ok()) else { return 2 };
    let target = mib * MIB;
    loop {
        let spare = left().saturating_sub(target);
        if spare < PAGE {
            break;
        }
        // A little short of what is spare, as others take memory too.
        let step = spare.min(STEP);
        let len = (step - step / 8) & !(PAGE - 1);
        if len == 0 || touch(len, 0).is_err() {
            break;
        }
    }
    loop {
        runtime::time::sleep(Duration::from_secs(60));
    }
}
