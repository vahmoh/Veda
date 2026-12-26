// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `nvme` — the driver for NVM Express disks: the SSDs of most PCs since
//! about 2016, and QEMU's `nvme`.
//!
//! Every namespace is served as the `block` protocol under `block/<serial>`
//! (`proto::block::serve`; the controller's serial number, to which a
//! namespace other than the first adds `-n<id>`), so the file system finds
//! the home disk by its serial number whatever the disk.
//!
//! The controller is reset and given an admin queue pair, for setting it
//! up, and one I/O queue pair, in which it works on many commands at once
//! (`queue`): READ, WRITE, FLUSH and, if it has it, DATASET MANAGEMENT,
//! which tells it what holds nothing any more. It reads and writes the
//! memory of `proto::block` itself, the client's own where that shares
//! some, which PRP entries describe (`command`). IDENTIFY gives the serial
//! number and model, the largest transfer, the namespaces, and their sizes
//! and block sizes (512 or 4096 bytes; formats with metadata are not used).
//!
//! It waits on an MSI-X (or MSI) interrupt when the controller has one, and
//! polls otherwise. A command that does not finish in time, or a controller
//! that reports a fatal error, has the controller reset, which drops every
//! command it has, and started again. The commands that waited too long
//! fail, and the others are given to it again.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use abi::{PAGE_SIZE, signals};
use ipc::WaitSet;
use nvme::command::{self, Entry, LIST};
use nvme::queue::{Failure, MOST_ENTRIES, Queue, Ring, SUBMISSION};
use proto::block::{self, BlockError, BlockInfo, Command, Served};
use proto::pci::{DmaBuffer, Registers, pcidev};
use runtime::object::{Channel, Interrupt, Resource};
use runtime::println;
use runtime::time::now_ns;

runtime::entry!(main);

/// The BAR of the controller's registers.
const REGISTERS: u8 = 0;

/// Registers (NVM Express 2.0, section 3.1).
mod reg {
    pub const CAP: usize = 0x00;
    pub const VS: usize = 0x08;
    pub const CC: usize = 0x14;
    pub const CSTS: usize = 0x1C;
    pub const AQA: usize = 0x24;
    pub const ASQ: usize = 0x28;
    pub const ACQ: usize = 0x30;
    pub const DOORBELLS: usize = 0x1000;
}

const CC_EN: u32 = 1 << 0;
/// 64-byte submission and 16-byte completion queue entries; 4 KiB pages;
/// the NVM command set.
const CC_IO_ENTRIES: u32 = 6 << 16 | 4 << 20;
const CSTS_RDY: u32 = 1 << 0;
const CSTS_CFS: u32 = 1 << 1;
/// Version 1.2, from which on IDENTIFY takes the number of a structure as a
/// whole byte. An older controller could take one for another.
const VERSION_1_2: u32 = 1 << 16 | 2 << 8;

/// Admin commands.
const ADMIN_CREATE_SQ: u8 = 0x01;
const ADMIN_CREATE_CQ: u8 = 0x05;
const ADMIN_IDENTIFY: u8 = 0x06;
const ADMIN_SET_FEATURES: u8 = 0x09;
const FEATURE_QUEUES: u32 = 0x07;
const IDENTIFY_NAMESPACE: u32 = 0;
const IDENTIFY_CONTROLLER: u32 = 1;
const IDENTIFY_NAMESPACES: u32 = 2;
/// What is particular to a command set, the NVM one (0) here.
const IDENTIFY_COMMAND_SET: u32 = 6;

/// The queue pairs, by their numbers with the controller.
const ADMIN: usize = 0;
const IO: usize = 1;
/// Entries of the admin queues.
const ADMIN_ENTRIES: u16 = 32;
/// Layout of the memory shared with the controller: the admin queues, the
/// I/O queues, the identify buffer, and the lists of the I/O commands.
const ADMIN_SQ: usize = 0;
const ADMIN_CQ: usize = PAGE_SIZE;
const IO_SQ: usize = 2 * PAGE_SIZE;
const IO_CQ: usize = 3 * PAGE_SIZE;
const IDENTIFY: usize = 4 * PAGE_SIZE;
const LISTS: usize = 5 * PAGE_SIZE;
const MEMORY: usize = (LISTS + MOST_ENTRIES as usize * LIST).next_multiple_of(PAGE_SIZE);
const _: () = assert!(MOST_ENTRIES as usize * SUBMISSION <= PAGE_SIZE);

