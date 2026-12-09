// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What a partition is for, as its type says: the partitions of the
//! operating systems Veda may share a disk with, which an installation
//! shows a person and leaves alone, and Veda's own.

use crate::Guid;

/// The EFI system partition, where every operating system on the computer
/// keeps its loader, in a directory of its own (`\EFI\<name>`).
pub const EFI_SYSTEM: Guid = Guid::new(0xC12A7328, 0xF81F, 0x11D2, [0xBA, 0x4B, 0x00, 0xA0, 0xC9, 0x3E, 0xC9, 0x3B]);

/// Veda's system partition: a FAT32 file system with the kernel, the
/// system image and the boot configuration, which the loader reads through
/// the firmware. Its type is Veda's own, so that no other system takes it
/// for a second EFI system partition or gives it a drive letter.
pub const VEDA_SYSTEM: Guid = Guid::new(0xEF57B965, 0x1E27, 0x455E, [0x90, 0x68, 0x21, 0x6B, 0x25, 0x53, 0xEF, 0x67]);
/// Veda's home partition: the snapshots of `/home`, which the file system
/// alone reads and writes.
pub const VEDA_HOME: Guid = Guid::new(0x4606EA6E, 0x27FC, 0x401E, [0x88, 0xD6, 0x7C, 0xD5, 0xB3, 0x0C, 0xCE, 0x85]);
/// Veda's model partition: the language models, which the models service
/// alone reads and writes.
pub const VEDA_MODELS: Guid = Guid::new(0x7CE58C75, 0x2B09, 0x4D19, [0xBC, 0x29, 0x98, 0x98, 0xE5, 0x4B, 0x51, 0x37]);

/// The names Veda gives its partitions in the table, which other systems'
/// tools show.
pub const VEDA_SYSTEM_NAME: &str = "Veda";
pub const VEDA_HOME_NAME: &str = "Veda home";
pub const VEDA_MODELS_NAME: &str = "Veda models";
pub const EFI_SYSTEM_NAME: &str = "EFI system partition";

const MICROSOFT_RESERVED: Guid =
    Guid::new(0xE3C9E316, 0x0B5C, 0x4DB8, [0x81, 0x7D, 0xF9, 0x2D, 0xF0, 0x02, 0x15, 0xAE]);
const MICROSOFT_BASIC_DATA: Guid =
    Guid::new(0xEBD0A0A2, 0xB9E5, 0x4433, [0x87, 0xC0, 0x68, 0xB6, 0xB7, 0x26, 0x99, 0xC7]);
const WINDOWS_RECOVERY: Guid = Guid::new(0xDE94BBA4, 0x06D1, 0x4D40, [0xA1, 0x6A, 0xBF, 0xD5, 0x01, 0x79, 0xD6, 0xAC]);
const LINUX_FILESYSTEM: Guid = Guid::new(0x0FC63DAF, 0x8483, 0x4772, [0x8E, 0x79, 0x3D, 0x69, 0xD8, 0x47, 0x7D, 0xE4]);
const LINUX_SWAP: Guid = Guid::new(0x0657FD6D, 0xA4AB, 0x43C4, [0x84, 0xE5, 0x09, 0x33, 0xC8, 0x4B, 0x4F, 0x4F]);
const LINUX_LVM: Guid = Guid::new(0xE6D6D379, 0xF507, 0x44C2, [0xA2, 0x3C, 0x23, 0x8F, 0x2A, 0x3D, 0xF9, 0x28]);
const LINUX_RAID: Guid = Guid::new(0xA19D880F, 0x05FC, 0x4D3B, [0xA0, 0x06, 0x74, 0x3F, 0x0F, 0x84, 0x91, 0x1E]);
const LINUX_HOME: Guid = Guid::new(0x933AC7E1, 0x2EB4, 0x4F13, [0xB8, 0x44, 0x0E, 0x14, 0xE2, 0xAE, 0xF9, 0x15]);
const LINUX_ROOT_AMD64: Guid = Guid::new(0x4F68BCE3, 0xE8CD, 0x4DB1, [0x96, 0xE7, 0xFB, 0xCA, 0xF9, 0x84, 0xB7, 0x09]);
const LINUX_ROOT_ARM64: Guid = Guid::new(0xB921B045, 0x1DF0, 0x41C3, [0xAF, 0x44, 0x4C, 0x6F, 0x28, 0x0D, 0x3F, 0xAE]);
const LINUX_LUKS: Guid = Guid::new(0xCA7D7CCB, 0x63ED, 0x4C53, [0x86, 0x1C, 0x17, 0x42, 0x53, 0x60, 0x59, 0xCC]);
const LINUX_BOOT: Guid = Guid::new(0xBC13C2FF, 0x59E6, 0x4262, [0xA3, 0x52, 0xB2, 0x75, 0xFD, 0x6F, 0x71, 0x72]);
const BIOS_BOOT: Guid = Guid::new(0x21686148, 0x6449, 0x6E6F, [0x74, 0x4E, 0x65, 0x65, 0x64, 0x45, 0x46, 0x49]);
const APPLE_APFS: Guid = Guid::new(0x7C3457EF, 0x0000, 0x11AA, [0xAA, 0x11, 0x00, 0x30, 0x65, 0x43, 0xEC, 0xAC]);
const APPLE_HFS: Guid = Guid::new(0x48465300, 0x0000, 0x11AA, [0xAA, 0x11, 0x00, 0x30, 0x65, 0x43, 0xEC, 0xAC]);

