// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A device as its driver sees it: what it is (`_HID`, `_CID`, `_UID`,
//! `_SUB`, `_STA`), what it uses (`_CRS`), what its `_DSM` answers, and
//! constant data of its own, as the `pcidev` protocol carries them.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::fmt::Display;

use acpi::bytecode::assembly::Term;
use acpi::bytecode::operation::Argument;
use acpi::device::Device;
use acpi::device::identity::identifier::UniqueIdentifier;
use acpi::foundation::name::Segment;
use acpi::foundation::writer::Writer;
use acpi::machine::object::Package;
use acpi::resource::descriptor::Descriptor;
use acpi::resource::interrupt::{Polarity, Signaling, Trigger};
use acpi::resource::pin::PinMode;
use acpi::resource::serial::{ClockPhase, ClockPolarity, SerialProtocol};
use acpi::resource::source::Source;
use acpi::{Host, Node, Object, Result};
use proto::pci::{AcpiDevice, AcpiResource};

use super::{Namespace, Question};

/// `_STA`: the device is present; and what a device without one is (present,
/// enabled, shown and functioning).
const PRESENT: u32 = 1;
const STATUS: u32 = 0xF;

impl<M: Host> Namespace<'_, M> {
    /// The device at `path`.
    pub fn describe(&self, path: &str) -> Option<AcpiDevice> {
        self.ask(|q| q.node(path).map(|n| q.describe(n)))
    }

    /// The present devices directly below the one at `path`.
    pub fn children(&self, path: &str) -> Vec<AcpiDevice> {
        self.ask(|q| {
            let below = q.node(path).map_or_else(Vec::new, |n| q.children(n));
            below.into_iter().map(|n| q.describe(n)).filter(|d| d.status & PRESENT != 0).collect()
        })
    }

    /// What the device at `path` answers function `function` of the
    /// interface `uuid` with (`_DSM`), if that is a number.
    pub fn dsm(&self, path: &str, uuid: &[u8], revision: u64, function: u64) -> Option<u64> {
        let none = Object::Package(Package::new(&[]));
        let arguments = [Object::Buffer(uuid), Object::Integer(revision), Object::Integer(function), none];
        self.ask(|q| {
            let (node, name) = (q.node(path)?, Segment::parse("_DSM").ok()?);
            let answer: Object<'_> = q.machine.query(q.host, node, name, &arguments).ok()??;
            answer.integer().ok()
        })
    }

    /// The value of object `name` of the device at `path`, as the AML that
    /// stands for it: `None` if there is no such object, an error if it
    /// fails or its value is no constant.
    pub fn data(&self, path: &str, name: &str) -> Result<Option<Vec<u8>>> {
        self.ask(|q| {
            let (Some(node), Ok(name)) = (q.node(path), Segment::parse(name)) else { return Ok(None) };
            let value: Option<Object<'_>> = q.machine.query(q.host, node, name, &[])?;
            value.map(constant).transpose()
        })
    }
}

/// The AML that stands for `value`: an error if it is no constant.
fn constant(value: Object<'_>) -> Result<Vec<u8>> {
    let mut length = Writer::measuring();
    value.assemble(Argument::Term, &mut length)?;
    let mut aml = vec![0; length.position()];
    value.assemble(Argument::Term, &mut Writer::new(&mut aml))?;
    Ok(aml)
}

/// What a device says of itself, as text: empty where it does not.
fn text(answer: Result<Option<impl Display>>) -> String {
    answer.ok().flatten().map_or_else(String::new, |t| t.to_string())
}

impl Question<'_, '_> {
    fn describe(&mut self, node: Node) -> AcpiDevice {
        let device = Device::new(node);
        let (resources, resource_error) = match self.resources(node) {
            Ok(resources) => (resources, String::new()),
            Err(e) => (Vec::new(), format!("_CRS: {e}")),
        };
        let path = self.path(node);
        let (machine, host) = (&mut *self.machine, &mut *self.host);
        let cids = device.compatible_identifiers(machine, host).ok().flatten().unwrap_or_default();
        let cids = cids.iter().flatten().map(|id| id.to_string()).collect();
        AcpiDevice {
            path,
            hid: text(device.hardware_identifier(machine, host)),
            cids,
            uid: match device.unique_identifier(machine, host) {
                Ok(Some(UniqueIdentifier::Number(n))) => n.to_string(),
                Ok(Some(UniqueIdentifier::Text(t))) => t.to_string(),
                _ => String::new(),
            },
            sub: text(device.subsystem_identifier(machine, host)),
            status: match device.reported_status(machine, host) {
                Ok(Some(status)) => status.to_bits().unwrap_or(STATUS),
                _ => STATUS,
            },
            resources,
            resource_error,
        }
    }

