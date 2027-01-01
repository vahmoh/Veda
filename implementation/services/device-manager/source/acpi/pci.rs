// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! PCI as the firmware describes it: the device that is a function
//! (`_ADR`), where its INTx goes (`_PRT`), and the memory that the root
//! bridges forward and that the motherboard's devices take (`_CRS`).

use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::ops::Range;

use acpi::device::Device;
use acpi::device::configuration::interrupt::InterruptModel;
use acpi::device::configuration::routing::{InterruptSource, PeripheralBus};
use acpi::device::identity::address::SlotAddress;
use acpi::machine::shape::Named;
use acpi::resource::address::{AddressRange, RangeKind};
use acpi::resource::descriptor::Descriptor;
use acpi::resource::range::MemoryRange;
use acpi::{Host, Node, Result};
use proto::pci::{AcpiResource, IntxLine};

use super::{Namespace, Question};

/// The ids of PCI root bridges (PCI Express ones, and others), and of the
/// motherboard's own devices.
const ROOT_BRIDGES: [&str; 2] = ["PNP0A08", "PNP0A03"];
const MOTHERBOARD: [&str; 2] = ["PNP0C01", "PNP0C02"];

/// Where a PCI function is, for finding it in the namespace: the root
/// bus above it, the bridges from that bus down to the function's own,
/// and the function there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PciPlace {
    /// The root bus above it.
    pub root: u8,
    /// The bridges from the root bus down to the function's bus, the
    /// topmost first, each by its slot and function on the bus above.
    /// None: the function is on the root bus.
    pub bridges: Vec<(u8, u8)>,
    pub slot: u8,
    pub function: u8,
}

/// The memory a device has (ends exclusive), or why its `_CRS` does not
/// say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceMemory {
    /// The device's path.
    pub device: String,
    pub ranges: Result<Vec<Range<u64>>>,
}

impl<M: Host> Namespace<'_, M> {
    /// The buses of the PCI root bridges.
    pub fn pci_roots(&self) -> Vec<u8> {
        self.0.borrow().roots.iter().map(|&(bus, _)| bus).collect()
    }

    /// The device that is the PCI function at `place`: the one below its
    /// bus's device (the root bridge, or the bridge above it, found the
    /// same way) whose `_ADR` is the function's, or any function of the
    /// slot's.
    pub fn pci_companion(&self, place: &PciPlace) -> Option<String> {
        self.ask(|q| {
            let bus = q.pci_buses(place).pop()??;
            let device = q.pci_child(bus, place.slot, place.function)?;
            Some(q.path(device))
        })
    }

    /// Where INTx `pin` (1 for INTA# to 4) of the function at `place` goes.
    /// The `_PRT` of the device that is its bus says (the root bridge's, or
    /// a bridge's own), with the interrupt model set to the I/O APICs'
    /// (`\_PIC (1)`, as an OS that uses them calls first): a GSI it names
    /// (level-triggered, active low), or the one an interrupt link device's
    /// `_CRS` holds. Where that bus has no `_PRT`, or none for the pin, the
    /// line goes up through the bridge above as that bridge's own pin,
    /// turned by the function's slot (the PCI-to-PCI bridge specification's
    /// rule: INTA# of slot 1 is the bridge's INTB#), and the bus above says,
    /// and so on up to the root bus.
    pub fn pci_interrupt(&self, place: &PciPlace, pin: u8) -> Option<IntxLine> {
        if !(1..=4).contains(&pin) {
            return None;
        }
        self.ask(|q| {
            InterruptModel::Advanced.announce(q.machine, q.host).ok()?;
            let buses = q.pci_buses(place);
            let (mut slot, mut on) = (place.slot, pin);
            for (level, bus) in buses.iter().enumerate().rev() {
                if let Some(line) = bus.and_then(|bus| q.routed(bus, slot, on)) {
                    return Some(IntxLine { pin, ..line });
                }
                let (above, _) = *place.bridges.get(level.checked_sub(1)?)?;
                on = (on - 1).wrapping_add(slot) % 4 + 1;
                slot = above;
            }
            None
        })
    }

    /// The memory windows that the PCI root bridge of bus `bus` forwards to
    /// its buses: those its `_CRS` has, but empty ones (the firmware's way
    /// of leaving one out) and translated ones, above the legacy area below
    /// 1 MiB. `None`: no root bridge has that bus.
    pub fn pci_root_windows(&self, bus: u8) -> Option<DeviceMemory> {
        self.ask(|q| {
            let &(_, root) = q.roots.iter().find(|(b, _)| *b == bus)?;
            Some(q.memory(root, |d| match d {
                Descriptor::Addresses(r) if r.translation == 0 && r.minimum >= 0x10_0000 => window(r),
                _ => None,
            }))
        })
    }

    /// The memory the firmware reserves for the motherboard, where no BAR
    /// may go: what each of its `PNP0C01` and `PNP0C02` devices uses.
    pub fn motherboard_memory(&self) -> Vec<DeviceMemory> {
        self.ask(|q| {
            let devices = q.devices_with(&MOTHERBOARD).into_iter();
            let used = devices.map(|n| {
                q.memory(n, |d| match *d {
                    Descriptor::Memory(MemoryRange { minimum, length: length @ 1.., .. }) => {
                        Some(minimum.into()..u64::from(minimum) + u64::from(length))
                    }
                    Descriptor::Addresses(ref r) => window(r),
                    _ => None,
                })
            });
            used.collect()
        })
    }
}