/// How long an admin command may take.
const ADMIN_TIMEOUT_NS: u64 = 30_000_000_000;
/// How often the controller is looked at while commands are under way: that
/// it reports no fatal error, and that none has waited too long.
const LOOK_NS: u64 = 1_000_000_000;
/// How often its completions are looked for without an interrupt.
const POLL_NS: u64 = 100_000;
/// The interrupt's key among what is waited for (see `block::Disks::wait`).
const INTERRUPT: u64 = u64::MAX;

struct Controller {
    regs: Registers,
    /// Its capabilities (CAP).
    cap: u64,
    mem: DmaBuffer,
    irq: Option<Interrupt>,
    /// Bytes between doorbells.
    stride: usize,
    admin: Ring,
    next_id: u16,
    io: Queue<DmaBuffer>,
    /// When it is looked at next (see [`LOOK_NS`]).
    look_at: u64,
    /// How often it was reset since it was first started.
    resets: u64,
    /// It did not start again after a reset: it is used no more.
    gone: bool,
}

/// A namespace being served.
struct Namespace {
    id: u32,
    blocks: u64,
    block_size: usize,
}

impl Controller {
    fn r32(&self, off: usize) -> u32 {
        self.regs.read32(off)
    }

    fn w32(&self, off: usize, v: u32) {
        self.regs.write32(off, v)
    }

    fn r64(&self, off: usize) -> u64 {
        self.r32(off) as u64 | (self.r32(off + 4) as u64) << 32
    }

    fn w64(&self, off: usize, v: u64) {
        self.w32(off, v as u32);
        self.w32(off + 4, (v >> 32) as u32);
    }

    /// Waits until `done` holds, up to `timeout_ns`.
    fn wait(&self, timeout_ns: u64, mut done: impl FnMut(&Controller) -> bool) -> bool {
        let end = now_ns() + timeout_ns;
        while !done(self) {
            if now_ns() > end {
                return false;
            }
            runtime::time::sleep(runtime::time::Duration::from_millis(1));
        }
        true
    }

    /// Tells the controller of the commands put in queue pair `queue`, up
    /// to `tail`.
    fn tell_submitted(&self, queue: usize, tail: u32) {
        // The commands and their data, before the doorbell.
        self.mem.publish();
        self.w32(reg::DOORBELLS + 2 * queue * self.stride, tail);
    }

    /// Tells it that the completions of queue pair `queue` were read, up to
    /// `head`.
    fn tell_completed(&self, queue: usize, head: u32) {
        self.w32(reg::DOORBELLS + (2 * queue + 1) * self.stride, head);
    }

