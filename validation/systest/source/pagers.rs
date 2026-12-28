// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Memory a program supplies a page at a time (`pager_create`). A page that
//! is not there is asked for once, however many need it, and they wait until
//! it is supplied or cannot be had. A call waits so too for the pages it
//! reads, but fails in the pager's own process. A wait ends with its thread,
//! its memory and its pager. Whatever reaches the memory keeps it in use;
//! that the last of it went is told once. No one writes it but its pager,
//! whose changes everyone sees.
//!
//! The pager is this process. The others that need its pages are copies of
//! it ([`Twin`]). Making one takes a resource ([`RESOURCE`]).

use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::signals::{READABLE, SIGNALED, TERMINATED};
use abi::startup::role;
use abi::{
    Error, ForeignState, PagerRequest, RawHandle, Rights, WaitItem, foreign_exit, map_flags, nr, process_state,
    resource_kind,
};
use runtime::object::{self, Channel, Event, Handle, Pager, Port, Process, Resource, Socket, Vmo};
use runtime::sync::Lazy;
use runtime::sys::call;
use runtime::thread::{self, JoinHandle};
use runtime::time::Duration;
use runtime::vm;

use crate::architecture::foreign::{READ_TLS, SYSCALL, defer_entry, loaded, page_fault, pc};
use crate::foreign::{Code, HOST_TLS, set_tls};
use crate::memory::{left, until};
use crate::{TestResult, check};

const PAGE: usize = abi::PAGE_SIZE;
/// What the tests' memory is known by to its pager.
const KEY: u64 = 0x5eda;
/// The request that says that no one reaches that memory any more.
const END: PagerRequest = PagerRequest { key: KEY, offset: 0, len: 0 };

fn s<E: core::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// What allows this program to make pagers: from `init`, which gives it to
/// the systest that the kernel command line asks for.
static RESOURCE: Lazy<Option<Resource>> =
    Lazy::new(|| runtime::env::take_handle(role::PAGER_RESOURCE).map(Resource::from_handle));

fn resource() -> Result<&'static Resource, String> {
    RESOURCE.get().as_ref().ok_or_else(|| "this program was given no resource to make pagers with".to_string())
}

fn new_pager() -> Result<Pager, String> {
    Pager::create(resource()?).map_err(|e| format!("making a pager: {e}"))
}

/// The deadline of what is to happen soon.
fn deadline() -> u64 {
    runtime::time::deadline_after(Duration::from_secs(20))
}

/// Gives what is not to happen the time to happen.
fn moment() {
    runtime::time::sleep(Duration::from_millis(50));
}

/// The byte at `offset` in the tests' memory: no two pages hold the same.
fn byte(offset: usize) -> u8 {
    (offset % 251 + offset / PAGE * 3) as u8
}

fn peek(at: usize) -> u8 {
    // SAFETY: memory the test mapped, readable.
    unsafe { core::ptr::read_volatile(at as *const u8) }
}

/// Whether the `len` bytes at address `at` are those of the tests' memory
/// from `offset` on.
fn holds(at: usize, offset: usize, len: usize) -> bool {
    (0..len).all(|i| peek(at + i) == byte(offset + i))
}

/// The requests that wait to be taken now.
fn requests(pager: &Pager) -> Result<Vec<PagerRequest>, String> {
    let mut out = [PagerRequest::default(); abi::PAGER_TAKE_MAX];
    let n = pager.take(&mut out).map_err(s)?;
    Ok(out[..n].to_vec())
}

/// Memory of a pager of this process's, mapped whole to be read.
struct Paged {
    pager: Pager,
    map: vm::Mapping,
}

impl Paged {
    fn new(pages: usize) -> Result<Paged, String> {
        let pager = new_pager()?;
        let vmo = pager.create_vmo(pages * PAGE, KEY).map_err(s)?;
        let map = vm::Mapping::new(vmo, pages * PAGE, map_flags::READ).map_err(s)?;
        Ok(Paged { pager, map })
    }

    /// Where page `page` is mapped.
    fn page(&self, page: usize) -> usize {
        self.map.addr() + page * PAGE
    }

    /// Another handle to the memory, for a copy of this process.
    fn handle(&self) -> Result<Handle, String> {
        self.map.vmo().0.duplicate(None).map_err(s)
    }

    /// Supplies `count` pages from page `first` on.
    fn supply(&self, first: usize, count: usize) -> TestResult {
        let bytes: Vec<u8> = (first * PAGE..(first + count) * PAGE).map(byte).collect();
        self.pager.supply(KEY, (first * PAGE) as u64, &bytes).map_err(|e| format!("supplying page {first}: {e}"))
    }

    /// Says that `count` pages from page `first` on cannot be had.
    fn fail(&self, first: usize, count: usize) -> TestResult {
        let (offset, len) = ((first * PAGE) as u64, (count * PAGE) as u64);
        self.pager.fail(KEY, offset, len).map_err(|e| format!("failing page {first}: {e}"))
    }

    /// Waits until a request waits to be taken.
    fn wait(&self) -> TestResult {
        self.pager.wait(READABLE, deadline()).map(|_| ()).map_err(|e| format!("no page is asked for: {e}"))
    }

    /// The pages whose requests wait now: the first of each and how many.
    fn waiting(&self) -> Result<Vec<(usize, usize)>, String> {
        let taken = requests(&self.pager)?;
        check(taken.iter().all(|r| r.key == KEY && r.len > 0), &format!("requests for pages: {taken:?}"))?;
        Ok(taken.iter().map(|r| (r.offset as usize / PAGE, r.len as usize / PAGE)).collect())
    }

    /// The same, once one waits.
    fn asked(&self) -> Result<Vec<(usize, usize)>, String> {
        self.wait()?;
        self.waiting()
    }
}

/// What a [`Worker`] is told to do that is no system call.
mod order {
    /// Reads the byte at an address.
    pub const PEEK: usize = usize::MAX;
    /// [`super::sweep`], with its arguments.
    pub const SWEEP: usize = usize::MAX - 1;
    /// [`super::sweep_calls`], with its arguments.
    pub const SWEEP_CALLS: usize = usize::MAX - 2;
}

/// A thread of a copy of this process that does what it is told, one thing
/// after another: a system call, or one of [`order`].
struct Worker(Channel);

impl Worker {
    /// Tells it to make system call `what`, or to do what that says of
    /// [`order`].
    fn tell(&self, what: usize, args: [usize; 6]) -> TestResult {
        let words = [what, args[0], args[1], args[2], args[3], args[4], args[5]];
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        self.0.write(&bytes, Vec::new()).map_err(|e| format!("telling the copy: {e}"))
    }

    fn peek(&self, at: usize) -> TestResult {
        self.tell(order::PEEK, [at, 0, 0, 0, 0, 0])
    }

    /// What came of what it was told to do, once it is done.
    fn result(&self) -> Result<Result<usize, Error>, String> {
        let answer = self.0.read_blocking(deadline()).map_err(|e| format!("the copy says nothing: {e}"))?;
        let word = answer.bytes.first_chunk::<8>().ok_or("the copy's answer is short")?;
        Ok(Error::from_return(isize::from_le_bytes(*word)))
    }

    /// Whether it is still at it a moment later.
    fn busy(&self) -> bool {
        let soon = runtime::time::deadline_after(Duration::from_millis(20));
        self.0.wait(READABLE, soon) == Err(Error::TimedOut)
    }
}

/// A copy of this process (`process_fork`) with [`Worker`]s, mostly one. What
/// was mapped here as it was made it has at the same addresses.
struct Twin {
    process: Process,
    workers: Vec<Worker>,
}

impl Twin {
    /// A copy that `moved` go to, under the names they have here.
    fn new(moved: Vec<Handle>) -> Result<Twin, String> {
        Twin::with_workers(1, moved)
    }

