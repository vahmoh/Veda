// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The system start-up sequence: which services run, with which
//! capabilities, and which of them are restarted if they fail.

use alloc::vec::Vec;

use abi::resource_kind;
use abi::startup::role;
use proto::startup::device_manager as roles;
use runtime::object::Handle;
use runtime::println;

use crate::{Init, Origin, RunsAs};

/// System services in start order. File systems come first (everything
/// else loads data through them), then the accounts (the lock screen signs
/// in through them), the network, Wi-Fi and Bluetooth services (drivers
/// attach to them as they start), device management and drivers, the
/// window system and the lock screen (which unlocks it), audio, the voice
/// agent, the desktop shell, and last the screensaver, the package manager,
/// the compute service and the models service, which nothing of the
/// desktop's start waits for; and the installer, where the person chose to
/// install Veda (`install` on the kernel command line) and nowhere else.
const SERVICES: [&str; 16] = [
    "filesystem",
    "accounts",
    "network",
    "wlan",
    "bluetooth",
    "device-manager",
    "compositor",
    "lock",
    "audio",
    "agent",
    "shell",
    "screensaver",
    "package-manager",
    "compute",
    "models",
    "installer",
];

/// Services that are started again if they exit. They hold no state other
/// processes cannot recover: drivers reconnect to a restarted compositor,
/// network, Wi-Fi or Bluetooth service (which keeps its paired devices on
/// the disk), the accounts service keeps its accounts on the disk and asks
/// init for the session, the shell rebuilds its windows, the lock screen
/// shows itself again on the screen the window system kept locked, the
/// screensaver tells the window system again when to start it, the
/// package manager recovers the change it was making from its journal,
/// the compute service finds the driver it fetched in its store and stops
/// a GPU VM whose programs it no longer knows, and the models service
/// finds the models it fetched on the model disk and starts the engine
/// again when a model is next asked something.
/// (The file system and the device manager are not restarted: one holds
/// the user's files, the other owns the running drivers. Nor is the
/// installer: one that ended while it wrote to a disk does not begin
/// again by itself.)
pub const RESTARTABLE: [&str; 13] = [
    "accounts",
    "compositor",
    "lock",
    "shell",
    "audio",
    "network",
    "wlan",
    "bluetooth",
    "agent",
    "screensaver",
    "package-manager",
    "compute",
    "models",
];

/// The application that installs Veda, and its program in the system
/// image.
pub const INSTALL: &str = "install";
const INSTALL_PROGRAM: &str = "bin/install";

/// Whether *Install Veda* belongs in the list of this start's
/// applications: it is for a Veda that is not installed (`live`), or is
/// being installed (`install`).
pub fn lists_install(init: &Init) -> bool {
    cmdline(init).split_whitespace().any(|a| a == "live" || a == "install")
}

fn dup(h: &Option<runtime::Vmo>) -> Option<Handle> {
    h.as_ref().and_then(|v| v.0.duplicate(None).ok())
}

fn init_resource(init: &Init, kind: usize, base: u64, size: u64) -> Option<Handle> {
    init.root.create(kind, base, size).ok().map(|r| r.into_handle())
}

/// What allows a program to supply memory a page at a time. Whoever touches
/// such memory, a service that a program hands it to as well, waits for that
/// program: it is for those that always answer.
fn pager_resource(init: &Init) -> Option<(u32, Handle)> {
    init_resource(init, resource_kind::PAGER, 0, 0).map(|h| (role::PAGER_RESOURCE, h))
}

/// The capabilities a program that the kernel command line asks for is
/// started with: none, but for the system's tests, which test pagers and
/// virtual machines.
fn handles_for_requested(init: &Init, name: &str) -> Vec<(u32, Handle)> {
    if name != "systest" {
        return Vec::new();
    }
    let hypervisor = init_resource(init, resource_kind::HYPERVISOR, 0, 0);
    let hypervisor = hypervisor.map(|h| (proto::startup::systest::HYPERVISOR_RESOURCE, h));
    pager_resource(init).into_iter().chain(hypervisor).collect()
}

