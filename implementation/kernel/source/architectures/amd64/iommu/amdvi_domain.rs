// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! A guest's domain with AMD-Vi: the page tables that translate its
//! devices' requests (the guest's memory, as its processors see it), and the
//! devices in it.

use alloc::vec::Vec;

use abi::Error;
use iommu::amd64::amdvi::{self, ADDRESS, Changes, PRESENT, Translation};

use super::amdvi::{Iommu, iommu, publish};
use crate::memory::{phys, phys_to_virt};
use crate::synchronization::SpinLock;

pub struct Domain {
    id: u16,
    /// The top table.
    root: u64,
    /// The devices in it: (a unit, requester id), once for every unit
    /// that may be the device's.
    devices: Vec<(usize, u16)>,
    /// Every page mapped so far is below this.
    mapped_end: u64,
    /// What changed since the last [`Domain::commit`].
    changes: SpinLock<Changes>,
}

fn table(frame: u64) -> &'static mut [u64; 512] {
    // SAFETY: the domain's tables are frames it owns, direct-mapped.
    unsafe { &mut *(phys_to_virt(frame) as *mut [u64; 512]) }
}

fn present(e: u64) -> bool {
    e & PRESENT != 0
}

impl Domain {
    /// An empty domain (`NotSupported` without an IOMMU).
    pub fn new() -> Result<Domain, Error> {
        let iommu = iommu().ok_or(Error::NotSupported)?;
        let id = iommu.domain_ids.lock().take().ok_or(Error::LimitReached)?;
        let Some(root) = phys::alloc_zeroed() else {
            iommu.domain_ids.lock().give_back(id);
            return Err(Error::NoMemory);
        };
        publish(root, 4096);
        Ok(Domain { id, root, devices: Vec::new(), mapped_end: 0, changes: SpinLock::new(Changes::default()) })
    }