    /// The same with `count` workers.
    fn with_workers(count: usize, mut moved: Vec<Handle>) -> Result<Twin, String> {
        let (mut workers, mut channels) = (Vec::new(), Vec::new());
        for _ in 0..count {
            let (ours, theirs) = Channel::create().map_err(s)?;
            workers.push(Worker(ours));
            channels.push(theirs.raw());
            moved.push(theirs.into_handle());
        }
        let names: Vec<RawHandle> = moved.iter().map(Handle::raw).collect();
        match runtime::process::fork(&names) {
            Ok(Some(process)) => {
                // They are the copy's now.
                for handle in moved {
                    let _ = handle.into_raw();
                }
                Ok(Twin { process, workers })
            }
            Ok(None) => {
                // To start a thread takes the heap, which no other thread
                // here is at: a test makes its copies before its threads.
                for &channel in &channels[1..] {
                    thread::spawn(move || obey(channel));
                }
                obey(channels[0])
            }
            Err(e) => Err(format!("process_fork: {e}")),
        }
    }

    /// Its state and exit code, once it has ended.
    fn ended(&self) -> Result<(u32, i64), String> {
        self.process.wait(TERMINATED, deadline()).map_err(|e| format!("the copy has not ended: {e}"))?;
        self.process.info().map(|i| (i.state, i.exit_code)).map_err(s)
    }
}

/// Its first worker's.
impl core::ops::Deref for Twin {
    type Target = Worker;

    fn deref(&self) -> &Worker {
        &self.workers[0]
    }
}

impl Drop for Twin {
    fn drop(&mut self) {
        let _ = self.process.kill();
    }
}

/// How a process ends whose access faults.
const CRASHED: (u32, i64) = (process_state::CRASHED, abi::EXIT_CODE_CRASHED);

/// What a [`Worker`] does until its process ends: what it is told on channel
/// `ch`, with system calls alone.
fn obey(ch: RawHandle) -> ! {
    let mut words = [0usize; 7];
    let mut actual = [0u32; 2];
    loop {
        let wait = [ch as usize, READABLE as usize, abi::DEADLINE_INFINITE as usize, 0, 0, 0];
        let read = [ch as usize, words.as_mut_ptr() as usize, size_of_val(&words), 0, 0, actual.as_mut_ptr() as usize];
        if call(nr::OBJECT_WAIT_ONE, wait).is_err() || call(nr::CHANNEL_READ, read).is_err() {
            runtime::sys::process_exit(1);
        }
        let [what, args @ ..] = words;
        let done = match what {
            order::PEEK => Ok(peek(args[0]).into()),
            order::SWEEP => Ok(sweep(args[0], args[1], args[2])),
            order::SWEEP_CALLS => Ok(sweep_calls(args[0], args[1], args[2])),
            _ => call(what, args),
        };
        let answer = done.map_or_else(Error::as_return, |value| value as isize);
        let _ = call(nr::CHANNEL_WRITE, [ch as usize, &raw const answer as usize, size_of_val(&answer), 0, 0, 0]);
    }
}

/// Memory this process and its copies both write, `len` bytes of it.
fn shared(len: usize) -> Result<vm::Mapping, String> {
    let flags = map_flags::READ | map_flags::WRITE | map_flags::SHARED;
    Vmo::create(len).and_then(|vmo| vm::Mapping::new(vmo, len, flags)).map_err(s)
}

/// A page that is there is read with no request. One that is not is asked
/// for by the first to touch it, in this process or another, and all who
/// did read it once it is supplied. The pages around it that are there are
/// mapped with it, each where it belongs.
pub fn test_pages() -> TestResult {
    let m = Paged::new(64)?;
    m.supply(3, 2)?;
    check(peek(m.page(3)) == byte(3 * PAGE), "a page supplied before it is touched")?;
    check(m.waiting()?.is_empty(), "a page that is there is not asked for")?;

    // The second finds the request waiting, the third finds it taken.
    let twins = [Twin::new(Vec::new())?, Twin::new(Vec::new())?, Twin::new(Vec::new())?];
    let at = m.page(9) + 1;
    twins[0].peek(at)?;
    m.wait()?;
    twins[1].peek(at)?;
    let here = thread::spawn(move || peek(at));
    moment();
    check(m.waiting()? == [(9, 1)], "one request for a page, however many need it")?;
    twins[2].peek(at)?;
    moment();
    check(m.waiting()?.is_empty(), "no other request for it once that is taken")?;
    check(twins.iter().all(|twin| twin.busy()), "whoever needs the page waits until it is supplied")?;
    m.supply(9, 1)?;
    let expected = byte(9 * PAGE + 1);
    for twin in &twins {
        check(twin.result()? == Ok(expected.into()), "another process reads the page it waited for")?;
    }
    check(here.join() == Ok(expected), "the pager's own process reads the page it waited for")?;

    // All but one of the others.
    m.supply(0, 40)?;
    m.supply(41, 23)?;
    check(peek(m.page(37)) == byte(37 * PAGE), "a page among others that are there")?;
    let whole = (0..64).filter(|&page| page != 40).all(|page| holds(m.page(page), page * PAGE, PAGE));
    check(whole && m.waiting()?.is_empty(), "each page holds what was supplied for it")?;
    twins[0].peek(m.page(40))?;
    check(m.asked()? == [(40, 1)], "the page among them that is not there is asked for")?;
    m.supply(40, 1)?;
    check(twins[0].result()? == Ok(byte(40 * PAGE).into()), "it is read once it is supplied")?;
    // A part of a slice of it.
    let slice = m.map.vmo().slice(5 * PAGE, 50 * PAGE).map_err(s)?;
    let part = slice.map(2 * PAGE, 40 * PAGE, map_flags::READ).map_err(s)?;
    let whole = (0..40).rev().all(|page| holds(part + page * PAGE, (7 + page) * PAGE, PAGE));
    vm::unmap(None, part, 40 * PAGE).map_err(s)?;
    check(whole && m.waiting()?.is_empty(), "each page of a part of a slice is the memory's")?;

    m.pager.supply(KEY, (3 * PAGE) as u64, &[0xff; PAGE]).map_err(s)?;
    let mut page = [0; PAGE];
    m.map.vmo().read(3 * PAGE, &mut page).map_err(s)?;
    let as_it_was = holds(m.page(3), 3 * PAGE, PAGE) && holds(page.as_ptr() as usize, 3 * PAGE, PAGE);
    check(as_it_was, "a page that is there stays as it is")
}

