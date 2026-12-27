// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! An AMD-Vi IOMMU's registers, and the structures it reads from and writes
//! to memory: the device table (which domain a device is in, and its
//! interrupt remapping table), the page tables of a domain (the "v1" host
//! format), the commands, the interrupt remapping entries and the event log
//! (AMD I/O Virtualization Technology specification, publication 48882,
//! chapters 2 and 3).

/// The registers' window: 16 KiB, the pointers of the rings being at 2000h.
pub const MMIO_SIZE: u64 = 0x4000;

/// Register offsets.
pub mod reg {
    pub const DEVICE_TABLE_BASE: usize = 0x0000;
    pub const COMMAND_BASE: usize = 0x0008;
    pub const EVENT_BASE: usize = 0x0010;
    pub const CONTROL: usize = 0x0018;
    pub const EXCLUSION_BASE: usize = 0x0020;
    pub const EXCLUSION_LIMIT: usize = 0x0028;
    pub const EXT_FEATURES: usize = 0x0030;
    /// The unit's own interrupt, as an x2APIC message (`IntCapXT`).
    pub const XT_GENERAL_INTERRUPT: usize = 0x0170;
    pub const COMMAND_HEAD: usize = 0x2000;
    pub const COMMAND_TAIL: usize = 0x2008;
    pub const EVENT_HEAD: usize = 0x2010;
    pub const EVENT_TAIL: usize = 0x2018;
    pub const STATUS: usize = 0x2020;

    /// The bits of the rings' pointers: byte offsets of 16-byte entries.
    pub const POINTER: u64 = 0x0007_FFF0;
}

/// Bits of the control register.
pub mod control {
    pub const IOMMU_ENABLE: u64 = 1 << 0;
    /// What the IVHD block's flags say of the unit's link (see
    /// [`super::control_flags`]).
    pub const HT_TUNNEL_ENABLE: u64 = 1 << 1;
    pub const EVENT_LOG_ENABLE: u64 = 1 << 2;
    pub const EVENT_INTERRUPT_ENABLE: u64 = 1 << 3;
    pub const PASS_POSTED_WRITE: u64 = 1 << 8;
    pub const RESPONSE_PASS_POSTED_WRITE: u64 = 1 << 9;
    /// The unit's own reads and writes of memory snoop the processors'
    /// caches.
    pub const COHERENT: u64 = 1 << 10;
    pub const ISOCHRONOUS: u64 = 1 << 11;
    pub const COMMAND_BUFFER_ENABLE: u64 = 1 << 12;
    /// Interrupt remapping entries of 128 bits.
    pub const GA_ENABLE: u64 = 1 << 17;
    /// Only the devices the firmware named may raise a system management
    /// interrupt, and what others raise is logged (see
    /// [`super::control_off`]).
    pub const SMI_FILTER_ENABLE: u64 = 1 << 22;
    pub const SMI_FILTER_LOG_ENABLE: u64 = 1 << 24;
    /// Their destinations are x2APIC ids.
    pub const XT_ENABLE: u64 = 1 << 50;
    /// The unit's own interrupt is the x2APIC registers', not its MSI.
    pub const INT_CAP_XT_ENABLE: u64 = 1 << 51;
}

/// The control register's bits for a unit whose IVHD block has the flags
/// `ivhd_flags`: its bits 0 to 3 (`HtTunEn`, `PassPW`, `ResPassPW`, `Isoc`)
/// as the firmware sets them. Always coherent, so that what the unit writes
/// (a completion wait's store, the event log) is seen by the processors:
/// without it, real units may leave a wait to time out.
pub fn control_flags(ivhd_flags: u8) -> u64 {
    let bits = [
        control::HT_TUNNEL_ENABLE,
        control::PASS_POSTED_WRITE,
        control::RESPONSE_PASS_POSTED_WRITE,
        control::ISOCHRONOUS,
    ];
    bits.iter()
        .enumerate()
        .filter(|&(i, _)| ivhd_flags & (1 << i) != 0)
        .fold(control::COHERENT, |all, (_, &bit)| all | bit)
}

/// The control register's value for a unit turned off, `on` being its value
/// before: only the firmware's filter of system management interrupts stays.
/// Interrupt remapping does not see those, and only the firmware knows which
/// devices may raise one: without its filter, a guest's device could too.
pub fn control_off(on: u64) -> u64 {
    on & (control::SMI_FILTER_ENABLE | control::SMI_FILTER_LOG_ENABLE)
}

/// Bits of the status register. The first three and `EVENT_OVERFLOW` are
/// cleared by writing them.
pub mod status {
    pub const EVENT_OVERFLOW: u64 = 1 << 0;
    pub const EVENT_LOG_INTERRUPT: u64 = 1 << 1;
    pub const COMPLETION_INTERRUPT: u64 = 1 << 2;
    pub const EVENT_LOG_RUN: u64 = 1 << 3;
    pub const COMMAND_BUFFER_RUN: u64 = 1 << 4;
    /// Every bit that writing clears.
    pub const CLEAR: u64 = 0x367;
}

