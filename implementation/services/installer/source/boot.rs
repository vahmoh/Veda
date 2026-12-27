// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The small files that make a computer start an installed Veda: where
//! each goes, and what it says.
//!
//! On **Veda's system partition**, beside the system image, the boot
//! configuration the loader reads ([`boot_config`]): it names the
//! partitions of this installation by their GUIDs, so that the system
//! finds its home whichever disk the firmware counts first.
//!
//! On **the EFI system partition**, in a directory of Veda's own
//! ([`DIRECTORY`]) as every system has one there:
//!
//! * Veda's loader, with the kernel in it, under the name of its
//!   architecture ([`Names`]);
//! * the loader's configuration ([`loader_config`]): which partition is
//!   Veda's system, and whether Veda is to start first;
//! * an entry for GRUB's menu ([`grub_entry`]) and a script that adds it
//!   to the GRUB of a Linux on the computer ([`grub_script`]). Veda writes
//!   to no partition of another system, so the entry is added from that
//!   Linux, with one command;
//! * a note for whoever finds the directory ([`README`]).
//!
//! The loader also goes to the path firmware starts when it knows no
//! other ([`Names::fallback`]), where no system has put its own.

use std::fmt::Write;

use disks::Guid;

/// Veda's directory on the EFI system partition, and the loader's
/// configuration in it: where the loader looks for them.
pub use bootorder::{CONFIG as LOADER_CONFIG, DIRECTORY, Names};
/// GRUB's menu entry and the script that adds it, in [`DIRECTORY`].
pub const GRUB_ENTRY: &str = "EFI/veda/grub.cfg";
pub const GRUB_SCRIPT: &str = "EFI/veda/add-to-grub.sh";
pub const README_PATH: &str = "EFI/veda/README.TXT";

/// The system's files on Veda's system partition, where the loader looks
/// for them on a USB stick too.
pub const IMAGE: &str = "VEDA/INITRD.IMG";
pub const BOOT_CONFIG: &str = "VEDA/BOOT.CFG";

/// The seconds the loader's menu waits where the computer has other
/// systems to start.
pub const MENU_SECONDS: u32 = 5;

/// The words Veda's loader carries in its file
/// (`implementation/bootloader`), by which an installation knows a loader
/// of Veda's from another system's: the one where firmware looks when it
/// knows no entry is replaced only if it is Veda's.
pub const LOADER_MARK: &[u8] = bootorder::MARK.as_bytes();

/// The largest file that is read to see whether it is Veda's loader.
pub const MOST_LOADER: usize = 16 << 20;

/// Whether `file` is a loader of Veda's.
pub fn is_loader(file: &[u8]) -> bool {
    file.windows(LOADER_MARK.len()).any(|part| part == LOADER_MARK)
}

/// What the installed system's boot configuration says besides where its
/// partitions are: carried over from the system that installs it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Carried {
    /// The screen resolution the loader asks the firmware for.
    pub resolution: Option<(u32, u32)>,
    /// More words for the kernel command line.
    pub words: Vec<String>,
}

impl Carried {
    /// From the installer's arguments: `install.resolution=1920x1080`,
    /// `install.words=tz=+01:00,log=debug`. What it cannot read it leaves
    /// out.
    pub fn parse<'a>(args: impl Iterator<Item = &'a str>) -> Carried {
        let mut carried = Carried::default();
        for arg in args {
            if let Some(value) = arg.strip_prefix("install.resolution=") {
                carried.resolution = value.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
            } else if let Some(value) = arg.strip_prefix("install.words=") {
                let plain = |w: &&str| !w.is_empty() && w.bytes().all(|b| b.is_ascii_graphic());
                carried.words = value.split(',').filter(plain).map(String::from).collect();
            }
        }
        carried
    }
}

/// The boot configuration of an installed Veda whose home is the
/// partition `home` and whose language models are on `models`.
pub fn boot_config(carried: &Carried, home: &Guid, models: Option<&Guid>) -> String {
    let mut text = String::from("# Veda boot configuration (read by the UEFI loader)\n");
    if let Some((w, h)) = carried.resolution {
        let _ = writeln!(text, "resolution={w}x{h}");
    }
    let _ = write!(text, "cmdline=home={home}");
    if let Some(models) = models {
        let _ = write!(text, " models.disk={models}");
    }
    for word in &carried.words {
        let _ = write!(text, " {word}");
    }
    text.push('\n');
    text
}

/// The loader's configuration (`bootorder::Installed` reads it): Veda's
/// system is the partition `system`; Veda starts `first`, or the computer
/// goes on starting what it does; this installation's number is
/// `installation`.
pub fn loader_config(system: &Guid, first: bool, installation: u64) -> String {
    format!(
        "# Veda's loader reads this (documentation/INSTALLING.md).\n\
         # The partition Veda's system is on, by its GUID:\n\
         system={system}\n\
         # Where Veda goes among the systems the computer starts, the first\n\
         # time its loader runs: first, or last.\n\
         order={}\n\
         # The seconds its menu waits where there are other systems to start.\n\
         menu={MENU_SECONDS}\n\
         # This installation's number: the loader tells the computer of each\n\
         # installation once.\n\
         installation={installation:016x}\n",
        if first { "first" } else { "last" }
    )
}