/// What the pager changes in a page that is there everyone sees who has it,
/// where it is mapped too. A page that is not there is not made by a change,
/// nor asked for: it comes as it is supplied.
pub fn test_changes() -> TestResult {
    let m = Paged::new(200)?;
    m.supply(0, 3)?;
    m.supply(4, 190)?;
    let twin = Twin::new(Vec::new())?;
    let slice = m.map.vmo().slice(2 * PAGE, 3 * PAGE).map_err(s)?;
    let other = slice.map(0, 3 * PAGE, map_flags::READ).map_err(s)?;
    let sees = |at: usize, value: u8| -> Result<bool, String> {
        twin.peek(at)?;
        Ok(twin.result()? == Ok(value.into()) && peek(at) == value)
    };
    let (before, after) = (m.page(1) + 99, m.page(4) + 100);
    check(sees(before, byte(PAGE + 99))? && sees(after, byte(4 * PAGE + 100))?, "the pages as they were supplied")?;

    // From inside page 1 to inside page 4, but for page 3.
    let new = alloc::vec![0xee; 3 * PAGE];
    m.pager.update(KEY, (PAGE + 100) as u64, &new).map_err(s)?;
    let changed = (100..2 * PAGE).all(|i| peek(m.page(1) + i) == 0xee) && (0..100).all(|i| peek(m.page(4) + i) == 0xee);
    check(changed, "what was changed is seen where the pages were mapped before")?;
    check(sees(before + 1, 0xee)? && sees(after - 1, 0xee)?, "and in another process")?;
    let elsewhere = peek(other) == 0xee && peek(other + 2 * PAGE + 99) == 0xee;
    check(elsewhere, "and through a slice")?;
    let mut read = [0; PAGE];
    m.map.vmo().read(2 * PAGE, &mut read).map_err(s)?;
    check(read == [0xee; PAGE], "and by a call")?;
    let around =
        holds(m.page(0), 0, PAGE + 100) && holds(after, 4 * PAGE + 100, 196 * PAGE - (4 * PAGE + 100) - 2 * PAGE);
    check(around, "nothing around it changes")?;
    check(m.waiting()?.is_empty(), "a change asks for no page")?;
    twin.peek(m.page(3))?;
    check(m.asked()? == [(3, 1)], "a page that was not there is not there after a change")?;
    m.supply(3, 1)?;
    check(twin.result()? == Ok(byte(3 * PAGE).into()), "it comes as it is supplied")?;

    // Zeros, to the end, more than one step of them.
    m.pager.clear(KEY, (5 * PAGE + 1) as u64, (195 * PAGE - 1) as u64).map_err(s)?;
    let cleared = (5 * PAGE + 1..194 * PAGE).all(|i| peek(m.page(0) + i) == 0);
    check(cleared && holds(after, 4 * PAGE + 100, PAGE - 99), "the bytes from one on are zeros")?;
    m.pager.update(KEY, 0, &[]).map_err(s)?;
    vm::unmap(None, other, 3 * PAGE).map_err(s)
}

/// The end of memory that is no whole number of pages is zeros, whatever
/// its frame held before (which `crate::memory` sees to).
pub(crate) fn last_page() -> TestResult {
    let pager = new_pager()?;
    let vmo = pager.create_vmo(2 * PAGE + 100, KEY).map_err(s)?;
    check(vmo.size() == Ok(3 * PAGE), "the size of memory that is no whole number of pages")?;
    pager.supply(KEY, 0, &alloc::vec![0xff; 2 * PAGE + 100]).map_err(s)?;
    let mut last = [0xaa; PAGE];
    vmo.read(2 * PAGE, &mut last).map_err(s)?;
    check(last[..100].iter().all(|&b| b == 0xff), "the bytes of a last page")?;
    check(last[100..].iter().all(|&b| b == 0), "the rest of a last page is zeros")
}

/// A call asks for the pages it reads all at once, those that follow each
/// other in one request. The pager is readable for as long as a request
/// waits, however it is waited for. It takes them oldest first, as many as
/// it wants, and a page supplied meanwhile is asked for no more.
pub fn test_requests() -> TestResult {
    let m = Paged::new(64)?;
    let out = shared(20 * PAGE)?;
    let handle = m.handle()?;
    let memory = handle.raw() as usize;
    let twin = Twin::new(alloc::vec![handle])?;
    m.supply(15, 1)?;
    twin.tell(nr::VMO_READ, [memory, 10 * PAGE, out.addr(), 20 * PAGE, 0, 0])?;
    m.wait()?;
    let mut one = [PagerRequest::default()];
    check(m.pager.take(&mut one) == Ok(1), "as many requests are taken as are wanted")?;
    let first = PagerRequest { key: KEY, offset: (10 * PAGE) as u64, len: (5 * PAGE) as u64 };
    check(one == [first], &format!("the oldest request is for the pages before the one that is there: {one:?}"))?;
    check(m.pager.wait(READABLE, 0) == Ok(READABLE), "a pager is readable while a request waits")?;
    check(m.waiting()? == [(16, 14)], "the next is for the pages after it")?;
    check(m.pager.wait(READABLE, 0) == Err(Error::TimedOut), "no longer once all are taken")?;
    m.supply(16, 14)?;
    check(twin.busy(), "a call waits for every page it reads")?;
    m.supply(10, 5)?;
    check(twin.result()? == Ok(20 * PAGE), "a call that waited for pages reads them")?;
    check(holds(out.addr(), 10 * PAGE, 20 * PAGE), "what it read")?;

    // The other ways to wait.
    let port = Port::create().map_err(s)?;
    let mut packets = [abi::PortPacket::default(); 2];
    object::wait_async(m.pager.raw(), &port, 5, READABLE).map_err(s)?;
    check(port.wait_packets(&mut packets, 0) == Err(Error::TimedOut), "no packet before a request")?;
    twin.peek(m.page(50))?;
    check(port.wait_packets(&mut packets, deadline()) == Ok(1) && packets[0].key == 5, "a packet with a request")?;
    object::wait_async(m.pager.raw(), &port, 6, READABLE).map_err(s)?;
    let again = port.wait_packets(&mut packets, 0) == Ok(1) && packets[0].key == 6;
    check(again, "registered while the request waits, a packet at once")?;
    let other = Event::create().map_err(s)?;
    let wanted = |handle, signals| WaitItem { handle, signals, ..WaitItem::default() };
    let mut items = [wanted(other.raw(), SIGNALED), wanted(m.pager.raw(), READABLE)];
    let found = object::wait_many(&mut items, 0) == Ok(1) && items[1].observed & READABLE != 0;
    check(found, "a pager among many is readable while a request waits")?;
    m.supply(50, 1)?;
    check(m.pager.wait(READABLE, 0) == Err(Error::TimedOut), "a page that was supplied is asked for no more")?;
    check(m.waiting()?.is_empty(), "nor is its request there to be taken")?;
    check(twin.result()? == Ok(byte(50 * PAGE).into()), "who waited for it reads it")?;

    let take = |max: usize| {
        let mut out = [PagerRequest::default(); abi::PAGER_TAKE_MAX + 1];
        call(nr::PAGER_TAKE, [m.pager.raw() as usize, out.as_mut_ptr() as usize, max, 0, 0, 0])
    };
    check(take(0) == Ok(0), "none wanted, none taken")?;
    check(take(abi::PAGER_TAKE_MAX + 1) == Err(Error::InvalidArgs), "more than one call takes")?;
    twin.peek(m.page(60))?;
    m.wait()?;
    let nowhere = call(nr::PAGER_TAKE, [m.pager.raw() as usize, 0, 1, 0, 0, 0]);
    check(nowhere == Err(Error::Fault) && m.waiting()? == [(60, 1)], "a request that cannot be told is not taken")
}

/// Runs foreign code on a thread of its own: how it ended, and its
/// registers then.
fn run(mut state: ForeignState) -> JoinHandle<(Result<usize, Error>, ForeignState)> {
    thread::spawn(move || (runtime::foreign::run(&mut state, 0), state))
}

