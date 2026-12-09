// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The disk a test installs Veda on (a script's `target-disk`), and what
//! the host sees of it afterwards (`expect-target-sound`).
//!
//! The disk is new and empty, or as a Linux leaves one: a GUID partition
//! table with an EFI system partition, a partition of Linux's and free
//! space after them. The EFI system partition holds a GRUB the host's
//! `grub-mkstandalone` builds, where a distribution keeps its own and
//! where firmware looks when it knows no entry, and the firmware has an
//! entry that starts it, as a PC's has once a Linux is installed. Its
//! menu has a stand-in for Linux, and Veda, if Veda's installer left its
//! entry for GRUB on the partition: the entry is read as the file's text
//! is, so what the test starts is what `add-to-grub.sh` puts into a
//! Linux's menu. The GRUB's configuration is in its own file (a
//! distribution's GRUB reads a `grub.cfg` beside it first, so there is
//! none).
//!
//! Afterwards the host checks what a guest cannot say of itself: that
//! `sgdisk` finds no fault with the partition table, that `fsck.vfat`
//! finds none with the FAT file systems (the EFI system partition, and
//! Veda's system partition), and that what was Linux's is as it was: its
//! partitions where they were, the data in them, and its GRUB.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::architecture;
use crate::image::fat32::{self, Fat32Builder};
use crate::image::pieces::{Part, Pieces, ReadAt};
use crate::ovmfvars::{self, Variable};
use crate::script::{Layout, Target};
use crate::util::{self, Result};

const MIB: u64 = 1 << 20;
const SECTOR: u64 = 512;

/// The Linux layout: an EFI system partition of the size distributions
/// make it, and a partition of Linux's, back to back from the first MiB.
const ESP_MIB: u64 = 300;
const LINUX_MIB: u64 = 4096;
const ESP_START: u64 = MIB;
const LINUX_START: u64 = ESP_START + ESP_MIB * MIB;

/// The partitions' own GUIDs, the same in every run (the firmware's entry
/// names the first).
const ESP_GUID: &str = "5e8d2c61-3f0a-4b7e-9c1d-2a6b8f4e7d10";
const LINUX_GUID: &str = "9b1f6a40-7c2e-4d35-8a90-c4e1d7b3f582";

/// The types of the partitions `fsck.vfat` checks: EFI system partitions,
/// and Veda's system partition.
const ESP_TYPE: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
const VEDA_SYSTEM_TYPE: &str = "ef57b965-1e27-455e-9068-216b2553ef67";
const LINUX_TYPE: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";

/// Where the GRUB is, as on a PC with Ubuntu, and its firmware entry.
const GRUB_DIRECTORY: &str = "EFI/ubuntu";
const GRUB_OPTION: u16 = 7;
const GRUB_NAME: &str = "ubuntu";

/// What the GRUB says on the serial port, for a test to wait for: that it
/// runs, and that its stand-in for Linux was started.
pub const GRUB_RUNS: &str = "GRUB of the test's Linux";
pub const LINUX_STARTS: &str = "the test's Linux would start here";

/// The host's programs a Linux layout and the checks need.
const TOOLS: [&str; 4] = ["sgdisk", "sfdisk", "fsck.vfat", "grub-mkstandalone"];

/// What this architecture's GRUB and removable-media loader are called.
fn platform() -> Option<(&'static str, &'static str, &'static str)> {
    match architecture::current().name {
        "amd64" => Some(("x86_64-efi", "grubx64.efi", "EFI/BOOT/BOOTX64.EFI")),
        "arm64" => Some(("arm64-efi", "grubaa64.efi", "EFI/BOOT/BOOTAA64.EFI")),
        _ => None,
    }
}

/// Why a script that needs the disk tools cannot run here, if it cannot.
pub fn missing_tools() -> Option<String> {
    if let Some(tool) = TOOLS.iter().find(|tool| util::find_on_path(tool).is_none()) {
        return Some(format!("needs {tool} on this computer"));
    }
    let Some((modules, ..)) = platform() else { return Some("needs a GRUB for this architecture".into()) };
    let directory = Path::new("/usr/lib/grub").join(modules);
    (!directory.is_dir()).then(|| format!("needs GRUB's modules for {modules} ({})", directory.display()))
}

