// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! QEMU's PC: the q35 machine (its ICH9 chipset), with EDK II's OVMF for
//! its firmware.

use std::path::Path;

use crate::architecture::Iommu;
use crate::qemu::Screen;

/// QEMU's emulator of the PC.
pub const BINARY: &str = "qemu-system-x86_64";

/// Where Linux distributions install OVMF, besides QEMU's own data
/// directories: Debian and Ubuntu, Fedora, Arch.
pub const FIRMWARE_DIRS: &[&str] = &["/usr/share/OVMF", "/usr/share/edk2/ovmf", "/usr/share/edk2/x64"];

/// The firmware and its variable store, as QEMU's own builds name them and
/// as Linux distributions do (Debian and Ubuntu, Fedora, Arch): both from
/// one place, as their sizes must match.
pub const FIRMWARE_FILES: &[(&str, &str)] = &[
    ("edk2-x86_64-code.fd", "edk2-i386-vars.fd"),
    ("OVMF_CODE.fd", "OVMF_VARS.fd"),
    ("OVMF_CODE_4M.fd", "OVMF_VARS_4M.fd"),
    ("OVMF_CODE.4m.fd", "OVMF_VARS.4m.fd"),
];

/// What installs the firmware.
pub const FIRMWARE_PACKAGES: &str = "the ovmf or edk2-ovmf package";

/// Memory that the firmware `code` needs blank at every reset, as it is at
/// power-on (its start and size), if any: OVMF's IGVM parameter area, from
/// the IGVM descriptor its reset vector carries (`OvmfPkg/ResetVector/X64/
/// IgvmMetadata.asm`): `IGVM`, its length, version 1 and the number of its
/// sections, then the sections, each a start (or offset), a size and an id,
/// the parameter area's 0x100.
///
/// OVMF reads the area at every boot for the number of processors and a
/// memory map that a VM started from an IGVM file is given there, without
/// telling whether this boot is one: a count it finds is taken as the
/// machine's. Before edk2's e4f99a8554 (December 2025) it also leaves the
/// area to the operating system as ordinary memory, which QEMU's resets
/// keep. So whatever Veda left there can pass for a processor count after a
/// reset (a program's header once had a 6 there), and the firmware then
/// waits for ever for processors that do not exist.
pub fn blank_at_reset(code: &[u8]) -> Option<(u64, u64)> {
    const PARAM_AREA: u32 = 0x100;
    let word = |at: usize| code.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let mut from = 0;
    while let Some(at) = code[from..].windows(4).position(|w| w == b"IGVM").map(|i| from + i) {
        from = at + 4;
        let (Some(length), Some(1), Some(sections)) = (word(at + 4), word(at + 8), word(at + 12)) else {
            continue;
        };
        if sections > 16 || length != 16 + 12 * sections {
            continue;
        }
        for section in (0..sections as usize).map(|i| at + 16 + 12 * i) {
            if let (Some(start), Some(size), Some(PARAM_AREA)) = (word(section), word(section + 4), word(section + 8))
                && size > 0
            {
                return Some((start as u64, size as u64));
            }
        }
    }
    None
}

/// The display, at 00:01.0 (where `-vga std` puts it, before any other
/// device takes it), as `id`: QEMU's standard VGA, whose memory holds the
/// firmware's framebuffer, and which Linux's bochs driver drives in the
/// driver VM; its EDID gives `screen` as its own size.
pub fn display_args(id: &str, screen: Screen) -> Vec<String> {
    let Screen { width: w, height: h, refresh } = screen;
    // Its memory holds a frame of the screen, for the firmware and for
    // Linux's driver: QEMU's 16 MiB up to 2560x1600, a power of two above.
    let memory = (w as u64 * h as u64 * 4).div_ceil(1 << 20).next_power_of_two().max(16);
    vec![
        String::from("-device"),
        format!("VGA,id={id},addr=0x1,xres={w},yres={h},refresh_rate={refresh},vgamem_mb={memory}"),
    ]
}

