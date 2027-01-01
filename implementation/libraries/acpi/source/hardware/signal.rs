// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Events signaled by pins or by interrupts of their own, handled by methods of a device.

use crate::foundation::error::{Error, Result};
use crate::foundation::name::Segment;
use crate::hardware::event::{find_handler, handle};
use crate::machine::host::Host;
use crate::machine::namespace::Node;
use crate::machine::object::Object;
use crate::machine::state::Machine;
use crate::resource::interrupt::Trigger;

const EVENT: Segment = Segment::literal(*b"_EVT");

pub fn service_pin(
    machine: &mut Machine<'_>,
    host: &mut dyn Host,
    controller: Node,
    pin: u16,
    trigger: Trigger,
) -> Result<()> {
    let handler = u8::try_from(pin)
        .ok()
        .and_then(|event| find_handler(machine, controller, event))
        .filter(|handler| handler.trigger == trigger);
    match handler {
        Some(handler) => handle(machine, host, handler.method, &[]),
        None => service_interrupt(machine, host, controller, pin.into()),
    }
}

pub fn service_interrupt(
    machine: &mut Machine<'_>,
    host: &mut dyn Host,
    device: Node,
    interrupt: u32,
) -> Result<()> {
    let method = machine.child(device, EVENT).ok_or(Error::UndefinedName)?;
    handle(machine, host, method, &[Object::Integer(interrupt.into())])
}
