// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `iommu::amd64::dmar`.

use super::*;
use std::vec;

/// A table as QEMU's intel-iommu makes it: one unit for everything,
/// naming the I/O APIC; and an RMRR for a USB controller.
pub fn qemu_table() -> Vec<u8> {
    let mut t = vec![0u8; 48];
    t[0..4].copy_from_slice(b"DMAR");
    t[36] = 38; // 39-bit host addresses
    t[37] = INTR_REMAP;
    // DRHD: INCLUDE_PCI_ALL, segment 0, at 0xFED90000, with an I/O
    // APIC scope (id 0, at 00:1f.7... as QEMU names it: bus 0xf0, 1f.0).
    let mut drhd = vec![0u8; 16];
    drhd[0..2].copy_from_slice(&0u16.to_le_bytes());
    drhd[4] = 1;
    drhd[8..16].copy_from_slice(&0xFED9_0000u64.to_le_bytes());
    drhd.extend_from_slice(&[3, 8, 0, 0, 0, 0xF0, 0x1F, 0x00]);
    let size = drhd.len() as u16;
    drhd[2..4].copy_from_slice(&size.to_le_bytes());
    t.extend_from_slice(&drhd);
    // RMRR for 00:14.0, 0x3E000000 to 0x3E0FFFFF.
    let mut rmrr = vec![0u8; 24];
    rmrr[0..2].copy_from_slice(&1u16.to_le_bytes());
    rmrr[8..16].copy_from_slice(&0x3E00_0000u64.to_le_bytes());
    rmrr[16..24].copy_from_slice(&0x3E0F_FFFFu64.to_le_bytes());
    rmrr.extend_from_slice(&[1, 8, 0, 0, 0, 0, 0x14, 0]);
    let size = rmrr.len() as u16;
    rmrr[2..4].copy_from_slice(&size.to_le_bytes());
    t.extend_from_slice(&rmrr);
    let len = t.len() as u32;
    t[4..8].copy_from_slice(&len.to_le_bytes());
    t
}

#[test]
fn reads_qemus_table() {
    let d = parse(&qemu_table()).unwrap();
    assert_eq!(d.flags, INTR_REMAP);
    assert_eq!(d.units.len(), 1);
    let u = &d.units[0];
    assert!(u.include_all);
    assert_eq!(u.base, 0xFED9_0000);
    assert_eq!(u.scopes, vec![Scope { kind: ScopeKind::IoApic(0), bus: 0xF0, path: vec![(0x1F, 0)] }]);
    assert_eq!(d.ioapic_source(0), Some(0xF0F8));
    assert_eq!(d.ioapic_source(1), None);
    assert_eq!(d.reserved.len(), 1);
    assert_eq!(d.reserved[0].limit, 0x3E0F_FFFF);
    assert_eq!(d.reserved[0].range(), Some(0x3E00_0000..0x3E10_0000));
    assert_eq!(d.reserved[0].scopes[0].source_id(), Some(0xA0));
    assert_eq!(d.units_for(0, 0x0200), [0]);
    assert_eq!(d.units_for(1, 0x0200), []);
}

#[test]
fn named_devices_go_to_their_unit() {
    let mut d = parse(&qemu_table()).unwrap();
    d.units.insert(
        0,
        Unit {
            segment: 0,
            base: 0xFED9_1000,
            include_all: false,
            scopes: vec![Scope { kind: ScopeKind::Endpoint, bus: 0, path: vec![(2, 0)] }],
        },
    );
    assert_eq!(d.units_for(0, 0x0010), [0]);
    assert_eq!(d.units_for(0, 0x0018), [1]);
}

/// What is below a bridge that a unit names is the bridge's
/// configuration's to say: such a device has every unit it may be
/// behind, and a device on the bridge's own bus is not below it.
#[test]
fn a_device_below_a_bridge_has_every_unit_it_may_be_behind() {
    let mut d = parse(&qemu_table()).unwrap();
    let bridge = Scope { kind: ScopeKind::Bridge, bus: 0, path: vec![(0x1C, 0)] };
    d.units.insert(
        0,
        Unit {
            segment: 0,
            base: 0xFED9_1000,
            include_all: false,
            scopes: vec![Scope { kind: ScopeKind::Endpoint, bus: 0, path: vec![(2, 0)] }, bridge.clone()],
        },
    );
    // Named by itself, the endpoint and the bridge alike: that unit.
    assert_eq!(d.units_for(0, 0x0010), [0]);
    assert_eq!(d.units_for(0, 0x00E0), [0]);
    // On the bridge's own bus and not named: of the rest.
    assert_eq!(d.units_for(0, 0x0018), [1]);
    // On another bus: below the bridge, or of the rest.
    assert_eq!(d.units_for(0, 0x0100), [0, 1]);
    assert_eq!(d.units_for(0, 0x0300), [0, 1]);
    // A device named through a bridge (a path of two hops) is on
    // another bus than the path starts on, whichever that is.
    d.units[0].scopes = vec![Scope { kind: ScopeKind::Endpoint, bus: 0, path: vec![(0x1C, 0), (0, 0)] }];
    assert_eq!(d.units_for(0, 0x0100), [0, 1]);
    assert_eq!(d.units_for(0, 0x0018), [1]);
    // As QEMU has it since it names what is on bus 0 (one unit, which
    // does not take the rest): what is behind its root ports is that
    // unit's, and a device behind nothing it names has none.
    d.units.truncate(1);
    d.units[0].scopes = vec![Scope { kind: ScopeKind::Endpoint, bus: 0, path: vec![(1, 0)] }, bridge];
    assert_eq!(d.units_for(0, 0x0100), [0]);
    assert_eq!(d.units_for(0, 0x0008), [0]);
    assert_eq!(d.units_for(0, 0x0010), []);
}

#[test]
fn refuses_what_is_not_a_table() {
    assert_eq!(parse(b"APIC"), Err(DmarError::NotDmar));
    let mut t = qemu_table();
    t[50] = 0xFF;
    t[51] = 0xFF;
    assert_eq!(parse(&t), Err(DmarError::Truncated));
    // Any host address width is read without harm.
    let mut t = qemu_table();
    t[36] = 0xFF;
    assert!(parse(&t).is_ok());
}

#[test]
fn reserved_memory_is_whole_pages() {
    // The RMRR's base and limit are 8 and 16 bytes into it, which is
    // 72 bytes into QEMU's table (after its header and the DRHD).
    let with = |base: u64, limit: u64| {
        let mut t = qemu_table();
        t[72 + 8..72 + 16].copy_from_slice(&base.to_le_bytes());
        t[72 + 16..72 + 24].copy_from_slice(&limit.to_le_bytes());
        let d = parse(&t).unwrap();
        // The table is read whatever the region: only its devices are
        // affected.
        assert_eq!(d.units.len(), 1);
        d.reserved[0].range()
    };
    assert_eq!(with(0x1000, 0x1FFF), Some(0x1000..0x2000));
    for (base, limit) in [(0x1800, 0x1FFF), (0x1000, 0x1FFE), (0x2000, 0x0FFF), (0, u64::MAX), (0x1000, 0xFFF)] {
        assert_eq!(with(base, limit), None, "{base:#x}-{limit:#x}");
    }
}
