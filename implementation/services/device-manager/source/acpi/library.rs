// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the firmware's ACPI tables say of the machine: which of the devices
//! they describe is a PCI function, which are below it, what each is and
//! uses, where interrupts go, and what memory is taken (the program's own
//! part, which finds the tables and reads the machine for them, is
//! `mod.rs`, beside this).
//!
//! Much of that is what the tables' code answers when it runs, on the
//! `acpi` crate's machine. It changes nothing outside itself: the machine
//! it runs against only looks like the real one (`host`).
//!
//! A [`Namespace`] is asked one question at a time. All that a question
//! runs of the firmware's code has a second together, however many devices
//! it looks at; whoever asks may bound several questions together
//! ([`Namespace::limit`]).
//!
//! * `device`: what a device is (`_HID`, `_STA`), what it uses (`_CRS`),
//!   and what else it answers, as the `pcidev` protocol carries them.
//! * `host`: the machine as the firmware's code has it.
//! * `pci`: PCI functions (`_ADR`), their interrupts (`_PRT`), and the
//!   memory of the root bridges and of the motherboard.

mod device;
mod host;
mod pci;
#[cfg(test)]
#[path = "../../../../../validation/unit/services/device-manager/acpi/tests.rs"]
mod tests;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::time::Duration;

use acpi::device::Device;
use acpi::machine::namespace::Walk;
use acpi::machine::object::ObjectType;
use acpi::{Host, Machine, Node, Result};

use host::Shadow;
pub use pci::{DeviceMemory, PciPlace};

/// How long the firmware's code may take to load a table, or to initialise
/// the devices: a table of a megabyte loads in some ten milliseconds.
const LOADING: Duration = Duration::from_secs(4);
/// How long it may take to answer a question.
const ANSWERING: Duration = Duration::from_secs(1);
/// After how many questions the machine's memory is cleared of what they
/// left there (of what loading left, it is once the devices are
/// initialised). By itself, the machine only does that when its memory is
/// full, and would come to use all of it; after every question, it would
/// take longer than the answers do.
const CLEARING: usize = 16;

/// What went wrong as the firmware's code ran: how often, and the first of
/// it: where and why, each once, with how often if that is more.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Faults {
    pub count: usize,
    pub first: Vec<String>,
}

/// The devices the firmware's tables describe, on a machine that `M` reads.
pub struct Namespace<'memory, M>(RefCell<Inner<'memory, M>>);

struct Inner<'memory, M> {
    machine: Machine<'memory>,
    host: Shadow<M>,
    /// The PCI root bridges, by the number of their bus.
    roots: Vec<(u8, Node)>,
    /// How many questions there were.
    asked: usize,
}

/// A question being answered.
struct Question<'a, 'memory> {
    machine: &'a mut Machine<'memory>,
    host: &'a mut dyn Host,
    roots: &'a [(u8, Node)],
}

/// `time` as the firmware's clock counts it, in tenths of a microsecond.
fn ticks(time: Duration) -> u64 {
    u64::try_from(time.as_nanos() / 100).unwrap_or(u64::MAX)
}

impl<'memory, M: Host> Namespace<'memory, M> {
    /// One without tables, which has `memory` for all that they define.
    pub fn new(memory: &'memory mut [u8], machine: M) -> Result<Namespace<'memory, M>> {
        let (machine, host) = (Machine::new(memory)?, Shadow::new(machine));
        Ok(Namespace(RefCell::new(Inner { machine, host, roots: Vec::new(), asked: 0 })))
    }

    /// Loads a table with definitions (the DSDT first, then each SSDT).
    /// What of it cannot be loaded is left out.
    pub fn load(&self, table: &[u8]) -> Faults {
        let (loaded, faults) = self.run(LOADING, |q| q.machine.load(q.host, table).map(drop));
        match loaded {
            // It was not begun: it is no such table.
            Err(e) if faults.count == 0 => Faults { count: 1, first: vec![e.to_string()] },
            _ => faults,
        }
    }

    /// Has the devices' `_INI` methods finish describing them (a touchpad's
    /// id and connections), as an operating system does once the tables are
    /// loaded, and finds the PCI root bridges.
    pub fn initialize(&self) -> Faults {
        // What fails is among the faults.
        let (_, faults) = self.run(LOADING, |q| q.machine.initialize(q.host));
        let roots = self.ask(|q| q.pci_roots());
        let mut inner = self.0.borrow_mut();
        inner.roots = roots;
        inner.machine.compact();
        faults
    }

    /// How many devices the tables define.
    pub fn devices(&self) -> usize {
        let machine = &self.0.borrow().machine;
        let nodes = machine.descendants(Node::ROOT);
        let devices = nodes.filter(|&n| machine.kind(n) == Ok(ObjectType::Device));
        // Some there are without any table (`\_SB`).
        devices.filter(|&n| matches!(machine.origin(n), Ok(Some(_)))).count()
    }

    /// Bounds what the firmware's code may take for all that is asked from
    /// now on (`None`: each question has its own bound alone).
    pub fn limit(&self, time: Option<Duration>) {
        self.0.borrow_mut().host.left = time.map_or(u64::MAX, ticks);
    }

    /// Whether the firmware's code took all that [`Namespace::limit`] gave
    /// it: what is asked since then is not answered, or in part.
    pub fn exhausted(&self) -> bool {
        self.0.borrow().host.left == 0
    }

    fn ask<T>(&self, answer: impl FnOnce(&mut Question<'_, 'memory>) -> T) -> T {
        self.run(ANSWERING, answer).0
    }

    /// What `answer` gives, which may run the firmware's code for `time`,
    /// and what went wrong as it did.
    fn run<T>(&self, time: Duration, answer: impl FnOnce(&mut Question<'_, 'memory>) -> T) -> (T, Faults) {
        let Inner { machine, host, roots, asked } = &mut *self.0.borrow_mut();
        host.begin(ticks(time));
        let answer = answer(&mut Question { machine, host, roots });
        host.end();
        *asked += 1;
        if asked.is_multiple_of(CLEARING) {
            machine.compact();
        }
        let first = host.faults.iter().map(|(f, times)| {
            let place = match f.method {
                Some(method) => machine.path(method).to_string(),
                None => format!("byte {:#x}", f.offset),
            };
            let often = if *times > 1 { format!(" ({times} times)") } else { String::new() };
            format!("{place}: {}{often}", f.error)
        });
        (answer, Faults { count: host.count, first: first.collect() })
    }
}

impl Question<'_, '_> {
    /// The object at `path` (`\_SB.PCI0`).
    fn node(&self, path: &str) -> Option<Node> {
        self.machine.find(Node::ROOT, path).ok()
    }

    fn path(&self, node: Node) -> String {
        self.machine.path(node).to_string()
    }

    /// The devices directly below `node`.
    fn children(&self, node: Node) -> Vec<Node> {
        let nodes = self.machine.children(node);
        nodes.filter(|&n| self.machine.kind(n) == Ok(ObjectType::Device)).collect()
    }

    /// The devices whose id, or one they are compatible with, is one of
    /// `ids`.
    fn devices_with(&mut self, ids: &[&str]) -> Vec<Node> {
        let mut found = Vec::new();
        let mut walk = Walk::new(Node::ROOT);
        while let Some(node) = walk.next(self.machine) {
            if self.machine.kind(node) == Ok(ObjectType::Device)
                && Device::new(node).is_any_of(self.machine, self.host, ids) == Ok(true)
            {
                found.push(node);
            }
        }
        found
    }
}
