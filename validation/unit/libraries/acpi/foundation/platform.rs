// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the platform defaults and of the arithmetic of access widths.

use acpi::foundation::address::AddressSpace;
use acpi::foundation::error::{Error, Result};
use acpi::foundation::platform::{
    CacheExtent, Function, Location, Platform, TICKS_PER_MICROSECOND, TICKS_PER_MILLISECOND, Width,
};

use crate::hardware::controller::controller;
use crate::machine::host::Pendulum;

struct Clock {
    now: u64,
    step: u64,
}

impl Platform for Clock {
    fn time(&mut self) -> u64 {
        self.now = self.now.wrapping_add(self.step);
        self.now
    }
}

#[test]
fn defaults_refuse_every_access() {
    let mut clock = Clock { now: 0, step: 1 };
    let location = Location::Port { address: 0x80 };
    assert_eq!(clock.read(location, Width::Byte), Err(Error::Unsupported));
    assert_eq!(
        clock.write(location, Width::Byte, 1),
        Err(Error::Unsupported)
    );
    clock.idle(100);
    clock.flush(CacheExtent::Everything);
    clock.flush(CacheExtent::Line { address: 0x40 });
}

#[test]
fn clocks_tick_ten_million_times_a_second() {
    assert_eq!(TICKS_PER_MICROSECOND, 10);
    assert_eq!(TICKS_PER_MILLISECOND, 10_000);
}

#[test]
fn stalls_wait_and_always_end() {
    let mut clock = Clock { now: 0, step: 3 };
    clock.stall(100);
    assert!((1000..1010).contains(&clock.now));
    let mut last = Clock {
        now: u64::MAX - 5,
        step: 1,
    };
    last.stall(1);
    assert_eq!(last.now, u64::MAX);
    last.stall(1);
    assert_eq!(last.now, 10);
}

struct Sluggish {
    looks: u64,
    pace: u64,
}

impl Platform for Sluggish {
    fn time(&mut self) -> u64 {
        self.looks += 1;
        self.looks / self.pace
    }
}

#[test]
fn clocks_are_trusted_as_long_as_they_move() {
    let looks = |microseconds, pace| {
        let mut clock = Sluggish { looks: 0, pace };
        clock.stall(microseconds);
        clock.looks
    };
    assert_eq!(looks(1, 200), 2_000);
    for (microseconds, patience) in [(1, 256), (2, 512), (u64::MAX, 1 << 20)] {
        assert_eq!(looks(microseconds, u64::MAX), patience + 1);
    }
}

#[test]
fn stalls_end_when_the_clock_swings_back_and_forth() {
    let mut pendulum = Pendulum::default();
    pendulum.stall(1);
    assert!((256..260).contains(&pendulum.swings));
}

#[derive(Default)]
struct Diary {
    now: u64,
    pauses: Vec<(char, u64)>,
}

impl Platform for Diary {
    fn read(&mut self, _: Location, _: Width) -> Result<u64> {
        Ok(0x02)
    }

    fn write(&mut self, _: Location, _: Width, _: u64) -> Result<()> {
        Ok(())
    }

    fn time(&mut self) -> u64 {
        self.now
    }

    fn stall(&mut self, microseconds: u64) {
        self.pauses.push(('S', microseconds));
        self.now += microseconds * 10;
    }

    fn idle(&mut self, until: u64) {
        self.pauses.push(('I', until - self.now));
        self.now = until;
    }
}

#[test]
fn waits_become_more_patient() {
    let mut diary = Diary::default();
    let outcome = controller().read(&mut diary, 0);
    assert_eq!(outcome, Err(Error::TimeExhausted));
    let (stalls, rests) = diary.pauses.split_at(7);
    assert_eq!(stalls, [1, 2, 4, 8, 16, 32, 64].map(|length| ('S', length)));
    assert_eq!(rests[..3], [1280, 2560, 5120].map(|length| ('I', length)));
    assert!(rests[3..].iter().all(|rest| *rest == ('I', 10_240)));
}

#[test]
fn widths_know_their_size() {
    let widths = [Width::Byte, Width::Word, Width::DoubleWord, Width::QuadWord];
    assert_eq!(widths.map(Width::bytes), [1, 2, 4, 8]);
    assert_eq!(widths.map(Width::bits), [8, 16, 32, 64]);
    assert_eq!(
        widths.map(Width::mask),
        [0xFF, 0xFFFF, 0xFFFF_FFFF, u64::MAX]
    );
    for bits in 0..=64 {
        let width = Width::covering(bits);
        assert!(width.bits() >= bits);
        assert!(width == Width::Byte || width.bits() / 2 < bits);
    }
    assert_eq!(Width::covering(u32::MAX), Width::QuadWord);
}