/// The machine's own arguments: the PC (q35), with its keyboard controller
/// (PS/2's, the i8042) if `keyboard`, and without it as on many PCs, keys
/// then only coming through USB; with an IOMMU if `iommu` says so, of the
/// kind this computer's processor comes with (`amd`: AMD-Vi, else Intel's
/// VT-d), remapping interrupts, which needs the I/O APIC in QEMU, not in
/// KVM, and comes before the devices it translates; KVM when the host
/// offers it, or otherwise the TCG emulator (multi-threaded, one host
/// thread per vCPU); and QEMU's most capable processor.
///
/// AMD-Vi's PCI function is at 00:1e.0: QEMU would otherwise put it in
/// the first free slot, the display's 00:01.0. It translates devices'
/// addresses only with `dma-remap`, and reaches x2APIC destinations only
/// with `xtsup`.
///
/// With devices of this computer's behind it ([`Iommu::Shadowed`], which is
/// VT-d's alone) the IOMMU is in caching mode, in which a guest tells it of
/// every mapping it makes, not only of those it takes away (Veda's driver
/// does:
/// `implementation/kernel/source/architectures/amd64/iommu`), and
/// translates addresses as wide as this computer's does: 48 bits (four
/// levels of tables) where that one does, else 39 (three levels).
pub fn machine_args(keyboard: bool, iommu: Iommu) -> Vec<String> {
    // AMD-V is this computer's processor's: its machines have AMD-Vi.
    machine_args_for(keyboard, iommu, Path::new("/sys/module/kvm_amd").exists())
}

/// [`machine_args`], for a computer with an AMD processor or not.
fn machine_args_for(keyboard: bool, iommu: Iommu, amd: bool) -> Vec<String> {
    let mut machine = String::from("q35");
    if !keyboard {
        machine.push_str(",i8042=off");
    }
    if iommu != Iommu::None {
        machine.push_str(",kernel-irqchip=split");
    }
    let mut args = vec!["-machine".to_string(), machine];
    match iommu {
        Iommu::None => {}
        Iommu::Emulated | Iommu::Shadowed { .. } if amd => args.extend(
            [
                "-device",
                "AMDVI-PCI,id=amdvi-pci,addr=0x1e",
                "-device",
                "amd-iommu,pci-id=amdvi-pci,dma-remap=on,intremap=on,xtsup=on",
            ]
            .map(String::from),
        ),
        Iommu::Emulated => args.extend(["-device", "intel-iommu,intremap=on,eim=on"].map(String::from)),
        Iommu::Shadowed { bits } => {
            let width = if bits >= 48 { 48 } else { 39 };
            args.push(String::from("-device"));
            args.push(format!("intel-iommu,intremap=on,eim=on,caching-mode=on,aw-bits={width}"));
        }
    }
    args.extend(["-accel", "kvm", "-accel", "tcg,thread=multi", "-cpu", "max"].map(String::from));
    args
}

/// How wide the addresses are that this computer's IOMMU `unit` (its
/// directory in sysfs, Intel's VT-d) translates: its capability register's
/// maximum guest address width (MGAW, bits 21:16, less one). `None`: not a
/// VT-d unit, or one too narrow for the machine's (below 39 bits).
pub fn host_iommu_bits(unit: &Path) -> Option<u8> {
    let cap = std::fs::read_to_string(unit.join("intel-iommu/cap")).ok()?;
    let cap = u64::from_str_radix(cap.trim().trim_start_matches("0x"), 16).ok()?;
    let bits = ((cap >> 16) & 0x3F) as u8 + 1;
    (bits >= 39).then_some(bits)
}

/// The machine's HD Audio controller: the ICH9's.
pub const HDA_CONTROLLER: &str = "ich9-intel-hda";

/// The device through which the guest ends QEMU with an exit code
/// (`isa-debug-exit`), at the I/O port the kernel writes it at
/// (`implementation/kernel/source/architectures/amd64/power.rs`).
pub const DEBUG_EXIT: &str = "isa-debug-exit,iobase=0xf4,iosize=0x04";

