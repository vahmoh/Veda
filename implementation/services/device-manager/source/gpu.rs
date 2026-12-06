// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! NVIDIA's graphics processors: which the computer has, what each says it
//! is, and the compute service's say over the GPU VM, which gets them.
//!
//! A card is all the functions of one PCI device that has a graphics
//! processor of NVIDIA's among them (its sound function for the screens
//! plugged into it, a USB controller on some): they share a reset and a
//! supply of power, so they go together. Where the GPU VM can run, the
//! cards are kept for it, driven or not: the driver VM's Linux has no
//! driver for them. Not the card the screen is on, though: the firmware's
//! picture, which Veda draws on, is in that card's memory, and a driver
//! that starts the card has to leave it be. NVIDIA's does where it is told
//! of the picture, as the GPU VM's Linux then is, but that is not tried
//! on enough computers to be what happens unasked: the GPU VM gets that
//! card only where the boot options give it (`gpu-virtual-machine.screen`). What each card is it says itself, in a register
//! (`nvidia::chip`), which is read here once, at the system's start; the
//! compute service decides by it whether NVIDIA's driver drives the card,
//! and asks for the GPU VM only then ([`proto::compute::gpuvm`]).

use alloc::string::String;
use alloc::vec::Vec;

use abi::{cache_policy, map_flags, signals};
use ipc::WaitSet;
use proto::compute::{Card, VmState, gpuvm};
use proto::pci::DeviceInfo;
use runtime::object::{Channel, Resource, Vmo};
use runtime::println;

use crate::pci::{Address, ConfigSpace};

/// The service that may ask for the GPU VM, and no other.
const COMPUTE: &str = "compute";

/// Why no GPU VM runs where the computer's only card of NVIDIA's is the
/// one the screen is on.
pub const ON_THE_SCREEN: &str =
    "the screen is on the card, and Veda does not compute yet on the card that shows its picture";

/// Whether the function is one of a card's: of a device that has an NVIDIA
/// graphics processor among its functions (`infos` are all the computer's).
pub fn of_a_card(a: Address, infos: &[(Address, DeviceInfo)]) -> bool {
    infos.iter().any(|(other, info)| {
        (other.bus, other.slot) == (a.bus, a.slot)
            && nvidia::is_gpu(info.vendor, info.device, info.class, info.subclass)
    })
}

/// Whether the firmware's picture, at `framebuffer` (0: none), is on the
/// card that function `a` is one of: the screen the computer started with
/// is plugged into it, and Veda draws on that picture.
pub fn shows_the_picture(a: Address, infos: &[(Address, DeviceInfo)], framebuffer: u64) -> bool {
    infos
        .iter()
        .any(|(other, info)| (other.bus, other.slot) == (a.bus, a.slot) && crate::holds_framebuffer(info, framebuffer))
}

/// What the card at `a` says it is (`nvidia::chip::BOOT_42`), read from
/// its first memory region while it is awake and decodes memory, as it is
/// made to for the reading; 0 where it cannot be read.
fn chip(mmio: &Resource, config: &ConfigSpace, a: Address, info: &DeviceInfo) -> u32 {
    const PAGE: usize = abi::PAGE_SIZE;
    let register = nvidia::chip::BOOT_42 as usize;
    let Some(bar) = info.bars.iter().find(|b| b.index == 0 && !b.io && b.address != 0 && b.size as usize > register)
    else {
        return 0;
    };
    config.awake(a, || {
        let at = bar.address + (register - register % PAGE) as u64;
        let Ok(vmo) = Vmo::create_physical(mmio, at, PAGE, cache_policy::UNCACHED) else { return 0 };
        let Ok(mapped) = vmo.map(0, PAGE, map_flags::READ) else { return 0 };
        // SAFETY: one page of the card's registers, mapped just above for
        // reading; the register is four bytes, aligned, within the page.
        let value = unsafe { core::ptr::read_volatile((mapped + register % PAGE) as *const u32) };
        let _ = runtime::vm::unmap(None, mapped, PAGE);
        value
    })
}

