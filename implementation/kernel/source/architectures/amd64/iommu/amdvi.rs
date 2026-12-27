// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! AMD-Vi. At boot every unit the firmware's IVRS table describes is set up
//! the same way, with one device table that they share, an entry for every
//! requester id:
//!
//! * DMA remapping. Every device starts in the host's domain, which passes
//!   its requests through untranslated. A device given to a guest
//!   ([`super::Domain::attach`]) is put in the guest's domain, whose page
//!   tables mirror the guest's memory; when the domain goes, the device
//!   reaches nothing at all.
//! * Interrupt remapping. Every device's interrupts are aborted until one
//!   is routed to it: it then has a remapping table of its own, with an
//!   entry per vector of the boot processor (vector V is raised through
//!   entry V). A device can only reach its own table, so it raises only its
//!   own interrupts. I/O APICs are devices of their own, which the IVRS
//!   table names.
//!
//! Each unit takes its commands from a ring and writes what it refuses to
//! an event log, and says so with an interrupt of its own: the MSI of its
//! PCI function. The kernel takes only so many events in a time
//! ([`iommu::allowance`]), the unit's interrupt being off meanwhile.
//!
//! The kernel uses the IOMMU only if every unit translates, and the table
//! names every I/O APIC.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering, fence};

use iommu::allowance::Allowance;
use iommu::amd64::amdvi::{self, Command, Event, EventLog, ExtFeatures, Irte, IrteFormat, control, reg, status};
use iommu::amd64::ivrs::{self, Ivrs};

use crate::architecture::amd64::{acpi, apic, idt, memory, percpu};
use crate::firmware::acpi::McfgEntry;
use crate::memory::paging::Cache;
use crate::memory::{kvirt, phys, phys_to_virt};
use crate::synchronization::SpinLock;

/// The host's domain: devices in it reach memory untranslated.
const HOST_DOMAIN: u16 = 1;

/// How long a unit may take to start, stop, or do its commands.
const TIMEOUT_NS: u64 = 1_000_000_000;

/// Commands given at a time, the wait after them included (the ring keeps a
/// slot free).
const BATCH: usize = 128;

/// Faults past this many go unlogged, but for every 1024th.
const FAULTS_LOGGED: u32 = 32;

/// Device table entries a page holds.
const ENTRIES_PER_PAGE: u64 = (4096 / amdvi::DEVICE_ENTRY_BYTES) as u64;

pub(super) struct Iommu {
    units: Vec<Unit>,
    pub(super) ivrs: Ivrs,
    devices: DeviceTable,
    /// The format of interrupt remapping entries.
    format: IrteFormat,
    /// Whether a unit caches absent entries (then adding one needs
    /// invalidating too).
    pub(super) np_cache: bool,
    /// The depth of guests' page tables.
    pub(super) levels: u32,
    /// The I/O APICs' requester ids: (I/O APIC id, requester id).
    ioapics: Vec<(u8, u16)>,
    interrupts: SpinLock<Interrupts>,
    /// The domain ids of guests' domains.
    pub(super) domain_ids: SpinLock<DomainIds>,
    /// Faults reported so far (only the first ones are logged).
    faults: SpinLock<u32>,
    /// When to look for events that raise no interrupt
    /// ([`Unit::take_events`]). At first for those that came while the units
    /// were set up.
    look_again: AtomicU64,
    /// Devices that left a guest's domain (they reach nothing until one
    /// takes them again), and whether they were refused since: a device
    /// whose guest ended may go on with what it was doing.
    left: SpinLock<Vec<(u16, bool)>>,
}

/// Domain ids for guests' domains: from 2 up (0 is for what is in none, 1
/// is the host's).
pub(super) struct DomainIds {
    next: u32,
    free: Vec<u16>,
}

impl DomainIds {
    pub(super) fn take(&mut self) -> Option<u16> {
        self.free.pop().or_else(|| {
            u16::try_from(self.next).ok().inspect(|_| {
                self.next += 1;
            })
        })
    }

    pub(super) fn give_back(&mut self, id: u16) {
        self.free.push(id);
    }
}

/// The interrupt remapping tables of the devices that have one (a frame
/// each, never freed), and whose each vector is.
struct Interrupts {
    tables: BTreeMap<u16, u64>,
    owners: BTreeMap<u8, u16>,
}

/// The device table: physically contiguous pages, an entry of four words
/// for every requester id it covers.
struct DeviceTable {
    base: u64,
    pages: u64,
    /// Held to change an entry.
    change: SpinLock<()>,
}