    /// Runs admin command `entry` and waits for it.
    fn run(&mut self, mut entry: Entry) -> Result<(), Failure> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        entry[0] |= u32::from(id) << 16;
        self.admin.push(&mut self.mem, &entry).map_err(|_| Failure::Unanswered)?;
        self.tell_submitted(ADMIN, self.admin.tail());
        let end = now_ns() + ADMIN_TIMEOUT_NS;
        loop {
            if let Some(done) = self.admin.pop(&self.mem) {
                self.tell_completed(ADMIN, self.admin.head());
                match done.status {
                    // An answer to a command that timed out before.
                    _ if done.id != id => continue,
                    0 => return Ok(()),
                    status => return Err(Failure::Status(status)),
                }
            }
            if now_ns() > end || self.r32(reg::CSTS) & CSTS_CFS != 0 {
                return Err(Failure::Unanswered);
            }
            let soon = now_ns() + 1_000_000;
            match &self.irq {
                Some(irq) => {
                    let _ = irq.wait_irq(soon);
                    let _ = irq.ack();
                }
                None => runtime::time::sleep_until(soon),
            }
        }
    }

    /// IDENTIFY: the 4 KiB structure `cns` names (of `namespace`).
    fn identify(&mut self, cns: u32, namespace: u32) -> Result<Vec<u8>, Failure> {
        let buffer = self.mem.phys() + IDENTIFY as u64;
        self.run(command::entry(ADMIN_IDENTIFY, namespace, [buffer, 0], [cns, 0, 0, 0, 0, 0]))?;
        self.mem.to_vec(IDENTIFY, PAGE_SIZE).map_err(|_| Failure::Unanswered)
    }

    /// Takes in what the controller has done, and from time to time looks
    /// whether it still does anything (see [`LOOK_NS`]).
    fn look(&mut self) {
        if self.io.reap(&self.mem) {
            self.tell_completed(IO, self.io.ring().head());
        }
        let now = now_ns();
        if now < self.look_at || !self.io.is_under_way() {
            return;
        }
        self.look_at = now + LOOK_NS;
        if self.r32(reg::CSTS) & CSTS_CFS != 0 {
            self.recover("reports a fatal error", now);
        } else if self.io.is_overdue(now) {
            self.recover("does not answer", now);
        }
    }

    /// Resets the controller for `why`, found at time `found`, and starts
    /// it again with the commands it had, or gives it up if it does not
    /// start.
    fn recover(&mut self, why: &str, found: u64) {
        self.resets += 1;
        match self.restart() {
            Ok(()) => {
                let again = self.io.again(&mut self.mem, found, now_ns());
                println!("the controller {}: it was reset, and given {} commands again", why, again);
            }
            Err(e) => {
                println!("the controller {} and does not start again ({}): its disks are given up", why, e);
                self.gone = true;
                self.io.give_up();
            }
        }
    }

    /// Resets the controller and starts it again with empty queues.
    fn restart(&mut self) -> Result<(), String> {
        if !self.disable() {
            return Err(String::from("does not reset"));
        }
        // What it had finished before it stopped has ended.
        self.io.reap(&self.mem);
        self.admin.clear(&mut self.mem).map_err(|e| format!("its queues: {e}"))?;
        self.io.clear(&mut self.mem).map_err(|e| format!("its queues: {e}"))?;
        start(self)
    }

    /// How long the controller may take to get ready, or to reset: CAP.TO,
    /// in 500 ms.
    fn ready_timeout(&self) -> u64 {
        ((self.cap >> 24) & 0xFF).max(1) * 500_000_000
    }

    /// Resets the controller: it stops, and drops its queues and every
    /// command in them. False if it does not.
    fn disable(&self) -> bool {
        if self.r32(reg::CC) & CC_EN != 0 {
            self.w32(reg::CC, self.r32(reg::CC) & !CC_EN);
        }
        self.wait(self.ready_timeout(), |c| c.r32(reg::CSTS) & CSTS_RDY == 0)
    }
}

/// Resets the controller and starts it with its admin queues, then its
/// I/O queue pair.
fn start(c: &mut Controller) -> Result<(), String> {
    if !c.disable() {
        return Err(String::from("does not reset"));
    }
    let timeout = c.ready_timeout();
    let base = c.mem.phys();
    // The sizes of queues are given less one.
    let entries = u32::from(c.admin.entries()) - 1;
    c.w32(reg::AQA, entries << 16 | entries);
    c.w64(reg::ASQ, base + ADMIN_SQ as u64);
    c.w64(reg::ACQ, base + ADMIN_CQ as u64);
    c.w32(reg::CC, CC_IO_ENTRIES | CC_EN);
    if !c.wait(timeout, |c| c.r32(reg::CSTS) & (CSTS_RDY | CSTS_CFS) != 0) || c.r32(reg::CSTS) & CSTS_CFS != 0 {
        return Err(String::from("does not start"));
    }
    // One I/O queue pair, its completions on interrupt entry 0.
    let fail = |what: &str, e: Failure| format!("{what}: {e}");
    c.run(command::entry(ADMIN_SET_FEATURES, 0, [0, 0], [FEATURE_QUEUES, 0, 0, 0, 0, 0]))
        .map_err(|e| fail("cannot have an I/O queue", e))?;
    let interrupts = if c.irq.is_some() { 1 << 1 } else { 0 };
    let (id, size) = (IO as u32, u32::from(c.io.ring().entries()) - 1);
    let cq = [size << 16 | id, interrupts | 1, 0, 0, 0, 0];
    c.run(command::entry(ADMIN_CREATE_CQ, 0, [base + IO_CQ as u64, 0], cq))
        .map_err(|e| fail("cannot make the I/O completion queue", e))?;
    let sq = [size << 16 | id, id << 16 | 1, 0, 0, 0, 0];
    c.run(command::entry(ADMIN_CREATE_SQ, 0, [base + IO_SQ as u64, 0], sq))
        .map_err(|e| fail("cannot make the I/O submission queue", e))?;
    Ok(())
}

