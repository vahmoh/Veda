// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the power management timer: its width, its wrapping and its exact conversion to time.

use acpi::foundation::address::AddressSpace;
use acpi::foundation::error::Error;
use acpi::hardware::timer::{FREQUENCY, Stopwatch, Timer};
use acpi::table::system::fixed::{ExtendedBlocks, FixedDescription, FixedFeatures};

use crate::hardware::fixed::{address, chipset, description};
use crate::machine::host::Gremlin;

fn wide_description() -> FixedDescription {
    FixedDescription {
        features: FixedFeatures {
            has_wide_timer: true,
            ..FixedFeatures::default()
        },
        ..description()
    }
}

#[test]
fn unused_bits_are_ignored() {
    let mut host = chipset();
    *host.port(0x408) = 0xAB12_3456;
    let narrow = Timer::new(&description()).unwrap();
    assert_eq!(narrow.read(&mut host), Ok(0x12_3456));
    let wide = Timer::new(&wide_description()).unwrap();
    assert_eq!(wide.read(&mut host), Ok(0xAB12_3456));
}

#[test]
fn differences_survive_wrapping() {
    let narrow = Timer::new(&description()).unwrap();
    assert_eq!(narrow.elapsed(0xFF_FFFF, 1), 2);
    assert_eq!(narrow.elapsed(5, 5), 0);
    let wide = Timer::new(&wide_description()).unwrap();
    assert_eq!(wide.elapsed(0xFFFF_FFFF, 1), 2);
    assert_eq!(wide.elapsed(0xFF_FFFF, 1), 0xFF00_0002);
}

#[test]
fn counts_become_time_without_drift() {
    assert_eq!(Timer::duration(0), 0);
    assert_eq!(Timer::duration(FREQUENCY - 1), 9_999_997);
    assert_eq!(Timer::duration(3_579_545), 10_000_000);
    assert_eq!(Timer::duration(FREQUENCY * 86_400), 864_000_000_000);
    assert_eq!(Timer::duration(1), 2);
    assert_eq!(Timer::duration(358), 1000);
    let last = Timer::duration(u64::MAX);
    let exact = u128::from(u64::MAX) * 10_000_000 / u128::from(FREQUENCY);
    assert_eq!(u128::from(last), exact.min(u64::MAX.into()));
}

#[test]
fn the_stopwatch_accumulates_over_wraps() {
    let mut host = chipset();
    *host.port(0x408) = 0xFF_FFF0;
    let timer = Timer::new(&description()).unwrap();
    let mut stopwatch = Stopwatch::start(timer, &mut host).unwrap();
    assert_eq!(stopwatch.time(&mut host), Ok(0));
    let mut count = 0_u64;
    for step in [0x10, 0x20_0000, 0xFF_FFFF, 0x80_0000, 1] {
        *host.port(0x408) += step;
        count += step;
        assert_eq!(stopwatch.time(&mut host), Ok(Timer::duration(count)));
    }
}

#[test]
fn the_timer_is_found_wherever_it_is() {
    let absent = FixedDescription {
        timer_block: 0,
        ..description()
    };
    let mut reduced = wide_description();
    reduced.features.is_hardware_reduced = true;
    for description in [absent, reduced] {
        assert_eq!(Timer::new(&description).unwrap_err(), Error::Unsupported);
    }
    let extended = FixedDescription {
        extended: Some(ExtendedBlocks {
            timer: address(AddressSpace::SystemMemory, 32, 0x7000),
            ..ExtendedBlocks::default()
        }),
        ..wide_description()
    };
    let mut host = chipset();
    host.store(0x7000, &[1, 2, 3, 4]);
    let timer = Timer::new(&extended).unwrap();
    assert_eq!(timer.read(&mut host), Ok(0x0403_0201));
    host.failure = Some(Error::DeviceFailure);
    assert_eq!(timer.read(&mut host), Err(Error::DeviceFailure));
    assert_eq!(
        Stopwatch::start(timer, &mut host).unwrap_err(),
        Error::DeviceFailure
    );
}

#[test]
fn gremlins_cannot_turn_back_the_time() {
    for description in [description(), wide_description()] {
        let timer = Timer::new(&description).unwrap();
        Gremlin::torment(|gremlin| {
            let Ok(mut stopwatch) = Stopwatch::start(timer, gremlin) else {
                return;
            };
            let mut latest = 0;
            for _ in 0..20 {
                let time = stopwatch.time(gremlin).unwrap_or(latest);
                assert!(time >= latest);
                latest = time;
            }
        });
    }
}