impl DeviceTable {
    /// A table for every requester id, or (without the 2 MiB that takes)
    /// for those up to `last`, with every device in the host's domain and
    /// no interrupt of any allowed.
    fn new(last: u16) -> Option<DeviceTable> {
        let all = amdvi::DEVICES as u64 / ENTRIES_PER_PAGE;
        let needed = last as u64 / ENTRIES_PER_PAGE + 1;
        let (base, pages) = [all, needed]
            .into_iter()
            .find_map(|pages| Some((phys::alloc_contiguous(pages, 4096, u64::MAX)?, pages)))?;
        let table = DeviceTable { base, pages, change: SpinLock::new(()) };
        let [low, high] = amdvi::entry_pass_through(HOST_DOMAIN);
        for sid in 0..pages * ENTRIES_PER_PAGE {
            let e = table.entry(sid as u16)?;
            // SAFETY: an entry of the table, which no unit reads yet.
            unsafe { e.write_volatile([low, high, amdvi::INTERRUPTS_BLOCKED, 0]) };
        }
        publish(base, pages * 4096);
        Some(table)
    }

    /// Device `sid`'s entry, if the table has one.
    fn entry(&self, sid: u16) -> Option<*mut [u64; 4]> {
        let at = self.base + sid as u64 * amdvi::DEVICE_ENTRY_BYTES as u64;
        ((sid as u64) < self.pages * ENTRIES_PER_PAGE).then(|| phys_to_virt(at) as *mut [u64; 4])
    }

    /// The first two words of device `sid`'s entry: what its requests
    /// reach.
    fn translation(&self, sid: u16) -> Option<[u64; 2]> {
        let e = self.entry(sid)? as *const [u64; 2];
        // SAFETY: the first half of an entry of the table.
        Some(unsafe { e.read_volatile() })
    }

    /// Writes the first two words of device `sid`'s entry, the one that
    /// makes it valid last.
    fn write_translation(&self, sid: u16, [low, high]: [u64; 2]) {
        let Some(e) = self.entry(sid) else { return };
        let e = e as *mut u64;
        // SAFETY (both): words of an entry of the table, which the units
        // read: volatile, in this order.
        unsafe { e.add(1).write_volatile(high) };
        fence(Ordering::Release);
        unsafe { e.write_volatile(low) };
        publish(self.base + sid as u64 * amdvi::DEVICE_ENTRY_BYTES as u64, 16);
    }

    /// Writes the third word of device `sid`'s entry: its interrupts.
    fn write_interrupts(&self, sid: u16, word: u64) {
        let Some(e) = self.entry(sid) else { return };
        // SAFETY: a word of an entry of the table, which the units read.
        unsafe { (e as *mut u64).add(2).write_volatile(word) };
        publish(self.base + sid as u64 * amdvi::DEVICE_ENTRY_BYTES as u64 + 16, 8);
    }
}

/// Writes back what the processor wrote to `[phys, phys + len)`, in case a
/// unit reads memory around the caches: the IVRS table does not say for
/// sure.
pub(super) fn publish(phys: u64, len: u64) {
    memory::flush_cache_range(phys_to_virt(phys), len);
}

pub(super) fn iommu() -> Option<&'static Iommu> {
    match super::IOMMU.get() {
        Some(super::Iommu::AmdVi(iommu)) => Some(iommu),
        _ => None,
    }
}

/// Sets up the units the IVRS table `table` describes; `None` (logged) if
/// they are not to be used.
pub(super) fn init(table: &[u8], platform: &acpi::Platform) -> Option<Iommu> {
    let ivrs = match ivrs::parse(table) {
        Ok(t) => t,
        Err(e) => {
            crate::kwarn!("iommu: the IVRS table: {}", e);
            return None;
        }
    };
    if ivrs.duplicates > 0 {
        crate::kwarn!("iommu: the IVRS table describes {} unit(s) twice", ivrs.duplicates);
    }
    match setup(ivrs, platform) {
        Ok(iommu) => {
            let x2apic = iommu.format == IrteFormat::X2Apic;
            crate::kinfo!(
                "iommu: {} AMD-Vi unit(s): interrupts remapped ({} destinations, {} IRTE), devices passed through \
                 until given to a guest ({}-level tables)",
                iommu.units.len(),
                if x2apic { "x2APIC" } else { "xAPIC" },
                if x2apic { "128-bit" } else { "32-bit" },
                iommu.levels
            );
            Some(iommu)
        }
        Err(why) => {
            crate::kinfo!("iommu: not used: {}", why);
            None
        }
    }
}