/// What the extended feature register says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExtFeatures(pub u64);

impl ExtFeatures {
    /// The unit delivers interrupts to x2APIC destinations.
    pub fn x2apic(&self) -> bool {
        self.0 & (1 << 2) != 0
    }

    /// The unit has the command that invalidates everything.
    pub fn invalidate_all(&self) -> bool {
        self.0 & (1 << 6) != 0
    }

    /// The unit reads 128-bit interrupt remapping entries.
    pub fn guest_apic(&self) -> bool {
        self.0 & (1 << 7) != 0
    }

    /// The depth of the page tables a domain is given: four levels, which
    /// every unit that translates walks (some walk more). `None`: the unit
    /// does not translate devices' addresses (`HATS` 11b).
    pub fn levels(&self) -> Option<u32> {
        ((self.0 >> 10) & 3 != 3).then_some(4)
    }
}

/// The identifier of a unit's PCI capability, and its flag that says the
/// unit may cache absent entries (then adding one needs invalidating too).
pub const CAPABILITY_ID: u8 = 0x0F;
pub const CAPABILITY_NP_CACHE: u32 = 1 << 26;
/// The identifier of a PCI function's MSI capability.
pub const CAPABILITY_MSI: u8 = 0x05;

/// The first capability `id` in a function's configuration space, read a
/// 32-bit word at a time by `read`.
pub fn find_capability(read: impl Fn(u8) -> u32, id: u8) -> Option<u8> {
    // The status register says whether there is a list.
    if read(0x04) & (1 << 20) == 0 {
        return None;
    }
    let mut at = read(0x34) as u8 & !3;
    for _ in 0..48 {
        if at < 0x40 {
            return None;
        }
        let header = read(at);
        if header as u8 == id {
            return Some(at);
        }
        at = (header >> 8) as u8 & !3;
    }
    None
}

/// Where the local APICs' message window is.
const MESSAGE_WINDOW: u64 = 0xFEE0_0000;

/// The address and data of the MSI that raises `vector` at the processor
/// with xAPIC id `destination`, unremapped (the unit's own).
pub fn unit_message(destination: u8, vector: u8) -> (u64, u32) {
    (MESSAGE_WINDOW | (destination as u64) << 12, vector as u32)
}

/// The value of `XT_GENERAL_INTERRUPT` that sends the unit's interrupt,
/// `vector`, to the processor with x2APIC id `destination` (fixed, to a
/// physical destination).
pub fn xt_interrupt(destination: u32, vector: u8) -> u64 {
    ((destination & 0x00FF_FFFF) as u64) << 8 | (vector as u64) << 32 | ((destination >> 24) as u64) << 56
}

/// The message by which a device raises its remapped interrupt: the unit
/// takes the data's low 11 bits as the index of the device's remapping
/// entry, and the entry says the destination and the vector. Entry `vector`
/// is vector `vector`'s.
pub fn msi_message(vector: u8) -> (u64, u32) {
    (MESSAGE_WINDOW, vector as u32)
}

/// The I/O APIC redirection entry that raises through remapping entry
/// `vector`: the usual format (fixed delivery, physical), whose destination
/// the remapping entry gives.
pub fn ioapic_entry(vector: u8, level: bool, active_low: bool, masked: bool) -> u64 {
    vector as u64 | (active_low as u64) << 13 | (level as u64) << 15 | (masked as u64) << 16
}

/// The requester ids a device table has an entry for.
pub const DEVICES: usize = 1 << 16;
/// The bytes of one entry.
pub const DEVICE_ENTRY_BYTES: usize = 32;

/// The device table base register, for a table of `pages` 4 KiB pages
/// (1 to 512) at `table`.
pub fn device_table_base(table: u64, pages: u64) -> u64 {
    (table & ADDRESS) | (pages - 1)
}

/// The base register of the command buffer or event log: a ring of
/// `2^log_entries` entries at `ring`.
pub fn ring_base(ring: u64, log_entries: u32) -> u64 {
    (ring & ADDRESS) | (log_entries as u64) << 56
}

/// The entries of the command buffer and of the event log (a page each),
/// and their logarithm.
pub const RING_ENTRIES: usize = 256;
pub const RING_LOG_ENTRIES: u32 = 8;

/// The address bits of a table pointer.
pub const ADDRESS: u64 = 0x000F_FFFF_FFFF_F000;

// Bits of a device table entry's first two words.
const VALID: u64 = 1 << 0;
const TRANSLATION_VALID: u64 = 1 << 1;
const MODE_SHIFT: u32 = 9;
const READ: u64 = 1 << 61;
const WRITE: u64 = 1 << 62;