/// The disk's file.
pub fn path() -> PathBuf {
    util::out_dir().join("test-target.img")
}

fn grub_path() -> PathBuf {
    util::out_dir().join("test-grub.efi")
}

/// A megabyte that is told from any other: the data of the test's Linux.
fn data(seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut out = Vec::with_capacity(MIB as usize);
    while out.len() < MIB as usize {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.extend_from_slice(&state.to_le_bytes());
    }
    out
}

/// Where the data of the test's Linux is: at the start of its partition,
/// in the middle, and at its end.
fn data_places() -> [u64; 3] {
    [LINUX_START, LINUX_START + LINUX_MIB / 2 * MIB, LINUX_START + (LINUX_MIB - 1) * MIB]
}

/// The GRUB's configuration: what a distribution's `grub.cfg` is to its
/// GRUB, with the entry Veda's installer left for it, if it did.
fn grub_config() -> String {
    format!(
        "serial --unit=0 --speed=115200\n\
         terminal_output console serial\n\
         echo \"{GRUB_RUNS}\"\n\
         set timeout=2\n\
         set default=0\n\
         menuentry 'Linux' {{\n\
         \techo \"{LINUX_STARTS}\"\n\
         \tsleep 3600\n\
         }}\n\
         if search --no-floppy --file --set=veda /EFI/veda/grub.cfg; then\n\
         \tsource ($veda)/EFI/veda/grub.cfg\n\
         \tset default=Veda\n\
         \techo \"GRUB has an entry for Veda\"\n\
         fi\n"
    )
}

/// Builds the GRUB, one file with its modules and its configuration in it.
fn build_grub() -> Result<Vec<u8>> {
    let (modules, ..) = platform().ok_or("no GRUB for this architecture")?;
    let config = util::out_dir().join("test-grub.cfg");
    util::write(&config, grub_config())?;
    let wanted =
        "part_gpt fat chain search search_fs_file search_fs_uuid echo sleep serial terminal configfile normal test";
    let mut command = Command::new("grub-mkstandalone");
    command.args(["-O", modules, "--locales=", "--fonts=", "--themes="]);
    command.arg(format!("--modules={wanted}"));
    command.arg("-o").arg(grub_path());
    command.arg(format!("boot/grub/grub.cfg={}", config.display()));
    quietly(&mut command)?;
    util::read(&grub_path())
}

/// Runs `command`, and returns what it printed; its failure says it.
fn quietly(command: &mut Command) -> Result<String> {
    let shown = format!("{command:?}");
    let output = command.output().map_err(|e| format!("failed to start {shown}: {e}"))?;
    let printed = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    if output.status.success() { Ok(printed) } else { Err(format!("{shown} failed ({}):\n{printed}", output.status)) }
}

/// The firmware's entry for the GRUB, and its place in the order: what a
/// Linux's installer leaves in a PC's firmware.
fn firmware_entry(grub: &str) -> Result<Vec<Variable>> {
    let global = ovmfvars::guid("8be4df61-93ca-11d2-aa0d-00e098032b8c").ok_or("the global variables' GUID")?;
    // A hard-drive node: the partition's number, where it is, and its
    // GUID as its signature.
    let mut drive = [0u8; bootorder::path::HARD_DRIVE_SIZE];
    drive[..4].copy_from_slice(&[4, 1, 42, 0]);
    drive[4..8].copy_from_slice(&1u32.to_le_bytes());
    drive[8..16].copy_from_slice(&(ESP_START / SECTOR).to_le_bytes());
    drive[16..24].copy_from_slice(&(ESP_MIB * MIB / SECTOR).to_le_bytes());
    drive[24..40].copy_from_slice(&ovmfvars::guid(ESP_GUID).ok_or("the partition's GUID")?);
    drive[40] = 2;
    drive[41] = 2;
    let mut option = [0u8; 512];
    let length = bootorder::option::build(&mut option, GRUB_NAME, &drive, &format!("{GRUB_DIRECTORY}/{grub}"))
        .ok_or("the firmware's entry for GRUB does not fit")?;
    // Non-volatile, for boot and run time.
    let attributes = 7;
    Ok(vec![
        Variable { name: format!("Boot{GRUB_OPTION:04X}"), guid: global, attributes, data: option[..length].to_vec() },
        Variable { name: "BootOrder".into(), guid: global, attributes, data: GRUB_OPTION.to_le_bytes().to_vec() },
    ])
}