fn setup(ivrs: Ivrs, platform: &acpi::Platform) -> Result<Iommu, &'static str> {
    if ivrs.units.is_empty() {
        return Err("the IVRS table describes no unit");
    }
    if ivrs.units.iter().any(|u| u.segment != 0) {
        return Err("a unit is on a PCI segment other than 0");
    }
    // An I/O APIC's interrupts are remapped as its, so it must be named.
    let mut ioapics = Vec::new();
    for io in &platform.ioapics {
        let sid = ivrs.ioapic_source(io.id).ok_or("the IVRS table does not name every I/O APIC")?;
        ioapics.push((io.id, sid));
    }
    let config = crate::firmware::acpi::ACPI
        .get()
        .and_then(|a| a.mcfg.iter().find(|m| m.segment == 0))
        .ok_or("no PCI Express configuration space to set up the units' interrupts through")?;
    let mut units = Vec::new();
    for u in &ivrs.units {
        units.push(Unit::new(u, ivrs.info.efr_supported(), config)?);
    }
    let destination = percpu::get(0).apic_id;
    let format = IrteFormat::choose(
        units.iter().all(|u| u.features.guest_apic()),
        units.iter().all(|u| u.features.x2apic()),
        apic::is_x2apic(),
        destination,
    )
    .ok_or("the boot processor's APIC id needs x2APIC interrupt remapping (XTSup), which a unit lacks")?;
    let np_cache = units.iter().any(|u| u.np_cache);
    let levels = units.iter().filter_map(|u| u.features.levels()).min().unwrap_or(4);
    // The last requester id the table must cover: of a bus there is, or of
    // an I/O APIC's.
    let last = ioapics.iter().map(|&(_, sid)| sid).fold((config.bus_end as u16) << 8 | 0xFF, u16::max);
    let devices = DeviceTable::new(last).ok_or("no memory for the device table")?;
    let base = amdvi::device_table_base(devices.base, devices.pages);
    for (i, unit) in units.iter().enumerate() {
        if let Err(e) = unit.enable(base, format, destination, idt::IOMMU_VECTOR) {
            for u in &units[..=i] {
                u.disable();
            }
            phys::free_contiguous(devices.base, devices.pages);
            return Err(e);
        }
    }
    Ok(Iommu {
        units,
        ivrs,
        devices,
        format,
        np_cache,
        levels,
        ioapics,
        interrupts: SpinLock::new(Interrupts { tables: BTreeMap::new(), owners: BTreeMap::new() }),
        domain_ids: SpinLock::new(DomainIds { next: 2, free: Vec::new() }),
        faults: SpinLock::new(0),
        look_again: AtomicU64::new(0),
        left: SpinLock::new(Vec::new()),
    })
}

impl Iommu {
    /// The units to tell of what changes for device `sid`: those that may
    /// be its, or all if the firmware names none.
    fn units_of(&self, sid: u16) -> Vec<usize> {
        let units = self.ivrs.units_for(0, sid);
        if units.is_empty() { (0..self.units.len()).collect() } else { units }
    }