/// The capabilities a system service is started with.
fn handles_for(init: &mut Init, name: &str) -> Vec<(u32, Handle)> {
    let mut out = Vec::new();
    match name {
        // The file system serves the system image, opens the person's files if
        // they are encrypted, and supplies the files that programs map a
        // page at a time.
        "filesystem" => {
            out.extend(init.initrd_vmo.0.duplicate(None).ok().map(|h| (role::INITRD, h)));
            out.extend(init.home_key.take().map(|h| (role::HOME_KEY, h)));
            out.extend(pager_resource(init));
        }
        // The installer writes it to the disk it installs on: a program on
        // the standard library, which takes it in a role of its own.
        "installer" => {
            out.extend(init.initrd_vmo.0.duplicate(None).ok().map(|h| (proto::installer::IMAGE_ROLE, h)));
        }
        // Hardware resources to delegate to drivers (but not the root
        // resource), and the system image to load the drivers from.
        "device-manager" => {
            out.extend(init.initrd_vmo.0.duplicate(None).ok().map(|h| (role::INITRD, h)));
            // Where the ACPI tables are, for the devices they describe; the
            // firmware's variables, for the driver VM.
            out.extend(dup(&init.boot_info).map(|h| (role::BOOT_INFO, h)));
            out.extend(dup(&init.firmware_variables).map(|h| (role::FIRMWARE_VARIABLES, h)));
            // The machine's ports, lines and physical addresses are the
            // architecture's (`architecture`); PCI functions are named by
            // requester ids.
            for (r, kind, range) in [
                (roles::IOPORT_RESOURCE, resource_kind::IOPORT, crate::architecture::IO_PORTS),
                (roles::IRQ_RESOURCE, resource_kind::IRQ, crate::architecture::IRQS),
                (roles::MMIO_RESOURCE, resource_kind::MMIO, crate::architecture::MMIO),
                (roles::DMA_RESOURCE, resource_kind::DMA, 0..0),
                (roles::HYPERVISOR_RESOURCE, resource_kind::HYPERVISOR, 0..0),
                (roles::PCI_RESOURCE, resource_kind::PCI, 0..0x1_0000),
            ] {
                out.extend(init_resource(init, kind, range.start, range.end - range.start).map(|h| (r, h)));
            }
        }
        "compositor" => {
            out.extend(dup(&init.framebuffer).map(|h| (role::FRAMEBUFFER, h)));
            out.extend(dup(&init.boot_info).map(|h| (role::BOOT_INFO, h)));
        }
        _ => {}
    }
    out
}

/// Starts all system services.
pub fn start_system(init: &mut Init) {
    let installing = cmdline(init).split_whitespace().any(|a| a == "install");
    for name in SERVICES {
        if name == "installer" && !installing {
            continue;
        }
        start_service(init, name, true);
    }
}

/// Starts one system service, with the system (`at_boot`) or again after
/// it exited.
pub fn start_service(init: &mut Init, name: &str, at_boot: bool) {
    let path = alloc::format!("bin/{name}");
    if init.initrd.find(&path).is_none() {
        println!("{} is not installed; skipping", name);
        return;
    }
    let handles = handles_for(init, name);
    // The agent takes its test options (`agent.endpoint=...`) from the
    // kernel command line. A live system (`live`, booted from a USB stick)
    // tells the file system and the device manager to leave the computer's
    // disks alone; tests ask the device manager for the driver VM
    // (`driver-virtual-machine`, with its options as
    // `driver-virtual-machine.NAME=VALUE`) or for none
    // (`driver-virtual-machine=off`), and give it options of its own
    // (`device-manager.NAME=VALUE`). At system start the window system
    // plays the startup sequence (`splash`) and the shell the startup sound
    // (`startup`, unless `startup-sound=off`); started again, they do
    // neither. With the lock screen installed, the window system starts
    // locked (`locked`), at system start and after a crash alike: the lock
    // service unlocks it, at once if no password is set.
    let cmdline = cmdline(init);
    let has = |option: &str| cmdline.split_whitespace().any(|a| a == option);
    let args: Vec<alloc::string::String> = match name {
        "agent" => cmdline.split_whitespace().filter(|a| a.starts_with("agent.")).map(Into::into).collect(),
        "compute" => cmdline.split_whitespace().filter(|a| a.starts_with("compute.")).map(Into::into).collect(),
        // With its own options, the one that has the compute service do
        // without a card: the engine runs in the GPU VM all the same.
        "models" => cmdline
            .split_whitespace()
            .filter(|a| a.starts_with("models.") || *a == "compute.without-card")
            .map(Into::into)
            .collect(),
        "device-manager" => cmdline
            .split_whitespace()
            .filter(|a| {
                *a == "live"
                    || *a == "install"
                    || *a == "driver-virtual-machine"
                    || a.starts_with("driver-virtual-machine.")
                    || a.starts_with("driver-virtual-machine=")
                    || *a == "gpu-virtual-machine"
                    || a.starts_with("gpu-virtual-machine.")
                    || a.starts_with("gpu-virtual-machine=")
                    || a.starts_with("device-manager.")
            })
            .map(Into::into)
            .collect(),
        // Where `/home` is kept: in memory on a live system, on the home
        // partition an installation named.
        "filesystem" => {
            cmdline.split_whitespace().filter(|a| *a == "live" || a.starts_with("home=")).map(Into::into).collect()
        }
        "compositor" => {
            let mut args = Vec::new();
            if at_boot {
                args.push("splash".into());
            }
            if init.initrd.find("bin/lock").is_some() {
                args.push("locked".into());
            }
            args
        }
        // What the installed system's boot configuration takes over from
        // this one's (`install.resolution=`, `install.words=`).
        "installer" => cmdline.split_whitespace().filter(|a| a.starts_with("install.")).map(Into::into).collect(),
        "shell" if at_boot && !has("startup-sound=off") => alloc::vec!["startup".into()],
        // With no lock screen to sign in at, the accounts service signs the
        // computer's administrator in itself.
        "accounts" if init.initrd.find("bin/lock").is_none() => alloc::vec!["no-lock-screen".into()],
        _ => Vec::new(),
    };
    if let Err(e) = init.spawn(name, &path, &args, handles, Origin::Service, RunsAs::system()) {
        println!("could not start {}: {:?}", name, e);
    }
}

