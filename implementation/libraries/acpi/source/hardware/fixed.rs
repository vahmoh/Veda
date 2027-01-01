// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The fixed hardware: events, control, the switch between modes, sleep registers and reset.

use crate::foundation::address::GenericAddress;
use crate::foundation::bits::{Bits, bits};
use crate::foundation::error::{Error, Result};
use crate::foundation::platform::{Location, MICROSECONDS_PER_MILLISECOND, Platform, Width, wait};
use crate::hardware::register::{Register, locate};
use crate::table::system::fixed::{ExtendedBlocks, FixedDescription};

const SHORTEST_EVENT_BLOCK: u8 = 4;
const SWITCH_TIMEOUT: u64 = 3_000 * MICROSECONDS_PER_MILLISECOND;

const EXPRESS_WAKE: u64 = 1 << 14;
const ENABLE_BITS: u64 = 0x0721;
const EVENT_BITS: u64 = 0xC731;

const IS_ENABLED: u64 = 1;
const RELOADS_ON_BUS_MASTER: u64 = 1 << 1;
const RELEASES_GLOBAL_LOCK: u64 = 1 << 2;
const SLEEP_KIND: u64 = 0x1C00;
const SLEEP_KIND_SHIFT: u32 = 10;
const SLEEPS: u64 = 1 << 13;

const DISABLES_ARBITRATION: u64 = 1;

const REDUCED_SLEEP_KIND_SHIFT: u32 = 2;
const REDUCED_SLEEPS: u64 = 1 << 5;
const REDUCED_WAKE: u64 = 1 << 7;