/// Pages that cannot be had: a call that needs one fails, an access faults,
/// and whoever needs it later asks again. Without its pager, no page can be
/// had that is not there, and those that are stay.
pub fn test_failed_pages() -> TestResult {
    let m = Paged::new(8)?;
    m.supply(0, 1)?;
    let out = shared(6 * PAGE)?;
    let caller = || -> Result<(Twin, usize), String> {
        let handle = m.handle()?;
        let memory = handle.raw() as usize;
        Ok((Twin::new(alloc::vec![handle])?, memory))
    };
    let (twin, memory) = caller()?;
    let read = |page: usize| twin.tell(nr::VMO_READ, [memory, page * PAGE, out.addr(), PAGE, 0, 0]);
    read(1)?;
    check(m.asked()? == [(1, 1)], "the page a call reads is asked for")?;
    m.fail(1, 1)?;
    check(twin.result()? == Err(Error::Io), "a call fails for a page that cannot be had")?;
    read(1)?;
    check(m.asked()? == [(1, 1)], "the page is asked for again")?;
    m.supply(1, 1)?;
    check(twin.result()? == Ok(PAGE) && holds(out.addr(), PAGE, PAGE), "and read, once it can be had")?;
    // The request is still waiting.
    read(2)?;
    m.wait()?;
    m.fail(0, 8)?;
    check(twin.result()? == Err(Error::Io) && m.waiting()?.is_empty(), "a page that failed is asked for no more")?;
    // What the kernel set aside for the pages is free again: 6 each time.
    let before = left();
    for _ in 0..1000 {
        twin.tell(nr::VMO_READ, [memory, 2 * PAGE, out.addr(), 6 * PAGE, 0, 0])?;
        m.wait()?;
        m.fail(2, 6)?;
        check(twin.result()? == Err(Error::Io), "a call fails for pages that cannot be had")?;
    }
    let taken = before.saturating_sub(left());
    check(taken < 3000 * PAGE, &format!("{} KiB stay taken for pages that failed", taken >> 10))?;
    twin.peek(m.page(2))?;
    check(m.asked()? == [(2, 1)], "the page a program touches is asked for")?;
    m.fail(2, 1)?;
    check(twin.ended()? == CRASHED, "an access to a page that cannot be had faults")?;

    // Foreign code reads a word 8 bytes into the page, and its host hears
    // where that faulted.
    let code = Code::new()?;
    let start = |page: usize| run(code.start_at(code.of(READ_TLS), m.page(page)));
    let running = start(3);
    check(m.asked()? == [(3, 1)], "the page foreign code touches is asked for")?;
    m.supply(3, 1)?;
    let (ended, state) = running.join().map_err(s)?;
    let word = u64::from_le_bytes(core::array::from_fn(|i| byte(3 * PAGE + 8 + i)));
    check(ended == Ok(foreign_exit::SYSCALL) && loaded(&state) == word, "foreign code reads a page it waited for")?;
    let faulted = |(ended, state): (Result<usize, Error>, ForeignState), page: usize| {
        ended == Ok(foreign_exit::EXCEPTION) && page_fault(&state) == Some((m.page(page) + 8) as u64)
    };
    let running = start(4);
    check(m.asked()? == [(4, 1)], "the next page foreign code touches is asked for")?;
    m.fail(4, 1)?;
    check(faulted(running.join().map_err(s)?, 4), "foreign code faults at a page that cannot be had")?;

    // The last handle to the pager closes while they wait, two of them for
    // the same page.
    let (twin, memory) = caller()?;
    let touching = [caller()?.0, caller()?.0];
    twin.tell(nr::VMO_READ, [memory, 5 * PAGE, out.addr(), PAGE, 0, 0])?;
    touching.iter().try_for_each(|twin| twin.peek(m.page(6)))?;
    let running = start(7);
    let mut asked = Vec::new();
    while asked.iter().map(|&(_, count)| count).sum::<usize>() < 3 {
        asked.extend(m.asked()?);
    }
    let Paged { pager, map } = m;
    let page = |page: usize| map.addr() + page * PAGE;
    let last = pager.0.duplicate(None).map_err(s)?;
    drop(pager);
    check(twin.busy() && touching.iter().all(|twin| twin.busy()), "a pager with a handle left has not gone")?;
    drop(last);
    check(twin.result()? == Err(Error::Io), "a call that waits for a page fails as its pager goes")?;
    for twin in &touching {
        check(twin.ended()? == CRASHED, "an access that waits for a page faults as its pager goes")?;
    }
    let (ended, state) = running.join().map_err(s)?;
    let faulted = ended == Ok(foreign_exit::EXCEPTION) && page_fault(&state) == Some((page(7) + 8) as u64);
    check(faulted, "so does foreign code's")?;
    check(holds(page(0), 0, PAGE) && holds(page(1), PAGE, PAGE), "pages that are there outlive their pager")?;
    twin.tell(nr::VMO_READ, [memory, 0, out.addr(), PAGE, 0, 0])?;
    check(twin.result()? == Ok(PAGE) && holds(out.addr(), 0, PAGE), "in every process")?;
    twin.tell(nr::VMO_READ, [memory, 5 * PAGE, out.addr(), PAGE, 0, 0])?;
    check(twin.result()? == Err(Error::Io), "without a pager, a call fails for a page that is not there")?;
    twin.peek(page(5))?;
    check(twin.ended()? == CRASHED, "without a pager, an access to one faults")
}

/// The process that supplies the pages is killed: who waits for one, asked
/// for already, hears that it cannot be had. Here that process is a copy of
/// this one, which waits as any other.
pub fn test_supplier_ends() -> TestResult {
    let (channel, theirs) = Channel::create().map_err(s)?;
    let allowed = resource()?.duplicate().map_err(s)?;
    let [way, allows] = [theirs.raw(), allowed.raw()].map(|name| name as usize);
    let words = shared(PAGE)?;
    let supplier = Twin::new(alloc::vec![theirs.into_handle(), allowed.into_handle()])?;
    let made = |what: usize, args: [usize; 6]| {
        supplier.tell(what, args)?;
        supplier.result()?.map_err(|e| format!("call {what} of the process that supplies: {e}"))
    };
    let pager = made(nr::PAGER_CREATE, [allows, 0, 0, 0, 0, 0])?;
    let memory = made(nr::PAGER_CREATE_VMO, [pager, 3 * PAGE, KEY as usize, 0, 0, 0])?;
    words.vmo().write(0, &(memory as RawHandle).to_le_bytes()).map_err(s)?;
    made(nr::CHANNEL_WRITE, [way, 0, 0, words.addr(), 1, 0])?;
    let sent = channel.read_blocking(deadline()).map_err(s)?.handles.pop().ok_or("no memory was sent")?;
    let map = vm::Mapping::new(Vmo::from_handle(sent), 3 * PAGE, map_flags::READ).map_err(s)?;

    let touching = Twin::new(Vec::new())?;
    touching.peek(map.addr())?;
    let memory = map.vmo().raw() as usize;
    let calling = thread::spawn(move || {
        let mut bytes = [0u8; 8];
        call(nr::VMO_READ, [memory, 2 * PAGE, bytes.as_mut_ptr() as usize, bytes.len(), 0, 0])
    });
    for _ in 0..2 {
        made(nr::OBJECT_WAIT_ONE, [pager, READABLE as usize, deadline() as usize, 0, 0, 0])?;
        check(made(nr::PAGER_TAKE, [pager, words.addr(), 1, 0, 0, 0])? == 1, "each waits for a page of its own")?;
    }
    check(touching.busy(), "they wait for the process that supplies")?;
    supplier.process.kill().map_err(s)?;
    check(calling.join() == Ok(Err(Error::Io)), "a call that waits for a page fails as its supplier ends")?;
    check(touching.ended()? == CRASHED, "an access that waits for a page faults as its supplier ends")
}

/// Programs run from memory a pager supplies: their code is asked for as
/// it is reached.
pub fn test_code() -> TestResult {
    let pager = new_pager()?;
    let vmo = pager.create_vmo(PAGE, KEY).map_err(s)?;
    let map = vm::Mapping::new(vmo, PAGE, map_flags::READ | map_flags::EXECUTE).map_err(s)?;
    let code = Code::new()?;
    let running = run(code.start_at(map.addr(), HOST_TLS.as_ptr() as usize));
    pager.wait(READABLE, deadline()).map_err(|e| format!("no code is asked for: {e}"))?;
    check(requests(&pager)? == [PagerRequest { len: PAGE as u64, ..END }], "the page of the code is asked for")?;
    let mut page = [0; PAGE];
    page[..SYSCALL.len()].copy_from_slice(SYSCALL);
    pager.supply(KEY, 0, &page).map_err(s)?;
    let (ended, state) = running.join().map_err(s)?;
    let ran = ended == Ok(foreign_exit::SYSCALL) && pc(&state) == map.addr() + SYSCALL.len();
    check(ran, &format!("the code runs once it is supplied: {ended:?} at {:#x}", pc(&state)))
}