/// Where each processor is, from QEMU's `info registers -a`: the code
/// segment's selector and the instruction pointer, whether it halted, and
/// what a fault in the kernel leaves: the `GS` base, through which the
/// kernel reaches its per-CPU data (user space's, after a fault between
/// its `swapgs` and the return to user space), and `CR2`, the address of
/// the last page fault.
pub fn processors(registers: &str) -> String {
    let mut out = Vec::new();
    let (mut cpu, mut rip, mut halted, mut gs) = ("", "", false, "");
    for line in registers.lines() {
        if let Some(n) = line.strip_prefix("CPU#") {
            (cpu, gs) = (n.trim(), "");
        } else if let Some(rest) = line.strip_prefix("RIP=") {
            rip = rest.split_whitespace().next().unwrap_or_default();
            halted = rest.split_whitespace().any(|w| w == "HLT=1");
        } else if let Some(rest) = line.strip_prefix("CS =") {
            let cs = rest.split_whitespace().next().unwrap_or_default();
            out.push(format!("processor {cpu} at {cs}:{rip}{}", if halted { " halted" } else { "" }));
        } else if let Some(rest) = line.strip_prefix("GS =") {
            gs = rest.split_whitespace().nth(1).unwrap_or_default();
        } else if line.starts_with("CR0=")
            && let Some(last) = out.last_mut()
        {
            let cr2 = line.split_whitespace().find_map(|w| w.strip_prefix("CR2=")).unwrap_or_default();
            last.push_str(&format!(" (GS base {gs}, CR2 {cr2})"));
        }
    }
    if out.is_empty() { String::from("no processors") } else { out.join(", ") }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An IGVM descriptor as OVMF's reset vector carries it, with `sections`
    /// (start or offset, size, id), amid other bytes.
    fn descriptor(sections: &[(u32, u32, u32)], version: u32) -> Vec<u8> {
        let mut image = b"..IGVM?..".to_vec();
        image.extend(b"IGVM");
        for v in [16 + 12 * sections.len() as u32, version, sections.len() as u32] {
            image.extend(v.to_le_bytes());
        }
        for &(a, b, c) in sections {
            image.extend([a, b, c].iter().flat_map(|v| v.to_le_bytes()));
        }
        image.extend(b"more");
        image
    }

    #[test]
    fn the_igvm_parameter_area_is_blanked() {
        // As Ubuntu's OVMF 2025.11 has it: the area, its memory map and its
        // processor count, then the HOB area.
        let ovmf =
            descriptor(&[(0x812000, 0x1000, 0x100), (0, 0xc0, 0x101), (0xc0, 16, 0x102), (0x813000, 0x1000, 0x200)], 1);
        assert_eq!(blank_at_reset(&ovmf), Some((0x812000, 0x1000)));
        // Without one (an older OVMF, or a build without the area), or of
        // another version: nothing to blank.
        assert_eq!(blank_at_reset(&descriptor(&[(0x813000, 0x1000, 0x200)], 1)), None);
        assert_eq!(blank_at_reset(&descriptor(&[(0x812000, 0x1000, 0x100)], 2)), None);
        assert_eq!(blank_at_reset(b"no descriptor here"), None);
    }

    #[test]
    fn the_machine_has_what_it_is_asked_for() {
        let machine_args = |keyboard, iommu| machine_args_for(keyboard, iommu, false);
        assert_eq!(
            machine_args(true, Iommu::None),
            ["-machine", "q35", "-accel", "kvm", "-accel", "tcg,thread=multi", "-cpu", "max"]
        );
        assert_eq!(
            machine_args(false, Iommu::Emulated),
            [
                "-machine",
                "q35,i8042=off,kernel-irqchip=split",
                "-device",
                "intel-iommu,intremap=on,eim=on",
                "-accel",
                "kvm",
                "-accel",
                "tcg,thread=multi",
                "-cpu",
                "max"
            ]
        );
    }

    #[test]
    fn an_amd_computers_machine_has_amd_vi() {
        assert_eq!(machine_args_for(true, Iommu::None, true), machine_args_for(true, Iommu::None, false));
        assert_eq!(
            machine_args_for(false, Iommu::Emulated, true),
            [
                "-machine",
                "q35,i8042=off,kernel-irqchip=split",
                "-device",
                "AMDVI-PCI,id=amdvi-pci,addr=0x1e",
                "-device",
                "amd-iommu,pci-id=amdvi-pci,dma-remap=on,intremap=on,xtsup=on",
                "-accel",
                "kvm",
                "-accel",
                "tcg,thread=multi",
                "-cpu",
                "max"
            ]
        );
    }

    /// With this computer's devices behind it, the IOMMU is told of every
    /// mapping, and is as wide as this computer's: an Alder Lake laptop's
    /// translates 39 bits (its capability register, as sysfs has it).
    #[test]
    fn an_iommu_with_this_computers_devices_is_as_wide_as_its_own() {
        let device = |iommu| machine_args_for(true, iommu, false)[3].clone();
        assert_eq!(device(Iommu::Shadowed { bits: 39 }), "intel-iommu,intremap=on,eim=on,caching-mode=on,aw-bits=39");
        assert_eq!(device(Iommu::Shadowed { bits: 46 }), "intel-iommu,intremap=on,eim=on,caching-mode=on,aw-bits=39");
        assert_eq!(device(Iommu::Shadowed { bits: 48 }), "intel-iommu,intremap=on,eim=on,caching-mode=on,aw-bits=48");
        let unit = std::env::temp_dir().join(format!("automation-iommu-{}", std::process::id()));
        std::fs::create_dir_all(unit.join("intel-iommu")).unwrap();
        let bits = |cap: &str| {
            std::fs::write(unit.join("intel-iommu/cap"), cap).unwrap();
            host_iommu_bits(&unit)
        };
        assert_eq!(bits("d2008c40660462\n"), Some(39));
        assert_eq!(bits("0x8d2008c406f0466\n"), Some(48));
        assert_eq!(bits("d2008c40250462\n"), None);
        assert_eq!(bits("no register"), None);
        let _ = std::fs::remove_dir_all(&unit);
        assert_eq!(host_iommu_bits(&unit), None);
    }

    #[test]
    fn processors_are_where_their_registers_say() {
        let registers = "CPU#0\nRAX=0000000000000000 RBX=0000000000000000\n\
            RIP=000000000000fff0 RFL=00000002 [-------] CPL=0 II=0 A20=1 SMM=0 HLT=0\n\
            ES =0000 0000000000000000 0000ffff 00009300\n\
            CS =f000 00000000ffff0000 0000ffff 00009b00\n\
            CPU#1\nRIP=ffffffff80029bf0 RFL=00000246 [---Z-P-] CPL=0 II=0 A20=1 SMM=0 HLT=1\n\
            CS =0008 0000000000000000 ffffffff 00a09b00 DPL=0 CS64 [-RA]\n";
        assert_eq!(
            processors(registers),
            "processor 0 at f000:000000000000fff0, processor 1 at 0008:ffffffff80029bf0 halted"
        );
        assert_eq!(processors(""), "no processors");
    }

    #[test]
    fn processors_show_what_a_fault_in_the_kernel_leaves() {
        // A fault between `swapgs` and `iretq`, which the kernel's report of
        // it faulted on: user space's GS base, and the per-CPU data at its
        // offset (24) from it.
        let registers = "CPU#0\n\
            RIP=ffffffff8005ca32 RFL=00000046 [---Z-P-] CPL=0 II=0 A20=1 SMM=0 HLT=1\n\
            CS =0008 0000000000000000 ffffffff 00a09b00 DPL=0 CS64 [-RA]\n\
            GS =0000 0000000000000000 ffffffff 00c00000\n\
            CR0=80050033 CR2=0000000000000018 CR3=000000007ea26000 CR4=003506a0\n\
            CPU#1\nRIP=ffffffff8004a6e5 RFL=00000246 [---Z-P-] CPL=0 II=0 A20=1 SMM=0 HLT=1\n\
            CS =0008 0000000000000000 ffffffff 00a09b00 DPL=0 CS64 [-RA]\n\
            GS =0000 ffffffff80078840 ffffffff 00c00000\n\
            CR0=80050033 CR2=0000000000000000 CR3=000000007ea26000 CR4=003506a0\n";
        assert_eq!(
            processors(registers),
            "processor 0 at 0008:ffffffff8005ca32 halted (GS base 0000000000000000, CR2 0000000000000018), \
             processor 1 at 0008:ffffffff8004a6e5 halted (GS base ffffffff80078840, CR2 0000000000000000)"
        );
    }
}