/// What a device table entry makes of a device's requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Translation {
    /// Passed through untranslated.
    PassThrough,
    /// Translated by the page tables at this address.
    Tables(u64),
    /// Refused.
    Blocked,
}

/// The first two words of a device table entry that passes a device's
/// requests through, in domain `domain`.
pub fn entry_pass_through(domain: u16) -> [u64; 2] {
    [VALID | TRANSLATION_VALID | READ | WRITE, domain as u64]
}

/// Those that translate them by the `levels`-level page tables at `root`,
/// in domain `domain`.
pub fn entry_translated(root: u64, levels: u32, domain: u16) -> [u64; 2] {
    let word = VALID | TRANSLATION_VALID | (levels as u64) << MODE_SHIFT | (root & ADDRESS) | READ | WRITE;
    [word, domain as u64]
}

/// Those that refuse them all: valid, without a valid translation. (An
/// entry that is not valid passes everything through.)
pub fn entry_blocked() -> [u64; 2] {
    [VALID, 0]
}

/// What the entry whose first words are `words` makes of requests.
pub fn translation(words: [u64; 2]) -> Translation {
    if words[0] & VALID == 0 {
        return Translation::PassThrough;
    }
    if words[0] & TRANSLATION_VALID == 0 {
        return Translation::Blocked;
    }
    match (words[0] >> MODE_SHIFT) & 7 {
        0 => Translation::PassThrough,
        _ => Translation::Tables(words[0] & ADDRESS),
    }
}

/// The domain the entry whose first words are `words` is in.
pub fn domain(words: [u64; 2]) -> u16 {
    words[1] as u16
}

/// The third word of an entry whose device may raise no interrupt: they are
/// remapped, and aborted.
pub const INTERRUPTS_BLOCKED: u64 = 1;

/// The third word of an entry whose device's interrupts go through the
/// remapping table of `2^log_entries` entries at `table` (64-byte aligned),
/// and through nothing else.
pub fn interrupts_remapped(table: u64, log_entries: u32) -> u64 {
    const PASS_NOTHING_BUT_REMAPPED: u64 = 0b10 << 60;
    1 | (log_entries as u64) << 1 | (table & 0x000F_FFFF_FFFF_FFC0) | PASS_NOTHING_BUT_REMAPPED
}

/// Page table entries: present.
pub const PRESENT: u64 = 1 << 0;
/// A page's: the device's requests snoop the processors' caches, whatever
/// the device asks for.
const FORCE_COHERENT: u64 = 1 << 60;

/// An entry of a table above the last, pointing to the table at `table`
/// whose level is `next_level` (1 the last). Reading and writing are
/// allowed, as a walk allows what every level does.
pub fn directory_entry(table: u64, next_level: u32) -> u64 {
    PRESENT | (next_level as u64) << 9 | (table & ADDRESS) | READ | WRITE
}

/// The entry that maps the 4 KiB page at `frame`; not present if it may be
/// neither read nor written. A guest may let its device ask not to snoop.
/// Without snooping, the device would read what memory held before the page
/// was cleared for the guest, as long as the zeros are only in a cache.
pub fn page_entry(frame: u64, read: bool, write: bool) -> u64 {
    if !read && !write {
        return 0;
    }
    PRESENT | FORCE_COHERENT | (frame & ADDRESS) | if read { READ } else { 0 } | if write { WRITE } else { 0 }
}

/// The level of the table an entry points to (0: it maps a page).
pub fn next_level(entry: u64) -> u32 {
    ((entry >> 9) & 7) as u32
}

/// Where `address` is in a table of level `level` (0 the last).
pub fn index(address: u64, level: u32) -> usize {
    ((address >> (12 + 9 * level)) & 0x1FF) as usize
}

/// A command: 128 bits, the opcode in the second word's top four.
pub type Command = [u32; 4];

fn command(opcode: u32, words: [u32; 4]) -> Command {
    [words[0], words[1] | opcode << 28, words[2], words[3]]
}

/// Has the unit write `value` to the 8-byte-aligned `address` once it has
/// done the commands before.
pub fn completion_wait(address: u64, value: u64) -> Command {
    const STORE: u32 = 1 << 0;
    const FLUSH: u32 = 1 << 2;
    let low = address as u32 & !7 | STORE | FLUSH;
    command(1, [low, (address >> 32) as u32 & 0x000F_FFFF, value as u32, (value >> 32) as u32])
}

/// Has the unit forget what it cached of device `sid`'s table entry.
pub fn invalidate_device_entry(sid: u16) -> Command {
    command(2, [sid as u32, 0, 0, 0])
}

/// Has the unit forget every translation of domain `domain`, at every
/// level.
pub fn invalidate_domain(domain: u16) -> Command {
    // The size bit with every address bit set up to 62: the whole space.
    const EVERY_ADDRESS: u64 = 0x7FFF_FFFF_FFFF_F000;
    const SIZE: u32 = 1 << 0;
    const DIRECTORIES: u32 = 1 << 1;
    command(3, [0, domain as u32, EVERY_ADDRESS as u32 | SIZE | DIRECTORIES, (EVERY_ADDRESS >> 32) as u32])
}