bits! {
    pub struct FixedEvents: u16 {
        timer: bool = 0,
        bus_master: bool = 4,
        global_lock: bool = 5,
        power_button: bool = 8,
        sleep_button: bool = 9,
        clock: bool = 10,
        express_wake: bool = 14,
        wake: bool = 15,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Request {
    Hibernate,
    TakePerformanceControl,
    TakeIdleControl,
}

#[derive(Clone, Copy, Debug, Default)]
struct Pair([Option<Register>; 2]);

impl Pair {
    fn new(blocks: [Option<Location>; 2], distance: u64) -> Self {
        Self(blocks.map(|block| {
            let location = block?.advanced(distance)?;
            Some(Register::at(location, Width::Word))
        }))
    }

    fn is_absent(&self) -> bool {
        self.0.iter().all(Option::is_none)
    }

    fn read(&self, platform: &mut dyn Platform) -> Result<u64> {
        let mut value = 0;
        for register in self.0.iter().flatten() {
            value |= register.read(platform)?;
        }
        Ok(value)
    }

    fn write(&self, platform: &mut dyn Platform, value: u64) -> Result<()> {
        for register in self.0.iter().flatten() {
            register.write(platform, value)?;
        }
        Ok(())
    }

    fn update(&self, platform: &mut dyn Platform, mask: u64, value: u64) -> Result<()> {
        for register in self.0.iter().flatten() {
            register.update(platform, mask, value)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FixedHardware {
    status: Pair,
    enable: Pair,
    control: Pair,
    auxiliary_control: Option<Register>,
    command: Option<Register>,
    enable_command: u8,
    disable_command: u8,
    hibernate_command: u8,
    performance_command: u8,
    idle_command: u8,
    reset: Option<(Register, u8)>,
    sleep_control: Option<Register>,
    sleep_status: Option<Register>,
    is_reduced: bool,
    has_express_wake: bool,
}

impl FixedHardware {
    #[must_use]
    pub fn new(description: &FixedDescription) -> Self {
        let description = description.effective();
        let features = description.features;
        let locate = |choose: fn(&ExtendedBlocks) -> GenericAddress, legacy: u32| {
            block(description.extended.as_ref().map(choose), legacy)
        };
        let events = [
            locate(|blocks| blocks.first_event, description.first_event_block),
            locate(|blocks| blocks.second_event, description.second_event_block),
        ];
        let controls = [
            locate(
                |blocks| blocks.first_control,
                description.first_control_block,
            ),
            locate(
                |blocks| blocks.second_control,
                description.second_control_block,
            ),
        ];
        let auxiliary_control = locate(
            |blocks| blocks.auxiliary_control,
            description.auxiliary_control_block,
        );
        let half = description.event_length.max(SHORTEST_EVENT_BLOCK) / 2;
        let byte = |location| Register::at(location, Width::Byte);
        let command = locate(|_| GenericAddress::ABSENT, description.command_port);
        let reset = description
            .reset_register
            .filter(|_| features.has_reset_register);
        let sleep = |address: Option<GenericAddress>| {
            address
                .filter(GenericAddress::is_present)
                .and_then(|address| self::locate(&address).ok())
                .map(byte)
        };
        Self {
            status: Pair::new(events, 0),
            enable: Pair::new(events, half.into()),
            control: Pair::new(controls, 0),
            auxiliary_control: auxiliary_control.map(byte),
            command: command.map(byte),
            enable_command: description.enable_command,
            disable_command: description.disable_command,
            hibernate_command: description.hibernate_command,
            performance_command: description.performance_command,
            idle_command: description.idle_command,
            reset: reset
                .and_then(|address| self::locate(&address).ok())
                .map(|location| (byte(location), description.reset_value.unwrap_or_default())),
            sleep_control: sleep(description.sleep_control),
            sleep_status: sleep(description.sleep_status),
            is_reduced: features.is_hardware_reduced,
            has_express_wake: features.has_express_wake,
        }
    }

    #[must_use]
    pub const fn is_reduced(&self) -> bool {
        self.is_reduced
    }

    pub fn is_enabled(&self, platform: &mut dyn Platform) -> Result<bool> {
        if self.command.is_none() {
            return Ok(true);
        }
        Ok(self.control.read(platform)? & IS_ENABLED != 0)
    }

    pub fn enable(&self, platform: &mut dyn Platform) -> Result<()> {
        self.switch(platform, self.enable_command, true)
    }

    pub fn disable(&self, platform: &mut dyn Platform) -> Result<()> {
        self.switch(platform, self.disable_command, false)
    }

    fn switch(&self, platform: &mut dyn Platform, command: u8, is_enabled: bool) -> Result<()> {
        if self.is_enabled(platform)? == is_enabled {
            return Ok(());
        }
        if self.enable_command == self.disable_command {
            return Err(Error::Unsupported);
        }
        let port = self.command.ok_or(Error::Unsupported)?;
        port.write(platform, command.into())?;
        wait(platform, SWITCH_TIMEOUT, |platform| {
            Ok(self.is_enabled(platform)? == is_enabled)
        })
    }

    pub fn request(&self, platform: &mut dyn Platform, request: Request) -> Result<()> {
        let command = match request {
            Request::Hibernate => self.hibernate_command,
            Request::TakePerformanceControl => self.performance_command,
            Request::TakeIdleControl => self.idle_command,
        };
        let port = self.command.filter(|_| command != 0);
        port.ok_or(Error::Unsupported)?
            .write(platform, command.into())
    }

    pub fn events(&self, platform: &mut dyn Platform) -> Result<FixedEvents> {
        self.status.read(platform).map(FixedEvents::unpack)
    }

    pub fn clear_events(&self, platform: &mut dyn Platform, events: FixedEvents) -> Result<()> {
        self.status.write(platform, events.pack()? & EVENT_BITS)
    }

    pub fn enabled_events(&self, platform: &mut dyn Platform) -> Result<FixedEvents> {
        let enabled = self.enable.read(platform)?;
        let is_waking = self.has_express_wake && enabled & EXPRESS_WAKE == 0;
        Ok(FixedEvents {
            express_wake: is_waking,
            ..FixedEvents::unpack(enabled & ENABLE_BITS)
        })
    }

    pub fn set_enabled_events(
        &self,
        platform: &mut dyn Platform,
        events: FixedEvents,
    ) -> Result<()> {
        let mut mask = ENABLE_BITS;
        let mut value = events.pack()? & ENABLE_BITS;
        if self.has_express_wake {
            mask |= EXPRESS_WAKE;
            value |= if events.express_wake { 0 } else { EXPRESS_WAKE };
        }
        self.enable.update(platform, mask, value)
    }

    pub fn take_events(&self, platform: &mut dyn Platform) -> Result<FixedEvents> {
        let active = self.status.read(platform)? & self.enable.read(platform)? & ENABLE_BITS;
        if active != 0 {
            self.status.write(platform, active)?;
        }
        Ok(FixedEvents::unpack(active))
    }

    pub fn release_global_lock(&self, platform: &mut dyn Platform) -> Result<()> {
        self.control
            .update(platform, RELEASES_GLOBAL_LOCK, RELEASES_GLOBAL_LOCK)
    }

    pub fn reload_on_bus_master(&self, platform: &mut dyn Platform, reloads: bool) -> Result<()> {
        let value = if reloads { RELOADS_ON_BUS_MASTER } else { 0 };
        self.control.update(platform, RELOADS_ON_BUS_MASTER, value)
    }

    pub fn allow_arbitration(&self, platform: &mut dyn Platform, allows: bool) -> Result<()> {
        let register = self.auxiliary_control.ok_or(Error::Unsupported)?;
        let value = if allows { 0 } else { DISABLES_ARBITRATION };
        register.update(platform, DISABLES_ARBITRATION, value)
    }

    pub fn reset(&self, platform: &mut dyn Platform) -> Result<()> {
        let (register, value) = self.reset.ok_or(Error::Unsupported)?;
        register.write(platform, value.into())
    }

    pub fn select_sleep(&self, platform: &mut dyn Platform, kinds: [u8; 2]) -> Result<()> {
        self.write_sleep(platform, kinds, false)
    }

    pub fn start_sleep(&self, platform: &mut dyn Platform, kinds: [u8; 2]) -> Result<()> {
        self.write_sleep(platform, kinds, true)
    }

    fn write_sleep(
        &self,
        platform: &mut dyn Platform,
        kinds: [u8; 2],
        is_starting: bool,
    ) -> Result<()> {
        if self.is_reduced {
            let register = self.sleep_control.ok_or(Error::Unsupported)?;
            let [kind, _] = kinds.map(u64::from);
            let kind = (kind & 7).wrapping_shl(REDUCED_SLEEP_KIND_SHIFT);
            let start = if is_starting { REDUCED_SLEEPS } else { 0 };
            return register.write(platform, kind | start);
        }
        if self.control.is_absent() {
            return Err(Error::Unsupported);
        }
        for (register, kind) in self.control.0.iter().zip(kinds) {
            if let Some(register) = register {
                let kind = u64::from(kind).wrapping_shl(SLEEP_KIND_SHIFT) & SLEEP_KIND;
                let start = if is_starting { SLEEPS } else { 0 };
                register.update(platform, SLEEP_KIND | SLEEPS, kind | start)?;
            }
        }
        Ok(())
    }

    pub fn has_woken(&self, platform: &mut dyn Platform) -> Result<bool> {
        if self.is_reduced {
            let register = self.sleep_status.ok_or(Error::Unsupported)?;
            return Ok(register.read(platform)? & REDUCED_WAKE != 0);
        }
        Ok(self.events(platform)?.wake)
    }

    pub fn clear_wake(&self, platform: &mut dyn Platform) -> Result<()> {
        if self.is_reduced {
            let register = self.sleep_status.ok_or(Error::Unsupported)?;
            return register.write(platform, REDUCED_WAKE);
        }
        let wake = FixedEvents {
            wake: true,
            ..FixedEvents::default()
        };
        self.clear_events(platform, wake)
    }
}

pub(crate) fn block(extended: Option<GenericAddress>, legacy: u32) -> Option<Location> {
    extended
        .filter(GenericAddress::is_present)
        .and_then(|address| locate(&address).ok())
        .or_else(|| {
            (legacy != 0).then_some(Location::Port {
                address: legacy.into(),
            })
        })
}
