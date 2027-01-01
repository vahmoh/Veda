// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `cargo automation acpi DIR`: what the device manager makes of a PC's
//! ACPI tables, worked out on the host. DIR holds the tables as Linux has
//! them (`sudo cp -r /sys/firmware/acpi/tables DIR`); the device manager's
//! own code (`device_manager::acpi`) loads the DSDT and the SSDTs and says
//! what it does on Veda: the PCI root bridges' windows (where the device
//! manager places the BARs a firmware leaves unplaced), the memory the
//! motherboard reserves, and for each function on a root bus or below its
//! bridges its ACPI device, where its INTx goes and the devices described
//! below it, with whatever could not be evaluated.
//!
//! The firmware's variables (its NVS memory, which Linux does not show)
//! read as zeros, but those given with `--set NAME=VALUE`. PCI
//! configuration space is read from files `DIR/pci/BB:DD.F` if there are
//! some, else from this machine's `/sys/bus/pci/devices` (64 bytes of each
//! function, all of it as root).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

use acpi::foundation::address::AddressSpace;
use acpi::foundation::platform::{Function, Location, Width};
use acpi::machine::declaration::{Declaration, Field};
use acpi::{Error, Machine, Node, Platform};
use device_manager::acpi::{Faults, Namespace, PciPlace};
use proto::pci::AcpiResource;

use crate::util::Result;

const USAGE: &str = "usage: cargo automation acpi DIR [--set NAME=VALUE]...";
/// The memory for what the tables define, as the device manager has it.
const NAMESPACE: usize = 32 << 20;

/// The computer the tables are of, as the host knows it.
struct Computer {
    /// Firmware memory given with `--set`; zeros elsewhere.
    memory: BTreeMap<u64, u8>,
    pci: BTreeMap<Function, Vec<u8>>,
    started: Instant,
}

impl Platform for &Computer {
    fn read(&mut self, location: Location, width: Width) -> acpi::Result<u64> {
        let mut value = [0; 8];
        let bytes = &mut value[..width.bytes().into()];
        match location {
            Location::Memory { address } => {
                for (i, b) in bytes.iter_mut().enumerate() {
                    *b = self.memory.get(&address.wrapping_add(i as u64)).copied().unwrap_or(0);
                }
            }
            Location::Configuration { function, offset } => match self.pci.get(&function) {
                Some(space) => {
                    let at = usize::from(offset);
                    bytes.copy_from_slice(space.get(at..at + bytes.len()).ok_or(Error::DeviceFailure)?);
                }
                // No function there: what the bus answers.
                None => bytes.fill(0xFF),
            },
            _ => return Err(Error::Unsupported),
        }
        Ok(u64::from_le_bytes(value))
    }

    fn time(&mut self) -> u64 {
        (self.started.elapsed().as_nanos() / 100) as u64
    }
}

impl acpi::Host for &Computer {}