    /// Has unit `u` do `commands`, logging its failure.
    pub(super) fn invalidate(&self, u: usize, commands: &[Command]) -> Result<(), &'static str> {
        let unit = &self.units[u];
        unit.invalidate(commands).inspect_err(|e| crate::kwarn!("iommu: unit at {:#x}: {}", unit.base, e))
    }

    /// Whether unit `u` is PCI function `sid`.
    pub(super) fn is_unit(&self, sid: u16) -> bool {
        self.units.iter().any(|u| u.device_id == sid)
    }

    /// The first two words of device `sid`'s table entry.
    pub(super) fn translation(&self, sid: u16) -> Option<[u64; 2]> {
        self.devices.translation(sid)
    }

    /// Sets what device `sid`'s requests reach (`None`: nothing), and has
    /// `units` forget what was before. The device's interrupts are as they
    /// were.
    pub(super) fn set_translation(
        &self,
        units: &[usize],
        sid: u16,
        words: Option<[u64; 2]>,
    ) -> Result<(), &'static str> {
        let _change = self.devices.change.lock();
        let old = self.devices.translation(sid).ok_or("the device table does not reach the device")?;
        // The entry refuses everything first, and the old one is forgotten,
        // so that no unit reads half of the new one.
        self.devices.write_translation(sid, amdvi::entry_blocked());
        let domain = amdvi::domain(old);
        for &u in units {
            let entry = amdvi::invalidate_device_entry(sid);
            match domain {
                0 => self.invalidate(u, &[entry])?,
                _ => self.invalidate(u, &[entry, amdvi::invalidate_domain(domain)])?,
            }
        }
        if let Some(words) = words {
            self.devices.write_translation(sid, words);
            for &u in units {
                self.invalidate(u, &[amdvi::invalidate_device_entry(sid)])?;
            }
        }
        Ok(())
    }

    /// Has device `sid`'s entry refuse everything, and `units` forget what
    /// it was. What they cached of its domain stays: that is for the caller
    /// to invalidate, once for all the devices it refuses.
    pub(super) fn block(&self, units: &[usize], sid: u16) -> Result<(), &'static str> {
        let _change = self.devices.change.lock();
        self.devices.translation(sid).ok_or("the device table does not reach the device")?;
        self.devices.write_translation(sid, amdvi::entry_blocked());
        let entry = amdvi::invalidate_device_entry(sid);
        // Every unit is told, even after one failed.
        let mut told = Ok(());
        for &u in units {
            told = told.and(self.invalidate(u, &[entry]));
        }
        told
    }

    /// Device `sid` left a guest's domain.
    pub(super) fn left_guest(&self, sid: u16) {
        let mut left = self.left.lock();
        if !left.iter().any(|&(s, _)| s == sid) {
            left.push((sid, false));
        }
    }

    /// Device `sid` is in a guest's domain again.
    pub(super) fn joined_guest(&self, sid: u16) {
        self.left.lock().retain(|&(s, _)| s != sid);
    }

    /// Points entry `vector` of device `sid`'s remapping table at `vector`
    /// of the boot processor. `false` if the device cannot have a table.
    fn route(&self, vector: u8, level: bool, sid: u16) -> bool {
        let mut interrupts = self.interrupts.lock();
        if let Some(&old) = interrupts.owners.get(&vector).filter(|&&old| old != sid) {
            if let Some(&table) = interrupts.tables.get(&old) {
                self.write_remapping(old, table, vector, None);
            }
            interrupts.owners.remove(&vector);
        }
        let table = match interrupts.tables.get(&sid) {
            Some(&table) => table,
            None => {
                let Some(table) = self.new_remapping_table(sid) else { return false };
                interrupts.tables.insert(sid, table);
                table
            }
        };
        let destination = percpu::get(0).apic_id;
        self.write_remapping(sid, table, vector, Some(Irte { vector, destination, level }));
        interrupts.owners.insert(vector, sid);
        true
    }

    /// An empty remapping table for device `sid`, which its table entry
    /// points to from then on.
    fn new_remapping_table(&self, sid: u16) -> Option<u64> {
        if self.devices.entry(sid).is_none() {
            crate::kwarn!("iommu: the device table does not reach requester {:#06x}: no interrupts for it", sid);
            return None;
        }
        // A page holds 256 entries of the wider format.
        let Some(table) = phys::alloc_zeroed() else {
            crate::kwarn!("iommu: no memory for the remapping table of requester {:#06x}", sid);
            return None;
        };
        publish(table, 4096);
        let _change = self.devices.change.lock();
        self.devices.write_interrupts(sid, amdvi::interrupts_remapped(table, amdvi::IRT_LOG_ENTRIES));
        for u in self.units_of(sid) {
            // A failure is logged; the unit still refuses the device's
            // interrupts.
            let _ = self.invalidate(u, &[amdvi::invalidate_device_entry(sid), amdvi::invalidate_interrupt_table(sid)]);
        }
        Some(table)
    }

    /// Writes entry `vector` of the remapping table of device `sid`, at
    /// `table` (`None`: not present), so that no unit ever reads half an
    /// entry.
    fn write_remapping(&self, sid: u16, table: u64, vector: u8, entry: Option<Irte>) {
        let bytes = self.format.bytes() as u64;
        let at = table + vector as u64 * bytes;
        // The entry's first word, which holds its present bit.
        let first = phys_to_virt(at) as *mut u32;
        let forget = || {
            publish(at, bytes);
            for u in self.units_of(sid) {
                let _ = self.invalidate(u, &[amdvi::invalidate_interrupt_table(sid)]);
            }
        };
        // SAFETY (all): the table is ours, direct-mapped, entry `vector` is
        // in it (256 entries of at most 16 bytes); volatile, since the
        // units read it.
        if unsafe { first.read_volatile() } & 1 != 0 {
            unsafe { first.write_volatile(0) };
            forget();
        }
        let Some(irte) = entry else { return };
        match self.format {
            IrteFormat::Basic => unsafe { first.write_volatile(irte.basic()) },
            IrteFormat::X2Apic => {
                let [low, high] = irte.wide();
                let e = phys_to_virt(at) as *mut u64;
                unsafe { e.add(1).write_volatile(high) };
                fence(Ordering::Release);
                unsafe { e.write_volatile(low) };
            }
        }
        forget();
    }

    fn log_fault(&self, unit: &Unit, e: Event) {
        let (bus, dev, func) = (e.source >> 8, (e.source >> 3) & 0x1F, e.source & 7);
        // What a device does after its guest ended reaches nothing, as it
        // should: said once.
        if e.code == amdvi::IO_PAGE_FAULT {
            let mut left = self.left.lock();
            if let Some(entry) = left.iter_mut().find(|(s, _)| *s == e.source) {
                if !entry.1 {
                    entry.1 = true;
                    crate::kinfo!(
                        "iommu: {:02x}:{:02x}.{} left its guest and goes on with its DMA; it reaches nothing",
                        bus,
                        dev,
                        func
                    );
                }
                return;
            }
        }
        let n = {
            let mut count = self.faults.lock();
            *count = count.wrapping_add(1);
            *count
        };
        if n > FAULTS_LOGGED && !n.is_multiple_of(1024) {
            return;
        }
        let what = match e.code {
            amdvi::IO_PAGE_FAULT if e.is_interrupt() => "an interrupt",
            amdvi::IO_PAGE_FAULT if e.is_write() => "a write",
            amdvi::IO_PAGE_FAULT => "a read",
            0x5 | 0x6 => "a command",
            _ => "a request",
        };
        crate::kwarn!(
            "iommu: unit at {:#x} refused {} at {:#x} from {:02x}:{:02x}.{}: {} (event {:#x}){}",
            unit.base,
            what,
            e.address,
            bus,
            dev,
            func,
            e.reason(),
            e.code,
            if n == FAULTS_LOGGED { "; the next faults go unlogged" } else { "" }
        );
    }
}

