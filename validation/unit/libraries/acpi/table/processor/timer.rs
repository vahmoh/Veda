// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the generic timer table: timers of the processor, timer blocks and watchdogs.

use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::table::processor::timer::{
    ExtendedTimers, FrameFlags, GenericTimers, GenericWatchdog, GenericWatchdogFlags,
    GlobalTimerFlags, NO_ADDRESS, PlatformTimer, TimerBlock, TimerFlags, TimerFrame,
    TimerInterrupt,
};
use acpi::table::system::header::Table;

use crate::{assert_revision, assert_table, encode, positions, seal, wire};

const fn interrupt(interrupt: u32) -> TimerInterrupt {
    TimerInterrupt {
        interrupt,
        flags: TimerFlags {
            is_edge_triggered: false,
            is_active_low: true,
            is_always_on: true,
        },
    }
}

fn processor_timers(count: u32, offset: u32) -> Vec<u8> {
    wire![
        u64::MAX,
        0_u32,
        29_u32,
        6_u32,
        30_u32,
        6_u32,
        27_u32,
        6_u32,
        26_u32,
        6_u32,
        u64::MAX,
        count,
        offset,
    ]
}

const PLAIN: ExtendedTimers<'static> = ExtendedTimers {
    read_address: NO_ADDRESS,
    guest_hypervisor: None,
    timers: List::new(&[]),
};

const fn timers(extended: Option<ExtendedTimers<'_>>) -> GenericTimers<'_> {
    GenericTimers {
        control_address: NO_ADDRESS,
        flags: GlobalTimerFlags {
            has_control_block: false,
            is_edge_triggered: false,
        },
        secure: interrupt(29),
        non_secure: interrupt(30),
        guest: interrupt(27),
        hypervisor: interrupt(26),
        extended,
    }
}

#[test]
fn processor_timers_may_stand_alone() {
    let expected = timers(Some(PLAIN));
    assert_table(&expected, &seal(*b"GTDT", 3, &processor_timers(0, 0)));
    let expected = timers(Some(ExtendedTimers {
        guest_hypervisor: Some(interrupt(28)),
        ..PLAIN
    }));
    let content = wire![processor_timers(0, 0), 28_u32, 6_u32];
    assert_table(&expected, &seal(*b"GTDT", 3, &content));
}

#[test]
fn the_first_revision_ends_with_the_processor_timers() {
    let expected = GenericTimers {
        control_address: 0x2A43_0000,
        flags: GlobalTimerFlags {
            has_control_block: true,
            is_edge_triggered: true,
        },
        ..timers(None)
    };
    let interrupts = &processor_timers(0, 0)[12..44];
    let bytes = seal(*b"GTDT", 1, &wire![0x2A43_0000_u64, 3_u32, interrupts]);
    assert_eq!(bytes.len(), 80);
    assert_revision(1, &expected, &bytes);
}

#[test]
fn the_control_block_is_found_in_every_revision() {
    let present = GlobalTimerFlags {
        has_control_block: true,
        is_edge_triggered: false,
    };
    let absent = GlobalTimerFlags {
        has_control_block: false,
        is_edge_triggered: true,
    };
    for (extended, flags, control_address, expected) in [
        (None, present, 0x1000, Some(0x1000)),
        (None, present, NO_ADDRESS, None),
        (None, absent, 0x1000, None),
        (Some(PLAIN), present, 0x1000, Some(0x1000)),
        (Some(PLAIN), absent, 0x1000, Some(0x1000)),
        (Some(PLAIN), present, NO_ADDRESS, None),
        (Some(PLAIN), absent, 0, Some(0)),
    ] {
        let timers = GenericTimers {
            control_address,
            flags,
            ..timers(extended)
        };
        assert_eq!(timers.control_block(), expected, "{timers:?}");
    }
    assert_eq!(GenericTimers::default().control_block(), None);
    assert!(GenericTimers::default().extended.is_some());
}

#[test]
fn platform_timers_follow_the_processor_timers() {
    let frames = [
        TimerFrame {
            number: 1,
            address: 2,
            user_address: NO_ADDRESS,
            physical: interrupt(3),
            guest: TimerInterrupt::default(),
            flags: FrameFlags {
                is_secure: true,
                is_always_on: false,
            },
        },
        TimerFrame::default(),
    ];
    let platform = [
        PlatformTimer::Block(TimerBlock {
            address: 0x2A81_0000,
            frames: List::new(&frames),
        }),
        PlatformTimer::Watchdog(GenericWatchdog {
            refresh_address: 0x2A45_0000,
            control_address: 0x2A44_0000,
            interrupt: 59,
            flags: GenericWatchdogFlags {
                is_edge_triggered: true,
                is_active_low: false,
                is_secure: true,
            },
        }),
    ];
    let structures = wire![
        [0_u8, 100, 0, 0],
        0x2A81_0000_u64,
        2_u32,
        20_u32,
        [1_u8, 0, 0, 0],
        2_u64,
        u64::MAX,
        3_u32,
        6_u32,
        0_u32,
        0_u32,
        1_u32,
        [0_u8, 0, 0, 0],
        0_u64,
        u64::MAX,
        [0_u8; 20],
        [1_u8, 28, 0, 0],
        0x2A45_0000_u64,
        0x2A44_0000_u64,
        59_u32,
        5_u32,
    ];
    let extended = ExtendedTimers {
        timers: List::new(&platform),
        ..PLAIN
    };
    let content = wire![processor_timers(2, 96), structures];
    let expected = timers(Some(extended));
    assert_table(&expected, &seal(*b"GTDT", 3, &content));
    let content = wire![processor_timers(2, 104), 28_u32, 6_u32, structures];
    let expected = timers(Some(ExtendedTimers {
        guest_hypervisor: Some(interrupt(28)),
        ..extended
    }));
    assert_table(&expected, &seal(*b"GTDT", 3, &content));
}

#[test]
fn frames_outside_their_block_are_refused() {
    let structures = wire![[0_u8, 20, 0, 0], 0_u64, 1_u32, 20_u32, [0_u8; 40]];
    let content = wire![processor_timers(1, 96), structures];
    let bytes = seal(*b"GTDT", 3, &content);
    let table = Table::<GenericTimers<'_>>::parse(&bytes).unwrap();
    let extended = table.content.extended.unwrap();
    let timer = extended.timers.iter().next().unwrap();
    assert_eq!(timer, Err(Error::UnexpectedEnd { position: 116 }));
    assert_eq!(encode(&table), bytes);
}

#[test]
fn every_field_has_its_place() {
    positions! {
        GlobalTimerFlags {
            has_control_block = 0,
            is_edge_triggered = 1,
        }
        FrameFlags {
            is_secure = 0,
            is_always_on = 1,
        }
    }
}
