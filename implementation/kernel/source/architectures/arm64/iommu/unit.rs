// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The SMMU itself: its registers, stream table and queues.

use iommu::allowance::Allowance;
use iommu::arm64::smmu::command::{self, Command};
use iommu::arm64::smmu::register as reg;
use iommu::arm64::smmu::{self, Capabilities, Commands, Errors, Event, Events, Notes, Orders, STE_BYTES, Ste};

use crate::architecture::arm64::memory::flush_cache_range;
use crate::memory::kvirt;
use crate::memory::paging::Cache;
use crate::memory::{phys, phys_to_virt};
use crate::synchronization::SpinLock;

/// How long registers may keep the kernel waiting (spins).
const SPINS: u32 = 10_000_000;
/// How long the SMMU may take to do its commands.
const TIMEOUT_NS: u64 = 1_000_000_000;
/// The queues' sizes, at most: 256 commands, 256 events.
const QUEUE_BITS: u32 = 8;
const COMMAND_BYTES: u64 = 16;
const EVENT_BYTES: u64 = 32;
/// Streams, at most: the 16 bits of a requester id.
const STREAM_BITS: u32 = 16;
/// The narrowest addresses four levels of tables start from level 0 with.
const ADDRESS_BITS_LEAST: u32 = 40;

pub struct Unit {
    pub capabilities: Capabilities,
    base: u64,
    /// It reads memory around the caches.
    flush: bool,
    /// The stream table, a frame's physical address, and its entries.
    table: u64,
    streams: u32,
    /// The command queue's frames, and how far it has been filled.
    command_queue: u64,
    commands: SpinLock<Commands>,
    /// The event queue's frames, how far it has been read, and how many more
    /// of its events may be taken for now.
    event_queue: u64,
    events: SpinLock<(Events, Allowance)>,
}

impl Unit {
    fn read32(&self, register: u64) -> u32 {
        // SAFETY: the SMMU's registers, mapped as a device's.
        unsafe { core::ptr::read_volatile((self.base + register) as *const u32) }
    }

    fn write32(&self, register: u64, value: u32) {
        // SAFETY: the SMMU's registers, mapped as a device's.
        unsafe { core::ptr::write_volatile((self.base + register) as *mut u32, value) };
    }

    fn write64(&self, register: u64, value: u64) {
        // SAFETY: the SMMU's registers, mapped as a device's.
        unsafe { core::ptr::write_volatile((self.base + register) as *mut u64, value) };
    }

    fn publish(&self, phys: u64, len: u64) {
        if self.flush {
            flush_cache_range(phys_to_virt(phys), len);
        } else {
            abi::barrier::device_write();
        }
    }

    /// Whether its walks see the processors' caches.
    pub fn coherent(&self) -> bool {
        !self.flush
    }