/// Makes the disk anew; returns the variables the firmware has with it.
pub fn prepare(target: Target) -> Result<Vec<Variable>> {
    let path = path();
    util::create_dir_all(&util::out_dir())?;
    let length = u64::from(target.mib) * MIB;
    let mut disk = Pieces::new(length);
    if target.layout == Layout::Empty {
        disk.write(&path)?;
        return Ok(Vec::new());
    }
    if length < LINUX_START + (LINUX_MIB + 1024) * MIB {
        return Err(format!("{} MiB is too little for a disk a Linux is on", target.mib));
    }
    let (_, grub_name, removable) = platform().ok_or("no GRUB for this architecture")?;
    let grub = build_grub()?;
    let own = format!("{GRUB_DIRECTORY}/{grub_name}");
    let mut files = Fat32Builder::new("ESP");
    files.add_file(&own, &grub)?;
    files.add_file(removable, &grub)?;
    disk.place(ESP_START, files.build((ESP_MIB * MIB / SECTOR) as u32, (ESP_START / SECTOR) as u32)?);
    for (number, place) in data_places().into_iter().enumerate() {
        disk.put(place, data(number as u64 + 1));
    }
    disk.write(&path)?;
    // The partition table, as a Linux's installer writes it.
    let mut command = Command::new("sgdisk");
    command.arg("--clear");
    command.args(["-n", &format!("1:{}:+{ESP_MIB}M", ESP_START / SECTOR), "-t", "1:ef00"]);
    command.args(["-u", &format!("1:{ESP_GUID}"), "-c", "1:EFI System Partition"]);
    command.args(["-n", &format!("2:{}:+{LINUX_MIB}M", LINUX_START / SECTOR), "-t", "2:8300"]);
    command.args(["-u", &format!("2:{LINUX_GUID}"), "-c", "2:Linux"]);
    command.arg(&path);
    quietly(&mut command)?;
    firmware_entry(grub_name)
}

/// A partition, as `sfdisk` lists it.
#[derive(Debug, PartialEq, Eq)]
struct Partition {
    start: u64,
    length: u64,
    kind: String,
    id: String,
}

/// The disk's partitions.
fn partitions(path: &Path) -> Result<Vec<Partition>> {
    let listed = quietly(Command::new("sfdisk").arg("--json").arg(path))?;
    let start = listed.find('{').ok_or("sfdisk listed nothing")?;
    let table: serde_json::Value = serde_json::from_str(&listed[start..]).map_err(|e| format!("sfdisk's list: {e}"))?;
    let table = &table["partitiontable"];
    if table["label"] != "gpt" {
        return Err(format!("the disk has no GUID partition table ({})", table["label"]));
    }
    let entries = table["partitions"].as_array().cloned().unwrap_or_default();
    let field = |entry: &serde_json::Value, name: &str| entry[name].as_str().unwrap_or_default().to_ascii_lowercase();
    entries
        .iter()
        .map(|entry| {
            let sectors = |name: &str| entry[name].as_u64().ok_or(format!("a partition without its {name}"));
            Ok(Partition {
                start: sectors("start")? * SECTOR,
                length: sectors("size")? * SECTOR,
                kind: field(entry, "type"),
                id: field(entry, "uuid"),
            })
        })
        .collect()
}

/// Copies a partition of the disk into a file of its own, its stretches
/// of zeros left out, for a program that checks a file system in a file.
fn copy_out(disk: &File, partition: &Partition, to: &Path) -> Result {
    let fail = |e: std::io::Error| format!("writing {}: {e}", to.display());
    let file = File::create(to).map_err(fail)?;
    file.set_len(partition.length).map_err(fail)?;
    let mut block = vec![0u8; MIB as usize];
    let mut at = 0;
    while at < partition.length {
        let length = (partition.length - at).min(MIB) as usize;
        ReadAt::read_at(disk, partition.start + at, &mut block[..length])?;
        if block[..length].iter().any(|&byte| byte != 0) {
            file.write_all_at(&block[..length], at).map_err(fail)?;
        }
        at += length as u64;
    }
    Ok(())
}