/// The kernel command line (from the boot information VMO).
pub fn cmdline(init: &Init) -> alloc::string::String {
    let Some(vmo) = &init.boot_info else { return alloc::string::String::new() };
    let mut buf = [0u8; core::mem::size_of::<abi::KernelBootInfo>()];
    if vmo.read(0, &mut buf).is_err() {
        return alloc::string::String::new();
    }
    // SAFETY: KernelBootInfo is plain old data written by the kernel.
    let info: abi::KernelBootInfo = unsafe { core::ptr::read_unaligned(buf.as_ptr() as *const abi::KernelBootInfo) };
    let len = (info.cmdline_len as usize).min(info.cmdline.len());
    alloc::string::String::from_utf8_lossy(&info.cmdline[..len]).into_owned()
}

/// Starts optional programs requested on the kernel command line,
/// `run=NAME` or `run=NAME:ARG1,ARG2,...`, as the session on now.
pub fn start_requested(init: &mut Init) {
    let Some(runs) = init.sessions.current().map(|(session, user)| RunsAs { session, user: user.clone() }) else {
        println!("no one is signed in: the programs the kernel command line asks for wait");
        return;
    };
    let cmdline = cmdline(init);
    for arg in cmdline.split_whitespace() {
        if let Some(spec) = arg.strip_prefix("run=") {
            let (name, args): (&str, Vec<alloc::string::String>) = match spec.split_once(':') {
                Some((name, args)) => (name, args.split(',').filter(|a| !a.is_empty()).map(Into::into).collect()),
                None => (spec, Vec::new()),
            };
            let path = alloc::format!("bin/{name}");
            let handles = handles_for_requested(init, name);
            match init.spawn(name, &path, &args, handles, Origin::Requested, runs.clone()) {
                Ok(_) => {}
                Err(e) => println!("cannot start {}: {:?}", name, e),
            }
        }
    }
    // Where Veda was started to be installed, the application for it opens
    // by itself, as the person's own.
    if cmdline.split_whitespace().any(|a| a == "install") && init.initrd.find(INSTALL_PROGRAM).is_some() {
        let args = [alloc::string::String::from("installing")];
        match init.spawn(INSTALL, INSTALL_PROGRAM, &args, Vec::new(), Origin::Launched, runs.clone()) {
            Ok(_) => {}
            Err(e) => println!("cannot start {}: {:?}", INSTALL, e),
        }
    }
    if cmdline.split_whitespace().any(|a| a == "systest") {
        let handles = handles_for_requested(init, "systest");
        match init.spawn("systest", "bin/systest", &[], handles, Origin::Requested, runs) {
            Ok(_) => {}
            Err(e) => println!("systest: FAIL (cannot start: {:?})", e),
        }
    }
}