pub fn command(args: &[String]) -> Result {
    let mut dir = None;
    let mut sets = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--set" => sets.push(it.next().ok_or(USAGE)?.as_str()),
            a if dir.is_none() && !a.starts_with('-') => dir = Some(Path::new(a)),
            _ => return Err(USAGE.into()),
        }
    }
    let dir = dir.ok_or(USAGE)?;
    let tables = definition_blocks(dir)?;
    let (source, pci) = match spaces(&dir.join("pci")) {
        Some(spaces) if !spaces.is_empty() => (format!("{}", dir.join("pci").display()), spaces),
        _ => {
            let own = Path::new("/sys/bus/pci/devices");
            (format!("this machine's {}", own.display()), spaces(own).unwrap_or_default())
        }
    };
    let mut computer = Computer { memory: BTreeMap::new(), pci, started: Instant::now() };
    if !sets.is_empty() {
        // The variables go where their fields are, which the tables say.
        let mut memory = vec![0; NAMESPACE];
        let mut machine = Machine::new(&mut memory).map_err(|e| e.to_string())?;
        for (_, table) in &tables {
            // What of it cannot be loaded is said below.
            let _ = machine.load(&mut &computer, table);
        }
        for s in sets {
            set(&machine, &mut computer, s)?;
        }
    }
    let mut memory = vec![0; NAMESPACE];
    let ns = Namespace::new(&mut memory, &computer).map_err(|e| e.to_string())?;
    let names: Vec<&str> = tables.iter().map(|(n, _)| n.as_str()).collect();
    println!("tables: {}", names.join(", "));
    for (name, table) in &tables {
        say(&ns.load(table), &format!("{name} was loaded"));
    }
    // The devices' _INI methods finish describing them, as the device
    // manager runs them.
    say(&ns.initialize(), "the devices were initialised");
    println!("{} devices", ns.devices());
    println!("PCI configuration space from {source}");

    let roots = BTreeSet::from_iter(ns.pci_roots());
    for &bus in &roots {
        let Some(root) = ns.pci_root_windows(bus) else { continue };
        let name = format!("{} (bus {bus:02x})", root.device);
        match root.ranges {
            Ok(w) if w.is_empty() => println!("{name}: no memory windows"),
            Ok(w) => println!("{name}: windows {}", ranges(&w)),
            Err(e) => println!("{name}: {e}: its windows are not known"),
        }
    }
    println!("the motherboard reserves:");
    for r in ns.motherboard_memory() {
        match r.ranges {
            Ok(m) if m.is_empty() => println!("  {}: no memory", r.device),
            Ok(m) => println!("  {}: {}", r.device, ranges(&m)),
            Err(e) => println!("  {}: {e}: what it reserves is not known", r.device),
        }
    }
    println!("functions on root buses and below their bridges:");
    for (f, space) in &computer.pci {
        let place = place(&computer.pci, f);
        if f.segment != 0 || !roots.contains(&place.root) || space.len() < 0x40 {
            continue;
        }
        let word = |at: usize| u16::from_le_bytes([space[at], space[at + 1]]);
        let mut line = format!(
            "  {:02x}:{:02x}.{} {:04x}:{:04x} class {:02x}{:02x}{:02x}",
            f.bus,
            f.device,
            f.function,
            word(0),
            word(2),
            space[0x0B],
            space[0x0A],
            space[0x09]
        );
        let pin = space[0x3D];
        if (1..=4).contains(&pin) {
            line += &match ns.pci_interrupt(&place, pin) {
                Some(r) => format!(
                    ", INT{}# on GSI {} ({}, active {})",
                    (b'A' + pin - 1) as char,
                    r.gsi,
                    if r.level { "level" } else { "edge" },
                    if r.active_low { "low" } else { "high" }
                ),
                None => format!(", INT{}# not routed", (b'A' + pin - 1) as char),
            };
        }
        let companion = ns.pci_companion(&place);
        match &companion {
            Some(c) => println!("{line}: {c}"),
            None => println!("{line}"),
        }
        for d in companion.iter().flat_map(|c| ns.children(c)) {
            let id = [&d.hid].into_iter().chain(&d.cids).find(|id| !id.is_empty());
            let used = match d.resources.as_slice() {
                _ if !d.resource_error.is_empty() => d.resource_error,
                [] => "uses nothing".to_string(),
                r => r.iter().map(resource).collect::<Vec<_>>().join("; "),
            };
            println!("      {} ({}): {used}", d.path, id.map_or("no id", |id| id));
        }
    }
    Ok(())
}

/// Says what went wrong as `what` was done.
fn say(faults: &Faults, what: &str) {
    if faults.count > 0 {
        println!("{} fault(s) as {what}:", faults.count);
    }
    for fault in &faults.first {
        println!("  {fault}");
    }
}

/// Where function `f` is among `functions` (each with its configuration
/// space), as the device manager works it out (`ConfigSpace::place`): the
/// bridges above it, each the one whose secondary bus is the bus below,
/// up to a bus none leads to.
fn place(functions: &BTreeMap<Function, Vec<u8>>, f: &Function) -> PciPlace {
    let bridge_to = |bus: u8| {
        functions.iter().find(|(b, space)| {
            b.segment == f.segment
                && b.bus != bus
                && space.len() > 0x19
                && space[0x0E] & 0x7F == 1
                && space[0x19] == bus
        })
    };
    let mut bridges = Vec::new();
    let mut bus = f.bus;
    while bridges.len() < 255
        && let Some((bridge, _)) = bridge_to(bus)
    {
        bridges.push((bridge.device, bridge.function));
        bus = bridge.bus;
    }
    bridges.reverse();
    PciPlace { root: bus, bridges, slot: f.device, function: f.function }
}

