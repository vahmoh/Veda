// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of event sources: fixed events, events of a block device and handlers for interrupts.

use acpi::bytecode::assembly::Package;
use acpi::device::Device;
use acpi::device::platform::event::{
    BlockEvent, EmbeddedControllerDevice, EventSource, GenericEventDevice,
};
use acpi::machine::shape::Named;

use crate::{answers, declares, name, path, print_terms, recording};

#[test]
fn events_come_from_registers_or_blocks() {
    answers! {
        EmbeddedControllerDevice, name("_GPE", 0x17_u8),
        event_source() => EventSource::Fixed(0x17),
    }
    let block = path("\\DEV1");
    answers! {
        EmbeddedControllerDevice, name("_GPE", Package((block, 3_u8))), |block|
        event_source() => EventSource::Block(BlockEvent {
            block,
            event: 3,
        }),
    }
    answers! {
        GenericEventDevice, recording("_EVT", 1, 0_u8),
        handle_interrupt(0x123) => (); "0x123",
    }
    answers! {
        Device, name("_SWS", 0xFFFF_FFFF_u32),
        wake_source() => None,
    }
    declares! {
        EventSource<'_>: EventSource::Fixed(0x6D),
    }
    let source = EventSource::Block(BlockEvent {
        block: Named::Path(block),
        event: 3,
    });
    let text = print_terms(&name("_GPE", source));
    assert_eq!(text, "Name (_GPE, Package () {\\DEV1, 3})");
}