/// The cards among the computer's functions (`functions`: each and what
/// it is), as the compute service is told of them; each is said in the log
/// too. The firmware's picture is at `framebuffer` (0: none); the GPU VM
/// gets the functions at `given`.
pub fn cards(
    mmio: &Resource,
    config: &ConfigSpace,
    functions: &[(Address, DeviceInfo)],
    framebuffer: u64,
    given: &[Address],
) -> Vec<Card> {
    let mut cards = Vec::new();
    for (a, info) in functions {
        if !nvidia::is_gpu(info.vendor, info.device, info.class, info.subclass) {
            continue;
        }
        let read = chip(mmio, config, *a, info);
        let address = alloc::format!("{:02x}:{:02x}.{}", a.bus, a.slot, a.function);
        match nvidia::chip::Chip::new(read) {
            Some(chip) => {
                let verdict = match chip.support() {
                    nvidia::chip::Support::Driven(_) => "NVIDIA's driver drives it",
                    nvidia::chip::Support::TooOld => "too old for NVIDIA's driver",
                    nvidia::chip::Support::TooNew => "too new for the driver this system has",
                };
                println!("nvidia {address}: {chip}: {verdict}");
            }
            None => println!("nvidia {address}: the card does not say what it is ({read:#x})"),
        }
        let screen = shows_the_picture(*a, functions, framebuffer);
        let given = given.contains(a);
        if screen && !given {
            println!("nvidia {address}: the screen is on it: the GPU VM does not get it");
        }
        cards.push(Card { address, device: info.device, chip: read, screen, given });
    }
    cards
}

/// The compute service's connection, and where it is listened for.
pub struct Service {
    listener: Option<Channel>,
    client: Option<Channel>,
}

/// The listener and the connection, among what the main loop waits on.
pub const LISTENER: u64 = u64::MAX - 4;
pub const CLIENT: u64 = u64::MAX - 5;

impl Service {
    /// Offers [`gpuvm`], if there is anything to say: cards, or why there
    /// are none for the GPU VM.
    pub fn offer() -> Service {
        let listener = proto::register(gpuvm::NAME).ok();
        if listener.is_none() {
            println!("cannot offer {}: the compute service will find no cards", gpuvm::NAME);
        }
        Service { listener, client: None }
    }

    /// What it waits on.
    pub fn wait(&self, ws: &mut WaitSet) {
        if let Some(listener) = &self.listener {
            ws.add(listener.raw(), signals::READABLE, LISTENER);
        }
        if let Some(client) = &self.client {
            ws.add(client.raw(), signals::READABLE | signals::PEER_CLOSED, CLIENT);
        }
    }

    /// Takes the connections waiting: the compute service's newest is the
    /// one served (it connects again when it has been started again);
    /// anyone else's is closed.
    pub fn accept(&mut self) {
        let Some(listener) = &self.listener else { return };
        while let Some((channel, who)) = proto::accept_with_identity(listener) {
            if who.service && who.name == COMPUTE {
                self.client = Some(channel);
            } else {
                println!("{} is not for {}", gpuvm::NAME, who.name);
            }
        }
    }

    /// Answers what the compute service has asked, with `server`.
    pub fn serve(&mut self, server: &mut dyn gpuvm::Server, observed: u32) {
        let Some(client) = &self.client else { return };
        while let Ok(message) = client.read() {
            if let Ok(reply) = gpuvm::dispatch(server, message) {
                let _ = reply.send(client);
            }
        }
        if observed & signals::PEER_CLOSED != 0 {
            self.client = None;
        }
    }
}

/// Why no GPU VM runs here, where none can, for the compute service.
pub fn unavailable(why: &str) -> (VmState, String) {
    (VmState::Unavailable, String::from(why))
}