/// The memory `r` is, if it is memory and not empty.
fn window(r: &AddressRange<'_>) -> Option<Range<u64>> {
    let memory = matches!(r.kind, RangeKind::Memory(_)) && r.length > 0 && r.maximum > r.minimum;
    if memory { Some(r.minimum..r.maximum.checked_add(1)?) } else { None }
}

impl Question<'_, '_> {
    /// The PCI root bridges, with the number of their bus (`_BBN`, 0
    /// without).
    pub fn pci_roots(&mut self) -> Vec<(u8, Node)> {
        let roots = self.devices_with(&ROOT_BRIDGES).into_iter();
        roots.map(|n| (Device::new(n).base_bus(self.machine, self.host).ok().flatten().unwrap_or(0), n)).collect()
    }

    /// The device below `bus` (a root bridge, or a bridge) that is the
    /// function in `slot`.
    fn pci_child(&mut self, bus: Node, slot: u8, function: u8) -> Option<Node> {
        let exact = SlotAddress { slot: slot.into(), function: function.into() };
        let any_function = SlotAddress { function: SlotAddress::EVERY_FUNCTION, ..exact };
        self.children(bus).into_iter().find(|&n| {
            let address = Device::new(n).address(self.machine, self.host);
            address == Ok(Some(exact)) || address == Ok(Some(any_function))
        })
    }

    /// The devices that are the buses above the function at `place`, the
    /// root bus first and its own last: the root bridge, then each bridge
    /// on the way down, as far as the firmware describes them (`None` from
    /// the first bridge it does not). None at all: no root bridge has that
    /// bus.
    fn pci_buses(&mut self, place: &PciPlace) -> Vec<Option<Node>> {
        let Some(&(_, root)) = self.roots.iter().find(|(bus, _)| *bus == place.root) else { return Vec::new() };
        let mut buses = vec![Some(root)];
        for &(slot, function) in &place.bridges {
            let above = buses.last().copied().flatten();
            buses.push(above.and_then(|bus| self.pci_child(bus, slot, function)));
        }
        buses
    }

    /// Where the `_PRT` of `bus` (a root bridge, or a bridge) says INTx
    /// `pin` of the functions in `slot` goes, if it has one that says.
    fn routed(&mut self, bus: Node, slot: u8, pin: u8) -> Option<IntxLine> {
        let routes = PeripheralBus::new(bus).interrupt_routes(self.machine, self.host).ok()??;
        // `_PRT` numbers INTA# 0.
        let is_ours = |slot_of: u16, pin_of: u8| slot_of == u16::from(slot) && pin_of == pin - 1;
        let route = routes.iter().flatten().find(|r| is_ours(r.address.slot, r.pin.into()))?;
        let (link, index) = match route.source {
            InterruptSource::Global(gsi) => return Some(IntxLine { pin, gsi, level: true, active_low: true }),
            InterruptSource::Link { device: Named::Node(link), index } => (link, index),
            InterruptSource::Link { device: Named::Path(path), index } => {
                let path = path.to_string();
                (self.machine.find(bus, &path).ok()?, index)
            }
        };
        self.resources(link).ok()?.into_iter().find_map(|r| match r {
            AcpiResource::Irq { irqs, edge, active_low, .. } => {
                Some(IntxLine { pin, gsi: *irqs.get(index as usize)?, level: !edge, active_low })
            }
            _ => None,
        })
    }

    /// The memory that `range` finds in what the device at `node` uses.
    fn memory(&mut self, node: Node, range: impl Fn(&Descriptor<'_>) -> Option<Range<u64>>) -> DeviceMemory {
        let resources = Device::new(node).resources(self.machine, self.host);
        let ranges = resources.and_then(|template| {
            let descriptors = template.unwrap_or_default().descriptors;
            descriptors.iter().filter_map(|d| d.map(|d| range(&d)).transpose()).collect()
        });
        DeviceMemory { device: self.path(node), ranges }
    }
}

#[cfg(test)]
#[path = "../../../../../validation/unit/services/device-manager/acpi/pci/tests.rs"]
mod tests;