/// See [`super::msi_message`].
pub(super) fn msi_message(iommu: &Iommu, vector: u8, source: u16) -> Option<(u64, u32)> {
    let sid = iommu.ivrs.effective_sid(0, source);
    iommu.route(vector, false, sid).then(|| amdvi::msi_message(vector))
}

/// See [`super::ioapic_entry`].
pub(super) fn ioapic_entry(
    iommu: &Iommu,
    ioapic: u8,
    vector: u8,
    level: bool,
    active_low: bool,
    masked: bool,
) -> Option<u64> {
    let &(_, sid) = iommu.ioapics.iter().find(|(id, _)| *id == ioapic)?;
    iommu.route(vector, level, sid).then(|| amdvi::ioapic_entry(vector, level, active_low, masked))
}

/// See [`super::release`].
pub(super) fn release(iommu: &Iommu, vector: u8) {
    let mut interrupts = iommu.interrupts.lock();
    if let Some(sid) = interrupts.owners.remove(&vector)
        && let Some(&table) = interrupts.tables.get(&sid)
    {
        iommu.write_remapping(sid, table, vector, None);
    }
}

/// See [`super::fault_interrupt`].
pub(super) fn fault_interrupt(iommu: &Iommu) {
    let left = iommu.units.iter().filter_map(|u| u.take_events(|e| iommu.log_fault(u, e)));
    iommu.look_again.store(left.min().unwrap_or(u64::MAX), Ordering::Relaxed);
}

/// See [`super::look_again`].
pub(super) fn look_again(iommu: &Iommu, now: u64) {
    if now >= iommu.look_again.load(Ordering::Relaxed) {
        fault_interrupt(iommu);
    }
}

/// One unit: its registers, its command ring and its event log.
struct Unit {
    /// Where its registers are (physical; for the log).
    base: u64,
    regs: u64,
    /// Its PCI function, and that function's configuration space.
    device_id: u16,
    config: u64,
    features: ExtFeatures,
    /// The flags of its IVHD block.
    ivhd_flags: u8,
    np_cache: bool,
    queue: SpinLock<Queue>,
    /// The event log (a frame).
    events: u64,
    /// How many more of its events may be taken for now; held to take them.
    allowance: SpinLock<Allowance>,
    /// Whether an overflow of the log was said.
    overflow_said: AtomicBool,
}

struct Queue {
    /// The ring of commands (a frame).
    ring: u64,
    /// Where the next command goes.
    tail: usize,
    /// The word the unit writes when it has done the commands before (a
    /// frame's first), and the value it writes next.
    status: u64,
    sequence: u64,
}

/// Spins until `done`, for at most [`TIMEOUT_NS`].
fn wait(done: impl Fn() -> bool) -> bool {
    let start = crate::time::now_ns();
    while !done() {
        if crate::time::now_ns() - start > TIMEOUT_NS {
            return done();
        }
        core::hint::spin_loop();
    }
    true
}