/// Has the unit forget what it cached of device `sid`'s remapping table.
pub fn invalidate_interrupt_table(sid: u16) -> Command {
    command(5, [sid as u32, 0, 0, 0])
}

/// Has the unit forget everything (only where
/// [`ExtFeatures::invalidate_all`] says so: elsewhere it is illegal).
pub fn invalidate_all() -> Command {
    command(8, [0; 4])
}

/// The format of interrupt remapping entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IrteFormat {
    /// 32 bits, to xAPIC destinations.
    Basic,
    /// 128 bits, to x2APIC destinations.
    X2Apic,
}

impl IrteFormat {
    /// The format for units that all read 128-bit entries (`guest_apic`)
    /// and all deliver to x2APIC destinations (`x2apic_units`), on a
    /// machine whose local APICs are in x2APIC mode (`x2apic`), its
    /// interrupts going to the processor with APIC id `destination`.
    /// `None`: that processor cannot be reached.
    pub fn choose(guest_apic: bool, x2apic_units: bool, x2apic: bool, destination: u32) -> Option<IrteFormat> {
        if x2apic && guest_apic && x2apic_units {
            Some(IrteFormat::X2Apic)
        } else if destination <= 0xFF {
            Some(IrteFormat::Basic)
        } else {
            None
        }
    }

    /// The bytes of an entry.
    pub fn bytes(&self) -> usize {
        match self {
            IrteFormat::Basic => 4,
            IrteFormat::X2Apic => 16,
        }
    }

    /// The control register's bits for it.
    pub fn control(&self) -> u64 {
        match self {
            IrteFormat::Basic => 0,
            IrteFormat::X2Apic => control::GA_ENABLE | control::XT_ENABLE,
        }
    }
}

/// An interrupt remapping entry: `vector` at the processor with APIC id
/// `destination`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Irte {
    pub vector: u8,
    pub destination: u32,
    /// A level-triggered line: the unit asks for its end of interrupt.
    pub level: bool,
}

impl Irte {
    /// The bits both formats have in their first word: present, fixed
    /// delivery, physical destination.
    fn flags(&self) -> u32 {
        1 | (self.level as u32) << 5
    }

    /// As a [`IrteFormat::Basic`] entry.
    pub fn basic(&self) -> u32 {
        self.flags() | (self.destination & 0xFF) << 8 | (self.vector as u32) << 16
    }

    /// As a [`IrteFormat::X2Apic`] entry.
    pub fn wide(&self) -> [u64; 2] {
        let low = self.flags() as u64 | ((self.destination & 0x00FF_FFFF) as u64) << 8;
        let high = self.vector as u64 | ((self.destination >> 24) as u64) << 56;
        [low, high]
    }
}

/// The logarithm of a remapping table's entries: one per vector.
pub const IRT_LOG_ENTRIES: u32 = 8;

/// Event codes.
pub const ILLEGAL_DEVICE_ENTRY: u8 = 0x1;
pub const IO_PAGE_FAULT: u8 = 0x2;

/// An entry of the event log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Event {
    pub code: u8,
    /// The requester id of the device, where it is one's.
    pub source: u16,
    /// The domain (of an I/O page fault).
    pub domain: u16,
    pub flags: u16,
    pub address: u64,
}

/// An I/O page fault's flags, as [`Event::flags`] holds them.
pub mod fault {
    pub const INTERRUPT: u16 = 1 << 3;
    pub const PRESENT: u16 = 1 << 4;
    pub const WRITE: u16 = 1 << 5;
    pub const RESERVED_BIT: u16 = 1 << 7;
    pub const TRANSLATION_REQUEST: u16 = 1 << 8;
}

impl Event {
    /// The event in `words`, if the unit wrote one there.
    pub fn decode(words: [u32; 4]) -> Option<Event> {
        let code = (words[1] >> 28) as u8;
        (code != 0).then_some(Event {
            code,
            source: words[0] as u16,
            domain: words[1] as u16,
            flags: (words[1] >> 16) as u16 & 0x0FFF,
            address: words[2] as u64 | (words[3] as u64) << 32,
        })
    }

    /// Whether it refused an interrupt, not an access to memory: flagged so,
    /// at an address interrupts are raised at (QEMU flags every I/O page
    /// fault as one).
    pub fn is_interrupt(&self) -> bool {
        let at_interrupts = (0xFEE0_0000..0xFEF0_0000).contains(&self.address)
            || (0xFD_0000_0000..0xFE_0000_0000).contains(&self.address);
        self.flags & fault::INTERRUPT != 0 && at_interrupts
    }

