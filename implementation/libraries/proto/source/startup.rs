// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What programs of the system's are started with, as the program that
//! starts each and the program itself agree: the roles of the handles it
//! gets (`abi::startup::role::USER` and above, which the POSIX layer hands
//! to a program on the standard library), and what its exit code says. One
//! definition for both sides.

use abi::startup::role::USER;

/// What `init` hands the device manager (`device-manager`): the hardware it
/// shares out among drivers.
pub mod device_manager {
    use super::USER;

    /// The I/O ports.
    pub const IOPORT_RESOURCE: u32 = USER + 1;
    /// The interrupts.
    pub const IRQ_RESOURCE: u32 = USER + 2;
    /// The physical memory of devices (MMIO).
    pub const MMIO_RESOURCE: u32 = USER + 3;
    /// Memory devices reach (DMA).
    pub const DMA_RESOURCE: u32 = USER + 4;
    /// Virtual machines, for the driver VM.
    pub const HYPERVISOR_RESOURCE: u32 = USER + 5;
    /// PCI functions: their MSIs, and giving them to virtual machines.
    pub const PCI_RESOURCE: u32 = USER + 6;
}

/// What the launcher hands an application the agent starts in the
/// background (`launcher::launch_headless`), which `ui` takes as the
/// application starts.
pub mod application {
    /// The window system's token (`display::headless_token`), an event,
    /// that the application presents to it before it makes a window
    /// (`display::run_headless`): its windows are then headless. Far above
    /// the roles programs give their own helpers (`USER` and the few after
    /// it), which no application is started with.
    pub const HEADLESS: u32 = super::USER + 0x100;
}

/// What `init` hands the system's tests (`systest`), if the kernel command
/// line asks for them.
pub mod systest {
    /// Virtual machines.
    pub const HYPERVISOR_RESOURCE: u32 = super::USER + 1;
}

/// What the device manager hands a driver it starts.
pub mod driver {
    /// The `pcidev` channel of the driver's device ([`crate::pci`]).
    pub const PCIDEV: u32 = super::USER + 10;
}

/// What the device manager hands the driver VM's monitor
/// (`driver-virtual-machine`), and what the monitor's exit code tells it.
pub mod driver_virtual_machine {
    use super::USER;

    /// Virtual machines.
    pub const HYPERVISOR_RESOURCE: u32 = USER + 1;
    /// The `pcidev` channels of the guest's PCI functions, one each.
    pub const DEVICE: u32 = USER + 2;
    /// On AMD64, the PC's keyboard controller, if the guest gets it: its
    /// data port, its command port, its keyboard's interrupt and its
    /// mouse's.
    pub const I8042_DATA: u32 = USER + 3;
    pub const I8042_COMMAND: u32 = USER + 4;
    pub const I8042_KEYBOARD: u32 = USER + 5;
    pub const I8042_MOUSE: u32 = USER + 6;
    /// The PC's firmware variables, if it has some.
    pub const VARIABLES: u32 = USER + 7;

    /// The picture the firmware left on the screen, as the monitor is told
    /// of it where the screen is on a card its guest gets
    /// (`framebuffer=0xc0000000,1920,1080,7680,1`): the card's driver has
    /// to leave the picture's memory be, and learns from the guest's
    /// kernel where that is. The address is the computer's; the monitor
    /// says the guest's.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Picture {
        pub at: u64,
        pub width: u32,
        pub height: u32,
        /// Bytes in a line.
        pub pitch: u32,
        /// How a pixel's four bytes are laid out, as the kernel's boot
        /// information says it: [`Picture::BGRX`] or [`Picture::RGBX`].
        pub format: u32,
    }

    impl Picture {
        /// The monitor's option that says it.
        pub const OPTION: &'static str = "framebuffer";
        pub const BGRX: u32 = 1;
        pub const RGBX: u32 = 2;

        /// The picture the option's value says, if it says one whole: a
        /// picture with lines and pixels, whose lines hold their pixels.
        pub fn named(value: &str) -> Option<Picture> {
            let mut parts = value.split(',');
            let at = u64::from_str_radix(parts.next()?.strip_prefix("0x")?, 16).ok()?;
            let mut number = || parts.next()?.parse::<u32>().ok();
            let picture = Picture { at, width: number()?, height: number()?, pitch: number()?, format: number()? };
            let whole = parts.next().is_none()
                && picture.at != 0
                && picture.width != 0
                && picture.height != 0
                && u64::from(picture.pitch) >= u64::from(picture.width) * 4
                && matches!(picture.format, Picture::BGRX | Picture::RGBX)
                && picture.at.checked_add(picture.size()).is_some();
            whole.then_some(picture)
        }

        /// How many bytes it takes.
        pub fn size(&self) -> u64 {
            u64::from(self.pitch) * u64::from(self.height)
        }
    }

    /// The option's value: what [`Picture::named`] reads.
    impl core::fmt::Display for Picture {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            write!(f, "{:#x},{},{},{},{}", self.at, self.width, self.height, self.pitch, self.format)
        }
    }

    /// How the monitor ended.
    pub mod exit_code {
        /// Linux powered the machine off.
        pub const POWER_OFF: i32 = 0;
        /// Linux asked for a restart.
        pub const RESTART: i32 = 2;
        /// Linux crashed, or shut its processor down.
        pub const CRASHED: i32 = 3;
        /// The guest did what the platform does not allow, or could not
        /// run.
        pub const FAULT: i32 = 4;
    }
}

#[cfg(test)]
mod tests {
    use alloc::string::ToString;

    use super::driver_virtual_machine::Picture;

    #[test]
    fn a_picture_is_read_as_it_is_said() {
        let picture = Picture { at: 0xC000_0000, width: 1920, height: 1080, pitch: 7680, format: Picture::BGRX };
        assert_eq!(picture.to_string(), "0xc0000000,1920,1080,7680,1");
        assert_eq!(Picture::named(&picture.to_string()), Some(picture));
        assert_eq!(picture.size(), 7680 * 1080);
    }

    #[test]
    fn a_picture_that_is_not_whole_is_none() {
        for value in [
            "",
            "0xc0000000",
            "c0000000,1920,1080,7680,1",
            "0x0,1920,1080,7680,1",
            "0xc0000000,0,1080,7680,1",
            "0xc0000000,1920,0,7680,1",
            "0xc0000000,1920,1080,7679,1",
            "0xc0000000,1920,1080,7680,3",
            "0xc0000000,1920,1080,7680,1,2",
            "0xffffffffffffffff,1920,1080,7680,1",
        ] {
            assert_eq!(Picture::named(value), None, "{value}");
        }
    }
}