/// The namespace `id`, if it can be served: its size and block size.
fn namespace(c: &mut Controller, id: u32) -> Option<Namespace> {
    let ns = c.identify(IDENTIFY_NAMESPACE, id).ok()?;
    let qword = |at: usize| u64::from_le_bytes(ns[at..at + 8].try_into().unwrap_or_default());
    let blocks = qword(0);
    let format = (ns[26] & 0xF) as usize | ((ns[26] >> 5) as usize & 3) << 4;
    let lbaf = u32::from_le_bytes(ns[128 + 4 * format..132 + 4 * format].try_into().unwrap_or_default());
    let (metadata, shift) = (lbaf & 0xFFFF, (lbaf >> 16) & 0xFF);
    if blocks == 0 {
        return None;
    }
    if metadata != 0 || !matches!(shift, 9 | 12) {
        // A block size of 2^shift bytes, which may be past what a u64 holds.
        let size = 1u64.checked_shl(shift).map_or_else(|| format!("2^{shift}"), |size| format!("{size}"));
        println!("namespace {}: blocks of {} bytes with {} of metadata are not supported", id, size, metadata);
        return None;
    }
    Some(Namespace { id, blocks, block_size: 1 << shift })
}

/// The controller and the namespaces it serves.
struct Nvme {
    c: Controller,
    namespaces: Vec<Namespace>,
    dma: Resource,
    /// Commands that were not begun, until it is told that they failed.
    refused: Vec<u64>,
}

impl block::Disks for Nvme {
    type Memory = DmaBuffer;

    fn memory(&mut self, bytes: usize) -> Option<DmaBuffer> {
        DmaBuffer::new(&self.dma, bytes).ok()
    }

    fn has_room(&self) -> bool {
        self.c.gone || self.c.io.has_room()
    }

    fn begin(&mut self, id: u64, disk: usize, command: Command<DmaBuffer>) {
        let Controller { io, mem, gone, .. } = &mut self.c;
        let begun = self
            .namespaces
            .get(disk)
            .is_some_and(|ns| !*gone && io.begin(mem, id, (ns.id, ns.block_size), command, now_ns()));
        if !begun {
            self.refused.push(id);
        }
    }

    fn wait(&mut self, others: &mut WaitSet, until: u64) -> Vec<(u64, u32)> {
        let c = &mut self.c;
        if c.io.take_untold() {
            c.tell_submitted(IO, c.io.ring().tail());
        }
        let until = if !self.refused.is_empty() {
            0
        } else if !c.io.is_under_way() {
            until
        } else if c.irq.is_some() {
            until.min(c.look_at)
        } else {
            until.min(now_ns() + POLL_NS)
        };
        if let Some(irq) = &c.irq {
            others.add(irq.raw(), signals::SIGNALED, INTERRUPT);
        }
        let mut ready = others.wait(until).unwrap_or_default();
        // Before the completions are taken: one that comes later raises it
        // again.
        if let (Some(at), Some(irq)) = (ready.iter().position(|&(key, _)| key == INTERRUPT), &c.irq) {
            ready.swap_remove(at);
            let _ = irq.ack();
        }
        ready
    }

    fn ended(&mut self) -> Vec<(u64, Result<(), BlockError>)> {
        self.c.look();
        let refused = core::mem::take(&mut self.refused).into_iter().map(|id| (id, Err(BlockError::Io)));
        let ended = self.c.io.ended().into_iter().map(|done| {
            let result = done.result.map_err(|why| {
                println!("namespace {}: {} failed: {}", done.entry[1], command::describe(&done.entry), why);
                BlockError::Io
            });
            (done.id, result)
        });
        refused.chain(ended).collect()
    }

    fn resets(&self) -> u64 {
        self.c.resets
    }
}