    /// Whether what was refused was a write (of an I/O page fault).
    pub fn is_write(&self) -> bool {
        self.flags & fault::WRITE != 0
    }

    /// What the unit found wrong, in words.
    pub fn reason(&self) -> &'static str {
        match self.code {
            ILLEGAL_DEVICE_ENTRY => "an illegal device table entry",
            IO_PAGE_FAULT if self.flags & fault::RESERVED_BIT != 0 => "a reserved bit set in a table",
            IO_PAGE_FAULT if self.flags & fault::PRESENT != 0 => "the page does not allow it",
            IO_PAGE_FAULT => "an I/O page fault",
            0x3 => "the device table could not be read",
            0x4 => "a page table could not be read",
            0x5 => "an illegal command",
            0x6 => "the command buffer could not be read",
            0x7 => "the device did not answer an invalidation",
            0x8 => "an invalid request of the device",
            0x9 => "an invalid page request",
            _ => "an unknown event",
        }
    }
}

/// A unit's event log and the registers that go with it, as [`take_events`]
/// reaches them.
pub trait EventLog {
    /// The status register.
    fn status(&self) -> u64;
    /// Clears the bits of it that writing clears.
    fn clear_status(&self, bits: u64);
    /// `EVENT_HEAD` and `EVENT_TAIL`.
    fn head(&self) -> u64;
    fn tail(&self) -> u64;
    /// Gives the log's room before `head` back to the unit.
    fn set_head(&self, head: u64);
    /// The log's entry at byte `offset`, which is cleared.
    fn take_entry(&self, offset: u64) -> [u32; 4];
    /// Starts the log again, empty: the unit stops logging once it
    /// overflows.
    fn restart(&self);
    /// Has the unit raise its interrupt for what it logs, or not. Returns
    /// whether that changed.
    fn set_interrupt(&self, on: bool) -> bool;
}

/// Hands each event in `log` to `report` and clears it, until it holds none
/// or `admits` lets no more be taken. Returns whether it holds none, its
/// interrupt on. Otherwise the interrupt is off, as a unit may raise it for
/// each event it logs (QEMU's does), so what is left has to be looked at
/// again; what the log has no room for is lost.
pub fn take_events(log: &impl EventLog, mut admits: impl FnMut() -> bool, mut report: impl FnMut(Event)) -> bool {
    const BYTES: u64 = RING_ENTRIES as u64 * 16;
    loop {
        // Cleared before the log is looked at: what is logged from then on
        // sets the bit again, without which no interrupt comes for it.
        let status = log.status();
        let noted = status & status::EVENT_LOG_INTERRUPT;
        if noted != 0 {
            log.clear_status(noted);
        }
        let head = (log.head() & reg::POINTER) % BYTES;
        let queued = head != log.tail() & reg::POINTER;
        let overflowed = status & status::EVENT_OVERFLOW != 0;
        if !queued && !overflowed && noted == 0 {
            // What was logged while the interrupt was off raised none.
            if log.set_interrupt(true) {
                continue;
            }
            return true;
        }
        if !admits() {
            log.set_interrupt(false);
            return false;
        }
        if queued {
            let words = log.take_entry(head);
            log.set_head((head + 16) % BYTES);
            if let Some(event) = Event::decode(words) {
                report(event);
            }
        } else if overflowed {
            log.restart();
        }
    }
}

#[cfg(test)]
mod tests {
    use core::cell::{Cell, RefCell};
    use std::vec::Vec;

    use super::*;

    /// A unit as its event log shows it (chapters 2 and 3 of the
    /// specification): a log of 256 entries, which it stops filling once it
    /// overflows. Its interrupt comes only as the status bit is set, or, as
    /// QEMU's does, for each event.
    struct Unit {
        entries: RefCell<[[u32; 4]; RING_ENTRIES]>,
        head: Cell<u64>,
        tail: Cell<u64>,
        status: Cell<u64>,
        interrupt_on: Cell<bool>,
        each_event: bool,
        interrupts: Cell<u32>,
        /// Events that devices still make: two before each access.
        to_come: Cell<u32>,
    }

    impl Unit {
        fn new(to_come: u32, each_event: bool) -> Unit {
            Unit {
                entries: RefCell::new([[0; 4]; RING_ENTRIES]),
                head: Cell::new(0),
                tail: Cell::new(0),
                status: Cell::new(0),
                interrupt_on: Cell::new(true),
                each_event,
                interrupts: Cell::new(0),
                to_come: Cell::new(to_come),
            }
        }

        fn raise(&self, bit: u64) {
            let was_set = self.status.get() & bit != 0;
            self.status.set(self.status.get() | bit);
            if self.interrupt_on.get() && (self.each_event || !was_set) {
                self.interrupts.set(self.interrupts.get() + 1);
            }
        }