/// The definition blocks in `dir`, in the firmware's order: the DSDT, then
/// the SSDTs as Linux numbers them.
fn definition_blocks(dir: &Path) -> Result<Vec<(String, Vec<u8>)>> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut blocks = Vec::new();
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let order = match name.strip_prefix("SSDT") {
            Some(n) => 1 + n.trim_end_matches(".dat").parse::<u32>().unwrap_or(0),
            None if name.starts_with("DSDT") => 0,
            None => continue,
        };
        let data = std::fs::read(e.path()).map_err(|e| format!("{name}: {e} (the tables are root's: copy them)"))?;
        if data.len() < 36 {
            return Err(format!("{name} is not an ACPI table"));
        }
        blocks.push((order, name, data));
    }
    if !blocks.iter().any(|b| b.0 == 0) {
        return Err(format!("no DSDT in {}", dir.display()));
    }
    blocks.sort();
    Ok(blocks.into_iter().map(|(_, n, d)| (n, d)).collect())
}

/// The configuration spaces in `dir`, named as `/sys/bus/pci/devices` names
/// them (`0000:00:1f.3`, with a `config` file) or as `00:1f.3` files.
fn spaces(dir: &Path) -> Option<BTreeMap<Function, Vec<u8>>> {
    let mut spaces = BTreeMap::new();
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(f) = pci_function(&name) else { continue };
        let file = if e.path().is_dir() { e.path().join("config") } else { e.path() };
        if let Ok(bytes) = std::fs::read(file) {
            spaces.insert(f, bytes);
        }
    }
    Some(spaces)
}

/// `0000:00:1f.3` or `00:1f.3`.
fn pci_function(name: &str) -> Option<Function> {
    let parts: Vec<&str> = name.split(':').collect();
    let (segment, bus, rest) = match parts.as_slice() {
        [s, b, r] => (u16::from_str_radix(s, 16).ok()?, *b, *r),
        [b, r] => (0, *b, *r),
        _ => return None,
    };
    let (device, function) = rest.split_once('.')?;
    Some(Function {
        segment,
        bus: u8::from_str_radix(bus, 16).ok()?,
        device: u8::from_str_radix(device, 16).ok()?,
        function: function.parse().ok()?,
    })
}

/// Puts `NAME=VALUE` where the firmware keeps the variable: its field of a
/// `SystemMemory` region.
fn set(machine: &Machine<'_>, computer: &mut Computer, spec: &str) -> Result {
    let bad = |why: &str| format!("--set {spec}: {why}");
    let (name, value) = spec.split_once('=').ok_or_else(|| bad("NAME=VALUE expected"))?;
    let value = match value.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => value.parse(),
    }
    .map_err(|_| bad("not a number"))?;
    let node = machine.find(Node::ROOT, name).map_err(|e| bad(&e.to_string()))?;
    let Ok(Declaration::Field(Field { region: Some(region), bank: None, offset, bits, .. })) =
        machine.declaration(node)
    else {
        return Err(bad("not a region's field"));
    };
    let Ok(Declaration::Region { space: AddressSpace::SystemMemory, address, .. }) = machine.declaration(region) else {
        return Err(bad("not in firmware memory"));
    };
    if offset % 8 != 0 || bits % 8 != 0 || bits > 64 {
        return Err(bad("not whole bytes"));
    }
    let at = address + u64::from(offset / 8);
    computer.memory.extend((at..).zip(value.to_le_bytes()).take(bits as usize / 8));
    let path = machine.path(node);
    println!("{path} = {value:#x} (at {at:#x})");
    Ok(())
}

fn ranges(r: &[std::ops::Range<u64>]) -> String {
    r.iter().map(|r| format!("{:#x}-{:#x}", r.start, r.end - 1)).collect::<Vec<_>>().join(", ")
}

fn resource(r: &AcpiResource) -> String {
    let list = |v: &[u32]| v.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    match r {
        AcpiResource::Irq { irqs, edge, active_low, .. } => format!(
            "interrupt {} ({}, active {})",
            list(irqs),
            if *edge { "edge" } else { "level" },
            if *active_low { "low" } else { "high" }
        ),
        AcpiResource::Io { base, length } => format!("I/O {base:#x} ({length})"),
        AcpiResource::Memory { base, length } => format!("memory {base:#x} ({length:#x})"),
        AcpiResource::Gpio { interrupt, pins, controller, .. } => {
            let pins = pins.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(",");
            format!("GPIO{} {pins} on {controller}", if *interrupt { " interrupt" } else { "" })
        }
        AcpiResource::Spi { chip_select, speed_hz, controller, .. } => {
            format!("SPI chip select {chip_select} at {speed_hz} Hz on {controller}")
        }
        AcpiResource::I2c { address, speed_hz, controller, .. } => {
            format!("I2C {address:#x} at {speed_hz} Hz on {controller}")
        }
        AcpiResource::Other { kind } => format!("descriptor {kind:#x}"),
    }
}