/// The calls of another process that read from a page not there yet wait
/// for it, then do as they were asked. A call that writes to such a page
/// faults, and asks for nothing. In the pager's own process none waits, and
/// nothing comes of the call.
pub fn test_calls() -> TestResult {
    let m = Paged::new(16)?;
    let (channel, theirs) = Channel::create().map_err(s)?;
    let (socket, other) = Socket::create().map_err(s)?;
    let (vmo, event) = (Vmo::create(PAGE).map_err(s)?, Event::create().map_err(s)?);
    let cache = Vmo::create_with(PAGE, abi::vmo_flags::DISCARDABLE).map_err(s)?;
    let moved = alloc::vec![
        theirs.into_handle(),
        other.into_handle(),
        vmo.0.duplicate(None).map_err(s)?,
        cache.0.duplicate(None).map_err(s)?,
        event.0.duplicate(None).map_err(s)?,
        m.handle()?,
    ];
    let names: Vec<usize> = moved.iter().map(|h| h.raw() as usize).collect();
    let twin = Twin::new(moved)?;
    // Has the copy make a call that needs page `page`, and does `answer`
    // once it waits for that.
    let answered = |page: usize, what: usize, args: [usize; 6], answer: &dyn Fn() -> TestResult| {
        twin.tell(what, args)?;
        let asked = m.asked()?;
        check(asked == [(page, 1)], &format!("call {what} asks for the page it reads, {page}: {asked:?}"))?;
        check(twin.busy(), &format!("call {what} waits for the page it reads"))?;
        answer()?;
        twin.result()
    };
    let supplied = |page: usize, what: usize, args: [usize; 6]| answered(page, what, args, &|| m.supply(page, 1));
    // A page of handles' names, not of the memory's own bytes.
    let supply_name = |page: usize, name: usize| {
        let mut bytes = [0; PAGE];
        bytes[..4].copy_from_slice(&(name as u32).to_le_bytes());
        m.pager.supply(KEY, (page * PAGE) as u64, &bytes).map_err(s)
    };

    let sent = supplied(0, nr::CHANNEL_WRITE, [names[0], m.page(0) + 8, 64, 0, 0, 0])?;
    let message = channel.read().map_err(|e| format!("a message from a page that was waited for: {sent:?}, {e}"))?;
    check(sent == Ok(0) && message.bytes.iter().copied().eq((8..72).map(byte)), "its bytes")?;
    let args = [names[0], 0, 0, m.page(1), 1, 0];
    let sent = answered(1, nr::CHANNEL_WRITE, args, &|| supply_name(1, names[4]))?;
    let message = channel.read().map_err(|e| format!("a handle named on a page that was waited for: {sent:?}, {e}"))?;
    let koid = |handle: &Handle| handle.basic_info().map(|i| i.koid);
    check(message.handles.first().map(koid) == Some(koid(&event.0)), "the handle that was named")?;
    let sent = supplied(2, nr::SOCKET_WRITE, [names[1], m.page(2) + 8, 64, 0, 0, 0])?;
    let mut bytes = [0; 100];
    let read = socket.read(&mut bytes);
    check(sent == Ok(64) && read == Ok(64) && holds(bytes.as_ptr() as usize, 2 * PAGE + 8, 64), "a socket's bytes")?;
    let mut page = [0; PAGE];
    for (n, target) in [(3, &vmo), (4, &cache)] {
        let written = supplied(n, nr::VMO_WRITE, [names[n - 1], 0, m.page(n), PAGE, 0, 0])?;
        target.read(0, &mut page).map_err(s)?;
        check(written == Ok(PAGE) && holds(page.as_ptr() as usize, n * PAGE, PAGE), "a memory object's bytes")?;
    }
    let forked = answered(5, nr::PROCESS_FORK, [m.page(5), 1, 0, 0, 0, 0], &|| supply_name(5, 0x7fff_fff0))?;
    check(forked == Err(Error::BadHandle), &format!("the names of handles for a copy: {forked:?}"))?;

    // The word is the same futex wherever the memory is mapped.
    let word = |page: usize| u32::from_le_bytes(core::array::from_fn(|i| byte(page * PAGE + i))) as usize;
    let waited = supplied(6, nr::FUTEX_WAIT, [m.page(6), word(6) + 1, deadline() as usize, 0, 0, 0])?;
    check(waited == Err(Error::ShouldWait), "a futex whose word is another")?;
    twin.tell(nr::FUTEX_WAIT, [m.page(7), word(7), deadline() as usize, 0, 0, 0])?;
    check(m.asked()? == [(7, 1)], "the page of a futex is asked for")?;
    m.supply(7, 1)?;
    let slice = m.map.vmo().slice(7 * PAGE, PAGE).map_err(s)?;
    let slice = vm::Mapping::new(slice, PAGE, map_flags::READ).map_err(s)?;
    until(20, "a thread woken that waits on a futex in a pager's memory", || {
        call(nr::FUTEX_WAKE, [slice.addr(), 1, 0, 0, 0, 0]) == Ok(1)
    })?;
    check(twin.result()? == Ok(0), "a futex in a pager's memory")?;

    let flags = map_flags::READ | map_flags::COMMIT;
    twin.tell(nr::VM_MAP, [0, names[5], 8 * PAGE, 4 * PAGE, 0, flags])?;
    check(m.asked()? == [(8, 4)], "a mapping that is to have its pages asks for them")?;
    m.supply(9, 3)?;
    check(twin.busy(), "it waits for all of them")?;
    m.supply(8, 1)?;
    let at = twin.result()?.map_err(|e| format!("mapping pages that were waited for: {e}"))?;
    twin.peek(at + 3 * PAGE)?;
    check(twin.result()? == Ok(byte(11 * PAGE).into()) && m.waiting()?.is_empty(), "they are mapped")?;

    twin.tell(nr::VMO_READ, [names[2], 0, m.page(12), 8, 0, 0])?;
    check(twin.result()? == Err(Error::Fault), "a call that writes to a pager's memory faults")?;
    let (ours, theirs) = Channel::create().map_err(s)?;
    let none = [
        (nr::VMO_READ, [m.map.vmo().raw() as usize, 12 * PAGE, page.as_mut_ptr() as usize, 8, 0, 0]),
        (nr::CHANNEL_WRITE, [theirs.raw() as usize, m.page(12), 8, 0, 0, 0]),
        (nr::VMO_WRITE, [vmo.raw() as usize, 0, m.page(12), 8, 0, 0]),
        (nr::VMO_WRITE, [cache.raw() as usize, 0, m.page(12), 8, 0, 0]),
        (nr::FUTEX_WAIT, [m.page(12), 0, deadline() as usize, 0, 0, 0]),
        (nr::VM_MAP, [0, m.map.vmo().raw() as usize, 12 * PAGE, PAGE, 0, flags]),
        (nr::PAGER_SUPPLY, [m.pager.raw() as usize, KEY as usize, 13 * PAGE, m.page(12), PAGE, 0]),
    ];
    for (what, args) in none {
        let made = call(what, args);
        check(made == Err(Error::ShouldWait), &format!("call {what} of the pager's own process: {made:?}"))?;
    }
    check(ours.read().err() == Some(Error::ShouldWait), "a call that fails so sends nothing")?;
    check(holds_all(&vmo, 3)? && holds_all(&cache, 4)?, "a call that fails so writes nothing")?;
    check(m.waiting()?.is_empty(), "a call that fails so asks for nothing")
}

