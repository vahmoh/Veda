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

// Flags of `INVALIDATE_IOMMU_PAGES`, beside the address.
/// The address says how much: more than one page.
const SIZE: u32 = 1 << 0;
/// The page directory entries cached go too.
const DIRECTORIES: u32 = 1 << 1;

/// Has the unit forget every translation of domain `domain`, at every
/// level.
pub fn invalidate_domain(domain: u16) -> Command {
    // The size bit with every address bit set up to 62: the whole space.
    const EVERY_ADDRESS: u64 = 0x7FFF_FFFF_FFFF_F000;
    command(3, [0, domain as u32, EVERY_ADDRESS as u32 | SIZE | DIRECTORIES, (EVERY_ADDRESS >> 32) as u32])
}

/// Has the unit forget what it cached of domain `domain` for the addresses
/// in `[start, end)` (`start < end`): one page, or else the smallest
/// naturally aligned power of two of bytes that holds them all. The page
/// directory entries cached go too, even for one page: a unit that caches
/// absent entries may hold one of a directory. A unit
/// takes such a size from the lowest clear bit of the address, from bit 12
/// up (chapter 2 of the specification, "INVALIDATE_IOMMU_PAGES").
pub fn invalidate_pages(domain: u16, start: u64, end: u64) -> Command {
    let (first, last) = (start & !0xFFF, (end - 1) & !0xFFF);
    if first == last {
        return command(3, [0, domain as u32, first as u32 | DIRECTORIES, (first >> 32) as u32]);
    }
    // The window is of 2^shift bytes (at least two pages).
    let shift = u64::BITS - (first ^ last).leading_zeros();
    // A lowest clear bit of 51 or more means everything.
    if shift >= 52 {
        return invalidate_domain(domain);
    }
    let size = 1u64 << shift;
    // The window's address, with every bit set below bit `shift - 1`.
    let address = first & !(size - 1) | (size / 2 - 4096);
    command(3, [0, domain as u32, address as u32 | SIZE | DIRECTORIES, (address >> 32) as u32])
}

/// What changed in a domain since its units were last told of it.
#[derive(Debug, Default)]
pub struct Changes {
    /// The addresses `[start, end)` that hold what changed, if anything did.
    range: Option<(u64, u64)>,
    /// Whether a unit did not do the last command.
    missed: bool,
}

impl Changes {
    /// Notes that what is mapped in `[start, end)` changed (`start < end`).
    pub fn add(&mut self, start: u64, end: u64) {
        self.range = Some(self.range.map_or((start, end), |(s, e)| (s.min(start), e.max(end))));
    }

    /// Notes that a unit did not do the last command. It may still have
    /// anything that command named, so the next one names the whole domain.
    pub fn missed(&mut self) {
        self.missed = true;
    }

    /// The command that has the units forget what they cached of what
    /// changed in domain `domain`, if they need one: after pages were taken
    /// away (`unmapped`), after others were added if a unit caches absent
    /// entries (`np_cache`), and after a command that a unit did not do.
    pub fn command(&mut self, domain: u16, unmapped: bool, np_cache: bool) -> Option<Command> {
        let Changes { range, missed } = core::mem::take(self);
        match range {
            _ if missed => Some(invalidate_domain(domain)),
            _ if !unmapped && !np_cache => None,
            Some((start, end)) => Some(invalidate_pages(domain, start, end)),
            None => unmapped.then(|| invalidate_domain(domain)),
        }
    }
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
#[path = "../../../../../../validation/unit/libraries/iommu/architectures/amd64/amdvi/tests.rs"]
mod tests;