        /// A device makes an event, if one is still to come.
        fn event(&self) {
            let Some(left) = self.to_come.get().checked_sub(1) else { return };
            self.to_come.set(left);
            if self.status.get() & status::EVENT_OVERFLOW != 0 {
                return;
            }
            let (tail, next) = (self.tail.get(), (self.tail.get() + 16) % (RING_ENTRIES as u64 * 16));
            if next == self.head.get() {
                self.raise(status::EVENT_OVERFLOW);
                return;
            }
            self.entries.borrow_mut()[tail as usize / 16] = [0x200, (IO_PAGE_FAULT as u32) << 28, left, 0];
            self.tail.set(next);
            self.raise(status::EVENT_LOG_INTERRUPT);
        }

        fn events(&self) {
            self.event();
            self.event();
        }

        fn empty(&self) -> bool {
            self.head.get() == self.tail.get()
        }
    }

    impl EventLog for Unit {
        fn status(&self) -> u64 {
            self.events();
            self.status.get()
        }

        fn clear_status(&self, bits: u64) {
            self.events();
            self.status.set(self.status.get() & !bits);
        }

        fn head(&self) -> u64 {
            self.events();
            self.head.get()
        }

        fn tail(&self) -> u64 {
            self.events();
            self.tail.get()
        }

        fn set_head(&self, head: u64) {
            self.events();
            self.head.set(head);
        }

        fn take_entry(&self, offset: u64) -> [u32; 4] {
            self.events();
            core::mem::take(&mut self.entries.borrow_mut()[offset as usize / 16])
        }

        fn restart(&self) {
            self.head.set(0);
            self.tail.set(0);
            self.status.set(self.status.get() & !(status::EVENT_OVERFLOW | status::EVENT_LOG_INTERRUPT));
            self.events();
        }

        fn set_interrupt(&self, on: bool) -> bool {
            self.events();
            self.interrupt_on.replace(on) != on
        }
    }

    #[test]
    fn logged_events_are_taken_until_none_is_left() {
        for each_event in [false, true] {
            for count in 1..1000 {
                let unit = Unit::new(count, each_event);
                unit.event();
                let mut seen = Vec::new();
                assert!(take_events(&unit, || true, |e| seen.push(e.address)));
                assert!(seen.is_sorted_by(|a, b| a > b) && seen[0] == u64::from(count) - 1, "{seen:?}");
                assert_eq!((unit.empty(), unit.status.get(), unit.to_come.get()), (true, 0, 0), "{count} events");
                // The next one raises the interrupt.
                let raised = unit.interrupts.get();
                unit.to_come.set(1);
                unit.event();
                assert_eq!(unit.interrupts.get(), raised + 1, "{count} events");
            }
        }
    }

    #[test]
    fn a_device_that_does_not_stop_is_left_with_its_events() {
        for each_event in [false, true] {
            let unit = Unit::new(100_000, each_event);
            unit.event();
            let (mut reported, mut allowed) = (0, 100);
            let mut admits = || {
                allowed -= 1;
                allowed >= 0
            };
            assert!(!take_events(&unit, &mut admits, |_| reported += 1));
            assert!((50..=100).contains(&reported), "{reported} events taken");
            // The unit is quiet although the device goes on.
            let raised = unit.interrupts.get();
            (0..1000).for_each(|_| unit.events());
            assert_eq!(unit.interrupts.get(), raised);
            assert!(unit.to_come.get() > 0 && !unit.empty());
            // Once there is time again, the log is emptied and started again,
            // and the interrupt is back on.
            unit.to_come.set(0);
            assert!(take_events(&unit, || true, |_| ()));
            assert!(unit.empty() && unit.status.get() == 0 && unit.interrupt_on.get());
        }
    }

    #[test]
    fn a_unit_whose_status_does_not_clear_is_left() {
        struct Stuck(u64);
        impl EventLog for Stuck {
            fn status(&self) -> u64 {
                self.0
            }
            fn clear_status(&self, _: u64) {}
            fn head(&self) -> u64 {
                0
            }
            fn tail(&self) -> u64 {
                0
            }
            fn set_head(&self, _: u64) {}
            fn take_entry(&self, _: u64) -> [u32; 4] {
                [0; 4]
            }
            fn restart(&self) {}
            fn set_interrupt(&self, _: bool) -> bool {
                false
            }
        }
        for status in [status::EVENT_LOG_INTERRUPT, status::EVENT_OVERFLOW] {
            let mut allowed = 10;
            let mut admits = || {
                allowed -= 1;
                allowed >= 0
            };
            assert!(!take_events(&Stuck(status), &mut admits, |_| ()));
        }
    }

