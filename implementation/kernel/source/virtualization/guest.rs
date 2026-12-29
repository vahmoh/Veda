// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Guests: virtual machines, each a guest-physical address space and its
//! virtual processors, and the devices given to it.
//!
//! A guest's memory is made of VMOs mapped at guest-physical addresses
//! (`guest_map`). Every page of a mapping is committed when it is mapped
//! and stays the VMO's, which the mapping holds: devices given to the
//! guest may reach any of them at any time, so none can come and go
//! behind the guest's back. Unmapping makes every processor and device
//! forget the pages before the mapping (and so perhaps the VMO) is dropped;
//! where the IOMMU does not confirm that the devices did, the guest holds the
//! mapping until it does ([`Mappings`]).
//!
//! Devices given to the guest (`guest_attach_device`) are in an IOMMU
//! domain of the guest's: its page tables mirror the guest's memory, so a
//! device reaches exactly what the guest's processors reach, at the same
//! addresses. The domain is made when the first device comes. When the guest
//! ends, its devices reach nothing before its memory goes; where the IOMMU
//! does not confirm that, the memory stays with the domain until it does.

use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::ops::Range;

use abi::Error;
use kernel::virtualization::mappings::Mappings;

use super::{Access, Vcpu};
use crate::architecture::iommu::Domain;
use crate::architecture::virtualization::GuestTables;
use crate::memory::PAGE_SIZE;
use crate::memory::vmo::{Vmo, VmoKind};
use crate::synchronization::{SpinLock, SpinLockGuard};

/// A guest may have at most this many processors.
pub const MAX_VCPUS: u32 = 64;

/// What guests that ended left and a device may still reach, as the IOMMU did
/// not confirm that it reaches nothing: their domains, and the memory these
/// lead to. It is asked again as the next guest is made.
static KEPT: SpinLock<Vec<(Domain, Mappings<Mapping>)>> = SpinLock::new(Vec::new());

struct Mapping {
    offset: u64,
    access: Access,
    vmo: Arc<Vmo>,
}

impl Mapping {
    /// Mirrors the mapping, in `range`, into the devices' domain.
    fn mirror(&self, domain: &mut Domain, range: Range<u64>) -> Result<(), Error> {
        for off in (0..range.end - range.start).step_by(PAGE_SIZE as usize) {
            let frame = self.vmo.page(self.offset + off, false).ok_or(Error::Internal)?;
            domain.map(range.start + off, frame, self.access.read, self.access.write)?;
        }
        Ok(())
    }
}

/// Takes the pages in `range` from the guest's processors and devices, which
/// may remember them still.
fn take_pages(tables: &mut GuestTables, domain: &mut Option<Domain>, range: Range<u64>) {
    for gpa in range.step_by(PAGE_SIZE as usize) {
        tables.unmap(gpa);
        if let Some(d) = domain {
            d.unmap(gpa);
        }
    }
}

/// Has the devices, if there are any, see their domain as it is now: what
/// [`Mappings::commit`] needs.
fn tell(domain: &Option<Domain>) -> impl FnOnce(bool) -> bool + '_ {
    |unmapped| domain.as_ref().is_none_or(|d| d.commit(unmapped))
}

pub struct Guest {
    pub koid: u64,
    /// How many processors the guest has (what the platform tells it).
    pub cpus: u32,
    tables: SpinLock<GuestTables>,
    mappings: SpinLock<Mappings<Mapping>>,
    /// The domain of the devices given to the guest, once there is one.
    domain: SpinLock<Option<Domain>>,
    vcpus: SpinLock<Vec<Weak<Vcpu>>>,
}

impl Guest {
    pub fn new(cpus: u32) -> Result<Arc<Guest>, Error> {
        if cpus == 0 || cpus > MAX_VCPUS {
            return Err(Error::InvalidArgs);
        }
        // What earlier guests left may go by now: first, as this one may need
        // the memory.
        let gone: Vec<_> = KEPT.lock().extract_if(.., |(domain, _)| domain.end()).collect();
        drop(gone);
        Ok(Arc::new(Guest {
            koid: crate::capability::new_koid(),
            cpus,
            tables: SpinLock::new(GuestTables::new().ok_or(Error::NoMemory)?),
            mappings: SpinLock::new(Mappings::new()),
            domain: SpinLock::new(None),
            vcpus: SpinLock::new(Vec::new()),
        }))
    }