    /// Writes `CR0`, and waits until it has taken.
    fn set_control(&self, value: u32) -> Result<(), &'static str> {
        self.write32(reg::CR0, value);
        for _ in 0..SPINS {
            if self.read32(reg::CR0ACK) == value {
                return Ok(());
            }
            core::hint::spin_loop();
        }
        Err("the SMMU does not take its control register")
    }

    /// Sets the SMMU up, every stream going through.
    pub fn new(phys_base: u64, coherent: bool) -> Result<Unit, &'static str> {
        let no_memory = "no memory for its tables";
        let base = kvirt::map_mmio(phys_base, 2 * reg::PAGE1, Cache::Uncached);
        // SAFETY: the SMMU's registers, mapped as a device's.
        let read = |r: u64| unsafe { core::ptr::read_volatile((base + r) as *const u32) };
        let capabilities = Capabilities::read(read(reg::IDR0), read(reg::IDR1), read(reg::IDR5));
        if !capabilities.stage2 {
            return Err("the SMMU has no stage 2 of the AArch64 format");
        }
        if !capabilities.granule_4k {
            return Err("the SMMU has no 4 KiB granules");
        }
        if capabilities.address_bits() < ADDRESS_BITS_LEAST {
            return Err("the SMMU's addresses are under 40 bits");
        }
        let bits = capabilities.stream_bits.min(STREAM_BITS);
        let streams = 1u32 << bits;
        let table_pages = (streams as u64 * STE_BYTES).div_ceil(4096);
        let table = phys::alloc_contiguous(table_pages, 1 << 22, u64::MAX).ok_or(no_memory)?;
        let command_bits = capabilities.command_bits.min(QUEUE_BITS);
        let event_bits = capabilities.event_bits.min(QUEUE_BITS);
        // On a boundary of their own size: the SMMU ignores the base's bits
        // below it.
        let queue = |bytes: u64| {
            phys::alloc_contiguous(bytes.div_ceil(4096), bytes.next_multiple_of(4096), u64::MAX).ok_or(no_memory)
        };
        let commands = queue(COMMAND_BYTES << command_bits)?;
        let events = queue(EVENT_BYTES << event_bits)?;
        let unit = Unit {
            capabilities,
            base,
            flush: !(coherent && capabilities.coherent),
            table,
            streams,
            command_queue: commands,
            commands: SpinLock::new(Commands::new(command_bits)),
            event_queue: events,
            events: SpinLock::new((Events::new(event_bits), Allowance::default())),
        };
        unit.set_control(0)?;
        for stream in 0..streams {
            unit.store(stream, &smmu::ste_bypass());
        }
        unit.publish(table, streams as u64 * STE_BYTES);
        unit.write32(reg::CR1, smmu::CR1_WRITE_BACK);
        unit.write32(reg::CR2, smmu::CR2_RECINVSID);
        unit.write64(reg::STRTAB_BASE, smmu::table_base(table));
        unit.write32(reg::STRTAB_BASE_CFG, smmu::table_config(bits));
        unit.write64(reg::CMDQ_BASE, smmu::queue_base(commands, command_bits));
        unit.write32(reg::CMDQ_PROD, 0);
        unit.write32(reg::CMDQ_CONS, 0);
        unit.write64(reg::EVENTQ_BASE, smmu::queue_base(events, event_bits));
        unit.write32(reg::EVENTQ_PROD, 0);
        unit.write32(reg::EVENTQ_CONS, 0);
        unit.set_control(smmu::CR0_CMDQEN | smmu::CR0_EVENTQEN)?;
        unit.command(&[command::forget_streams(), command::forget_translations()])?;
        unit.set_control(capabilities.control())?;
        Ok(unit)
    }

    /// Turns the interrupts on, whose lines are routed.
    pub fn enable_interrupts(&self) {
        let on = smmu::IRQ_GERROR | smmu::IRQ_EVENTQ;
        self.write32(reg::IRQ_CTRL, on);
        for _ in 0..SPINS {
            if self.read32(reg::IRQ_CTRLACK) == on {
                return;
            }
            core::hint::spin_loop();
        }
        crate::kwarn!("iommu: the SMMU does not take its interrupts' control");
    }

    /// Has the SMMU do `commands`, and waits until it has done them.
    pub fn command(&self, commands: &[Command]) -> Result<(), &'static str> {
        let start = crate::time::now_ns();
        let may_wait = || {
            core::hint::spin_loop();
            crate::time::now_ns() - start <= TIMEOUT_NS
        };
        self.commands.lock().give(self, commands, may_wait)
    }

    /// The entry of `stream`.
    fn entry(&self, stream: u32) -> *mut Ste {
        phys_to_virt(self.table + stream as u64 * STE_BYTES) as *mut Ste
    }

    /// Writes all of `stream`'s entry, as nothing reads it yet.
    fn store(&self, stream: u32, ste: &Ste) {
        // SAFETY: an entry of the table, of the frames the unit owns.
        unsafe { core::ptr::write_volatile(self.entry(stream), *ste) };
    }

    /// Changes `stream`'s entry to `ste` while the SMMU may be reading it:
    /// invalid first, so that it never reads half of it, then the rest,
    /// then the word that makes it valid.
    pub fn set_stream(&self, stream: u32, ste: &Ste) -> Result<(), &'static str> {
        if stream >= self.streams {
            return Err("a stream beyond the table");
        }
        let entry = self.entry(stream) as *mut u64;
        let at = self.table + stream as u64 * STE_BYTES;
        // SAFETY (all three): words of the entry.
        unsafe { core::ptr::write_volatile(entry, 0) };
        self.publish(at, STE_BYTES);
        self.command(&[command::forget_stream(stream)])?;
        for (i, &word) in ste.iter().enumerate().skip(1) {
            unsafe { core::ptr::write_volatile(entry.add(i), word) };
        }
        self.publish(at, STE_BYTES);
        unsafe { core::ptr::write_volatile(entry, ste[0]) };
        self.publish(at, STE_BYTES);
        self.command(&[command::forget_stream(stream)])
    }

    /// The tables of the guest's domain that `stream` is in, if it is in one.
    pub fn tables_of(&self, stream: u32) -> Option<u64> {
        if stream >= self.streams {
            return None;
        }
        // SAFETY: an entry of the table, of the frames the unit owns.
        smmu::ste_tables(&unsafe { core::ptr::read_volatile(self.entry(stream)) })
    }

    /// Hands the events in the queue to `report` and acknowledges the SMMU's
    /// errors: as many as may be taken now ([`iommu::allowance`]). Returns
    /// when to look at the rest, if any are left: the SMMU raises no
    /// interrupt while there are.
    #[must_use]
    pub fn take_events(&self, report: impl FnMut(Event)) -> Option<u64> {
        let mut events = self.events.lock();
        let (events, allowance) = &mut *events;
        let empty = events.take(self, || allowance.take(crate::time::now_ns()), report);
        (!empty).then(|| allowance.renewed_at())
    }
}

impl Notes for Unit {
    fn filled(&self) -> u32 {
        self.read32(reg::EVENTQ_PROD)
    }

    fn entry(&self, index: u32) -> [u64; 4] {
        let at = phys_to_virt(self.event_queue + index as u64 * EVENT_BYTES);
        if self.flush {
            flush_cache_range(at, EVENT_BYTES);
        }
        // The entry, after the index that says it is there.
        abi::barrier::device_read();
        // SAFETY: an entry of the queue, which the SMMU has written.
        let entry = unsafe { core::ptr::read_volatile(at as *const [u64; 4]) };
        // And before the index that gives its room back.
        abi::barrier::device_read();
        entry
    }

    fn give_back(&self, taken: u32) {
        self.write32(reg::EVENTQ_CONS, taken);
    }
}

impl Orders for Unit {
    fn write(&self, index: u32, command: Command) {
        let at = self.command_queue + index as u64 * COMMAND_BYTES;
        // SAFETY: an entry of the queue, whose frames are the SMMU's and
        // this code's.
        unsafe { core::ptr::write_volatile(phys_to_virt(at) as *mut Command, command) };
        self.publish(at, COMMAND_BYTES);
    }

    fn give(&self, given: u32) {
        self.write32(reg::CMDQ_PROD, given);
    }

    fn done(&self) -> u32 {
        self.read32(reg::CMDQ_CONS)
    }
}

impl Errors for Unit {
    fn errors(&self) -> (u32, u32) {
        (self.read32(reg::GERROR), self.read32(reg::GERRORN))
    }

    fn acknowledge(&self, errors: u32) {
        self.write32(reg::GERRORN, errors);
    }
}
