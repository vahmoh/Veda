// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `disks::kinds`.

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
    let veda: BTreeSet<_> = [VEDA_SYSTEM, VEDA_HOME, VEDA_MODELS].iter().filter(|g| Kind::of(g).is_veda()).collect();
    assert_eq!(veda.len(), 3);
    for other in [EFI_SYSTEM, MICROSOFT_BASIC_DATA, LINUX_FILESYSTEM, Guid::ZERO] {
        assert!(!Kind::of(&other).is_veda());
    }
}