    #[test]
    fn features() {
        // As QEMU 10.2 reports them: PreF, PPR, GT, IA, GA, HE and HATS 10b,
        // and XT with xtsup=on.
        let plain = ExtFeatures(0x0000_0000_0000_29D3);
        assert!(plain.invalidate_all() && plain.guest_apic() && !plain.x2apic());
        assert_eq!(plain.levels(), Some(4));
        assert!(ExtFeatures(plain.0 | 4).x2apic());
        assert_eq!(ExtFeatures(3 << 10).levels(), None);
        assert_eq!(ExtFeatures(0).levels(), Some(4));
        assert!(!ExtFeatures(0).invalidate_all() && !ExtFeatures(0).guest_apic());
    }

    #[test]
    fn unit_control_flags() {
        assert_eq!(control_flags(0), 1 << 10);
        for flags in 0..16u8 {
            let bit = |i: u8, control: u32| if flags & (1 << i) != 0 { 1u64 << control } else { 0 };
            let expected = 1 << 10 | bit(0, 1) | bit(1, 8) | bit(2, 9) | bit(3, 11);
            assert_eq!(control_flags(flags), expected, "{flags:#x}");
            // Bits 4 to 7 say nothing of the control register.
            for high in 1..16u8 {
                assert_eq!(control_flags(high << 4 | flags), expected, "{high:#x}{flags:x}");
            }
        }
    }

    #[test]
    fn a_unit_turned_off_keeps_the_filter_of_the_firmware() {
        assert_eq!(control_off(0), 0);
        // SmiFEn and SmiFLogEn stay as they were, nothing else does.
        assert_eq!(control_off(1 << 22), 1 << 22);
        assert_eq!(control_off(1 << 24), 1 << 24);
        assert_eq!(control_off(!0), 1 << 22 | 1 << 24);
    }

    #[test]
    fn device_table_entries() {
        let host = entry_pass_through(1);
        assert_eq!(host, [0x6000_0000_0000_0003, 1]);
        assert_eq!(translation(host), Translation::PassThrough);
        assert_eq!(domain(host), 1);
        let guest = entry_translated(0x1234_5000, 4, 7);
        assert_eq!(guest, [0x6000_0000_1234_5803, 7]);
        assert_eq!(translation(guest), Translation::Tables(0x1234_5000));
        assert_eq!(entry_translated(0x1000, 3, 2)[0], 0x6000_0000_0000_1603);
        // Revoked: valid, with no valid translation, neither read nor write.
        assert_eq!(entry_blocked(), [1, 0]);
        assert_eq!(translation(entry_blocked()), Translation::Blocked);
        // An entry that is not valid passes everything: never written.
        assert_eq!(translation([0, 0]), Translation::PassThrough);
    }

    #[test]
    fn device_table_interrupts() {
        // IV, IntCtl 00b: every interrupt aborted.
        assert_eq!(INTERRUPTS_BLOCKED, 1);
        // IV, 2^8 entries, IntCtl 10b.
        assert_eq!(interrupts_remapped(0x8765_4000, IRT_LOG_ENTRIES), 0x2000_0000_8765_4011);
    }

    #[test]
    fn base_registers() {
        assert_eq!(device_table_base(0x20_0000, 512), 0x20_01FF);
        assert_eq!(device_table_base(0x5000, 1), 0x5000);
        assert_eq!(ring_base(0x7000, RING_LOG_ENTRIES), 0x0800_0000_0000_7000);
    }

    #[test]
    fn page_table_entries() {
        for (level, expected) in [(3, 0x6000_0000_0000_9601), (2, 0x6000_0000_0000_9401), (1, 0x6000_0000_0000_9201)] {
            let e = directory_entry(0x9000, level);
            assert_eq!(e, expected);
            assert_eq!(next_level(e), level);
        }
        // Present, coherent whatever the device asks for (bit 60), read, write.
        assert_eq!(page_entry(0xA000, true, false), 0x3000_0000_0000_A001);
        assert_eq!(page_entry(0xA000, false, true), 0x5000_0000_0000_A001);
        assert_eq!(page_entry(0xA000, true, true), 0x7000_0000_0000_A001);
        assert_eq!(page_entry(0xA000, false, false), 0);
        assert_eq!(next_level(page_entry(0xA000, true, true)), 0);
        let address = (5u64 << 39) | (6 << 30) | (7 << 21) | (8 << 12) | 0x123;
        assert_eq!([3, 2, 1, 0].map(|level| index(address, level)), [5, 6, 7, 8]);
    }

    #[test]
    fn commands() {
        assert_eq!(completion_wait(0x0001_2345_6788, 9), [0x2345_678D, 0x1000_0001, 9, 0]);
        assert_eq!(invalidate_device_entry(0x00F8), [0x00F8, 0x2000_0000, 0, 0]);
        assert_eq!(invalidate_domain(0x1234), [0, 0x3000_1234, 0xFFFF_F003, 0x7FFF_FFFF]);
        assert_eq!(invalidate_interrupt_table(0xA0), [0xA0, 0x5000_0000, 0, 0]);
        assert_eq!(invalidate_all(), [0, 0x8000_0000, 0, 0]);
    }

