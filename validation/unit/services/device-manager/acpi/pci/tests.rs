// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `device_manager::acpi::pci`: companions, interrupts and memory
//! from the tables of made-up boards.

use acpi::Error;

use super::super::tests::Board;
use super::*;

/// Function 0 of `slot`, below `bridges` from root bus 0.
fn place(bridges: &[(u8, u8)], slot: u8) -> PciPlace {
    PciPlace { root: 0, bridges: bridges.to_vec(), slot, function: 0 }
}

/// A line to `gsi`, as a GSI that `_PRT` names is.
fn line(pin: u8, gsi: u32) -> Option<IntxLine> {
    Some(IntxLine { pin, gsi, level: true, active_low: true })
}

/// A function below bridges: the bridge's own `_PRT` says where its
/// lines go, as a PC's port for a graphics card has one; below a bridge
/// without (QEMU's root ports, a card's own bridge) the line is the
/// bridge's pin, turned by the function's slot, on the bus above.
#[test]
fn functions_below_bridges() {
    let board = Board::default();
    let ns = board.with(
        r#"Scope (\_SB) {
            Device (PCI0) {
                Name (_HID, EisaId ("PNP0A08"))
                Name (_PRT, Package () {
                    Package () { 0x001CFFFF, 0, 0, 16 }, Package () { 0x001CFFFF, 1, 0, 17 },
                    Package () { 0x001CFFFF, 2, 0, 18 }, Package () { 0x001CFFFF, 3, 0, 19 }
                })
                // A port for a graphics card, with the lines of its bus.
                Device (PEG0) {
                    Name (_ADR, 0x00010000)
                    Name (_PRT, Package () { Package () { 0xFFFF, 0, 0, 24 }, Package () { 0xFFFF, 1, 0, 25 } })
                    Device (GFX0) { Name (_ADR, Zero) }
                }
                // A port the firmware describes, without its lines; and one
                // it describes as every function of its slot.
                Device (RP01) { Name (_ADR, 0x001C0000) }
                Device (RP09) { Name (_ADR, 0x001DFFFF) }
            }
        }"#,
    );
    ns.initialize();
    let goes = |bridges: &[(u8, u8)], slot, pin| ns.pci_interrupt(&place(bridges, slot), pin);
    // The bridge's own `_PRT`.
    assert_eq!(goes(&[(1, 0)], 0, 1), line(1, 24));
    assert_eq!(goes(&[(1, 0)], 0, 2), line(2, 25));
    // Without one: INTA# of slot 0 is the bridge's INTA#, of slot 1 its
    // INTB#, and INTD# of slot 1 its INTA#.
    assert_eq!(goes(&[(0x1C, 0)], 0, 1), line(1, 16));
    assert_eq!(goes(&[(0x1C, 0)], 1, 1), line(1, 17));
    assert_eq!(goes(&[(0x1C, 0)], 1, 4), line(4, 16));
    // Through two bridges, the lower one not described at all: INTD# of
    // slot 3 is INTC# of the bridge in slot 2, which is INTA# of the port.
    assert_eq!(goes(&[(0x1C, 0), (2, 0)], 3, 4), line(4, 16));
    // A slot of the port's bus that its `_PRT` does not have goes up too,
    // and the root says nothing of slot 1.
    assert_eq!(goes(&[(1, 0)], 5, 1), None);
    // A bridge on a slot the root routes nothing for; no INTx; a slot no
    // bus has; a root bus there is none of.
    assert_eq!(goes(&[(0x1D, 0)], 0, 1), None);
    assert_eq!(goes(&[(0x1C, 0)], 0, 0), None);
    assert_eq!(goes(&[(0x1C, 0)], 0, 5), None);
    assert_eq!(goes(&[(0x1C, 0)], 0xFF, 4), line(4, 18));
    assert_eq!(ns.pci_interrupt(&PciPlace { root: 7, ..place(&[(0x1C, 0)], 0) }, 1), None);

    // The devices that describe them.
    let companion = |bridges: &[(u8, u8)], slot| ns.pci_companion(&place(bridges, slot));
    assert_eq!(companion(&[], 0x1C).as_deref(), Some("\\_SB.PCI0.RP01"));
    assert_eq!(ns.pci_companion(&PciPlace { function: 1, ..place(&[], 0x1C) }), None);
    assert_eq!(ns.pci_companion(&PciPlace { function: 3, ..place(&[], 0x1D) }).as_deref(), Some("\\_SB.PCI0.RP09"));
    assert_eq!(companion(&[(1, 0)], 0).as_deref(), Some("\\_SB.PCI0.PEG0.GFX0"));
    assert_eq!(companion(&[(0x1C, 0)], 0), None);
    assert_eq!(companion(&[(0x1E, 0), (1, 0)], 0), None);
    assert_eq!(ns.pci_companion(&PciPlace { root: 7, ..place(&[], 0x1C) }), None);
}

