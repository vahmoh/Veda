// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The machine as the firmware's code has it. The code reads memory and
//! PCI configuration space as they are, and finds there what it wrote
//! (the settings its `_INI` methods work out, which the rest of it goes
//! by): what it writes is kept here, and never reaches the machine. What
//! it writes anywhere else (an I/O port, the embedded controller) is
//! dropped, for the sake of the code around it, and nothing can be read
//! there.
//!
//! It is not waited for either: the clock it sees moves on by as much as it
//! sleeps. That clock stops for good, which ends whatever runs, once what
//! was asked of it has taken the time it may.
//!
//! A register that chooses what another one shows (an `IndexField`'s, a
//! `BankField`'s) chooses nothing here, so what is behind it is not to be
//! relied on.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use acpi::foundation::platform::{Function, Location, TICKS_PER_MICROSECOND, Width};
use acpi::machine::host::{Fault, PhysicalTable, TableQuery};
use acpi::{Error, Host, Platform, Result};

/// How many bytes the firmware's code may write: there is an end to what a
/// loop gone wrong takes.
const WRITTEN: usize = 1 << 16;
/// How many faults are kept, of all there are.
const FAULTS: usize = 16;

/// A byte of memory, or of a PCI function's configuration space.
type Place = (Option<Function>, u64);

/// What the firmware's code made of a byte: the bits it changed, and what
/// they are now.
#[derive(Clone, Copy, Default)]
struct Written {
    bits: u8,
    value: u8,
}

pub struct Shadow<M> {
    machine: M,
    written: BTreeMap<Place, Written>,
    /// The latest read. The part of a register that a field is not is
    /// written back as it was read: what differs is what was written.
    latest: Option<(Location, Width, u64)>,
    /// How long the firmware's code believes to have slept.
    slept: u64,
    /// When what is asked was, and when it has taken its time.
    began: u64,
    deadline: u64,
    /// What all that is asked may still take.
    pub left: u64,
    /// The faults the firmware's code met: how many, and the first of them,
    /// each once, with how often it was met.
    pub count: usize,
    pub faults: Vec<(Fault, usize)>,
}

impl<M: Host> Shadow<M> {
    pub fn new(machine: M) -> Shadow<M> {
        Shadow {
            machine,
            written: BTreeMap::new(),
            latest: None,
            slept: 0,
            began: 0,
            deadline: 0,
            left: u64::MAX,
            count: 0,
            faults: Vec::new(),
        }
    }

    /// Something is asked, which may take `time`.
    pub fn begin(&mut self, time: u64) {
        self.began = self.machine.time();
        self.deadline = self.began.saturating_add(time.min(self.left));
        self.count = 0;
        self.faults.clear();
    }

    /// It is answered.
    pub fn end(&mut self) {
        let taken = self.machine.time().saturating_sub(self.began);
        self.left = self.left.saturating_sub(taken);
    }
}

/// Where the bytes at `location` are kept once written, if they are.
fn place(location: Location) -> Option<Place> {
    match location {
        Location::Memory { address } => Some((None, address)),
        Location::Configuration { function, offset } => Some((Some(function), offset.into())),
        _ => None,
    }
}

impl<M: Host> Platform for Shadow<M> {
    fn read(&mut self, location: Location, width: Width) -> Result<u64> {
        let (space, start) = place(location).ok_or(Error::Unsupported)?;
        let mut bytes = self.machine.read(location, width)?.to_le_bytes();
        for (i, byte) in bytes.iter_mut().enumerate().take(width.bytes().into()) {
            if let Some(written) = self.written.get(&(space, start.wrapping_add(i as u64))) {
                *byte = *byte & !written.bits | written.value;
            }
        }
        let value = u64::from_le_bytes(bytes);
        self.latest = Some((location, width, value));
        Ok(value)
    }

    fn write(&mut self, location: Location, width: Width, value: u64) -> Result<()> {
        let Some((space, start)) = place(location) else { return Ok(()) };
        let before = self.latest.take().filter(|&(l, w, _)| (l, w) == (location, width));
        let changed = before.map_or(u64::MAX, |(.., before)| before ^ value);
        let bytes = changed.to_le_bytes().into_iter().zip(value.to_le_bytes());
        for (i, (bits, value)) in bytes.enumerate().take(width.bytes().into()) {
            if self.written.len() >= WRITTEN {
                return Err(Error::InsufficientSpace);
            }
            let written = self.written.entry((space, start.wrapping_add(i as u64))).or_default();
            written.bits |= bits;
            written.value = written.value & !bits | value & bits;
        }
        Ok(())
    }

    fn time(&mut self) -> u64 {
        let now = self.machine.time();
        if now < self.deadline { now.saturating_add(self.slept) } else { u64::MAX }
    }

    fn idle(&mut self, until: u64) {
        self.slept = self.slept.saturating_add(until.saturating_sub(self.time()));
    }

    fn stall(&mut self, microseconds: u64) {
        self.slept = self.slept.saturating_add(microseconds.saturating_mul(TICKS_PER_MICROSECOND));
    }
}

impl<M: Host> Host for Shadow<M> {
    fn find_table(&mut self, query: TableQuery<'_>) -> Option<PhysicalTable> {
        self.machine.find_table(query)
    }

    fn diagnose(&mut self, fault: Fault) {
        self.count += 1;
        if let Some((_, times)) = self.faults.iter_mut().find(|(known, _)| *known == fault) {
            *times += 1;
        } else if self.faults.len() < FAULTS {
            self.faults.push((fault, 1));
        }
    }
}

#[cfg(test)]
#[path = "../../../../../validation/unit/services/device-manager/acpi/host/tests.rs"]
mod tests;
