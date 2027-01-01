// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The firmware's description of the machine (ACPI): which devices it
//! places below which PCI functions, what they are and which resources
//! they use, for their drivers. A driver only learns about the devices
//! below its own PCI function.
//!
//! What the tables say is worked out in the library (`library.rs`, beside
//! this). Here the tables are found and mapped, and the machine is read for
//! the code in them.

use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::ops::Range;

use abi::{KernelBootInfo, cache_policy, map_flags};
use acpi::foundation::platform::{Function, Location, Width};
use acpi::machine::host::{PhysicalTable, TableQuery};
use acpi::table::system::directory::{Directory, Entry};
use acpi::{Error, Host, Platform, Result};
use device_manager::acpi::{DeviceMemory, Faults, Namespace};
use proto::pci::DeviceInfo;
use runtime::object::{Resource, Vmo};
use runtime::println;

use crate::architecture::config::CONFIG_BYTES;
use crate::architecture::dmar;
use crate::pci::{Address, ConfigSpace};

const PAGE: u64 = 4096;
/// Tables larger than this are not believed (a DSDT is under 1 MiB).
const MAX_TABLE: usize = 8 << 20;
/// The memory for what the tables define, which takes some five times their
/// size, and for what their code makes as it runs. What is not used of it
/// costs nothing.
const NAMESPACE: usize = 32 << 20;

/// Firmware memory, mapped as it is first read: the ACPI tables and the
/// firmware's variables. The tables, and what the kernel reported as the
/// firmware's ACPI memory, are RAM and are mapped cached; anything else
/// AML reads (device registers) uncached, with the accesses its fields'
/// access types say.
pub struct FirmwareMemory {
    mmio: Resource,
    ram: Vec<(u64, u64)>,
    windows: RefCell<Vec<Window>>,
}

struct Window {
    start: u64,
    end: u64,
    cached: bool,
    address: usize,
    _vmo: Vmo,
}

impl FirmwareMemory {
    fn new(mmio: Resource, boot: &KernelBootInfo) -> FirmwareMemory {
        let n = (boot.acpi_memory_count as usize).min(boot.acpi_memory.len());
        let ram = boot.acpi_memory[..n].iter().map(|r| (r[0], r[1])).collect();
        FirmwareMemory { mmio, ram, windows: RefCell::new(Vec::new()) }
    }

    fn is_ram(&self, start: u64, end: u64) -> bool {
        self.ram.iter().any(|&(s, e)| start >= s && end <= e)
    }

    /// Maps the pages covering `[start, end)`, or finds them mapped.
    fn window(&self, start: u64, end: u64, cached: bool) -> Option<usize> {
        let found = self
            .windows
            .borrow()
            .iter()
            .find(|w| w.cached == cached && start >= w.start && end <= w.end)
            .map(|w| w.address + (start - w.start) as usize);
        if found.is_some() {
            return found;
        }
        let first = start & !(PAGE - 1);
        let mut last = end.checked_next_multiple_of(PAGE)?;
        if cached {
            // Tables are read in pieces: map 64 KiB at a time (inside the
            // firmware's range, when it is one the kernel reported).
            let limit = self.ram.iter().find(|&&(s, e)| first >= s && first < e).map_or(last, |&(_, e)| e);
            last = last.max(first.saturating_add(16 * PAGE).min(limit));
        }
        let size = (last - first) as usize;
        let cache = if cached { cache_policy::WRITE_BACK } else { cache_policy::UNCACHED };
        let vmo = Vmo::create_physical(&self.mmio, first, size, cache).ok()?;
        let address = vmo.map(0, size, map_flags::READ).ok()?;
        self.windows.borrow_mut().push(Window { start: first, end: last, cached, address, _vmo: vmo });
        Some(address + (start - first) as usize)
    }