/// As QEMU's q35 has it: `_PRT` answers for the model `_PIC` sets, its
/// routes through interrupt link devices defined after it (in APIC mode,
/// to the I/O APIC's inputs from 16, level-triggered and active high); a
/// route can name a GSI itself too.
#[test]
fn interrupts_in_apic_mode() {
    let board = Board::default();
    let ns = board.with(
        r#"Name (PICF, Zero)
        Method (_PIC, 1) { PICF = Arg0 }
        Scope (\_SB) {
            Device (PCI0) {
                Name (_HID, EisaId ("PNP0A08"))
                Name (PRTP, Package () { Package () { 0x0002FFFF, 0, LNKA, 0 } })
                Name (PRTA, Package () {
                    Package () { 0x0002FFFF, 0, GSIA, 0 },
                    Package () { 0x0003FFFF, 1, 0, 0x11 },
                    Package () { 0x0004FFFF, 0, GSIA, 1 },
                    Package () { 0x0005FFFF, 0, NONE, 0 }
                })
                Method (_PRT) {
                    If (PICF) { Return (PRTA) }
                    Return (PRTP)
                }
            }
            Device (GSIA) {
                Name (_HID, EisaId ("PNP0C0F"))
                Name (_CRS, ResourceTemplate () { Interrupt (ResourceConsumer, Level, ActiveHigh, Shared) { 16 } })
            }
            Device (LNKA) {
                Name (_HID, EisaId ("PNP0C0F"))
                Name (_CRS, ResourceTemplate () { IRQ (Level, ActiveLow, Shared) { 11 } })
            }
        }
        External (\_SB.PCI0.NONE, DeviceObj)"#,
    );
    ns.initialize();
    let goes = |slot, pin| ns.pci_interrupt(&place(&[], slot), pin);
    assert_eq!(goes(2, 1), Some(IntxLine { pin: 1, gsi: 16, level: true, active_low: false }));
    assert_eq!(goes(3, 2), line(2, 0x11));
    assert_eq!(goes(3, 1), None);
    // An interrupt the link does not have, and a link there is none of.
    assert_eq!(goes(4, 1), None);
    assert_eq!(goes(5, 1), None);
}

#[test]
fn routes_that_make_no_sense_are_passed_over() {
    let board = Board::default();
    let ns = board.with(
        r#"Scope (\_SB) {
            Device (PCI0) {
                Name (_HID, EisaId ("PNP0A08"))
                Name (_PRT, Package () {
                    Package () { 0x0003FFFF, Ones, 0, 0x11 },
                    Package () { 0x0003FFFF },
                    "INTA",
                    Package () { 0x0003FFFF, 0, 0, 0x10 }
                })
            }
        }"#,
    );
    ns.initialize();
    assert_eq!(ns.pci_interrupt(&place(&[], 3), 1), line(1, 0x10));
    assert_eq!(ns.pci_interrupt(&place(&[], 3), 0), None);
}