    /// The tables that translate the guest's physical addresses.
    pub fn tables(&self) -> SpinLockGuard<'_, GuestTables> {
        self.tables.lock()
    }

    /// Maps `len` bytes of `vmo` from `offset` at `gpa`: `NotSupported` for
    /// memory whose pages need not all be there, `Busy` where a device may
    /// still reach what was unmapped.
    pub fn map(&self, vmo: Arc<Vmo>, offset: u64, len: u64, gpa: u64, access: Access) -> Result<(), Error> {
        if matches!(vmo.kind(), VmoKind::Paged { .. } | VmoKind::Discardable(_)) {
            return Err(Error::NotSupported);
        }
        if len == 0 || !offset.is_multiple_of(PAGE_SIZE) || !gpa.is_multiple_of(PAGE_SIZE) {
            return Err(Error::InvalidArgs);
        }
        let len = crate::memory::checked_page_align_up(len).ok_or(Error::OutOfRange)?;
        if offset.checked_add(len).is_none_or(|e| e > vmo.size())
            || gpa.checked_add(len).is_none_or(|e| e > GuestTables::LIMIT)
        {
            return Err(Error::OutOfRange);
        }
        let range = gpa..gpa + len;
        let mut mappings = self.mappings.lock();
        let mut tables = self.tables.lock();
        let mut domain = self.domain.lock();
        let mut gone = mappings.make_room(&range, tell(&domain))?;
        let mut done = 0;
        let mut mapped = Ok(());
        while done < len && mapped.is_ok() {
            mapped = vmo
                .page(offset + done, true)
                .ok_or(Error::NoMemory)
                .and_then(|frame| tables.map(gpa + done, frame, access, vmo.cache()).map_err(|_| Error::NoMemory));
            if mapped.is_ok() {
                done += PAGE_SIZE;
            }
        }
        let mapping = Mapping { offset, access, vmo };
        if mapped.is_ok()
            && let Some(d) = domain.as_mut()
        {
            mapped = mapping.mirror(d, range.clone());
        }
        if mapped.is_ok() {
            mappings.map(range, mapping);
        } else {
            // A processor (or device) may have reached the pages already:
            // they are forgotten everywhere before the VMO can go.
            take_pages(&mut tables, &mut domain, range.clone());
            mappings.hold(range, mapping);
        }
        gone.extend(mappings.commit(tell(&domain)));
        drop((tables, domain, mappings));
        // (The processors forgot what was held before as it was unmapped.)
        if mapped.is_err() {
            crate::architecture::tlb::shootdown_guest_memory();
        }
        drop(gone);
        mapped
    }

    /// Removes the mappings inside `[gpa, gpa+len)`, which must be whole
    /// mappings.
    pub fn unmap(&self, gpa: u64, len: u64) -> Result<(), Error> {
        let end = gpa.checked_add(len).ok_or(Error::InvalidArgs)?;
        let gone = {
            let mut mappings = self.mappings.lock();
            let mut tables = self.tables.lock();
            let mut domain = self.domain.lock();
            for range in mappings.unmap(gpa..end)? {
                take_pages(&mut tables, &mut domain, range);
            }
            // No device may still reach the pages when they are released:
            // until none does, they are held.
            mappings.commit(tell(&domain))
        };
        // Nor any processor.
        crate::architecture::tlb::shootdown_guest_memory();
        drop(gone);
        Ok(())
    }

    /// Gives the guest PCI function `device` (a requester id): its DMA
    /// reaches the guest's memory from now on, and only that.
    pub fn attach_device(&self, device: u16) -> Result<(), Error> {
        let mut mappings = self.mappings.lock();
        let mut domain = self.domain.lock();
        if domain.is_none() {
            let mut d = Domain::new()?;
            for (range, m) in mappings.iter() {
                m.mirror(&mut d, range)?;
            }
            *domain = Some(d);
        }
        domain.as_mut().ok_or(Error::Internal)?.attach(device)?;
        let gone = mappings.commit(tell(&domain));
        drop((domain, mappings));
        drop(gone);
        Ok(())
    }

    /// Registers a new virtual processor (`None`: the id is taken, or the
    /// guest has all its processors).
    pub fn add_vcpu(&self, vcpu: &Arc<Vcpu>) -> bool {
        let mut vcpus = self.vcpus.lock();
        vcpus.retain(|w| w.strong_count() > 0);
        if vcpus.len() as u32 >= self.cpus || vcpus.iter().filter_map(|w| w.upgrade()).any(|v| v.id == vcpu.id) {
            return false;
        }
        vcpus.push(Arc::downgrade(vcpu));
        true
    }

    /// The guest's virtual processors.
    pub fn vcpus(&self) -> Vec<Arc<Vcpu>> {
        self.vcpus.lock().iter().filter_map(|w| w.upgrade()).collect()
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        // The devices go first: they reach nothing from now on. Then the
        // tables go with the guest: no processor may keep translations of
        // them (or of the pages, which the mappings release now, unless a
        // device may still reach them).
        let domain = self.domain.lock().take();
        if let Some(mut domain) = domain
            && !domain.end()
        {
            crate::kwarn!("guest {}: its memory is kept, as a device may still reach it", self.koid);
            KEPT.lock().push((domain, core::mem::take(&mut *self.mappings.lock())));
        }
        crate::architecture::tlb::shootdown_guest_memory();
    }
}