    #[test]
    fn interrupt_entries() {
        let irte = Irte { vector: 0x51, destination: 3, level: false };
        assert_eq!(irte.basic(), 0x0051_0301);
        assert_eq!(irte.wide(), [0x301, 0x51]);
        let level = Irte { level: true, ..irte };
        assert_eq!(level.basic(), 0x0051_0321);
        assert_eq!(level.wide(), [0x321, 0x51]);
        // Past 255, and past 2^24: bits 31:24 go to the top of the entry.
        let far = Irte { vector: 0x30, destination: 0x103, level: false };
        assert_eq!(far.wide(), [0x1_0301, 0x30]);
        let farther = Irte { destination: 0x0100_0005, ..far };
        assert_eq!(farther.wide(), [0x501, 0x0100_0000_0000_0030]);
    }

    #[test]
    fn interrupt_format() {
        let choose = IrteFormat::choose;
        assert_eq!(choose(true, true, true, 0), Some(IrteFormat::X2Apic));
        assert_eq!(choose(true, true, true, 300), Some(IrteFormat::X2Apic));
        assert_eq!(choose(true, false, true, 0), Some(IrteFormat::Basic));
        assert_eq!(choose(false, true, true, 0xFF), Some(IrteFormat::Basic));
        assert_eq!(choose(true, true, false, 0), Some(IrteFormat::Basic));
        assert_eq!(choose(true, false, true, 0x100), None);
        assert_eq!(IrteFormat::X2Apic.control(), (1 << 17) | (1 << 50));
        assert_eq!((IrteFormat::Basic.control(), IrteFormat::Basic.bytes(), IrteFormat::X2Apic.bytes()), (0, 4, 16));
    }

    #[test]
    fn messages() {
        assert_eq!(msi_message(0x51), (0xFEE0_0000, 0x51));
        assert_eq!(ioapic_entry(0x31, true, true, false), 0xA031);
        assert_eq!(ioapic_entry(0x31, false, false, true), 0x1_0031);
        assert_eq!(unit_message(2, 0xF5), (0xFEE0_2000, 0xF5));
        assert_eq!(xt_interrupt(0x0102_0304, 0xF5), 0x0100_00F5_0203_0400);
    }

    #[test]
    fn capabilities_are_found() {
        // As QEMU's AMDVI-PCI has them: MSI (the real one), a HyperTransport
        // one, a second MSI and AMD-Vi's, from the head of the list.
        let config = |at: u8| -> u32 {
            match at {
                0x04 => 1 << 20,
                0x34 => 0x64,
                0x64 => 0x60 << 8 | 0x05,
                0x60 => 0x58 << 8 | 0x08,
                0x58 => 0x40 << 8 | 0x05,
                0x40 => 0x000F,
                _ => 0,
            }
        };
        assert_eq!(find_capability(config, CAPABILITY_MSI), Some(0x64));
        assert_eq!(find_capability(config, CAPABILITY_ID), Some(0x40));
        assert_eq!(find_capability(config, 0x10), None);
        // Without a list, or with one that loops.
        assert_eq!(find_capability(|_| 0, CAPABILITY_MSI), None);
        let looping = |at: u8| match at {
            0x04 => 1 << 20,
            0x34 => 0x40,
            _ => 0x40 << 8 | 0x01,
        };
        assert_eq!(find_capability(looping, CAPABILITY_MSI), None);
    }

    #[test]
    fn events() {
        // A write of 02:00.0 in domain 3 refused: present, write.
        let e = Event::decode([0x0200, 0x2030_0003, 0x5000, 0x1]).unwrap();
        assert_eq!((e.code, e.source, e.domain, e.address), (IO_PAGE_FAULT, 0x0200, 3, 0x1_0000_5000));
        assert!(e.is_write() && !e.is_interrupt());
        assert_eq!(e.reason(), "the page does not allow it");
        let flags = |f: u16| Event { flags: f, ..e };
        assert_eq!(flags(0).reason(), "an I/O page fault");
        // Present, with a reserved bit set (bits 20 and 23 of the second word).
        let reserved = Event::decode([0x0200, 0x2090_0003, 0x5000, 0x1]).unwrap();
        assert_eq!(reserved.reason(), "a reserved bit set in a table");
        assert!(!flags(fault::TRANSLATION_REQUEST).is_write());
        // Flagged an interrupt: one only where interrupts are raised.
        assert!(!flags(fault::INTERRUPT).is_interrupt());
        assert!(Event { address: 0xFEE0_0000, ..flags(fault::INTERRUPT) }.is_interrupt());
        for code in 1..=9 {
            let e = Event::decode([0, (code as u32) << 28, 0, 0]).unwrap();
            assert_eq!(e.code, code);
            assert_ne!(e.reason(), "an unknown event");
        }
        assert_eq!(Event::decode([0; 4]), None);
    }
}