fn main() -> i32 {
    let Some(h) = runtime::env::take_handle(proto::startup::driver::PCIDEV) else {
        println!("no pcidev channel");
        return 1;
    };
    let pci = pcidev::Client::new(Channel::from_handle(h));
    let location = pci.info().map(|i| format!("{:02x}:{:02x}.{}", i.bus, i.slot, i.function)).unwrap_or_default();
    if !matches!(pci.enable(true), Ok(Ok(()))) {
        println!("cannot enable the controller");
        return 1;
    }
    let Ok(Ok(dma)) = pci.dma_resource() else {
        println!("no DMA resource");
        return 1;
    };
    let regs = match Registers::map(&pci, REGISTERS) {
        Ok(regs) => regs,
        Err(e) => {
            println!("cannot map the registers (BAR {}): {}", REGISTERS, e);
            return 1;
        }
    };
    let Ok(mem) = DmaBuffer::new(&dma, MEMORY) else {
        println!("no DMA memory");
        return 1;
    };
    let mut c = Controller {
        regs,
        cap: 0,
        mem,
        irq: None,
        stride: 4,
        admin: Ring::new(ADMIN_ENTRIES, ADMIN_SQ, ADMIN_CQ),
        next_id: 0,
        io: Queue::new(Ring::new(MOST_ENTRIES, IO_SQ, IO_CQ), LISTS),
        look_at: 0,
        resets: 0,
        gone: false,
    };
    c.cap = c.r64(reg::CAP);
    let cap = c.cap;
    c.stride = 4 << ((cap >> 32) & 0xF);
    // The doorbells of both queue pairs, as far apart as CAP.DSTRD says,
    // are inside the registers.
    if c.regs.len() < reg::DOORBELLS + 4 * c.stride {
        println!("register window too small ({} bytes) for doorbells {} bytes apart", c.regs.len(), c.stride);
        return 1;
    }
    // I/O queues of as many entries as it takes (CAP.MQES, less one) and are
    // of use, the NVM command set (CAP.CSS), 4 KiB pages (CAP.MPSMIN).
    let entries = ((cap & 0xFFFF) + 1).min(MOST_ENTRIES.into()) as u16;
    let mpsmin = (cap >> 48) & 0xF;
    if entries < 2 || cap & (1 << 37) == 0 || mpsmin != 0 {
        println!("controller at {}: not one this driver takes (capabilities {:#x})", location, cap);
        return 1;
    }
    c.io = Queue::new(Ring::new(entries, IO_SQ, IO_CQ), LISTS);
    c.irq = proto::pci::enable_msix(&pci).or_else(|| proto::pci::enable_msi(&pci));
    if let Err(why) = start(&mut c) {
        println!("controller at {}: {}", location, why);
        return 1;
    }
    let Ok(controller) = c.identify(IDENTIFY_CONTROLLER, 0) else {
        println!("controller at {}: IDENTIFY CONTROLLER failed", location);
        return 1;
    };
    // Identify strings: ASCII, padded with spaces.
    let serial = block::device_text(&controller[4..24]);
    let model = block::device_text(&controller[24..64]);
    let nvm = if c.r32(reg::VS) >= VERSION_1_2 { c.identify(IDENTIFY_COMMAND_SET, 0).ok() } else { None };
    let Ok(list) = c.identify(IDENTIFY_NAMESPACES, 0) else {
        println!("controller at {}: no namespace list", location);
        return 1;
    };
    let ids: Vec<u32> =
        list.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).take_while(|&id| id != 0).collect();
    let namespaces: Vec<Namespace> = ids.iter().filter_map(|&id| namespace(&mut c, id)).collect();
    if namespaces.is_empty() {
        println!("controller at {} ({}): no namespaces", location, model);
        return 0;
    }

    // One disk per namespace: the first named by the controller's serial
    // number, the others by it and their ids.
    let base = block::disk_id(&serial, &format!("nvme-{location}"));
    let polling = if c.irq.is_some() { "" } else { ", polling" };
    let served: Vec<Served> = namespaces
        .iter()
        .enumerate()
        .map(|(i, ns)| {
            let id = if i == 0 { base.clone() } else { format!("{}-n{}", base, ns.id) };
            let info = BlockInfo {
                sectors: ns.blocks,
                sector_size: ns.block_size as u32,
                read_only: false,
                serial: if serial.is_empty() { String::new() } else { id.clone() },
                model: model.clone(),
            };
            let description = format!(
                "{} namespace {}: {} MiB in {}-byte blocks ({}){}",
                location,
                ns.id,
                info.mib(),
                ns.block_size,
                model,
                polling
            );
            let limits = command::limits(&controller, nvm.as_deref(), info.sector_size);
            Served { id, info, limits, description }
        })
        .collect();
    block::serve(&mut Nvme { c, namespaces, dma, refused: Vec::new() }, &served);
    1
}
