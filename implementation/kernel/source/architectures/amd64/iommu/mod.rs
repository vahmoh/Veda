// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! The IOMMU (Intel VT-d or AMD-Vi): what devices reach of memory, and
//! which interrupts they may raise.
//!
//! At boot, before any device has an interrupt, every unit the firmware
//! describes is set up: interrupts are remapped, so that a device raises
//! only its own; and every device starts in the host's domain, which passes
//! its requests through untranslated, so Veda's own drivers reach memory as
//! they would without an IOMMU. A device given to a guest
//! ([`Domain::attach`]) is put in the guest's domain, whose page tables
//! mirror the guest's memory; when the domain goes, the device reaches
//! nothing at all.
//!
//! Which IOMMU it is, the firmware's tables say: the DMAR table is Intel's
//! ([`vtd`]), the IVRS table AMD's ([`amdvi`]). If its units cannot do all
//! of that, the kernel leaves them alone: devices work as they would
//! without one, and none can be given to a guest.

mod amdvi;
mod amdvi_domain;
mod vtd;

use abi::Error;

use crate::synchronization::Once;

/// The machine's IOMMU.
enum Iommu {
    Vtd(vtd::Iommu),
    AmdVi(amdvi::Iommu),
}

static IOMMU: Once<Iommu> = Once::new();

/// Whether the IOMMU is in use: devices' DMA and interrupts are remapped,
/// and functions can be given to guests.
pub fn active() -> bool {
    IOMMU.get().is_some()
}

/// Sets up the IOMMU, if the firmware describes one (after the ACPI tables
/// and the I/O APICs, before any interrupt of a device is routed).
pub fn init() {
    let Some(platform) = super::acpi::PLATFORM.get() else { return };
    let found = if let Some(table) = platform.dmar {
        vtd::init(table, platform).map(Iommu::Vtd)
    } else if let Some(table) = platform.ivrs {
        amdvi::init(table, platform).map(Iommu::AmdVi)
    } else {
        None
    };
    if let Some(iommu) = found {
        IOMMU.set(iommu);
    }
}

/// The message an MSI of device `source` (its requester id) sends to raise
/// `vector` on the boot processor: through a remapping entry, which only
/// that device may raise. `None` if interrupts are not remapped.
pub(in crate::architecture) fn msi_message(vector: u8, source: u16) -> Option<(u64, u32)> {
    match IOMMU.get()? {
        Iommu::Vtd(iommu) => Some(vtd::msi_message(iommu, vector, source)),
        Iommu::AmdVi(iommu) => amdvi::msi_message(iommu, vector, source),
    }
}

/// The redirection entry by which I/O APIC `ioapic` raises `vector` on the
/// boot processor, through a remapping entry. `None` if interrupts are not
/// remapped.
pub(in crate::architecture) fn ioapic_entry(
    ioapic: u8,
    vector: u8,
    level: bool,
    active_low: bool,
    masked: bool,
) -> Option<u64> {
    match IOMMU.get()? {
        Iommu::Vtd(iommu) => Some(vtd::ioapic_entry(iommu, ioapic, vector, level, active_low, masked)),
        Iommu::AmdVi(iommu) => amdvi::ioapic_entry(iommu, ioapic, vector, level, active_low, masked),
    }
}

/// Whether the kernel has to end a level-triggered line at its I/O APIC
/// itself: AMD-Vi's remapping entries say nothing of the trigger mode, so a
/// remapped line may come as an edge (QEMU's AMD-Vi delivers it so), and then
/// the local APIC's end of interrupt never reaches the I/O APIC.
pub(in crate::architecture) fn ends_lines() -> bool {
    matches!(IOMMU.get(), Some(Iommu::AmdVi(_)))
}

/// No device raises `vector` any more (its remapping entry is cleared).
pub(in crate::architecture) fn release(vector: u8) {
    match IOMMU.get() {
        Some(Iommu::Vtd(iommu)) => vtd::release(iommu, vector),
        Some(Iommu::AmdVi(iommu)) => amdvi::release(iommu, vector),
        None => {}
    }
}

/// The fault event interrupt: logs what the units refused.
pub(in crate::architecture) fn fault_interrupt() {
    match IOMMU.get() {
        Some(Iommu::Vtd(iommu)) => vtd::fault_interrupt(iommu),
        Some(Iommu::AmdVi(iommu)) => amdvi::fault_interrupt(iommu),
        None => {}
    }
}

/// Logs what the units refused and raised no interrupt for, once it is time
/// to look (from the timer's interrupts).
pub fn look_again(now: u64) {
    match IOMMU.get() {
        Some(Iommu::Vtd(iommu)) => vtd::look_again(iommu, now),
        Some(Iommu::AmdVi(iommu)) => amdvi::look_again(iommu, now),
        None => {}
    }
}

/// A guest's domain: the page tables that translate its devices' requests
/// (the guest's memory, as its processors see it), and the devices in it.
/// When it goes, its devices reach nothing.
pub enum Domain {
    Vtd(vtd::Domain),
    AmdVi(amdvi_domain::Domain),
}

impl Domain {
    /// An empty domain (`NotSupported` without an IOMMU).
    pub fn new() -> Result<Domain, Error> {
        match IOMMU.get().ok_or(Error::NotSupported)? {
            Iommu::Vtd(_) => vtd::Domain::new().map(Domain::Vtd),
            Iommu::AmdVi(_) => amdvi_domain::Domain::new().map(Domain::AmdVi),
        }
    }

    /// Maps the page at `address` to `frame`. The devices see it after
    /// [`Domain::commit`].
    pub fn map(&mut self, address: u64, frame: u64, read: bool, write: bool) -> Result<(), Error> {
        match self {
            Domain::Vtd(d) => d.map(address, frame, read, write),
            Domain::AmdVi(d) => d.map(address, frame, read, write),
        }
    }

    /// Removes the mapping of the page at `address`, if any. The page may
    /// be reused only once [`Domain::commit`] says that the units forgot it.
    pub fn unmap(&mut self, address: u64) {
        match self {
            Domain::Vtd(d) => d.unmap(address),
            Domain::AmdVi(d) => d.unmap(address),
        }
    }

    /// Makes the devices see the domain as it is now: the units forget
    /// what they cached of it. Needed after unmapping (before the pages are
    /// reused), and after mapping on units that cache absent entries.
    ///
    /// Says whether every unit did as it was told. If not, a device may
    /// still reach what was unmapped, until a later commit after unmapping
    /// makes up for it.
    #[must_use]
    pub fn commit(&self, unmapped: bool) -> bool {
        match self {
            Domain::Vtd(d) => d.commit(unmapped),
            Domain::AmdVi(d) => d.commit(unmapped),
        }
    }

    /// Puts device `sid` (a requester id on segment 0) in the domain. It
    /// must not be in another guest's; a device the firmware keeps memory
    /// for comes only if the domain maps that memory where it is.
    pub fn attach(&mut self, sid: u16) -> Result<(), Error> {
        match self {
            Domain::Vtd(d) => d.attach(sid),
            Domain::AmdVi(d) => d.attach(sid),
        }
    }

    /// Takes the devices out of the domain: they reach nothing from now on.
    ///
    /// Says whether every unit did as it was told. If not, a device may
    /// still reach what the domain leads to, and this is to be called again.
    #[must_use]
    pub fn end(&mut self) -> bool {
        match self {
            Domain::Vtd(d) => d.end(),
            Domain::AmdVi(d) => d.end(),
        }
    }
}