/// What a partition is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    EfiSystem,
    /// Windows' own: the space it reserves, and its recovery environment.
    WindowsSystem,
    /// A file system of Windows', or one both it and Linux read: its type
    /// does not say which.
    Windows,
    Linux,
    LinuxSwap,
    /// The boot code of a GRUB started by a BIOS.
    BiosBoot,
    Apple,
    VedaSystem,
    VedaHome,
    VedaModels,
    /// A type this list does not know: another system's, left alone as all
    /// the others are.
    Other,
}

impl Kind {
    /// The kind of a partition of type `type_guid`.
    pub fn of(type_guid: &Guid) -> Kind {
        match *type_guid {
            EFI_SYSTEM => Kind::EfiSystem,
            MICROSOFT_RESERVED | WINDOWS_RECOVERY => Kind::WindowsSystem,
            MICROSOFT_BASIC_DATA => Kind::Windows,
            LINUX_FILESYSTEM | LINUX_LVM | LINUX_RAID | LINUX_HOME | LINUX_ROOT_AMD64 | LINUX_ROOT_ARM64
            | LINUX_LUKS | LINUX_BOOT => Kind::Linux,
            LINUX_SWAP => Kind::LinuxSwap,
            BIOS_BOOT => Kind::BiosBoot,
            APPLE_APFS | APPLE_HFS => Kind::Apple,
            VEDA_SYSTEM => Kind::VedaSystem,
            VEDA_HOME => Kind::VedaHome,
            VEDA_MODELS => Kind::VedaModels,
            _ => Kind::Other,
        }
    }

    /// Whether the partition is one of Veda's.
    pub fn is_veda(self) -> bool {
        matches!(self, Kind::VedaSystem | Kind::VedaHome | Kind::VedaModels)
    }

    /// What to call it for a person choosing where to install.
    pub fn label(self) -> &'static str {
        match self {
            Kind::EfiSystem => "EFI system partition",
            Kind::WindowsSystem => "Windows (system)",
            Kind::Windows => "Windows or shared files",
            Kind::Linux => "Linux",
            Kind::LinuxSwap => "Linux (swap)",
            Kind::BiosBoot => "Boot loader",
            Kind::Apple => "macOS",
            Kind::VedaSystem => "Veda",
            Kind::VedaHome => "Veda (home)",
            Kind::VedaModels => "Veda (language models)",
            Kind::Other => "Another system",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::string::ToString;

    #[test]
    fn the_types_are_as_their_systems_write_them() {
        // From the UEFI specification, Microsoft's and systemd's lists.
        for (guid, text, kind) in [
            (EFI_SYSTEM, "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", Kind::EfiSystem),
            (MICROSOFT_RESERVED, "e3c9e316-0b5c-4db8-817d-f92df00215ae", Kind::WindowsSystem),
            (MICROSOFT_BASIC_DATA, "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7", Kind::Windows),
            (WINDOWS_RECOVERY, "de94bba4-06d1-4d40-a16a-bfd50179d6ac", Kind::WindowsSystem),
            (LINUX_FILESYSTEM, "0fc63daf-8483-4772-8e79-3d69d8477de4", Kind::Linux),
            (LINUX_SWAP, "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f", Kind::LinuxSwap),
            (LINUX_LVM, "e6d6d379-f507-44c2-a23c-238f2a3df928", Kind::Linux),
            (LINUX_RAID, "a19d880f-05fc-4d3b-a006-743f0f84911e", Kind::Linux),
            (LINUX_HOME, "933ac7e1-2eb4-4f13-b844-0e14e2aef915", Kind::Linux),
            (LINUX_ROOT_AMD64, "4f68bce3-e8cd-4db1-96e7-fbcaf984b709", Kind::Linux),
            (LINUX_ROOT_ARM64, "b921b045-1df0-41c3-af44-4c6f280d3fae", Kind::Linux),
            (LINUX_LUKS, "ca7d7ccb-63ed-4c53-861c-1742536059cc", Kind::Linux),
            (LINUX_BOOT, "bc13c2ff-59e6-4262-a352-b275fd6f7172", Kind::Linux),
            (BIOS_BOOT, "21686148-6449-6e6f-744e-656564454649", Kind::BiosBoot),
            (APPLE_APFS, "7c3457ef-0000-11aa-aa11-00306543ecac", Kind::Apple),
            (APPLE_HFS, "48465300-0000-11aa-aa11-00306543ecac", Kind::Apple),
            (VEDA_SYSTEM, "ef57b965-1e27-455e-9068-216b2553ef67", Kind::VedaSystem),
            (VEDA_HOME, "4606ea6e-27fc-401e-88d6-7cd5b30cce85", Kind::VedaHome),
            (VEDA_MODELS, "7ce58c75-2b09-4d19-bc29-9898e54b5137", Kind::VedaModels),
        ] {
            assert_eq!(guid.to_string(), text);
            assert_eq!(Kind::of(&guid), kind, "{text}");
        }
        assert_eq!(Kind::of(&Guid::random([7; 16])), Kind::Other);
    }

    #[test]
    fn only_vedas_partitions_are_vedas() {
        let veda: BTreeSet<_> =
            [VEDA_SYSTEM, VEDA_HOME, VEDA_MODELS].iter().filter(|g| Kind::of(g).is_veda()).collect();
        assert_eq!(veda.len(), 3);
        for other in [EFI_SYSTEM, MICROSOFT_BASIC_DATA, LINUX_FILESYSTEM, Guid::ZERO] {
            assert!(!Kind::of(&other).is_veda());
        }
    }
}
