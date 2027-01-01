// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of processor register blocks: throttling and entry into idle states.

use acpi::foundation::error::Error;
use acpi::foundation::platform::Location;
use acpi::hardware::processor::ProcessorBlock;
use acpi::table::system::fixed::{ExtendedBlocks, FixedDescription};

use crate::machine::host::{Gremlin, Simulator};

fn description(duty_offset: u8, duty_width: u8) -> FixedDescription {
    FixedDescription {
        duty_offset,
        duty_width,
        second_idle_latency: 100,
        third_idle_latency: 1000,
        extended: Some(ExtendedBlocks::default()),
        ..FixedDescription::default()
    }
}

#[test]
fn duties_are_set_and_removed() {
    let mut host = Simulator::default();
    *host.port(0x410) = 0x8000_0001;
    let block = ProcessorBlock::new(&description(1, 3), 0x410, 6).unwrap();
    assert_eq!(block.duty_steps(), 8);
    assert_eq!(block.duty(&mut host), Ok(None));
    block.throttle(&mut host, Some(5)).unwrap();
    assert_eq!(*host.port(0x410), 0x8000_0001 | 5 << 1 | 1 << 4);
    assert_eq!(block.duty(&mut host), Ok(Some(5)));
    block.throttle(&mut host, None).unwrap();
    assert_eq!(*host.port(0x410), 0x8000_0001 | 5 << 1);
    for duty in [0, 8, u32::MAX] {
        let outcome = block.throttle(&mut host, Some(duty));
        assert_eq!(outcome, Err(Error::ValueOutOfRange));
    }
}

#[test]
fn unusable_duties_are_refused() {
    let mut host = Simulator::default();
    for (offset, width) in [(1, 0), (2, 3), (0, 32), (30, 3), (0, 5), (200, 200)] {
        let block = ProcessorBlock::new(&description(offset, width), 0x410, 6).unwrap();
        assert_eq!(block.duty_steps(), 1, "{offset} {width}");
        assert_eq!(block.duty(&mut host), Err(Error::Unsupported));
    }
    let low = ProcessorBlock::new(&description(0, 4), 0x410, 6).unwrap();
    low.throttle(&mut host, Some(10)).unwrap();
    assert_eq!(*host.port(0x410), 0x1A);
    let high = ProcessorBlock::new(&description(5, 27), 0x410, 6).unwrap();
    assert_eq!(high.duty_steps(), 1 << 27);
    let short = ProcessorBlock::new(&description(1, 3), 0x410, 3).unwrap();
    assert_eq!(short.throttle(&mut host, None), Err(Error::Unsupported));
    let enough = ProcessorBlock::new(&description(1, 3), 0x410, 4).unwrap();
    assert_eq!(enough.throttle(&mut host, Some(7)), Ok(()));
}

#[test]
fn idle_states_are_entered_by_reading() {
    let mut host = Simulator {
        is_recording: true,
        ..Simulator::default()
    };
    let block = ProcessorBlock::new(&description(0, 0), 0x410, 6).unwrap();
    block.enter_second_level(&mut host).unwrap();
    block.enter_third_level(&mut host).unwrap();
    let read = |address| format!("read {:?} Byte = 0x0", Location::Port { address });
    assert_eq!(host.journal, [read(0x414), read(0x415)]);
    let slow = FixedDescription {
        second_idle_latency: 101,
        third_idle_latency: 1001,
        ..FixedDescription::default()
    };
    let slow = ProcessorBlock::new(&slow, 0x410, 6).unwrap();
    assert_eq!(slow.enter_second_level(&mut host), Err(Error::Unsupported));
    assert_eq!(slow.enter_third_level(&mut host), Err(Error::Unsupported));
    let short = ProcessorBlock::new(&description(0, 0), 0x410, 5).unwrap();
    assert_eq!(short.enter_second_level(&mut host), Ok(()));
    assert_eq!(short.enter_third_level(&mut host), Err(Error::Unsupported));
}

#[test]
fn processors_without_a_block_are_refused() {
    for (address, length) in [(0, 6), (0x410, 0)] {
        let outcome = ProcessorBlock::new(&description(1, 3), address, length);
        assert_eq!(outcome.unwrap_err(), Error::Unsupported);
    }
}

#[test]
fn reduced_hardware_neither_throttles_nor_idles_through_registers() {
    let mut host = Simulator::default();
    let mut description = description(1, 3);
    description.features.is_hardware_reduced = true;
    let block = ProcessorBlock::new(&description, 0x410, 6).unwrap();
    assert_eq!(block.duty(&mut host), Err(Error::Unsupported));
    assert_eq!(block.enter_second_level(&mut host), Err(Error::Unsupported));
    assert_eq!(block.enter_third_level(&mut host), Err(Error::Unsupported));
}

#[test]
fn gremlins_cannot_break_a_processor_block() {
    let block = ProcessorBlock::new(&description(1, 3), 0x810, 6).unwrap();
    Gremlin::torment(|gremlin| {
        if let Ok(duty) = block.duty(gremlin) {
            let is_refused = block.throttle(gremlin, duty) == Err(Error::ValueOutOfRange);
            assert_eq!(is_refused, duty == Some(0), "{duty:?}");
        }
        block.enter_second_level(gremlin).ok();
        block.enter_third_level(gremlin).ok();
    });
}