    /// The `len` bytes at `address`, which are a table's: those are always
    /// in RAM.
    fn table(&'static self, address: u64, len: usize) -> Option<&'static [u8]> {
        if len > MAX_TABLE {
            return None;
        }
        let at = self.window(address, address.checked_add(len as u64)?, true)?;
        // SAFETY: `at` maps `len` readable bytes for as long as the window
        // lives, which is as long as `self` does; nothing writes a table.
        Some(unsafe { core::slice::from_raw_parts(at as *const u8, len) })
    }

    /// Reads the bytes at `address`: copied if they are RAM, else as device
    /// registers are, with accesses of `width` bytes (1, 2, 4 or 8) one
    /// after the other; one its width does not align (in a region that is
    /// not) is made a byte at a time.
    pub fn read(&self, address: u64, width: usize, buf: &mut [u8]) -> bool {
        let Some(end) = address.checked_add(buf.len() as u64) else { return false };
        let cached = self.is_ram(address, end);
        let Some(at) = self.window(address, end, cached) else { return false };
        // SAFETY: `at` maps `buf.len()` readable bytes for as long as the
        // window lives (the life of the process); each access is inside
        // them, and aligned to its width.
        unsafe {
            if cached {
                core::ptr::copy_nonoverlapping(at as *const u8, buf.as_mut_ptr(), buf.len());
                return true;
            }
            for (i, chunk) in buf.chunks_mut(width).enumerate() {
                let p = at + i * width;
                match chunk.len() {
                    8 if p.is_multiple_of(8) => {
                        chunk.copy_from_slice(&core::ptr::read_volatile(p as *const u64).to_le_bytes())
                    }
                    4 if p.is_multiple_of(4) => {
                        chunk.copy_from_slice(&core::ptr::read_volatile(p as *const u32).to_le_bytes())
                    }
                    2 if p.is_multiple_of(2) => {
                        chunk.copy_from_slice(&core::ptr::read_volatile(p as *const u16).to_le_bytes())
                    }
                    _ => {
                        for (j, b) in chunk.iter_mut().enumerate() {
                            *b = core::ptr::read_volatile((p + j) as *const u8);
                        }
                    }
                }
            }
        }
        true
    }
}

/// The machine, for the code in the firmware's tables: its memory, PCI
/// configuration space as the device manager reads it (the host bridge's
/// registers, which a root bridge's `_CRS` may size its windows by), and
/// the tables themselves.
pub struct Firmware {
    memory: &'static FirmwareMemory,
    config: Rc<ConfigSpace>,
    tables: Vec<Entry<'static>>,
}

impl Firmware {
    /// Reads configuration space through the configuration mechanism
    /// (`architecture::config`): segment 0, as much of each function's
    /// space as it reaches, in one access, or in two where that is wider
    /// than any there is (4 bytes); one its width does not align is made a
    /// byte at a time.
    fn read_config(&self, f: Function, offset: u16, buf: &mut [u8]) -> bool {
        let reach = usize::from(CONFIG_BYTES);
        if f.segment != 0 || f.device > 31 || f.function > 7 || usize::from(offset) + buf.len() > reach {
            return false;
        }
        let a = Address { bus: f.bus, slot: f.device, function: f.function };
        let widest = buf.len().min(4);
        let width = if usize::from(offset).is_multiple_of(widest) { widest } else { 1 };
        for (chunk, at) in buf.chunks_mut(width).zip((offset..).step_by(width)) {
            let value = self.config.read(a, at, width as u8);
            chunk.copy_from_slice(&value.to_le_bytes()[..width]);
        }
        true
    }
}

impl Platform for Firmware {
    fn read(&mut self, location: Location, width: Width) -> Result<u64> {
        let mut value = [0; 8];
        let width = usize::from(width.bytes());
        let is_read = match location {
            Location::Memory { address } => self.memory.read(address, width, &mut value[..width]),
            Location::Configuration { function, offset } => self.read_config(function, offset, &mut value[..width]),
            _ => return Err(Error::Unsupported),
        };
        if is_read { Ok(u64::from_le_bytes(value)) } else { Err(Error::DeviceFailure) }
    }