/// Checks the disk: its partition table and its FAT file systems.
pub fn check() -> Result {
    let path = path();
    let verified = quietly(Command::new("sgdisk").arg("-v").arg(&path))?;
    if !verified.contains("No problems found") {
        return Err(format!("sgdisk finds fault with the target disk's partition table:\n{verified}"));
    }
    let partitions = partitions(&path)?;
    let disk = File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let copy = util::out_dir().join("test-target-part.img");
    let mut checked = 0;
    for (number, partition) in partitions.iter().enumerate() {
        if ![ESP_TYPE, VEDA_SYSTEM_TYPE].contains(&partition.kind.as_str()) {
            continue;
        }
        copy_out(&disk, partition, &copy)?;
        let result = quietly(Command::new("fsck.vfat").arg("-n").arg(&copy));
        util::remove_file(&copy)?;
        result.map_err(|e| format!("fsck.vfat finds fault with partition {} of the target disk: {e}", number + 1))?;
        checked += 1;
    }
    if checked == 0 {
        return Err("the target disk has no FAT file system to check".into());
    }
    util::status("Checked", format!("the target disk: its partition table and {checked} FAT file system(s)"));
    Ok(())
}

/// Checks that what was Linux's on the disk is as it was: its partitions
/// where they were, the data in them, and its GRUB.
pub fn check_kept() -> Result {
    let path = path();
    let partitions = &partitions(&path)?;
    let disk = &File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let was = [
        Partition { start: ESP_START, length: ESP_MIB * MIB, kind: ESP_TYPE.into(), id: ESP_GUID.into() },
        Partition { start: LINUX_START, length: LINUX_MIB * MIB, kind: LINUX_TYPE.into(), id: LINUX_GUID.into() },
    ];
    for partition in &was {
        if !partitions.contains(partition) {
            return Err(format!("a partition of the test's Linux is not as it was: {partition:?} in {partitions:?}"));
        }
    }
    for (number, place) in data_places().into_iter().enumerate() {
        if disk.bytes(place, MIB as usize)? != data(number as u64 + 1) {
            return Err(format!("the data of the test's Linux at byte {place} of the target disk has changed"));
        }
    }
    let (_, grub_name, removable) = platform().ok_or("no GRUB for this architecture")?;
    let grub = util::read(&grub_path())?;
    let esp = Part { image: disk, start: ESP_START, len: ESP_MIB * MIB };
    for file in [format!("{GRUB_DIRECTORY}/{grub_name}"), removable.to_string()] {
        if fat32::read_file(&esp, &file)? != grub {
            return Err(format!("{file} on the target disk is no longer the GRUB of the test's Linux"));
        }
    }
    util::status("Checked", "the target disk: what was Linux's is as it was");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The firmware's entry for the GRUB is one Veda's loader reads as a
    /// system on the EFI system partition.
    #[test]
    fn the_firmware_entry_is_a_system_on_the_partition() {
        let variables = firmware_entry("grubx64.efi").unwrap();
        assert_eq!(variables[0].name, "Boot0007");
        let option = bootorder::option::LoadOption::parse(&variables[0].data).unwrap();
        assert!(option.is_system());
        let mut name = [0u8; 16];
        assert_eq!(option.name(&mut name), "ubuntu");
        let partition = bootorder::path::partition(option.path).unwrap();
        assert_eq!(partition.to_string().to_ascii_lowercase(), ESP_GUID);
        assert!(bootorder::path::file(option.path).unwrap().is_named("EFI/ubuntu/grubx64.efi"));
        assert_eq!(variables[1].data, [7, 0]);
    }

    #[test]
    fn the_data_of_the_linux_is_told_apart() {
        assert_ne!(data(1), data(2));
        assert_eq!(data(3).len(), MIB as usize);
        assert_eq!(data(3), data(3));
    }
}
