// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Which of Veda's virtual machines the monitor runs: the two differ in the
//! programs their Linux starts with and in what of Veda those programs
//! reach, and in nothing of the machine itself.
//!
//! The driver VM has the drivers Veda takes from Linux (documentation/
//! DRIVERVM.md). The GPU VM has NVIDIA's driver and the programs that
//! compute on NVIDIA's cards (documentation/NVIDIA.md); it is apart from
//! the driver VM because it runs programs people bring, with their files,
//! beside a driver that is not free software, and neither should be where
//! the keyboard, the network and the sound are.

/// A virtual machine the monitor runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The driver VM.
    Drivers,
    /// The GPU VM.
    Gpu,
}

impl Role {
    /// The role the monitor's `role=` argument names; the driver VM's is
    /// the default, and has no name there.
    pub fn named(name: &str) -> Option<Role> {
        (name == "gpu").then_some(Role::Gpu)
    }

    /// The role's Linux starts with this file of the system image (the
    /// kernel is the same).
    pub const fn initramfs(self) -> &'static str {
        match self {
            Role::Drivers => "linux/initramfs.cpio",
            Role::Gpu => "linux/gpu/initramfs.cpio",
        }
    }

    /// What its Linux is told it is, on the kernel's command line
    /// (`veda.role=`), for the guest's `init`; nothing for the driver VM.
    pub const fn option(self) -> &'static str {
        match self {
            Role::Drivers => "",
            Role::Gpu => " veda.role=gpu",
        }
    }

    /// The services its Linux may connect to. The driver VM's are those
    /// drivers attach to (sound, displays, network cards, Wi-Fi radios,
    /// Bluetooth controllers, input); the GPU VM's Linux connects to none:
    /// what it needs of Veda (files) it is handed, on the service it
    /// provides.
    pub const fn connects(self) -> &'static [&'static str] {
        match self {
            Role::Drivers => &[
                proto::audio::audiodev::NAME,
                proto::displaydev::displaydev::NAME,
                proto::net::netdev::NAME,
                proto::wlan::wlanphy::NAME,
                proto::bluetooth::bluetoothdev::NAME,
                proto::input::NAME,
            ],
            Role::Gpu => &[],
        }
    }

    /// The services its Linux may provide: the driver VM's renderer, the
    /// GPU VM's driver and programs.
    pub const fn provides(self) -> &'static [&'static str] {
        match self {
            Role::Drivers => &[proto::gpu::gpu::NAME],
            Role::Gpu => &[proto::compute::computevm::NAME],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_machines_share_nothing_of_veda() {
        for name in Role::Gpu.connects().iter().chain(Role::Gpu.provides()) {
            assert!(!Role::Drivers.connects().contains(name) && !Role::Drivers.provides().contains(name));
        }
        // Neither reaches the files, which the GPU VM is handed narrowed.
        for role in [Role::Drivers, Role::Gpu] {
            assert!(!role.connects().contains(&proto::fs::vfs::NAME));
        }
    }

    #[test]
    fn the_driver_vm_is_the_default() {
        assert_eq!(Role::named("gpu"), Some(Role::Gpu));
        assert_eq!(Role::named("drivers"), None);
        assert_eq!(Role::Drivers.option(), "");
        assert_ne!(Role::Drivers.initramfs(), Role::Gpu.initramfs());
    }
}