impl Unit {
    /// Maps the unit's registers and its function's configuration space, and
    /// checks that it translates devices' addresses.
    fn new(unit: &ivrs::Unit, has_features: bool, mcfg: &McfgEntry) -> Result<Unit, &'static str> {
        let regs = kvirt::map_mmio(unit.base, amdvi::MMIO_SIZE, Cache::Uncached);
        // SAFETY: the registers were just mapped.
        let features = if has_features {
            ExtFeatures(unsafe { core::ptr::read_volatile((regs + reg::EXT_FEATURES as u64) as *const u64) })
        } else {
            ExtFeatures::default()
        };
        crate::kdebug!(
            "iommu: unit at {:#x}: function {:#06x}, extended features {:#x} (the table says {:?})",
            unit.base,
            unit.device_id,
            features.0,
            unit.features
        );
        if features.levels().is_none() {
            return Err("a unit does not translate devices' addresses");
        }
        let (bus, function) = ((unit.device_id >> 8) as u8, (unit.device_id & 0xFF) as u64);
        if !(mcfg.bus_start..=mcfg.bus_end).contains(&bus) {
            return Err("a unit's PCI function is on a bus without configuration space");
        }
        let config = kvirt::map_mmio(mcfg.base + ((bus as u64) << 20) + (function << 12), 4096, Cache::Uncached);
        let frames = [phys::alloc_zeroed(), phys::alloc_zeroed(), phys::alloc_zeroed()];
        let [Some(ring), Some(status), Some(events)] = frames else {
            frames.into_iter().flatten().for_each(phys::free);
            return Err("no memory for a unit's rings");
        };
        publish(ring, 4096);
        publish(events, 4096);
        let mut unit_is = Unit {
            base: unit.base,
            regs,
            device_id: unit.device_id,
            config,
            features,
            ivhd_flags: unit.flags,
            np_cache: true,
            queue: SpinLock::new(Queue { ring, tail: 0, status, sequence: 0 }),
            events,
            allowance: SpinLock::new(Allowance::default()),
            overflow_said: AtomicBool::new(false),
        };
        // Without the capability the table says is there, assume the unit
        // caches absent entries.
        let capability = unit.capability;
        if (0x40..0x100).contains(&capability) && capability.is_multiple_of(4) {
            let word = unit_is.config_read(capability as u8);
            if word as u8 == amdvi::CAPABILITY_ID {
                unit_is.np_cache = word & amdvi::CAPABILITY_NP_CACHE != 0;
            }
        }
        Ok(unit_is)
    }

    fn read64(&self, r: usize) -> u64 {
        // SAFETY: `r` is a register of the unit, mapped uncached.
        unsafe { core::ptr::read_volatile((self.regs + r as u64) as *const u64) }
    }

    fn write64(&self, r: usize, value: u64) {
        // SAFETY: as above.
        unsafe { core::ptr::write_volatile((self.regs + r as u64) as *mut u64, value) };
    }

    fn config_read(&self, offset: u8) -> u32 {
        // SAFETY: the function's configuration space is mapped uncached, and
        // `offset` is in it.
        unsafe { core::ptr::read_volatile((self.config + (offset & !3) as u64) as *const u32) }
    }

    fn config_write16(&self, offset: u8, value: u16) {
        // SAFETY: as above.
        unsafe { core::ptr::write_volatile((self.config + (offset & !1) as u64) as *mut u16, value) };
    }

    fn config_write32(&self, offset: u8, value: u32) {
        // SAFETY: as above.
        unsafe { core::ptr::write_volatile((self.config + (offset & !3) as u64) as *mut u32, value) };
    }

    /// Turns the unit on: its device table, rings and interrupt (to `vector`
    /// of the processor with APIC id `destination`), and has it forget what
    /// it cached before.
    fn enable(&self, device_table: u64, format: IrteFormat, destination: u32, vector: u8) -> Result<(), &'static str> {
        // What the firmware left on goes off first, but for its filter of
        // system management interrupts.
        self.disable();
        self.write64(reg::STATUS, status::CLEAR);
        self.write64(reg::EXCLUSION_BASE, 0);
        self.write64(reg::EXCLUSION_LIMIT, 0);
        let (ring, events) = (self.queue.lock().ring, self.events);
        self.write64(reg::DEVICE_TABLE_BASE, device_table);
        self.write64(reg::COMMAND_BASE, amdvi::ring_base(ring, amdvi::RING_LOG_ENTRIES));
        self.write64(reg::EVENT_BASE, amdvi::ring_base(events, amdvi::RING_LOG_ENTRIES));
        for r in [reg::COMMAND_HEAD, reg::COMMAND_TAIL, reg::EVENT_HEAD, reg::EVENT_TAIL] {
            self.write64(r, 0);
        }
        // Its own interrupt, when it has something to say: its function's
        // MSI, or the x2APIC registers for a processor the MSI cannot name.
        let interrupt = match u8::try_from(destination) {
            Ok(destination) => {
                self.set_msi(destination, vector)?;
                0
            }
            Err(_) if self.features.x2apic() => {
                self.write64(reg::XT_GENERAL_INTERRUPT, amdvi::xt_interrupt(destination, vector));
                control::INT_CAP_XT_ENABLE
            }
            Err(_) => return Err("a unit's interrupt cannot reach the boot processor"),
        };
        self.write64(
            reg::CONTROL,
            self.read64(reg::CONTROL)
                | control::IOMMU_ENABLE
                | control::EVENT_LOG_ENABLE
                | control::EVENT_INTERRUPT_ENABLE
                | control::COMMAND_BUFFER_ENABLE
                | format.control()
                | amdvi::control_flags(self.ivhd_flags)
                | interrupt,
        );
        let running = status::COMMAND_BUFFER_RUN | status::EVENT_LOG_RUN;
        if !wait(|| self.read64(reg::STATUS) & running == running) {
            return Err("a unit did not start");
        }
        self.forget_everything()
    }

    /// Points the MSI of the unit's function at `vector` of the processor
    /// with xAPIC id `destination`.
    fn set_msi(&self, destination: u8, vector: u8) -> Result<(), &'static str> {
        const BUS_MASTER: u16 = 1 << 2;
        const ENABLE: u16 = 1 << 0;
        const MESSAGES: u16 = 7 << 4;
        const ADDRESS_64: u16 = 1 << 7;
        const MASKING: u16 = 1 << 8;
        // The first MSI capability (QEMU lists a second one, which is none).
        let msi = amdvi::find_capability(|at| self.config_read(at), amdvi::CAPABILITY_MSI)
            .ok_or("a unit's PCI function has no MSI")?;
        // It sends the message as a bus master.
        self.config_write16(0x04, self.config_read(0x04) as u16 | BUS_MASTER);
        let flags = (self.config_read(msi) >> 16) as u16 & !(ENABLE | MESSAGES);
        self.config_write16(msi + 2, flags);
        let (address, data) = amdvi::unit_message(destination, vector);
        self.config_write32(msi + 4, address as u32);
        let data_at = if flags & ADDRESS_64 != 0 {
            self.config_write32(msi + 8, (address >> 32) as u32);
            msi + 12
        } else {
            msi + 8
        };
        self.config_write16(data_at, data as u16);
        if flags & MASKING != 0 {
            self.config_write32(data_at + 4, 0);
        }
        self.config_write16(msi + 2, flags | ENABLE);
        Ok(())
    }

    /// Has the unit forget every entry and translation it may have cached.
    fn forget_everything(&self) -> Result<(), &'static str> {
        if self.features.invalidate_all() {
            return self.invalidate(&[amdvi::invalidate_all()]);
        }
        // One by one: every device's entry and remapping table, and every
        // domain's translations.
        let mut commands = Vec::with_capacity(BATCH);
        for id in 0..=u16::MAX {
            commands.extend([
                amdvi::invalidate_device_entry(id),
                amdvi::invalidate_interrupt_table(id),
                amdvi::invalidate_domain(id),
            ]);
            if commands.len() >= BATCH - 3 || id == u16::MAX {
                self.invalidate(&commands)?;
                commands.clear();
            }
        }
        Ok(())
    }

    /// Turns the unit off (when it is taken over from the firmware, or when
    /// another unit could not be set up).
    fn disable(&self) {
        let on = self.read64(reg::CONTROL);
        let rings = control::COMMAND_BUFFER_ENABLE | control::EVENT_LOG_ENABLE | control::EVENT_INTERRUPT_ENABLE;
        if on & rings != 0 {
            self.write64(reg::CONTROL, on & !rings);
            wait(|| self.read64(reg::STATUS) & (status::COMMAND_BUFFER_RUN | status::EVENT_LOG_RUN) == 0);
        }
        self.write64(reg::CONTROL, on & !(rings | control::IOMMU_ENABLE));
        self.write64(reg::CONTROL, amdvi::control_off(on));
    }

    /// Has the unit do `commands` and waits until it has.
    fn invalidate(&self, commands: &[Command]) -> Result<(), &'static str> {
        let mut q = self.queue.lock();
        for batch in commands.chunks(BATCH - 1) {
            self.submit(&mut q, batch)?;
        }
        Ok(())
    }

    /// Gives the unit the commands `batch`, and waits for them: the ring is
    /// empty before and after.
    fn submit(&self, q: &mut Queue, batch: &[Command]) -> Result<(), &'static str> {
        q.sequence = q.sequence.wrapping_add(1).max(1);
        let (status, sequence) = (phys_to_virt(q.status) as *mut u64, q.sequence);
        let ring = phys_to_virt(q.ring) as *mut Command;
        // SAFETY (all): the status word and the ring are frames of the
        // queue, direct-mapped; `tail` is below RING_ENTRIES.
        unsafe { status.write_volatile(0) };
        publish(q.status, 8);
        let done = amdvi::completion_wait(q.status, sequence);
        for command in batch.iter().copied().chain(core::iter::once(done)) {
            unsafe { ring.add(q.tail).write_volatile(command) };
            publish(q.ring + q.tail as u64 * 16, 16);
            q.tail = (q.tail + 1) % amdvi::RING_ENTRIES;
        }
        fence(Ordering::Release);
        self.write64(reg::COMMAND_TAIL, q.tail as u64 * 16);
        let stopped = || self.read64(reg::STATUS) & status::COMMAND_BUFFER_RUN == 0;
        // SAFETY: as above.
        let written = || unsafe { status.read_volatile() } == sequence;
        wait(|| written() || stopped());
        if written() {
            return Ok(());
        }
        let why = if stopped() { "a unit refused a command" } else { "a unit did not finish its commands" };
        self.restart_commands(q);
        Err(why)
    }

    /// Empties the command ring and starts it again (the unit stops at a
    /// command it cannot do).
    fn restart_commands(&self, q: &mut Queue) {
        let on = self.read64(reg::CONTROL);
        self.write64(reg::CONTROL, on & !control::COMMAND_BUFFER_ENABLE);
        wait(|| self.read64(reg::STATUS) & status::COMMAND_BUFFER_RUN == 0);
        self.write64(reg::COMMAND_HEAD, 0);
        self.write64(reg::COMMAND_TAIL, 0);
        q.tail = 0;
        self.write64(reg::CONTROL, on);
        // Running again before the next command is given, or it would be
        // taken for refused.
        if on & control::COMMAND_BUFFER_ENABLE != 0 {
            wait(|| self.read64(reg::STATUS) & status::COMMAND_BUFFER_RUN != 0);
        }
    }

    /// Hands the events the unit logged to `report` and clears them, and
    /// starts the log again if it overflowed: as many as may be taken now
    /// ([`iommu::allowance`]). Returns when to look at the rest, if any are
    /// left: the unit raises no interrupt until then.
    #[must_use]
    fn take_events(&self, report: impl FnMut(Event)) -> Option<u64> {
        let mut allowance = self.allowance.lock();
        let may = || allowance.take(crate::time::now_ns());
        let empty = amdvi::take_events(self, may, report);
        (!empty).then(|| allowance.renewed_at())
    }
}