    /// What the device at `node` uses; nothing if it has no `_CRS`. The
    /// controllers of its connections are absolute paths where there is
    /// such a device.
    pub fn resources(&mut self, node: Node) -> Result<Vec<AcpiResource>> {
        let template = Device::new(node).resources(self.machine, self.host)?.unwrap_or_default();
        let mut resources = template.descriptors.iter().map(|d| resource(d?)).collect::<Result<Vec<_>>>()?;
        for r in &mut resources {
            if let AcpiResource::Gpio { controller, .. }
            | AcpiResource::Spi { controller, .. }
            | AcpiResource::I2c { controller, .. } = r
                && !controller.is_empty()
                && let Ok(found) = self.machine.find(node, controller)
            {
                *controller = self.path(found);
            }
        }
        Ok(resources)
    }
}

/// A descriptor as the protocol carries it, with the controller of a
/// connection as it is named there.
fn resource(descriptor: Descriptor<'_>) -> Result<AcpiResource> {
    let controller = |source: Source<'_>| source.path.map_or_else(String::new, |p| p.to_string());
    let other = |kind| AcpiResource::Other { kind };
    let interrupts = |irqs: Vec<u32>, s: Signaling| AcpiResource::Irq {
        irqs,
        edge: s.trigger == Trigger::Edge,
        active_low: s.polarity == Polarity::ActiveLow,
        shared: s.is_shared,
    };
    Ok(match descriptor {
        Descriptor::Memory(m) => AcpiResource::Memory { base: m.minimum.into(), length: m.length.into() },
        Descriptor::Ports(p) => AcpiResource::Io { base: p.minimum, length: p.length.into() },
        Descriptor::Interrupts(i) => interrupts(i.numbers().collect(), i.signaling),
        Descriptor::ExtendedInterrupts(i) => interrupts(i.numbers.iter().collect::<Result<_>>()?, i.signaling),
        Descriptor::PinConnection(pin) => {
            let (interrupt, signaling, restriction, shared) = match pin.usage.mode {
                PinMode::Interrupt(s) => (true, s, 0, s.is_shared),
                PinMode::InputOutput { restriction, is_shared } => {
                    (false, Signaling::default(), restriction.into(), is_shared)
                }
                PinMode::Unknown { .. } => return Ok(other(0x8C)),
            };
            AcpiResource::Gpio {
                interrupt,
                pins: pin.pins.iter().collect::<Result<_>>()?,
                controller: controller(pin.source),
                pull: pin.pull.into(),
                restriction,
                shared,
                edge: signaling.trigger == Trigger::Edge,
                polarity: signaling.polarity.into(),
                wake: signaling.is_wake_capable,
                debounce: pin.debounce_timeout,
            }
        }
        Descriptor::SerialBus(bus) => match bus.protocol {
            SerialProtocol::PeripheralInterface(spi) => AcpiResource::Spi {
                controller: controller(bus.source),
                chip_select: spi.timing.selection,
                speed_hz: spi.timing.hertz,
                bits: spi.timing.data_bits,
                cpol: spi.timing.polarity == ClockPolarity::StartsHigh,
                cpha: spi.timing.phase == ClockPhase::Second,
                cs_active_high: spi.wiring.is_selected_high,
            },
            SerialProtocol::InterIntegratedCircuit(i2c) => AcpiResource::I2c {
                controller: controller(bus.source),
                address: i2c.target.address,
                speed_hz: i2c.target.hertz,
                ten_bit: i2c.addressing.is_ten_bit,
            },
            _ => other(0x8E),
        },
        // The rest by the type alone.
        Descriptor::Channels(_) => other(0x05),
        Descriptor::StartDependent(_) => other(0x06),
        Descriptor::EndDependent => other(0x07),
        Descriptor::FixedChannel(_) => other(0x0A),
        Descriptor::SmallVendor(_) => other(0x0E),
        Descriptor::Register(_) => other(0x82),
        Descriptor::Vendor(_) => other(0x84),
        Descriptor::Addresses(_) => other(0x87),
        Descriptor::PinFunction(_) => other(0x8D),
        Descriptor::PinConfiguration(_) => other(0x8F),
        Descriptor::PinGroup(_) => other(0x90),
        Descriptor::PinGroupFunction(_) => other(0x91),
        Descriptor::PinGroupConfiguration(_) => other(0x92),
        Descriptor::ClockInput(_) => other(0x93),
        Descriptor::Unknown { tag, .. } => other(tag),
    })
}

#[cfg(test)]
#[path = "../../../../../validation/unit/services/device-manager/acpi/device/tests.rs"]
mod tests;
