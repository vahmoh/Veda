// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The mailboxes that hand waiting processors to the operating system and take them back.

use crate::foundation::error::{Error, Result};
use crate::foundation::platform::{Location, MICROSECONDS_PER_MILLISECOND, Platform, Width, wait};
use crate::table::processor::interrupt::{GenericProcessor, MultiprocessorWakeup, WakeupCommand};

const TARGET: u64 = 4;
const VECTOR: u64 = 8;
const LENGTH: u64 = 16;
const TIMEOUT: u64 = 1_000 * MICROSECONDS_PER_MILLISECOND;
const NOBODY: u64 = 0xFFFF_FFFF;

#[derive(Clone, Copy, Debug)]
struct Mailbox {
    address: u64,
}

impl Mailbox {
    const fn new(address: u64) -> Result<Self> {
        if address == 0 || address.checked_add(LENGTH).is_none() {
            return Err(Error::Unsupported);
        }
        Ok(Self { address })
    }

    fn read(self, platform: &mut dyn Platform, position: u64, width: Width) -> Result<u64> {
        let address = self.address.wrapping_add(position);
        platform.read(Location::Memory { address }, width)
    }

    fn write(
        self,
        platform: &mut dyn Platform,
        position: u64,
        width: Width,
        value: u64,
    ) -> Result<()> {
        let address = self.address.wrapping_add(position);
        platform.write(Location::Memory { address }, width, value)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct WakeupChannel(Mailbox);

impl WakeupChannel {
    pub fn new(wakeup: &MultiprocessorWakeup) -> Result<Self> {
        Mailbox::new(wakeup.mailbox_address).map(Self)
    }

    pub fn wake(&self, platform: &mut dyn Platform, controller: u32, vector: u64) -> Result<()> {
        self.await_silence(platform)?;
        self.0.write(platform, VECTOR, Width::QuadWord, vector)?;
        self.command(platform, controller, WakeupCommand::WakeUp)
    }

    pub fn confirm_return(&self, platform: &mut dyn Platform, controller: u32) -> Result<()> {
        self.await_silence(platform)?;
        self.command(platform, controller, WakeupCommand::Test)
    }

    fn command(
        self,
        platform: &mut dyn Platform,
        controller: u32,
        command: WakeupCommand,
    ) -> Result<()> {
        let target = controller.into();
        let command = u16::from(command).into();
        self.0.write(platform, TARGET, Width::DoubleWord, target)?;
        self.0.write(platform, 0, Width::Word, command)?;
        self.await_silence(platform)
    }

    fn await_silence(self, platform: &mut dyn Platform) -> Result<()> {
        wait(platform, TIMEOUT, |platform| {
            self.0
                .read(platform, 0, Width::Word)
                .map(|command| command == 0)
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ParkedProcessor {
    mailbox: Mailbox,
    interface: u32,
}

impl ParkedProcessor {
    pub fn new(processor: &GenericProcessor) -> Result<Self> {
        if processor.parking_version == 0 {
            return Err(Error::Unsupported);
        }
        Ok(Self {
            mailbox: Mailbox::new(processor.parked_address)?,
            interface: processor.interface,
        })
    }

    pub fn is_parked(&self, platform: &mut dyn Platform) -> Result<bool> {
        let interface = self.mailbox.read(platform, 0, Width::DoubleWord)?;
        Ok(interface == NOBODY)
    }

    pub fn release(&self, platform: &mut dyn Platform, vector: u64) -> Result<()> {
        if !self.is_parked(platform)? {
            return Err(Error::Pending);
        }
        let interface = self.interface.into();
        self.mailbox
            .write(platform, VECTOR, Width::QuadWord, vector)?;
        self.mailbox
            .write(platform, 0, Width::DoubleWord, interface)
    }

    pub fn has_departed(&self, platform: &mut dyn Platform) -> Result<bool> {
        let vector = self.mailbox.read(platform, VECTOR, Width::QuadWord)?;
        Ok(vector == 0)
    }
}