/// As an Alder Lake laptop's firmware has them: the root bridge's `_CRS`
/// sizes its bus range by the host bridge's PCIEXBAR, read through a
/// `PCI_Config` region of the device at `_ADR` 0 below it (00:00.0), and
/// takes its memory windows from the firmware's variables, emptying the
/// 64-bit one when there is none.
#[test]
fn a_root_bridges_windows_from_the_host_bridge_and_the_firmwares_variables() {
    let board = Board::default();
    let ns = board.with(
        r#"OperationRegion (SANV, SystemMemory, 0x5000, 0x18)
        Field (SANV, AnyAcc, NoLock, Preserve) { M32B, 32, M32L, 32, M64B, 64, M64L, 64 }
        Scope (\_SB) {
            Device (PC00) {
                Name (_HID, EisaId ("PNP0A08"))
                Name (_CID, EisaId ("PNP0A03"))
                Name (_ADR, Zero)
                Device (MC) {
                    Name (_ADR, Zero)
                    OperationRegion (HBUS, PCI_Config, 0, 0x100)
                    Field (HBUS, DWordAcc, NoLock, Preserve) { Offset (0x60), PXEN, 1, PXSZ, 3 }
                }
                Name (BUF0, ResourceTemplate () {
                    WordBusNumber (ResourceProducer, MinFixed, MaxFixed, PosDecode, 0, 0, 0xFF, 0, 0x100,,, PB00)
                    // The legacy area.
                    DWordMemory (ResourceProducer, PosDecode, MinFixed, MaxFixed, Cacheable, ReadWrite,
                        0, 0xA0000, 0xBFFFF, 0, 0x20000)
                    DWordMemory (ResourceProducer, PosDecode, MinFixed, MaxFixed, Cacheable, ReadWrite,
                        0, 0, 0xDFFFFFFF, 0, 0xE0000000,,, PM01)
                    QWordMemory (ResourceProducer, PosDecode, MinFixed, MaxFixed, Cacheable, ReadWrite,
                        0, 0x10000, 0x1FFFF, 0, 0x10000,,, PM02)
                })
                Method (_CRS) {
                    Local0 = 0x10000000 >> ^MC.PXSZ
                    CreateWordField (BUF0, ^PB00._MAX, PBMX)
                    PBMX = (Local0 >> 20) - 2
                    CreateWordField (BUF0, ^PB00._LEN, PBLN)
                    PBLN = (Local0 >> 20) - 1
                    CreateDWordField (BUF0, ^PM01._MIN, M1MN)
                    CreateDWordField (BUF0, ^PM01._MAX, M1MX)
                    CreateDWordField (BUF0, ^PM01._LEN, M1LN)
                    M1LN = M32L
                    M1MN = M32B
                    M1MX = M1MN + M1LN - 1
                    If (M64L == 0) {
                        CreateQWordField (BUF0, ^PM02._LEN, MSLN)
                        MSLN = 0
                    } Else {
                        CreateQWordField (BUF0, ^PM02._MIN, M2MN)
                        CreateQWordField (BUF0, ^PM02._MAX, M2MX)
                        CreateQWordField (BUF0, ^PM02._LEN, M2LN)
                        M2LN = M64L
                        M2MN = M64B
                        M2MX = M2MN + M2LN - 1
                    }
                    Return (BUF0)
                }
            }
        }"#,
    );
    ns.initialize();
    let windows = |ranges| Some(DeviceMemory { device: "\\_SB.PC00".into(), ranges });
    // The windows Linux finds on the laptop, where the firmware keeps them.
    board.put(0x5000, &0x6880_0000u32.to_le_bytes());
    board.put(0x5004, &0x5780_0000u32.to_le_bytes());
    board.put(0x5008, &0x40_0000_0000u64.to_le_bytes());
    board.put(0x5010, &0x40_0000_0000u64.to_le_bytes());
    // Without the host bridge's registers, they are not known.
    assert_eq!(ns.pci_root_windows(0), windows(Err(Error::DeviceFailure)));
    // PCIEXBAR on, 128 MiB: 128 buses.
    board.put_pci((0, 0), 0x60, &[0x03]);
    let low = 0x6880_0000..0xC000_0000;
    assert_eq!(ns.pci_root_windows(0), windows(Ok(vec![low.clone(), 0x40_0000_0000..0x80_0000_0000])));
    // No 64-bit window: the firmware empties it, which leaves it out.
    board.put(0x5010, &0u64.to_le_bytes());
    assert_eq!(ns.pci_root_windows(0), windows(Ok(Vec::from([low]))));
    // No root bridge has that bus.
    assert_eq!(ns.pci_root_windows(1), None);
}

#[test]
fn memory_the_motherboard_takes() {
    let board = Board::default();
    let ns = board.with(
        r#"Scope (\_SB) {
            Device (PCI0) { Name (_HID, EisaId ("PNP0A03")) Name (_BBN, 0x40) }
            Device (MEM) {
                Name (_HID, EisaId ("PNP0C01"))
                Name (_CRS, ResourceTemplate () {
                    Memory32Fixed (ReadWrite, 0xFED00000, 0x1000)
                    Memory32Fixed (ReadWrite, 0xFFFFF000, 0x1000)
                    // Nothing, as firmware leaves one out.
                    Memory32Fixed (ReadWrite, 0, 0)
                    IO (Decode16, 0x60, 0x60, 1, 1)
                    QWordMemory (ResourceConsumer, PosDecode, MinFixed, MaxFixed, NonCacheable, ReadWrite,
                        0, 0xC0000000, 0xCFFFFFFF, 0, 0x10000000)
                })
            }
            Device (NONE) { Name (_HID, EisaId ("PNP0C02")) }
            Device (OTHR) {
                Name (_HID, "VEDA0001")
                Name (_CID, Package () { "VEDA0002", EisaId ("PNP0C02") })
                Method (_CRS) { Return (1 / Zero) }
            }
        }"#,
    );
    ns.initialize();
    assert_eq!(ns.pci_roots(), [0x40]);
    let memory = |device: &str, ranges| DeviceMemory { device: device.into(), ranges };
    let ranges = vec![0xFED0_0000..0xFED0_1000, 0xFFFF_F000..0x1_0000_0000, 0xC000_0000..0xD000_0000];
    let expected = [
        memory("\\_SB.MEM", Ok(ranges)),
        memory("\\_SB.NONE", Ok(Vec::new())),
        memory("\\_SB.OTHR", Err(Error::DivisionByZero)),
    ];
    assert_eq!(ns.motherboard_memory(), expected);
}