/// A call reads a page that is there, then one that is not yet. As it waits
/// for that, another thread of its process unmaps the first: the call
/// faults, and the kernel, which had found the first there, does not.
pub fn test_unmapped_meanwhile() -> TestResult {
    let m = Paged::new(1)?;
    let at = vm::allocate(None, 2 * PAGE, 0, map_flags::READ | map_flags::WRITE).map_err(s)?;
    vm::unmap(None, at + PAGE, PAGE).map_err(s)?;
    vm::map(None, m.map.vmo(), 0, PAGE, at + PAGE, map_flags::READ | map_flags::FIXED).map_err(s)?;
    let (ours, theirs) = Channel::create().map_err(s)?;
    let name = theirs.raw() as usize;
    let twin = Twin::with_workers(2, alloc::vec![theirs.into_handle()])?;
    twin.tell(nr::CHANNEL_WRITE, [name, at, 2 * PAGE, 0, 0, 0])?;
    check(m.asked()? == [(0, 1)], "the page a call reads after another is asked for")?;
    twin.workers[1].tell(nr::VM_UNMAP, [0, at, PAGE, 0, 0, 0])?;
    check(twin.workers[1].result()? == Ok(0), "another thread runs while a call waits for a page")?;
    m.supply(0, 1)?;
    check(twin.result()? == Err(Error::Fault), "a call faults whose memory was unmapped as it waited")?;
    check(ours.read().err() == Some(Error::ShouldWait), "a call that faults sends nothing")?;
    vm::unmap(None, at, 2 * PAGE).map_err(s)
}

/// Whether the first page of `vmo` holds page `page` of the tests' memory.
fn holds_all(vmo: &Vmo, page: usize) -> Result<bool, String> {
    let mut bytes = [0; PAGE];
    vmo.read(0, &mut bytes).map_err(s)?;
    Ok(holds(bytes.as_ptr() as usize, page * PAGE, PAGE))
}

/// Handles, slices, mappings and copies of a process share the pages, whose
/// memory is taken once, and keep the memory in use. As the last goes, the
/// pager is told, once, the key is free, and so is the memory.
pub fn test_last_use() -> TestResult {
    /// Enough of it to see it taken and given back.
    const PAGES: usize = 4096;
    /// What the system's other programs may take or give back meanwhile.
    const SLACK: usize = PAGES * PAGE / 4;
    let taken_by_me = || object::process_self_info().map(|i| i.memory_bytes as usize).map_err(s);
    let (before, mine) = (left(), taken_by_me()?);
    let Paged { pager, map } = Paged::new(PAGES)?;
    let used = pager.create_vmo(PAGE, KEY).err();
    check(used == Some(Error::AlreadyExists), "a key whose memory is in use is not free")?;
    let slice = map.vmo().slice(2 * PAGE, PAGE).map_err(s)?;
    let part = slice.map(0, PAGE, map_flags::READ).map_err(s)?;
    let twin = Twin::new(Vec::new())?;
    twin.peek(part)?;
    pager.wait(READABLE, deadline()).map_err(s)?;
    let third = PagerRequest { key: KEY, offset: (2 * PAGE) as u64, len: PAGE as u64 };
    check(requests(&pager)? == [third], "a slice's page is asked for as the whole memory's")?;
    let bytes: Vec<u8> = (0..64 * PAGE).map(byte).collect();
    for first in (0..PAGES).step_by(64) {
        pager.supply(KEY, (first * PAGE) as u64, &bytes).map_err(s)?;
    }
    check(twin.result()? == Ok(byte(2 * PAGE).into()), "a copy of the process reads the slice")?;
    twin.peek(map.addr() + 5 * PAGE)?;
    check(twin.result()? == Ok(byte(5 * PAGE).into()), "and the whole")?;
    check(holds(part, 2 * PAGE, PAGE) && holds(map.addr(), 0, 3 * PAGE), "this process reads both")?;
    let (taken, counted) = (before.saturating_sub(left()), taken_by_me()?.saturating_sub(mine));
    let size = PAGES * PAGE;
    check(taken.abs_diff(size) < SLACK, &format!("{} KiB are taken for {} KiB", taken >> 10, size >> 10))?;
    check(counted.abs_diff(size) < SLACK, &format!("{} KiB of {} KiB are counted", counted >> 10, size >> 10))?;

    let quiet = |what: &str| check(requests(&pager)?.is_empty(), &format!("{what} keeps the memory in use"));
    drop(slice);
    drop(map);
    quiet("a mapping of a slice whose handle is closed")?;
    vm::unmap(None, part, PAGE).map_err(s)?;
    quiet("a copy of the process")?;
    let opened = pager.open_vmo(KEY).map_err(|e| format!("opening memory a copy of the process has: {e}"))?;
    twin.process.kill().map_err(s)?;
    twin.ended()?;
    let mut page = [0; PAGE];
    opened.read(7 * PAGE, &mut page).map_err(s)?;
    check(holds(page.as_ptr() as usize, 7 * PAGE, PAGE), "memory that was opened again has its pages")?;
    let again = opened.0.duplicate(None).map_err(s)?;
    drop(opened);
    moment();
    quiet("a handle's duplicate")?;
    drop(again);
    pager.wait(READABLE, deadline()).map_err(|e| format!("the end of the memory is not told: {e}"))?;
    check(pager.open_vmo(KEY).err() == Some(Error::NotFound), "memory no one uses is not opened")?;
    let supplied = pager.supply(KEY, 0, &page);
    check(supplied == Err(Error::NotFound), "memory no one uses is not supplied")?;
    check(requests(&pager)? == [END], "the end of the memory is told once")?;
    check(pager.wait(READABLE, 0) == Err(Error::TimedOut), "and nothing else")?;
    until(20, "the memory free again", || left() + SLACK >= before)?;

    // The key's next memory has no page of the last.
    let next = pager.create_vmo(PAGE, KEY).map_err(|e| format!("a key that is free again: {e}"))?;
    check(next.read(0, &mut page) == Err(Error::ShouldWait), "new memory has none of the old one's pages")?;
    drop(next);
    // Its end is not told yet as the key is used again: then it never is.
    let next = pager.create_vmo(PAGE, KEY).map_err(|e| format!("a key whose memory's end is not told yet: {e}"))?;
    check(requests(&pager)?.is_empty(), "the end of a memory is not told once its key has another")?;
    drop(next);
    check(requests(&pager)? == [END], "the end of the last memory is")?;

    // Opened as its last handle closes on another processor, it is in use
    // or it has ended, never both.
    for round in 0..300 {
        let vmo = pager.create_vmo(PAGE, KEY).map_err(s)?;
        let closing = thread::spawn(move || drop(vmo));
        for _ in 0..round * 20 {
            core::hint::spin_loop();
        }
        let opened = pager.open_vmo(KEY);
        closing.join().map_err(s)?;
        if let Ok(vmo) = opened {
            check(requests(&pager)?.is_empty(), "the end of memory that was opened is told")?;
            drop(vmo);
        } else {
            check(opened.err() == Some(Error::NotFound), "memory that has ended is not opened")?;
        }
        check(requests(&pager)? == [END], "the end of memory opened as its last handle closed")?;
    }
    Ok(())
}

