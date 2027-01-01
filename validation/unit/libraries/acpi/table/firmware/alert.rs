// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the alert standard format table, whose last record carries a mark.

use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::table::firmware::alert::{
    AlertAddresses, AlertBoot, AlertControl, AlertControlFunction, AlertControls, AlertInformation,
    AlertInformationFlags, AlertSensor, AlertSensors, AlertStandard, AlertStructure,
};
use acpi::table::system::header::Table;

use crate::{assert_table, codes, encode, refuse, seal, wire};

#[test]
fn every_record_survives_the_trip() {
    let alerts = [AlertSensor {
        address: 1,
        command: 2,
        mask: 3,
        value: 4,
        sensor_kind: 5,
        event_kind: 6,
        event_offset: 7,
        event_source: 8,
        severity: 9,
        sensor: 10,
        entity: 11,
        instance: 12,
    }];
    let controls = [AlertControl {
        function: AlertControlFunction::PowerCycle,
        address: 1,
        command: 2,
        value: 3,
    }];
    let structures = [
        AlertStructure::Information(AlertInformation {
            minimum_watchdog_seconds: 1,
            minimum_polling_interval: 2,
            system: 3,
            manufacturer: 4,
            flags: AlertInformationFlags {
                uses_checked_bus_protocols: true,
            },
        }),
        AlertStructure::Sensors(AlertSensors {
            assertion_mask: 1,
            deassertion_mask: 2,
            alerts: List::new(&alerts),
        }),
        AlertStructure::Controls(AlertControls {
            controls: List::new(&controls),
        }),
        AlertStructure::Boot(AlertBoot {
            capabilities: [1, 2, 3, 4, 5, 6, 7],
            completion: 8,
            enterprise: 9,
            command: 10,
            parameter: 11,
            options: 12,
            manufacturer_options: 13,
        }),
        AlertStructure::Addresses(AlertAddresses {
            memory_address: 0xA0,
            devices: &[0x88, 0x5C],
        }),
    ];
    let expected = AlertStandard {
        structures: List::new(&structures),
    };
    let content = wire![
        [0_u8, 0, 16, 0, 1, 2, 3, 0, 4, 0, 0, 0, 1, 0, 0, 0],
        [1_u8, 0, 20, 0, 1, 2, 1, 12],
        [1_u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
        [2_u8, 0, 12, 0, 1, 4, 0, 0, 3, 1, 2, 3],
        [3_u8, 0, 23, 0, 1, 2, 3, 4, 5, 6, 7, 8],
        [9_u8, 0, 0, 0, 10, 11, 0, 12, 0, 13, 0],
        [0x84_u8, 0, 8, 0, 0xA0, 2, 0x88, 0x5C],
    ];
    assert_table(&expected, &seal(*b"ASF!", 0x20, &content));
}

#[test]
fn nothing_after_the_last_record_counts() {
    let content = wire![[0x84_u8, 0, 6, 0, 1, 0], b"garbage behind the end"];
    let bytes = seal(*b"ASF!", 0x20, &content);
    let table = Table::<AlertStandard<'_>>::parse(&bytes).unwrap();
    assert_eq!(table.content.structures.iter().count(), 1);
    let mut reader = Reader::new(&content);
    assert!(reader.read::<AlertStandard<'_>>().is_ok());
    assert!(reader.is_empty());
    assert_eq!(encode(&table).len(), 42);
    let broken = seal(*b"ASF!", 0x20, &[4, 0, 6, 0, 1, 0, 0, 0, 2, 0]);
    let table = Table::<AlertStandard<'_>>::parse(&broken).unwrap();
    let mut structures = table.content.structures.iter();
    assert!(structures.next().unwrap().is_ok());
    assert_eq!(
        structures.next(),
        Some(Err(Error::InvalidStructure { position: 42 }))
    );
    assert_eq!(structures.next(), None);
    let empty = seal(*b"ASF!", 0x20, &[]);
    let table = Table::<AlertStandard<'_>>::parse(&empty).unwrap();
    assert_eq!(encode(&table), empty);
}

#[test]
fn the_mark_is_no_part_of_the_kind() {
    let structure = AlertStructure::Unknown {
        kind: 0x80,
        data: &[0; 4],
    };
    assert_eq!(refuse(&structure), Error::ValueOutOfRange);
}

#[test]
fn every_name_has_its_code() {
    codes! {
        AlertControlFunction: u8 {
            Reset = 0,
            PowerOff = 1,
            PowerOn = 2,
            PowerCycle = 3,
        }
    }
}