    fn time(&mut self) -> u64 {
        runtime::time::now_ns() / 100
    }
}

impl Host for Firmware {
    fn find_table(&mut self, query: TableQuery<'_>) -> Option<PhysicalTable> {
        let found = self.tables.iter().find(|t| query.matches(&t.header))?;
        Some(PhysicalTable { address: found.address, length: found.header.length })
    }
}

/// The first of `tables` with signature `signature`.
pub fn find<'a>(tables: &'a [Entry<'static>], signature: &[u8; 4]) -> Option<&'a Entry<'static>> {
    tables.iter().find(|t| t.header.signature.bytes() == *signature)
}

/// Logs what went wrong as `what` was done.
fn log(faults: &Faults, what: &str) {
    if faults.count > 0 {
        println!("acpi: {} fault(s) as {}", faults.count, what);
    }
    for fault in &faults.first {
        println!("acpi: {}", fault);
    }
}

/// A table that describes a device's hardware rather than the machine's,
/// which goes with the device to its driver (`pcidev::acpi_tables`): its
/// signature, and the devices it describes.
struct DeviceTable {
    signature: &'static [u8; 4],
    describes: fn(&DeviceInfo) -> bool,
}

/// An Intel audio controller's NHLT: the links of its DSP, and the
/// microphones and ports on them.
const DEVICE_TABLES: [DeviceTable; 1] = [DeviceTable { signature: b"NHLT", describes: intel_audio }];

fn intel_audio(info: &DeviceInfo) -> bool {
    info.vendor == 0x8086 && info.class == 0x04 && matches!(info.subclass, 0x01 | 0x03)
}

pub struct Acpi {
    /// The devices the tables describe.
    pub namespace: Namespace<'static, Firmware>,
    pub memory: &'static FirmwareMemory,
    /// The firmware's [`DEVICE_TABLES`].
    device_tables: Vec<Entry<'static>>,
    /// The memory the firmware keeps for devices (`architecture::dmar`):
    /// each range, with the requester ids of the functions it is for.
    reserved: Vec<(Vec<u16>, Range<u64>)>,
}

impl Acpi {
    /// Finds and loads the firmware's tables. Logs what it found.
    pub fn load(mmio: &Resource, boot: &KernelBootInfo, config: Rc<ConfigSpace>) -> Option<Acpi> {
        if boot.acpi_rsdp == 0 {
            println!("acpi: the firmware has no ACPI tables");
            return None;
        }
        let memory: &'static FirmwareMemory = Box::leak(Box::new(FirmwareMemory::new(mmio.duplicate().ok()?, boot)));
        let directory = match Directory::open(|address, len| memory.table(address, len), boot.acpi_rsdp) {
            Ok(directory) => directory,
            Err(e) => {
                println!("acpi: cannot read the tables: {}", e);
                return None;
            }
        };
        // Those with device definitions: the DSDT, which the root table
        // does not list, then the others.
        let blocks: Vec<Entry<'static>> = directory.definition_blocks().flatten().collect();
        let dsdt = find(&blocks, b"DSDT").copied();
        let tables: Vec<Entry<'static>> = directory.entries().flatten().chain(dsdt).collect();
        let (count, reserved) = (tables.len(), dmar::reserved_memory(&tables));
        let device_tables = DEVICE_TABLES.iter().filter_map(|d| find(&tables, d.signature).copied()).collect();
        let machine = Firmware { memory, config, tables };
        let namespace = match Namespace::new(vec![0; NAMESPACE].leak(), machine) {
            Ok(namespace) => namespace,
            Err(e) => {
                println!("acpi: no memory for the devices: {}", e);
                return None;
            }
        };
        let mut loaded = 0;
        for t in &blocks {
            let faults = namespace.load(t.bytes);
            loaded += usize::from(faults.count == 0);
            log(&faults, &format!("{} '{}' was loaded", t.header.signature, t.header.identity.product));
        }
        // The devices' _INI methods finish describing them (a touchpad's id
        // and connections), as an OS runs them once the tables are loaded.
        log(&namespace.initialize(), "the devices were initialised");
        println!(
            "acpi: {} tables, {} of {} with device definitions loaded whole: {} devices, {} PCI root bridge(s)",
            count,
            loaded,
            blocks.len(),
            namespace.devices(),
            namespace.pci_roots().len()
        );
        Some(Acpi { namespace, memory, device_tables, reserved })
    }

    /// The memory the firmware keeps for function `bus:slot.function`, as
    /// `[start, end)` ranges.
    pub fn reserved_memory(&self, bus: u8, slot: u8, function: u8) -> Vec<Range<u64>> {
        let sid = (bus as u16) << 8 | (slot as u16) << 3 | function as u16;
        self.reserved.iter().filter(|(of, _)| of.contains(&sid)).map(|(_, r)| r.clone()).collect()
    }

    /// The firmware's tables that describe the hardware of the function
    /// `info` is ([`DEVICE_TABLES`]), whole.
    pub fn device_tables(&self, info: &DeviceInfo) -> Vec<Vec<u8>> {
        let described = DEVICE_TABLES.iter().filter(|d| (d.describes)(info));
        described.filter_map(|d| find(&self.device_tables, d.signature)).map(|t| t.bytes.to_vec()).collect()
    }

    /// The memory the firmware reserves for the motherboard (that its
    /// `PNP0C01` and `PNP0C02` devices use), which no BAR may be placed
    /// over. Logs what of it is not known.
    pub fn motherboard_memory(&self) -> Vec<Range<u64>> {
        let mut reserved = Vec::new();
        for DeviceMemory { device, ranges } in self.namespace.motherboard_memory() {
            match ranges {
                Ok(r) => reserved.extend(r),
                Err(e) => println!("acpi: {}: {}: what it reserves for the motherboard is not known", device, e),
            }
        }
        reserved
    }

    /// The memory windows of the PCI root bridge of bus `bus` (see
    /// [`Namespace::pci_root_windows`]); none if no root bridge has that
    /// bus, or its `_CRS` fails (which it logs).
    pub fn pci_root_windows(&self, bus: u8) -> Vec<Range<u64>> {
        let Some(DeviceMemory { device, ranges }) = self.namespace.pci_root_windows(bus) else { return Vec::new() };
        ranges.unwrap_or_else(|e| {
            println!("acpi: {}: {}: its windows are not known", device, e);
            Vec::new()
        })
    }
}