/// No one writes the memory but its pager, whose handle stays in its
/// process, and does what its rights allow. What a call cannot do it
/// refuses.
pub fn test_refusals() -> TestResult {
    let m = Paged::new(4)?;
    m.supply(0, 4)?;
    let (vmo, rw) = (m.map.vmo(), map_flags::READ | map_flags::WRITE);
    let duplicate = |rights: Rights| m.pager.0.duplicate(Some(rights)).map(Pager::from_handle).map_err(s);
    let (takes, supplies) = (duplicate(Rights::READ)?, duplicate(Rights::WRITE)?);
    let page = [0; PAGE];
    // Making a pager takes its resource, which allows nothing else.
    let create = |with: RawHandle| call(nr::PAGER_CREATE, [with as usize, 0, 0, 0, 0, 0]).err();
    check(create(abi::INVALID_HANDLE) == Some(Error::BadHandle), "a pager is made without a resource")?;
    check(create(vmo.raw()) == Some(Error::WrongType), "a pager is made with what is no resource")?;
    let allows = resource()?;
    let mut others = (0..=resource_kind::LAST).filter(|&kind| kind != resource_kind::PAGER);
    let nothing_else = others.all(|kind| allows.create(kind, 0, 0).err() == Some(Error::AccessDenied));
    check(nothing_else, "the resource to make pagers with allows something else")?;
    let denied = [
        (vmo.map(0, PAGE, rw).err(), "a mapping that writes it"),
        (vm::protect(None, m.page(0), PAGE, rw).err(), "its mapping made writable"),
        (vmo.write(0, &page).err(), "a call that writes it"),
        (vmo.set_size(8 * PAGE).err(), "growing it"),
        (takes.create_vmo(PAGE, KEY + 1).err(), "new memory without WRITE"),
        (takes.supply(KEY, 0, &page).err(), "supplying without WRITE"),
        (takes.fail(KEY, 0, PAGE as u64).err(), "failing without WRITE"),
        (takes.update(KEY, 0, &page).err(), "changing without WRITE"),
        (supplies.take(&mut [PagerRequest::default()]).err(), "taking requests without READ"),
        (supplies.open_vmo(KEY).err(), "opening memory without READ"),
        (runtime::process::fork(&[m.pager.raw()]).err(), "a pager moved to a copy of the process"),
        (send(&m.pager)?, "a pager sent on a channel"),
        (start_with(&m.pager)?, "a pager given to a new process"),
    ];
    for (got, what) in denied {
        check(got == Some(Error::AccessDenied), &format!("{what} is denied: {got:?}"))?;
    }
    check(holds(m.page(0), 0, 4 * PAGE), "what is denied changes nothing")?;
    let end = (4 * PAGE) as u64;
    let refused = [
        (vmo.phys_addr(0).err(), Error::NotSupported, "the address of a page"),
        (m.pager.create_vmo(0, KEY + 1).err(), Error::InvalidArgs, "memory of no size"),
        (m.pager.create_vmo((1 << 40) + 1, KEY + 1).err(), Error::InvalidArgs, "memory too large"),
        (m.pager.supply(KEY, 1, &page).err(), Error::InvalidArgs, "a page from inside another"),
        (m.pager.supply(KEY, 0, &page[1..]).err(), Error::InvalidArgs, "a part of a page"),
        (m.pager.supply(KEY, end, &page).err(), Error::OutOfRange, "a page past the end"),
        (m.pager.supply(KEY + 1, 0, &page).err(), Error::NotFound, "a page of no memory"),
        (m.pager.fail(KEY, 0, 0).err(), Error::InvalidArgs, "failing no page"),
        (m.pager.fail(KEY, end, PAGE as u64).err(), Error::OutOfRange, "failing a page past the end"),
        (m.pager.fail(KEY + 1, 0, PAGE as u64).err(), Error::NotFound, "failing a page of no memory"),
        (m.pager.update(KEY, end - 1, &page[..2]).err(), Error::OutOfRange, "changing bytes past the end"),
        (m.pager.clear(KEY, 1, u64::MAX).err(), Error::OutOfRange, "clearing more than there is"),
        (m.pager.update(KEY + 1, 0, &page).err(), Error::NotFound, "changing no memory"),
        (m.pager.open_vmo(KEY + 1).err(), Error::NotFound, "opening no memory"),
    ];
    for (got, expected, what) in refused {
        check(got == Some(expected), &format!("{what} is refused: {got:?}"))?;
    }

    // Memory that has ended keeps its key until the pager has heard of it.
    let pager = new_pager()?;
    for key in 0..abi::PAGER_MAX_MEMORIES as u64 {
        pager.create_vmo(PAGE, key).map_err(|e| format!("the memory of key {key}: {e}"))?;
    }
    let another = || pager.create_vmo(PAGE, KEY + (1 << 32)).err();
    check(another() == Some(Error::LimitReached), "a pager has only so many keys")?;
    check(requests(&pager)?.len() == abi::PAGER_TAKE_MAX, "a call takes as many requests as it may")?;
    check(another().is_none(), "a key it has heard the end of is free")
}

/// How sending a pager's handle on a channel fails.
fn send(pager: &Pager) -> Result<Option<Error>, String> {
    let (ours, _theirs) = Channel::create().map_err(s)?;
    Ok(ours.write(b"", alloc::vec![pager.0.duplicate(None).map_err(s)?]).err())
}

/// How starting a process with a pager's handle fails.
fn start_with(pager: &Pager) -> Result<Option<Error>, String> {
    let process = crate::bare_process(0).map_err(s)?;
    let name = "main";
    let made = call(nr::THREAD_CREATE, [process.raw() as usize, name.as_ptr() as usize, name.len(), 0, 0, 0]);
    // SAFETY: a fresh handle from the kernel.
    let main = unsafe { Handle::from_raw(made.map_err(s)? as RawHandle) };
    let (entry, given) = (abi::USER_SPACE_START, pager.0.duplicate(None).map_err(s)?.into_raw());
    let args = [process.raw() as usize, main.raw() as usize, entry, entry + PAGE, given as usize, 0];
    let started = call(nr::PROCESS_START, args);
    let _ = process.kill();
    Ok(started.err())
}

/// What the kernel's log says from `offset` on, and where it ends.
fn log(mut offset: u64) -> Result<(String, u64), String> {
    let (mut text, mut bytes) = (Vec::new(), alloc::vec![0; 4096]);
    loop {
        let (n, next) = object::log_read(offset, &mut bytes).map_err(s)?;
        if n == 0 {
            return Ok((String::from_utf8_lossy(&text).into_owned(), offset));
        }
        text.extend_from_slice(&bytes[..n]);
        offset = next;
    }
}

/// A wait for a page ends as its process does, killed or ended by another of
/// its threads, and no one else's with it. It ends as the memory goes. An
/// interruption waits for the page ([`interrupted`], in a program of its
/// own).
pub fn test_waits_end() -> TestResult {
    let (_, start) = log(0)?;
    let m = Paged::new(4)?;
    let handle = m.handle()?;
    let memory = handle.raw() as usize;
    let (touching, calling) = (Twin::new(Vec::new())?, Twin::new(alloc::vec![handle])?);
    let ending = Twin::with_workers(2, Vec::new())?;
    let killed = (process_state::KILLED, abi::EXIT_CODE_KILLED);
    touching.peek(m.page(0))?;
    check(m.asked()? == [(0, 1)], "the page a program touches is asked for")?;
    let at = m.page(0);
    let here = thread::spawn(move || peek(at));
    touching.process.kill().map_err(s)?;
    check(touching.ended()? == killed, "a process that waits for a page is killed at once")?;
    m.supply(0, 1)?;
    check(here.join() == Ok(byte(0)), "another that waits for the page reads it")?;
    let out = shared(PAGE)?;
    calling.tell(nr::VMO_READ, [memory, PAGE, out.addr(), PAGE, 0, 0])?;
    check(m.asked()? == [(1, 1)], "the page a call reads is asked for")?;
    calling.process.kill().map_err(s)?;
    check(calling.ended()? == killed, "a process whose call waits for a page is killed at once")?;
    m.supply(1, 1)?;
    check(holds(m.page(1), PAGE, PAGE), "a page no one waits for any more is supplied")?;
    ending.peek(m.page(3))?;
    check(m.asked()? == [(3, 1)], "the page one of two threads touches is asked for")?;
    ending.workers[1].tell(nr::PROCESS_EXIT, [7, 0, 0, 0, 0, 0])?;
    check(ending.ended()? == (process_state::EXITED, 7), "a process exits as one of its threads waits for a page")?;
    // The last who can reach its memory: nothing of it is left, nor is the
    // request that no one took.
    let own = Paged::new(1)?;
    let last = Twin::new(Vec::new())?;
    last.peek(own.page(0))?;
    own.wait()?;
    let Paged { pager, map } = own;
    drop(map);
    last.process.kill().map_err(s)?;
    check(last.ended()? == killed, "the last process that has the memory is killed at once")?;
    check(requests(&pager)? == [END], "the memory of a process killed as it waits has no user left")?;
    let (said, _) = log(start)?;
    let faults = said.lines().find(|line| line.contains("page fault at"));
    check(faults.is_none(), &format!("a process killed as it waits is said to have failed: {faults:?}"))?;

    let Paged { pager, map } = m;
    let code = Code::new()?;
    let running = run(code.start_at(code.of(READ_TLS), map.addr() + 2 * PAGE));
    pager.wait(READABLE, deadline()).map_err(|e| format!("no page is asked for: {e}"))?;
    let at = map.addr() + 2 * PAGE + 8;
    drop(map);
    let (ended, state) = running.join().map_err(s)?;
    let faulted = ended == Ok(foreign_exit::EXCEPTION) && page_fault(&state) == Some(at as u64);
    check(faulted, "an access that waits for a page faults as its memory goes")?;
    pager.wait(READABLE, deadline()).map_err(|e| format!("the end of the memory is not told: {e}"))?;
    check(requests(&pager)? == [END], "a page of memory that has gone is asked for no more")?;

    let allowed = resource()?.duplicate().map_err(s)?.into_handle();
    let copy = crate::posix::start_copy_given(&["paged"], alloc::vec![(role::PAGER_RESOURCE, allowed)])?;
    let ended = copy.join(deadline()).map_err(s)?;
    check(ended == 0, &format!("the copy that is interrupted ended with {ended} (see the log)"))
}