#[test]
fn widths_fit_addresses_and_lengths() {
    assert_eq!(Width::fitting(0, 8), Width::QuadWord);
    assert_eq!(Width::fitting(0, u64::MAX), Width::QuadWord);
    assert_eq!(Width::fitting(0, 7), Width::DoubleWord);
    assert_eq!(Width::fitting(4, 8), Width::DoubleWord);
    assert_eq!(Width::fitting(6, 8), Width::Word);
    assert_eq!(Width::fitting(7, 8), Width::Byte);
    assert_eq!(Width::fitting(8, 1), Width::Byte);
    assert_eq!(Width::fitting(8, 0), Width::Byte);
}

#[test]
fn locations_advance_until_their_space_ends() {
    let function = Function::default();
    let space = AddressSpace::GenericSerialBus;
    let last = u64::MAX;
    let cases = [
        (
            Location::Memory { address: 1 },
            Location::Memory { address: 3 },
        ),
        (Location::Port { address: 1 }, Location::Port { address: 3 }),
        (
            Location::Configuration {
                function,
                offset: 1,
            },
            Location::Configuration {
                function,
                offset: 3,
            },
        ),
        (
            Location::BaseAddressRegister {
                function,
                register: 0x10,
                offset: 1,
            },
            Location::BaseAddressRegister {
                function,
                register: 0x10,
                offset: 3,
            },
        ),
        (
            Location::EmbeddedController { address: 1 },
            Location::EmbeddedController { address: 3 },
        ),
        (
            Location::RealTimeClockMemory { address: 1 },
            Location::RealTimeClockMemory { address: 3 },
        ),
        (
            Location::FixedHardware { address: 1 },
            Location::FixedHardware { address: 3 },
        ),
        (
            Location::Other { space, address: 1 },
            Location::Other { space, address: 3 },
        ),
    ];
    for (start, end) in cases {
        assert_eq!(start.advanced(0), Some(start));
        assert_eq!(start.advanced(2), Some(end));
        assert_eq!(start.advanced(last), None);
    }
    let configuration = Location::Configuration {
        function,
        offset: 0,
    };
    assert!(configuration.advanced(0xFFFF).is_some());
    assert_eq!(configuration.advanced(0x1_0000), None);
}

#[test]
fn accesses_fit_when_they_end_inside_of_their_space() {
    let function = Function::default();
    let locations: [fn(u64) -> Location; 6] = [
        |address| Location::Memory { address },
        |address| Location::Port { address },
        |address| Location::EmbeddedController { address },
        |address| Location::RealTimeClockMemory { address },
        |address| Location::Other {
            space: AddressSpace::GenericSerialBus,
            address,
        },
        |offset| Location::BaseAddressRegister {
            function: Function::default(),
            register: 0x10,
            offset,
        },
    ];
    for locate in locations {
        for (width, last) in [
            (Width::Word, u64::MAX - 1),
            (Width::DoubleWord, u64::MAX - 3),
            (Width::QuadWord, u64::MAX - 7),
        ] {
            assert!(locate(0).fits(width));
            assert!(locate(u64::MAX).fits(Width::Byte));
            assert!(locate(last).fits(width), "{:?}", locate(last));
            assert!(!locate(last + 1).fits(width), "{:?}", locate(last));
        }
    }
    let register = |offset| Location::Configuration { function, offset };
    assert!(register(0xFF8).fits(Width::QuadWord));
    assert!(register(0xFFF).fits(Width::Byte));
    for (offset, width) in [
        (0xFFF, Width::Word),
        (0x1000, Width::Byte),
        (u16::MAX, Width::QuadWord),
    ] {
        assert!(!register(offset).fits(width));
    }
    let special = Location::FixedHardware { address: u64::MAX };
    assert!(special.fits(Width::QuadWord));
}

#[test]
fn functions_are_found_by_their_address() {
    let bus = Function {
        segment: 1,
        bus: 2,
        ..Function::default()
    };
    let last = Function {
        device: 31,
        function: 7,
        ..bus
    };
    assert_eq!(bus.at(0), Ok(bus));
    assert_eq!(bus.at(0x001F_0007), Ok(last));
    assert_eq!(last.at(0x0000_FFFF), Ok(bus));
    for address in [8, 0x100, 0x0020_0000, 0x0100_0000, 1 << 32, u64::MAX] {
        assert_eq!(bus.at(address), Err(Error::ValueOutOfRange), "{address:#X}");
    }
}