    fn iommu(&self) -> &'static Iommu {
        // A domain exists only with the IOMMU.
        iommu().expect("a domain without an IOMMU")
    }

    /// Requests reach addresses below this.
    fn limit(&self) -> u64 {
        1 << (12 + 9 * self.iommu().levels)
    }

    /// Notes that `[start, end)` changed, for the next commit.
    fn changed(&self, start: u64, end: u64) {
        self.changes.lock().add(start, end);
    }

    /// Maps the page at `address` to `frame`. The devices see it after
    /// [`Domain::commit`].
    pub fn map(&mut self, address: u64, frame: u64, read: bool, write: bool) -> Result<(), Error> {
        if address >= self.limit() {
            return Err(Error::OutOfRange);
        }
        let mut t = self.root;
        for level in (1..self.iommu().levels).rev() {
            let at = t + amdvi::index(address, level) as u64 * 8;
            let e = &mut table(t)[amdvi::index(address, level)];
            if !present(*e) {
                let next = phys::alloc_zeroed().ok_or(Error::NoMemory)?;
                publish(next, 4096);
                *e = amdvi::directory_entry(next, level);
                publish(at, 8);
            }
            t = *e & ADDRESS;
        }
        let i = amdvi::index(address, 0);
        table(t)[i] = amdvi::page_entry(frame, read, write);
        publish(t + i as u64 * 8, 8);
        // Below the limit: the sum does not overflow.
        self.mapped_end = self.mapped_end.max(address + 4096);
        self.changed(address, address + 4096);
        Ok(())
    }

    /// The last table on the way to the page at `address`, if it is there.
    fn last_table(&self, address: u64) -> Option<u64> {
        let mut t = self.root;
        for level in (1..self.iommu().levels).rev() {
            let e = table(t)[amdvi::index(address, level)];
            if !present(e) {
                return None;
            }
            t = e & ADDRESS;
        }
        Some(t)
    }

    /// The frame the page at `address` is mapped to, if it is.
    fn translate(&self, address: u64) -> Option<u64> {
        if address >= self.limit() {
            return None;
        }
        let e = table(self.last_table(address)?)[amdvi::index(address, 0)];
        present(e).then_some(e & ADDRESS)
    }

    /// Removes the mapping of the page at `address`, if any. The page may
    /// be reused only once [`Domain::commit`] says that the units forgot it.
    pub fn unmap(&mut self, address: u64) {
        let Some(t) = self.last_table(address) else { return };
        let i = amdvi::index(address, 0);
        if !present(table(t)[i]) {
            return;
        }
        table(t)[i] = 0;
        publish(t + i as u64 * 8, 8);
        self.changed(address, address + 4096);
    }

    /// The units that have a device of the domain's.
    fn units(&self) -> Vec<usize> {
        let mut units: Vec<usize> = self.devices.iter().map(|&(u, _)| u).collect();
        units.dedup();
        units
    }

    /// Makes the devices see the domain as it is now: the units forget
    /// what they cached of what changed. Needed after unmapping (before the
    /// pages are reused), and after mapping on units that cache absent
    /// entries.
    ///
    /// Only what changed is named: a unit a hypervisor emulates for a device
    /// of its own (QEMU's) walks the tables over all it is told to forget,
    /// which for the whole of a guest's memory takes seconds.
    ///
    /// Says whether every unit did as it was told. If not, a device may
    /// still reach what was unmapped, until a later commit makes up for it.
    #[must_use]
    pub fn commit(&self, unmapped: bool) -> bool {
        let iommu = self.iommu();
        let Some(command) = self.changes.lock().command(self.id, unmapped, iommu.np_cache) else { return true };
        let mut done = true;
        for u in self.units() {
            done &= iommu.invalidate(u, &[command]).is_ok();
        }
        if !done {
            self.changes.lock().missed();
        }
        done
    }

    /// Puts device `sid` (a requester id on segment 0) in the domain. It
    /// must be in the host's domain, or in none (left by a guest that
    /// ended); not in another guest's. A device the firmware keeps memory
    /// for (a unity or exclusion IVMD block: the firmware may go on using it
    /// with the device) comes only if the domain maps that memory where it is: else it stays
    /// the host's, as it does if that memory is not whole pages.
    pub fn attach(&mut self, sid: u16) -> Result<(), Error> {
        let iommu = self.iommu();
        let (bus, dev, func) = (sid >> 8, (sid >> 3) & 0x1F, sid & 7);
        // The id its requests carry, whose table entry translates them.
        let alias = iommu.ivrs.effective_sid(0, sid);
        if iommu.is_unit(sid) || iommu.is_unit(alias) {
            crate::kwarn!("iommu: {:02x}:{:02x}.{} is an IOMMU; it stays the host's", bus, dev, func);
            return Err(Error::NotSupported);
        }
        for r in iommu.ivrs.reserved.iter().filter(|r| r.confines() && (r.applies(sid) || r.applies(alias))) {
            let Some(range) = r.range() else {
                crate::kwarn!(
                    "iommu: {:02x}:{:02x}.{} has memory the firmware keeps for it ({:#x}, {:#x} bytes) that is not \
                     whole pages; it stays the host's",
                    bus,
                    dev,
                    func,
                    r.base,
                    r.length
                );
                return Err(Error::NotSupported);
            };
            if range.clone().step_by(4096).any(|page| self.translate(page) != Some(page)) {
                crate::kwarn!(
                    "iommu: {:02x}:{:02x}.{} has memory the firmware keeps for it ({:#x}-{:#x}), which the domain \
                     does not have where it is; it stays the host's",
                    bus,
                    dev,
                    func,
                    range.start,
                    range.end - 1
                );
                return Err(Error::NotSupported);
            }
        }
        let units = iommu.ivrs.units_for(0, sid);
        let Some(entry) = iommu.translation(alias).filter(|_| !units.is_empty()) else {
            crate::kwarn!("iommu: {:02x}:{:02x}.{} is behind no unit the firmware names", bus, dev, func);
            return Err(Error::NotSupported);
        };
        // Devices whose requests carry one id have one entry: they go to the
        // same domain.
        match amdvi::translation(entry) {
            Translation::Tables(root) if root != self.root => return Err(Error::Busy),
            Translation::Tables(_) if self.devices.iter().any(|&(_, s)| s == sid) => return Err(Error::Busy),
            _ => {}
        }
        // Another device of the domain's may carry the same id, and have the
        // entry already.
        let already = matches!(amdvi::translation(entry), Translation::Tables(root) if root == self.root);
        // The units that had no device of the domain's yet.
        let new_units: Vec<usize> =
            units.iter().copied().filter(|&u| !self.devices.iter().any(|&(du, _)| du == u)).collect();
        // Recorded before the units hear of it, so that the domain revokes
        // it whatever happens.
        self.devices.extend(units.iter().map(|&u| (u, sid)));
        self.devices.sort_unstable();
        self.devices.dedup();
        if already {
            // Not written again: that would refuse everything for a while,
            // and for good on failure, to the device that has it.
            // (On failure it stays recorded: the unit may come to read it.)
            for &u in &new_units {
                if iommu.invalidate(u, &[amdvi::invalidate_device_entry(alias)]).is_err() {
                    return Err(Error::Internal);
                }
            }
        } else {
            let entry = amdvi::entry_translated(self.root, iommu.levels, self.id);
            if let Err(e) = iommu.set_translation(&units, alias, entry) {
                crate::kwarn!("iommu: {:02x}:{:02x}.{}: {}", bus, dev, func, e);
                // Unless the units could not be told: then it stays recorded,
                // for them to be told of what changes, and for the domain to
                // revoke it again before its tables go.
                if self.refuse(&units, alias).is_ok() {
                    self.devices.retain(|&(_, s)| s != sid);
                    iommu.left_guest(alias);
                }
                return Err(Error::Internal);
            }
        }
        // A device or a unit new to the domain may not have looked at what
        // was mapped before (QEMU's does not, for a device whose entry was
        // refusing everything): the next commit names all of it.
        if self.mapped_end > 0 && (!already || !new_units.is_empty()) {
            self.changed(0, self.mapped_end);
        }
        iommu.joined_guest(alias);
        crate::kinfo!("iommu: {:02x}:{:02x}.{} is in domain {} now", bus, dev, func, self.id);
        Ok(())
    }

    /// Has the device of table entry `alias` reach nothing from now on, and
    /// then `units`, which may be its, forget the domain's translations. Even
    /// if the entry was refusing everything: a unit may have failed to forget
    /// them as it came to.
    fn refuse(&self, units: &[usize], alias: u16) -> Result<(), &'static str> {
        let iommu = self.iommu();
        iommu.block(units, alias)?;
        units.iter().try_for_each(|&u| iommu.invalidate(u, &[amdvi::invalidate_domain(self.id)]))
    }

    /// Takes the devices out of the domain: they reach nothing from now on,
    /// and then the units forget the domain's translations, once, no device
    /// being in it any more.
    ///
    /// Says whether every unit did as it was told. If not, a device may
    /// still reach what the domain leads to, and this is to be called again.
    #[must_use]
    pub fn end(&mut self) -> bool {
        let iommu = self.iommu();
        let mut forgotten = true;
        let mut sids: Vec<u16> = self.devices.iter().map(|&(_, s)| s).collect();
        sids.sort_unstable();
        sids.dedup();
        for sid in sids {
            let units: Vec<usize> = self.devices.iter().filter(|&&(_, s)| s == sid).map(|&(u, _)| u).collect();
            let alias = iommu.ivrs.effective_sid(0, sid);
            // Another guest's by now, if this failed before: as it came
            // there, its units forgot the entry it had here.
            let entry = iommu.translation(alias).map(amdvi::translation);
            if matches!(entry, Some(Translation::Tables(root)) if root != self.root) {
                continue;
            }
            let (bus, dev, func) = (sid >> 8, (sid >> 3) & 0x1F, sid & 7);
            if let Err(e) = iommu.block(&units, alias) {
                crate::kwarn!("iommu: {:02x}:{:02x}.{}: {}; domain {} is kept", bus, dev, func, e, self.id);
                forgotten = false;
                continue;
            }
            iommu.left_guest(alias);
            crate::kinfo!("iommu: {:02x}:{:02x}.{} left domain {}: it reaches nothing", bus, dev, func, self.id);
        }
        for u in self.units() {
            forgotten &= iommu.invalidate(u, &[amdvi::invalidate_domain(self.id)]).is_ok();
        }
        if forgotten {
            self.devices.clear();
        }
        forgotten
    }
}

impl Drop for Domain {
    fn drop(&mut self) {
        // (If a unit could not be told, the tables stay, lest a device walk
        // freed memory.)
        if !self.end() {
            return;
        }
        let iommu = self.iommu();
        let mut tables: Vec<(u64, u32)> = alloc::vec![(self.root, iommu.levels - 1)];
        while let Some((t, level)) = tables.pop() {
            if level > 0 {
                let below = table(t).iter().filter(|&&e| present(e) && amdvi::next_level(e) != 0);
                tables.extend(below.map(|&e| (e & ADDRESS, level - 1)));
            }
            phys::free(t);
        }
        iommu.domain_ids.lock().give_back(self.id);
    }
}