/// `systest paged`: a thread that waits for a page is interrupted. It waits
/// on, reads the page, and the interruption comes then.
pub fn interrupted() -> i32 {
    match try_interrupted() {
        Ok(()) => 0,
        Err(e) => {
            runtime::println!("paged: {e}");
            1
        }
    }
}

fn try_interrupted() -> TestResult {
    let m = Paged::new(1)?;
    call(nr::SIGNAL_ENTRY_SET, [defer_entry(), 0, 0, 0, 0, 0]).map_err(s)?;
    let at = m.page(0);
    let waiting = thread::spawn(move || {
        // Interruptions are for threads with a thread pointer.
        set_tls(HOST_TLS.as_ptr() as usize)?;
        let read = peek(at);
        // The signal entry deferred it, so that it ends this.
        let slept = call(nr::SLEEP, [deadline() as usize, abi::wait_flags::DEFERRED, 0, 0, 0, 0]);
        set_tls(0)?;
        Ok::<_, String>((read, slept))
    });
    check(m.asked()? == [(0, 1)], "the page the thread touches is asked for")?;
    call(nr::THREAD_INTERRUPT, [waiting.thread().raw() as usize, 0, 0, 0, 0, 0]).map_err(s)?;
    moment();
    check(m.waiting()?.is_empty(), "an interrupted thread asks for its page again")?;
    m.supply(0, 1)?;
    let (read, slept) = waiting.join().map_err(s)??;
    check(read == byte(0), "an interrupted thread reads the page it waited for")?;
    check(slept == Err(Error::Interrupted), &format!("the interruption that came meanwhile: {slept:?}"))
}

/// The page a sweep of `pages` pages, a power of two, reads as its `n`th:
/// each of them once, in an order of the seed's own.
fn swept(n: usize, pages: usize, seed: usize) -> usize {
    (n * (2 * seed + 1) + seed) % pages
}

/// Reads a byte of each of the `pages` pages of the tests' memory, mapped at
/// `at`: how many are wrong.
fn sweep(at: usize, pages: usize, seed: usize) -> usize {
    let offset = |n: usize| swept(n, pages, seed) * PAGE + n * 61 % PAGE;
    (0..pages).map(offset).filter(|&offset| peek(at + offset) != byte(offset)).count()
}

/// The same by calls that read the last byte of one page and the first of
/// the next: how many are wrong. Those whose page cannot be had are made
/// again.
fn sweep_calls(vmo: usize, pages: usize, seed: usize) -> usize {
    let wrong = |&n: &usize| {
        let offset = (swept(n, pages, seed) * PAGE).saturating_sub(1);
        let mut bytes = [0; 2];
        let args = [vmo, offset, bytes.as_mut_ptr() as usize, bytes.len(), 0, 0];
        while call(nr::VMO_READ, args) == Err(Error::Io) {}
        bytes != [byte(offset), byte(offset + 1)]
    };
    (0..pages).filter(wrong).count()
}

/// Supplies what is asked for of `m`, memory of `pages` pages, until `stop`:
/// how often each page was asked for. With each go the three after it; if
/// `failing`, one in five cannot be had the first time.
fn serve(m: &Paged, pages: usize, stop: &Event, failing: bool) -> Result<Vec<u8>, String> {
    let mut times = alloc::vec![0; pages];
    let wanted = |handle, signals| WaitItem { handle, signals, ..WaitItem::default() };
    loop {
        let mut items = [wanted(m.pager.raw(), READABLE), wanted(stop.raw(), SIGNALED)];
        object::wait_many(&mut items, deadline()).map_err(|e| format!("neither a request nor the end: {e}"))?;
        if items[1].observed & SIGNALED != 0 {
            return Ok(times);
        }
        for page in m.waiting()?.into_iter().flat_map(|(first, count)| first..first + count) {
            times[page] += 1;
            if failing && page % 5 == 0 && times[page] == 1 {
                m.fail(page, 1)?;
            } else {
                m.supply(page, 4.min(pages - page))?;
            }
        }
    }
}

/// Four processes need the same pages at once, in as many orders, by
/// touching them and by calls, while they are supplied in a fifth: each
/// reads what it should, and no page is asked for again that was supplied.
pub fn test_many_at_once() -> TestResult {
    const PAGES: usize = 256;
    for round in 0..15 {
        let failing = round % 3 == 2;
        let m = Arc::new(Paged::new(PAGES)?);
        let stop = Arc::new(Event::create().map_err(s)?);
        let mut twins = Vec::new();
        for n in 0..4 {
            let handle = m.handle()?;
            let memory = handle.raw() as usize;
            twins.push((Twin::new(alloc::vec![handle])?, memory, 4 * round + n));
        }
        let serving = {
            let (m, stop) = (m.clone(), stop.clone());
            thread::spawn(move || serve(&m, PAGES, &stop, failing))
        };
        let swept = (|| {
            for (n, (twin, memory, seed)) in twins.iter().enumerate() {
                // An access would end the process for a page that fails.
                if n % 2 == 0 || failing {
                    twin.tell(order::SWEEP_CALLS, [*memory, PAGES, *seed, 0, 0, 0])?;
                } else {
                    twin.tell(order::SWEEP, [m.page(0), PAGES, *seed, 0, 0, 0])?;
                }
            }
            twins.iter().try_for_each(|(twin, ..)| {
                let wrong = twin.result()?;
                check(wrong == Ok(0), &format!("pages that are not what was supplied: {wrong:?}"))
            })
        })();
        stop.signal().map_err(s)?;
        let times = serving.join().map_err(s)??;
        swept?;
        for (page, times) in times.into_iter().enumerate() {
            let most = if failing && page % 5 == 0 { 2 } else { 1 };
            check(times <= most, &format!("page {page} is asked for {times} times"))?;
        }
        drop(twins);
        let Paged { pager, map } = Arc::into_inner(m).ok_or("the memory is served still")?;
        drop(map);
        pager.wait(READABLE, deadline()).map_err(|e| format!("the end of the memory is not told: {e}"))?;
        check(requests(&pager)? == [END], "the end of the memory is told once")?;
    }
    Ok(())
}
