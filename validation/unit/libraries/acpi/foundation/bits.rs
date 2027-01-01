// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of packed flags and named values: every bit is kept, and nothing too large is written.

use acpi::foundation::address::PeripheralAddress;
use acpi::foundation::error::Error;
use acpi::table::diagnosis::dump::{DumpFlags, DumpSignal};
use acpi::table::system::fixed::{CachePersistence, FixedFeatures, PowerProfile};

use crate::{assert_encoding, refuse};

#[test]
fn every_flag_has_its_own_bit() {
    for bit in 0..24 {
        let features = FixedFeatures::from_bits(1 << bit);
        assert_eq!(features.to_bits(), Ok(1 << bit), "{features:?}");
    }
    assert_eq!(
        FixedFeatures::from_bits(0xFF00_0000),
        FixedFeatures::default()
    );
    let features = FixedFeatures::from_bits(3 << 22);
    assert_eq!(features.cache_persistence, CachePersistence::Unknown(3));
}

#[test]
fn numbers_fill_their_ranges_exactly() {
    let address = PeripheralAddress {
        function: 7,
        device: 0x1F,
        bus: 0xFF,
    };
    assert_eq!(address.to_bits(), Ok(u16::MAX));
    assert_encoding(&address, &[0xFF, 0xFF]);
    for wrong in [
        PeripheralAddress {
            function: 8,
            ..address
        },
        PeripheralAddress {
            device: 0x20,
            ..address
        },
    ] {
        assert_eq!(wrong.to_bits(), Err(Error::ValueOutOfRange));
        assert_eq!(refuse(&wrong), Error::ValueOutOfRange);
    }
}

#[test]
fn a_name_that_does_not_fit_is_refused() {
    let flags = DumpFlags {
        signal: DumpSignal::Unknown(4),
    };
    assert_eq!(refuse(&flags), Error::ValueOutOfRange);
}

#[test]
fn every_value_has_one_name() {
    for value in 0..=u8::MAX {
        let profile = PowerProfile::from(value);
        assert_eq!(u8::from(profile), value);
        assert_eq!(matches!(profile, PowerProfile::Unknown(_)), value > 8);
        assert_encoding(&profile, &[value]);
    }
    assert_eq!(PowerProfile::default(), PowerProfile::Unspecified);
}
