// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The embedded controller: a small processor with registers and queries behind two ports.

use crate::foundation::bits::bits;
use crate::foundation::error::{Error, Result};
use crate::foundation::name::Segment;
use crate::foundation::platform::{Location, MICROSECONDS_PER_MILLISECOND, Platform, Width, wait};
use crate::hardware::event::handle;
use crate::hardware::register::{Register, locate};
use crate::machine::host::Host;
use crate::machine::namespace::Node;
use crate::machine::state::Machine;
use crate::table::device::embedded::EmbeddedControllerBoot;

const READ: u8 = 0x80;
const WRITE: u8 = 0x81;
const BEGIN_BURST: u8 = 0x82;
const END_BURST: u8 = 0x83;
const QUERY: u8 = 0x84;
const BURST_ACKNOWLEDGEMENT: u8 = 0x90;

const TIMEOUT: u64 = 500 * MICROSECONDS_PER_MILLISECOND;

bits! {
    pub struct ControllerStatus: u8 {
        has_output: bool = 0,
        has_input: bool = 1,
        was_command: bool = 3,
        is_bursting: bool = 4,
        has_event: bool = 5,
        has_management_event: bool = 6,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct EmbeddedController {
    command: Register,
    data: Register,
}

impl EmbeddedController {
    #[must_use]
    pub const fn new(command: Location, data: Location) -> Self {
        Self {
            command: Register::at(command, Width::Byte),
            data: Register::at(data, Width::Byte),
        }
    }

    pub fn from_table(table: &EmbeddedControllerBoot<'_>) -> Result<Self> {
        Ok(Self::new(locate(&table.control)?, locate(&table.data)?))
    }

    pub fn status(&self, platform: &mut dyn Platform) -> Result<ControllerStatus> {
        read_byte(self.command, platform).map(ControllerStatus::from_bits)
    }

    pub fn read(&self, platform: &mut dyn Platform, address: u8) -> Result<u8> {
        self.send(platform, self.command, READ)?;
        self.send(platform, self.data, address)?;
        self.receive(platform)
    }

    pub fn write(&self, platform: &mut dyn Platform, address: u8, value: u8) -> Result<()> {
        self.send(platform, self.command, WRITE)?;
        self.send(platform, self.data, address)?;
        self.send(platform, self.data, value)?;
        self.wait_for_input(platform).map(drop)
    }

    pub fn query(&self, platform: &mut dyn Platform) -> Result<Option<u8>> {
        self.send(platform, self.command, QUERY)?;
        let query = self.receive(platform)?;
        Ok((query != 0).then_some(query))
    }

    pub fn begin_burst(&self, platform: &mut dyn Platform) -> Result<()> {
        self.send(platform, self.command, BEGIN_BURST)?;
        if self.receive(platform)? == BURST_ACKNOWLEDGEMENT {
            Ok(())
        } else {
            Err(Error::DeviceFailure)
        }
    }

    pub fn end_burst(&self, platform: &mut dyn Platform) -> Result<()> {
        self.send(platform, self.command, END_BURST)?;
        self.wait_until(platform, |status| !status.is_bursting)
            .map(drop)
    }

    pub fn service(
        &self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        device: Node,
    ) -> Result<()> {
        let mut outcome = Ok(());
        for _ in 0..=u8::MAX {
            if !self.status(host)?.has_event {
                break;
            }
            let Some(query) = self.query(host)? else {
                break;
            };
            let method = machine.child(device, Segment::numbered(b'Q', query));
            if let Some(method) = method {
                let result = handle(machine, host, method, &[]);
                outcome = outcome.and(result);
            }
        }
        outcome
    }

    fn send(&self, platform: &mut dyn Platform, register: Register, value: u8) -> Result<()> {
        if self.wait_for_input(platform)?.has_output {
            read_byte(self.data, platform)?;
        }
        register.write(platform, value.into())
    }

    fn receive(&self, platform: &mut dyn Platform) -> Result<u8> {
        self.wait_until(platform, |status| status.has_output)?;
        read_byte(self.data, platform)
    }

    fn wait_for_input(&self, platform: &mut dyn Platform) -> Result<ControllerStatus> {
        self.wait_until(platform, |status| !status.has_input)
    }

    fn wait_until(
        &self,
        platform: &mut dyn Platform,
        is_ready: impl Fn(ControllerStatus) -> bool,
    ) -> Result<ControllerStatus> {
        let mut status = ControllerStatus::default();
        wait(platform, TIMEOUT, |platform| {
            status = self.status(platform)?;
            Ok(is_ready(status))
        })?;
        Ok(status)
    }
}

fn read_byte(register: Register, platform: &mut dyn Platform) -> Result<u8> {
    let [value, ..] = register.read(platform)?.to_le_bytes();
    Ok(value)
}
