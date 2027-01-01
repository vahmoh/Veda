// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Display adapters: the outputs they drive, their firmware image and their startup choice.

use crate::device::display::output::OutputIdentifier;
use crate::foundation::bits::{bits, choice, enumeration};
use crate::foundation::error::Result;
use crate::foundation::layout::{narrow, size};
use crate::foundation::slice;
use crate::machine::host::Host;
use crate::machine::query::interface;
use crate::machine::sequence::Sequence;
use crate::machine::state::Machine;

const LARGEST_READ: u32 = 4096;

enumeration! {
    pub enum SwitchingMode: u8 {
        SystemSwitches = 0,
        FirmwareSwitches = 1,
        Locked = 2,
        SystemSwitchesEvents = 3,
    }
}

bits! {
    pub struct SwitchingPolicy: u32 {
        mode: SwitchingMode = 0..=1,
        keeps_brightness: bool = 2,
    }
}

enumeration! {
    pub enum StartupDevice: u32 {
        Mainboard = 0,
        PeripheralBus = 1,
        GraphicsPort = 2,
        Express = 3,
    }
}

bits! {
    pub struct StartupOptions: u32 {
        has_mainboard: bool = 0,
        has_peripheral_bus: bool = 1,
        has_graphics_port: bool = 2,
        has_express: bool = 3,
    }
}

choice! {
    pub enum StartupOutcome {
        Success,
        Failure,
    }
}

interface! {
    pub struct DisplayAdapter {
        set_switching_policy(policy: SwitchingPolicy) = b"_DOS",
        outputs<'machine>() -> Sequence<'machine, OutputIdentifier> = b"_DOD",
        image<'machine>(offset: u32, length: u32) -> &'machine [u8] = b"_ROM",
        startup_device() -> StartupDevice = b"_GPD",
        set_startup_device(device: StartupDevice) -> StartupOutcome = b"_SPD",
        startup_options() -> StartupOptions = b"_VPO",
    }
}

impl DisplayAdapter {
    pub fn copy_image(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        memory: &mut [u8],
    ) -> Result<usize> {
        let mut copied = 0_usize;
        while let Some(rest) = memory.get_mut(copied..).filter(|rest| !rest.is_empty()) {
            let length = narrow(rest.len()).min(LARGEST_READ);
            let part = self.image(machine, host, narrow(copied), length)?;
            let part = part.unwrap_or_default();
            let count = part.len().min(rest.len());
            slice::copy(part, rest);
            copied = copied.saturating_add(count);
            if count < size(length) {
                break;
            }
        }
        Ok(copied)
    }
}