impl EventLog for Unit {
    fn status(&self) -> u64 {
        self.read64(reg::STATUS)
    }

    fn clear_status(&self, bits: u64) {
        self.write64(reg::STATUS, bits);
    }

    fn head(&self) -> u64 {
        self.read64(reg::EVENT_HEAD)
    }

    fn tail(&self) -> u64 {
        self.read64(reg::EVENT_TAIL)
    }

    fn set_head(&self, head: u64) {
        self.write64(reg::EVENT_HEAD, head);
    }

    fn take_entry(&self, offset: u64) -> [u32; 4] {
        let at = phys_to_virt(self.events + offset) as *mut [u32; 4];
        // SAFETY: an entry of the log, a frame of the unit's (`offset` is in
        // it), which the unit wrote.
        let words = unsafe { at.read_volatile() };
        unsafe { at.write_volatile([0; 4]) };
        publish(self.events + offset, 16);
        words
    }

    fn restart(&self) {
        if !self.overflow_said.swap(true, Ordering::Relaxed) {
            crate::kwarn!("iommu: unit at {:#x}: the event log overflowed; some faults were lost", self.base);
        }
        let on = self.read64(reg::CONTROL);
        self.write64(reg::CONTROL, on & !control::EVENT_LOG_ENABLE);
        wait(|| self.read64(reg::STATUS) & status::EVENT_LOG_RUN == 0);
        self.write64(reg::STATUS, status::EVENT_OVERFLOW | status::EVENT_LOG_INTERRUPT);
        self.write64(reg::EVENT_HEAD, 0);
        self.write64(reg::EVENT_TAIL, 0);
        self.write64(reg::CONTROL, on);
    }

    fn set_interrupt(&self, on: bool) -> bool {
        let control = self.read64(reg::CONTROL);
        let wanted =
            if on { control | control::EVENT_INTERRUPT_ENABLE } else { control & !control::EVENT_INTERRUPT_ENABLE };
        if wanted != control {
            self.write64(reg::CONTROL, wanted);
        }
        wanted != control
    }
}
