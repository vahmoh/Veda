// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of kinds of devices: the identifiers of every kind, and devices recognized by them.

use acpi::Error;
use acpi::bytecode::assembly::Package;
use acpi::device::Device;
use acpi::device::identity::identifier::{Identifier, Search};
use acpi::device::identity::kind::DeviceKind;
use acpi::foundation::identifier::CompressedIdentifier;

use crate::{Laboratory, device, locate, name};

const IDENTIFIERS: [(&str, DeviceKind); 44] = [
    ("PNP0A03", DeviceKind::PeripheralBus),
    ("PNP0A05", DeviceKind::Container),
    ("PNP0A06", DeviceKind::Container),
    ("PNP0A08", DeviceKind::PeripheralBus),
    ("PNP0B00", DeviceKind::RealTimeClock),
    ("PNP0B01", DeviceKind::RealTimeClock),
    ("PNP0B02", DeviceKind::RealTimeClock),
    ("PNP0C08", DeviceKind::FixedHardware),
    ("PNP0C09", DeviceKind::EmbeddedController),
    ("PNP0C0A", DeviceKind::Battery),
    ("PNP0C0B", DeviceKind::Fan),
    ("PNP0C0C", DeviceKind::PowerButton),
    ("PNP0C0D", DeviceKind::Lid),
    ("PNP0C0E", DeviceKind::SleepButton),
    ("PNP0C0F", DeviceKind::InterruptLink),
    ("PNP0C33", DeviceKind::ErrorDevice),
    ("PNP0C80", DeviceKind::MemoryDevice),
    ("ACPI0001", DeviceKind::ControllerBus),
    ("ACPI0002", DeviceKind::SmartBattery),
    ("ACPI0003", DeviceKind::PowerSource),
    ("ACPI0004", DeviceKind::Module),
    ("ACPI0005", DeviceKind::ControllerBus),
    ("ACPI0006", DeviceKind::EventBlock),
    ("ACPI0007", DeviceKind::Processor),
    ("ACPI0008", DeviceKind::LightSensor),
    ("ACPI0009", DeviceKind::InterruptController),
    ("ACPI000A", DeviceKind::InterruptController),
    ("ACPI000B", DeviceKind::InterruptController),
    ("ACPI000C", DeviceKind::ProcessorAggregator),
    ("ACPI000D", DeviceKind::PowerMeter),
    ("ACPI000E", DeviceKind::Clock),
    ("ACPI000F", DeviceKind::PresenceSensor),
    ("ACPI0010", DeviceKind::ProcessorContainer),
    ("ACPI0011", DeviceKind::DescribedButtons),
    ("ACPI0012", DeviceKind::PersistentRoot),
    ("ACPI0013", DeviceKind::GenericEventDevice),
    ("ACPI0014", DeviceKind::RadioCalibrator),
    ("ACPI0015", DeviceKind::SerialBusHost),
    ("ACPI0016", DeviceKind::ComputeLinkBridge),
    ("ACPI0017", DeviceKind::ComputeLinkRoot),
    ("ACPI0018", DeviceKind::AudioComposition),
    ("ACPI0019", DeviceKind::FirmwareInventory),
    ("SMBUS01", DeviceKind::MethodBus),
    ("IPI0001", DeviceKind::ManagementController),
];

#[test]
fn every_identifier_belongs_to_one_kind() {
    for (identifier, kind) in IDENTIFIERS {
        let text = Identifier::Text(identifier.into());
        assert_eq!(DeviceKind::of(text), Some(kind));
        assert!(kind.identifiers().contains(&identifier));
        if let Ok(number) = CompressedIdentifier::parse(identifier) {
            assert_eq!(DeviceKind::of(Identifier::Number(number)), Some(kind));
        }
    }
    let kinds = DeviceKind::ALL.iter();
    let known: usize = kinds.map(|kind| kind.identifiers().len()).sum();
    assert_eq!(known, IDENTIFIERS.len());
    for stranger in ["", "ACPI001A", "ACPI000", "PNP0C14"] {
        assert_eq!(DeviceKind::of(Identifier::Text(stranger.into())), None);
    }
}

#[test]
fn devices_are_recognized() {
    let number = CompressedIdentifier::parse("PNP0C0A").unwrap();
    let compatible = name("_CID", Package(("VEND0002", "ACPI0010", "PNP0C0B")));
    let mut laboratory = Laboratory::new((
        device("BAT0", name("_HID", number)),
        device("PACK", (name("_HID", "VEND0001"), compatible)),
        device("NONE", name("_HID", "VEND0001")),
        device("BARE", ()),
        device("ODD0", name("_HID", Package(()))),
        device("ODD1", name("_CID", Package((Package(()), "PNP0C0B")))),
    ));
    let (mut machine, host) = laboratory.boot();
    for (path, expected) in [
        ("BAT0", Ok(Some(DeviceKind::Battery))),
        ("PACK", Ok(Some(DeviceKind::ProcessorContainer))),
        ("NONE", Ok(None)),
        ("BARE", Ok(None)),
        ("ODD0", Err(Error::UnexpectedType)),
        ("ODD1", Err(Error::UnexpectedType)),
    ] {
        let device = Device::new(locate(&machine, path));
        assert_eq!(device.kind(&mut machine, host), expected, "{path}");
    }
    let mut search = Search::new(DeviceKind::Battery.identifiers());
    let found = search.next(&mut machine, host).unwrap().unwrap();
    assert_eq!(machine.path(found.node()).to_string(), "\\BAT0");
}