/// How GRUB names a FAT file system: its number, in two halves.
pub fn grub_uuid(id: u32) -> String {
    format!("{:04X}-{:04X}", id >> 16, id & 0xFFFF)
}

/// An entry for GRUB's menu that starts Veda's loader `names.loader` from
/// the EFI system partition whose file system has the number `id`.
pub fn grub_entry(names: &Names, id: u32) -> String {
    format!(
        "menuentry 'Veda' --class veda --class os {{\n\
         \tinsmod part_gpt\n\
         \tinsmod fat\n\
         \tinsmod chain\n\
         \tsearch --no-floppy --fs-uuid --set=root {}\n\
         \tchainloader /{}\n\
         }}\n",
        grub_uuid(id),
        names.loader
    )
}

/// The script that adds [`grub_entry`] to the GRUB of the Linux it is run
/// from.
pub fn grub_script() -> &'static str {
    GRUB_SCRIPT_TEXT
}

const GRUB_SCRIPT_TEXT: &str = r##"#!/bin/sh
# Adds Veda to the GRUB menu of this Linux, or takes it out again.
#
# Veda's installer put this file on the EFI system partition, beside
# Veda's loader. Run it as root from the Linux whose GRUB menu is to
# offer Veda:
#
#     sudo sh /boot/efi/EFI/veda/add-to-grub.sh
#
# (the partition may be mounted elsewhere: /efi, or /boot). To take the
# entry out of the menu again:
#
#     sudo sh /boot/efi/EFI/veda/add-to-grub.sh remove
#
# It writes one file, /etc/grub.d/25_veda, and has GRUB make its menu
# again. Nothing else on this system is changed.

set -eu

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
entry=$here/grub.cfg
scripts=${VEDA_GRUB_SCRIPTS:-/etc/grub.d}
target=$scripts/25_veda

fail() {
	echo "add-to-grub: $*" >&2
	exit 1
}

# Has GRUB make its menu again, with the command this distribution has.
remake() {
	if [ -n "${VEDA_GRUB_SCRIPTS:-}" ]; then
		return 0
	fi
	if command -v update-grub >/dev/null 2>&1; then
		update-grub
	elif command -v grub2-mkconfig >/dev/null 2>&1 && [ -d /boot/grub2 ]; then
		grub2-mkconfig -o /boot/grub2/grub.cfg
	elif command -v grub-mkconfig >/dev/null 2>&1 && [ -d /boot/grub ]; then
		grub-mkconfig -o /boot/grub/grub.cfg
	else
		echo "add-to-grub: $target is written. Now make GRUB's menu again with" >&2
		echo "add-to-grub: your distribution's command (grub-mkconfig, update-grub)." >&2
	fi
}

[ -d "$scripts" ] || fail "there is no $scripts here: this system does not use GRUB's menu scripts"
if [ -z "${VEDA_GRUB_SCRIPTS:-}" ] && [ "$(id -u)" != 0 ]; then
	fail "run this as root: sudo sh $0"
fi

if [ "${1:-add}" = remove ]; then
	rm -f "$target"
	remake
	echo "Veda is out of GRUB's menu."
	exit 0
fi

[ -r "$entry" ] || fail "$entry is missing: install Veda again to have it back"

{
	echo '#!/bin/sh'
	echo "# Veda's entry in GRUB's menu, from $entry."
	echo '# Made by add-to-grub.sh; "add-to-grub.sh remove" takes it out.'
	echo 'exec tail -n +5 "$0"'
	cat "$entry"
} >"$target.new"
chmod 755 "$target.new"
mv -f "$target.new" "$target"
remake
echo "Veda is in GRUB's menu."
"##;

/// A note for whoever finds Veda's directory on the EFI system partition.
pub const README: &str = "\
This directory belongs to Veda, an operating system installed on this
computer.

  vedax64.efi / vedaaa64.efi   Veda's loader and kernel, which the firmware
                               starts
  LOADER.CFG                   tells the loader where Veda's system is
  grub.cfg                     an entry for the GRUB menu of a Linux
  add-to-grub.sh               adds that entry: run it from that Linux as
                               root (sudo sh add-to-grub.sh)

Veda itself is on partitions of its own, named \"Veda\", \"Veda home\" and
\"Veda models\". To remove Veda: delete those partitions and this directory
from another system, and Veda's entry from the firmware's boot menu.
";

#[cfg(test)]
#[path = "../../../../verification/unit/services/installer/boot/tests.rs"]
mod tests;
