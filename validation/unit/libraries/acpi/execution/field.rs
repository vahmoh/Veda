// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of field accesses: widths, update rules, index and bank registers, locking and wide fields.

use acpi::bytecode::assembly::{Buffer, Term};
use acpi::bytecode::attribute::{AccessType, UpdateRule};
use acpi::bytecode::field::FieldEntry::Gap;
use acpi::bytecode::operation::Operation;
use acpi::foundation::address::AddressSpace;
use acpi::foundation::error::Error;
use acpi::foundation::platform::Platform;
use acpi::machine::namespace::Node;

use crate::{
    Laboratory, compile, flags, give, method, path, price, region, run_with, store, trace, unit,
};

const PRESERVE: UpdateRule = UpdateRule::Preserve;

fn memory_field(access: AccessType, update: UpdateRule, body: impl Term) -> Laboratory {
    let mut laboratory = Laboratory::new((
        region("REGI", AddressSpace::SystemMemory, 0x1000, 0x20),
        Operation::Field.of((
            "REGI",
            flags(access, false, update),
            (
                unit("AAAA", 8),
                unit("BBBB", 4),
                unit("CCCC", 12),
                Gap { bits: 8 },
                unit("DDDD", 32),
                unit("EEEE", 96),
            ),
        )),
        method("MAIN", 0, body),
    ));
    laboratory.host.is_recording = true;
    laboratory
}

fn memory_journal(access: AccessType, update: UpdateRule, body: impl Term) -> Vec<String> {
    let mut laboratory = memory_field(access, update, body);
    laboratory.call("MAIN", &[]);
    let journal = laboratory
        .host
        .journal
        .iter()
        .filter(|entry| !entry.starts_with("loaded"));
    journal
        .map(|entry| entry.replace("Memory { address: ", "").replace(" }", ""))
        .collect()
}

#[test]
fn partial_bytes_are_preserved() {
    assert_eq!(
        memory_journal(AccessType::Byte, PRESERVE, store(0xABC_u64, "CCCC")),
        [
            "read 4097 Byte = 0x0",
            "write 4097 Byte = 0xC0",
            "write 4098 Byte = 0xAB"
        ]
    );
}

#[test]
fn update_rules_fill_the_neighborhood() {
    assert_eq!(
        memory_journal(
            AccessType::Byte,
            UpdateRule::WriteAsOnes,
            store(5_u64, "BBBB")
        ),
        ["write 4097 Byte = 0xF5"]
    );
    assert_eq!(
        memory_journal(
            AccessType::Word,
            UpdateRule::WriteAsZeros,
            store(5_u64, "BBBB")
        ),
        ["write 4096 Word = 0x500"]
    );
    assert_eq!(
        memory_journal(
            AccessType::DoubleWord,
            UpdateRule::WriteAsOnes,
            store(0_u64, "CCCC")
        ),
        ["write 4096 DoubleWord = 0xFF000FFF"]
    );
}

#[test]
fn wider_accesses_touch_aligned_units() {
    assert_eq!(
        memory_journal(
            AccessType::DoubleWord,
            PRESERVE,
            store(0x1122_3344_u64, "DDDD")
        ),
        ["write 4100 DoubleWord = 0x11223344"]
    );
    assert_eq!(
        memory_journal(
            AccessType::QuadWord,
            PRESERVE,
            store(0x1122_3344_u64, "DDDD")
        ),
        [
            "read 4096 QuadWord = 0x0",
            "write 4096 QuadWord = 0x1122334400000000"
        ]
    );
}

#[test]
fn unspecified_accesses_use_the_smallest_sufficient_width() {
    let journal =
        |body: &'static str| memory_journal(AccessType::Any, PRESERVE, store(0_u64, body));
    assert_eq!(journal("AAAA"), ["write 4096 Byte = 0x0"]);
    assert_eq!(
        journal("BBBB"),
        ["read 4097 Byte = 0x0", "write 4097 Byte = 0x0"]
    );
    assert_eq!(
        journal("CCCC"),
        ["read 4096 DoubleWord = 0x0", "write 4096 DoubleWord = 0x0"]
    );
    assert_eq!(journal("DDDD"), ["write 4100 DoubleWord = 0x0"]);
}

#[test]
fn reads_assemble_their_units() {
    let mut laboratory = memory_field(AccessType::Byte, PRESERVE, give(path("CCCC")));
    laboratory.host.store(0x1000, &[0x11, 0x22, 0x33, 0x44]);
    assert_eq!(laboratory.call("MAIN", &[]), "0x332");
}

#[test]
fn wide_fields_move_buffers() {
    let mut laboratory = memory_field(AccessType::DoubleWord, PRESERVE, give(path("EEEE")));
    laboratory
        .host
        .store(0x1008, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
    assert_eq!(
        laboratory.call("MAIN", &[]),
        "Buffer([01, 02, 03, 04, 05, 06, 07, 08, 09, 0A, 0B, 0C])"
    );
    let written = memory_journal(
        AccessType::DoubleWord,
        PRESERVE,
        store(Buffer(&[1, 2, 3, 4, 5]), "EEEE"),
    );
    assert_eq!(
        written,
        [
            "write 4104 DoubleWord = 0x4030201",
            "write 4108 DoubleWord = 0x5",
            "write 4112 DoubleWord = 0x0"
        ]
    );
    let written = memory_journal(AccessType::QuadWord, PRESERVE, store("AB", "EEEE"));
    assert_eq!(
        written,
        [
            "write 4104 QuadWord = 0x4241",
            "read 4112 QuadWord = 0x0",
            "write 4112 QuadWord = 0x0",
        ]
    );
}

#[test]
fn accesses_stay_inside_the_region() {
    let mut laboratory = Laboratory::new((
        region("REGI", AddressSpace::SystemMemory, 0x1000, 2),
        Operation::Field.of((
            "REGI",
            flags(AccessType::Byte, false, PRESERVE),
            (Gap { bits: 8 }, unit("GOOD", 8), unit("EVIL", 8)),
        )),
        method("GETG", 0, give(path("GOOD"))),
        method("GETE", 0, give(path("EVIL"))),
        method("SETE", 0, store(1_u64, "EVIL")),
    ));
    assert_eq!(laboratory.call("GETG", &[]), "0x0");
    assert_eq!(laboratory.call("GETE", &[]), "IndexOutOfBounds");
    assert_eq!(laboratory.call("SETE", &[]), "IndexOutOfBounds");
}

#[test]
fn fields_are_accessed_completely_or_not_at_all() {
    let terms = "OperationRegion (REGI, SystemMemory, 0x1000, 4)
        Field (REGI, ByteAcc, NoLock, Preserve) {GOOD, 32}
        Field (REGI, ByteAcc, Lock, Preserve) {OVER, 33}
        OperationRegion (LAST, SystemMemory, 0xFFFFFFFFFFFFFFF0, 0x20)
        Field (LAST, ByteAcc, NoLock, Preserve) {LOWS, 120, HIGH, 8, WRAP, 8}
        Field (LAST, ByteAcc, NoLock, Preserve) {Offset (15), BOTH, 16}
        OperationRegion (PORT, SystemIO, 0x70, 2)
        Field (PORT, ByteAcc, NoLock, Preserve) {INDX, 1, Offset (1), DATX, 8}
        IndexField (INDX, DATX, ByteAcc, NoLock, Preserve) {BYT0, 8, BYT1, 8, BYT2, 8}
        IndexField (INDX, DATX, ByteAcc, NoLock, Preserve) {WIDE, 24}
        BankField (PORT, INDX, 2, ByteAcc, NoLock, Preserve) {BNK0, 8}";
    for (body, expected, accesses) in [
        ("GOOD = 0", "0x0", 4),
        ("OVER = 0", "IndexOutOfBounds", 0),
        ("Local0 = OVER", "IndexOutOfBounds", 0),
        ("HIGH = 7", "0x7", 1),
        ("WRAP = 7", "IndexOutOfBounds", 0),
        ("BOTH = 7", "IndexOutOfBounds", 0),
        ("Local0 = BOTH", "IndexOutOfBounds", 0),
        ("BYT1 = 7", "0x7", 3),
        ("BYT2 = 7", "ValueOutOfRange", 0),
        ("WIDE = 7", "ValueOutOfRange", 0),
        ("Local0 = WIDE", "ValueOutOfRange", 0),
        ("BNK0 = 7", "ValueOutOfRange", 0),
    ] {
        let (outcome, journal) = trace(terms, body);
        assert_eq!(
            (outcome.as_str(), journal.len()),
            (expected, accesses),
            "{body} {journal:?}"
        );
    }
}

fn indexed(body: impl Term) -> Laboratory {
    let mut laboratory = Laboratory::new((
        region("REGI", AddressSpace::SystemPort, 0x70, 2),
        Operation::Field.of((
            "REGI",
            flags(AccessType::Byte, false, PRESERVE),
            (unit("INDX", 8), unit("DATX", 8)),
        )),
        Operation::IndexField.of((
            "INDX",
            "DATX",
            flags(AccessType::Byte, false, PRESERVE),
            (
                Gap { bits: 0x80 },
                unit("FULL", 8),
                unit("HALF", 4),
                unit("LONG", 20),
            ),
        )),
        method("MAIN", 0, body),
    ));
    laboratory.host.is_recording = true;
    laboratory
}

fn port_journal(laboratory: &Laboratory) -> Vec<String> {
    let journal = laboratory
        .host
        .journal
        .iter()
        .filter(|entry| !entry.starts_with("loaded"));
    journal
        .map(|entry| entry.replace("Port { address: ", "").replace(" } Byte", ""))
        .collect()
}

#[test]
fn index_registers_select_before_every_access() {
    let mut laboratory = indexed(give(path("FULL")));
    laboratory
        .host
        .registers
        .insert("Port { address: 113 }".to_owned(), 0x5A);
    assert_eq!(laboratory.call("MAIN", &[]), "0x5A");
    assert_eq!(
        port_journal(&laboratory),
        ["write 112 = 0x10", "read 113 = 0x5A"]
    );
    let mut laboratory = indexed(store(0xF_u64, "HALF"));
    laboratory
        .host
        .registers
        .insert("Port { address: 113 }".to_owned(), 0x5A);
    laboratory.call("MAIN", &[]);
    assert_eq!(
        port_journal(&laboratory),
        [
            "write 112 = 0x11",
            "read 113 = 0x5A",
            "write 112 = 0x11",
            "write 113 = 0x5F"
        ]
    );
    let mut laboratory = indexed(store(0xFEDCB_u64, "LONG"));
    laboratory.call("MAIN", &[]);
    assert_eq!(
        port_journal(&laboratory),
        [
            "write 112 = 0x11",
            "read 113 = 0x0",
            "write 112 = 0x11",
            "write 113 = 0xB0",
            "write 112 = 0x12",
            "write 113 = 0xDC",
            "write 112 = 0x13",
            "write 113 = 0xFE",
        ]
    );
}

#[test]
fn banks_are_selected_before_their_fields() {
    let mut laboratory = Laboratory::new((
        region("REGI", AddressSpace::SystemPort, 0x40, 8),
        Operation::Field.of((
            "REGI",
            flags(AccessType::Byte, false, PRESERVE),
            unit("BANK", 4),
        )),
        Operation::BankField.of((
            "REGI",
            "BANK",
            2_u64,
            flags(AccessType::Byte, false, PRESERVE),
            (Gap { bits: 32 }, unit("VALU", 8)),
        )),
        method("MAIN", 0, store(7_u64, "VALU")),
    ));
    laboratory.host.is_recording = true;
    laboratory.call("MAIN", &[]);
    assert_eq!(
        port_journal(&laboratory),
        ["read 64 = 0x0", "write 64 = 0x2", "write 68 = 0x7"]
    );
}

#[test]
fn locked_fields_hold_the_global_lock() {
    let terms = || {
        (
            region("REGI", AddressSpace::SystemPort, 0x40, 8),
            Operation::Field.of((
                "REGI",
                flags(AccessType::Byte, true, PRESERVE),
                unit("VALU", 16),
            )),
            method("MAIN", 0, store(0x102_u64, "VALU")),
        )
    };
    let mut laboratory = Laboratory::new(terms());
    laboratory.host.is_recording = true;
    laboratory.call("MAIN", &[]);
    assert_eq!(
        port_journal(&laboratory),
        ["lock", "write 64 = 0x2", "write 65 = 0x1", "unlock"]
    );
    let mut laboratory = Laboratory::new(terms());
    laboratory.host.is_locked_by_firmware = true;
    let (mut machine, host) = laboratory.boot();
    let task = machine
        .spawn(machine.find(Node::ROOT, "MAIN").unwrap(), &[])
        .unwrap();
    assert!(machine.run(host).is_some());
    assert!(machine.outcome(task).unwrap().is_none());
    host.is_locked_by_firmware = false;
    assert_eq!(machine.run(host), None);
    assert!(machine.outcome(task).unwrap().is_some());
}

fn memory_accesses(terms: &str, body: &str) -> (String, Vec<String>) {
    let (outcome, journal) = trace(terms, body);
    let shorten = |entry: String| {
        entry
            .replace("Memory { address: 40", "")
            .replace(" } Byte", "")
    };
    (outcome, journal.into_iter().map(shorten).collect())
}

#[test]
fn long_values_are_written_piece_by_piece() {
    let terms = "OperationRegion (REGI, SystemMemory, 4000, 0x20)
        Field (REGI, ByteAcc, NoLock, Preserve) {
            FLD0, 8, FLD1, 16, , 2, FLD2, 4, Offset (8), FLD3, 12, Offset (16), FLD4, 72
        }
        Device (DEV0) {}";
    for (body, expected) in [
        ("FLD0 = 0x1234", vec!["write 00 = 0x34"]),
        ("FLD0 = \"\"", vec![]),
        ("FLD0 = Buffer (0) {}", vec![]),
        ("FLD0 = \"A\"", vec!["write 00 = 0x41"]),
        (
            "FLD0 = \"ABC\"",
            vec!["write 00 = 0x41", "write 00 = 0x42", "write 00 = 0x43"],
        ),
        (
            "FLD1 = Buffer () {1, 2, 3}",
            vec![
                "write 01 = 0x1",
                "write 02 = 0x2",
                "write 01 = 0x3",
                "write 02 = 0x0",
            ],
        ),
        (
            "FLD2 = Buffer () {0x15, 2}",
            vec![
                "read 03 = 0x0",
                "write 03 = 0x14",
                "read 03 = 0x14",
                "write 03 = 0x8",
            ],
        ),
        (
            "FLD3 = Buffer () {0x11, 0x22, 0x33}",
            vec![
                "write 08 = 0x11",
                "read 09 = 0x0",
                "write 09 = 0x2",
                "write 08 = 0x33",
                "read 09 = 0x2",
                "write 09 = 0x0",
            ],
        ),
    ] {
        assert_eq!(memory_accesses(terms, body).1, expected, "{body}");
    }
    for body in ["FLD0 = Package () {1}", "FLD0 = DEV0", "FLD0 = Debug"] {
        let expected = ("UnexpectedType".to_owned(), Vec::new());
        assert_eq!(memory_accesses(terms, body), expected, "{body}");
    }
    let bytes = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 0, 0, 0, 0, 0, 0, 0, 0];
    let places = (16..25).cycle();
    let writes = places
        .zip(bytes)
        .map(|(place, byte)| format!("write {place} = {byte:#X}"));
    let body = "FLD4 = Buffer () {1, 2, 3, 4, 5, 6, 7, 8, 9, 10}";
    assert_eq!(memory_accesses(terms, body).1, writes.collect::<Vec<_>>());
    let body = "Return (FLD3 = Buffer () {0x11, 0x22, 0x33})";
    assert_eq!(memory_accesses(terms, body).0, "Buffer([11, 22, 33])");
}

#[test]
fn every_piece_is_selected_under_one_lock() {
    let terms = "OperationRegion (REGI, SystemMemory, 4000, 0x20)
        Field (REGI, ByteAcc, Lock, Preserve) {INDX, 8, DATX, 8, FLD0, 8}
        IndexField (INDX, DATX, ByteAcc, NoLock, Preserve) {Offset (0x10), FLD1, 8}
        BankField (REGI, INDX, 7, ByteAcc, NoLock, Preserve) {Offset (3), FLD2, 8}";
    let run = |body| memory_accesses(terms, body).1;
    assert_eq!(
        run("FLD0 = \"AB\""),
        ["lock", "write 02 = 0x41", "write 02 = 0x42", "unlock"]
    );
    assert_eq!(run("FLD0 = \"\""), Vec::<&str>::new());
    let index = ["lock", "write 00 = 0x10", "unlock"];
    let first = ["lock", "write 01 = 0x41", "unlock"];
    let second = ["lock", "write 01 = 0x42", "unlock"];
    assert_eq!(run("FLD1 = \"AB\""), [index, first, index, second].concat());
    let bank = ["lock", "write 00 = 0x7", "unlock"];
    let (first, second) = (["write 03 = 0x41"], ["write 03 = 0x42"]);
    assert_eq!(
        run("FLD2 = \"AB\""),
        [&bank[..], &first, &bank, &second].concat()
    );
}

#[test]
fn selections_must_fit_their_register() {
    let terms = "OperationRegion (REGI, SystemMemory, 4000, 0x20)
        Field (REGI, ByteAcc, Lock, WriteAsZeros) {
            INDX, 4, , 4, DATX, 8, BANK, 2, , 6, FLD0, 8, WIDE, 64
        }
        IndexField (INDX, DATX, ByteAcc, NoLock, WriteAsZeros) {
            Offset (15), LAST, 8, NEXT, 8
        }
        IndexField (INDX, DATX, ByteAcc, NoLock, WriteAsZeros) {Offset (15), BOTH, 16}
        BankField (REGI, BANK, 3, ByteAcc, NoLock, WriteAsZeros) {Offset (16), GOOD, 8}
        BankField (REGI, BANK, 4, ByteAcc, NoLock, WriteAsZeros) {Offset (16), EVIL, 8}
        BankField (REGI, WIDE, Ones, ByteAcc, NoLock, WriteAsZeros) {Offset (16), HUGE, 8}";
    let run = |body: &str| {
        let (outcome, journal) = memory_accesses(terms, body);
        (outcome, journal.join(", "))
    };
    let index = "lock, write 00 = 0xF, unlock, lock, ";
    let bank = "lock, write 02 = 0x3, unlock, ";
    for (body, expected) in [
        ("LAST = 0", format!("{index}write 01 = 0x0, unlock")),
        ("Return (LAST)", format!("{index}read 01 = 0x0, unlock")),
        ("GOOD = 0", format!("{bank}write 16 = 0x0")),
        ("Return (GOOD)", format!("{bank}read 16 = 0x0")),
    ] {
        assert_eq!(run(body), ("0x0".to_owned(), expected), "{body}");
    }
    let refused = ("ValueOutOfRange".to_owned(), String::new());
    for body in [
        "NEXT = 5",
        "Return (NEXT)",
        "BOTH = 0x1234",
        "Return (BOTH)",
        "EVIL = 5",
        "Return (EVIL)",
    ] {
        assert_eq!(run(body), refused, "{body}");
    }
    let (outcome, journal) = run("Return (HUGE)");
    assert_eq!(outcome, "0x0");
    assert_eq!(journal.matches("= 0xFF").count(), 8);
}

#[test]
fn fields_behind_references_stay_fields() {
    let terms = "OperationRegion (REGI, SystemMemory, 4000, 0x20)
        Field (REGI, ByteAcc, NoLock, Preserve) {INDX, 8, DATX, 8, FLD0, 8}
        IndexField (INDX, DATX, ByteAcc, NoLock, Preserve) {Offset (0x10), FLD1, 8}
        BankField (REGI, INDX, 7, ByteAcc, NoLock, Preserve) {Offset (3), FLD2, 8}
        Name (BUFF, Buffer (8) {1, 2, 3, 4, 5, 6, 7, 8})
        CreateWordField (BUFF, 2, FLD3)
        Method (STOR, 1) {Arg0 = 0x11 Return (ObjectType (Arg0))}
        Method (COPY, 1) {CopyObject (0x11, Arg0) Return (ObjectType (Arg0))}
        Method (SUMM, 1) {Add (0x10, 1, Arg0) Return (ObjectType (Arg0))}
        Method (READ, 1) {Local0 = RefOf (Arg0) Return (DerefOf (DerefOf (Local0)) + 1)}";
    let run = |body: &str| memory_accesses(terms, body);
    for method in ["STOR", "COPY", "SUMM"] {
        for (field, writes) in [
            ("FLD0", vec!["write 02 = 0x11"]),
            ("FLD1", vec!["write 00 = 0x10", "write 01 = 0x11"]),
            ("FLD2", vec!["write 00 = 0x7", "write 03 = 0x11"]),
        ] {
            let body = format!("Return ({method} (RefOf ({field})))");
            let (answer, accesses) = run(&body);
            assert_eq!(answer, "0x5", "{body}");
            assert_eq!(accesses, writes, "{body}");
        }
        let body = format!("{method} (RefOf (FLD3)) Return (BUFF)");
        let (answer, _) = run(&body);
        assert_eq!(answer, "Buffer([01, 02, 11, 00, 05, 06, 07, 08])", "{body}");
    }
    let (answer, accesses) = run("Return (READ (RefOf (FLD2)))");
    assert_eq!(answer, "0x1");
    assert_eq!(accesses, ["write 00 = 0x7", "read 03 = 0x0"]);
}

#[test]
fn hesitating_hosts_are_asked_again() {
    let mut laboratory = memory_field(
        AccessType::Byte,
        PRESERVE,
        (store(0xABC_u64, "CCCC"), give(path("CCCC"))),
    );
    laboratory.host.pending = 7;
    let (mut machine, host) = laboratory.boot();
    let task = machine
        .spawn(machine.find(Node::ROOT, "MAIN").unwrap(), &[])
        .unwrap();
    assert!(machine.run(host).is_some());
    while machine.run(host).is_some() {}
    assert_eq!(host.pending, 0);
    assert_eq!(machine.outcome(task).unwrap().unwrap().integer(), Ok(0xABC));
}

#[test]
fn failing_devices_abort_the_method() {
    let mut laboratory = Laboratory::new((
        region("REGI", AddressSpace::from(0xEE), 0, 8),
        Operation::Field.of((
            "REGI",
            flags(AccessType::Byte, true, PRESERVE),
            unit("VALU", 8),
        )),
        method("MAIN", 0, give(path("VALU"))),
    ));
    laboratory.host.is_recording = true;
    let (mut machine, host) = laboratory.boot();
    host.failure = Some(Error::DeviceFailure);
    let outcome = machine.call(host, Node::ROOT, "MAIN", &[]).unwrap_err();
    assert_eq!(outcome, Error::DeviceFailure);
    assert_eq!(host.journal.last().unwrap(), "unlock");
}

#[test]
fn fields_of_no_width_touch_nothing() {
    let mut laboratory = Laboratory::new((
        region("REGI", AddressSpace::SystemPort, 0, 8),
        Operation::Field.of((
            "REGI",
            flags(AccessType::Byte, false, PRESERVE),
            unit("NONE", 0),
        )),
        method("MAIN", 0, (store(5_u64, "NONE"), give(path("NONE")))),
    ));
    laboratory.host.is_recording = true;
    assert_eq!(laboratory.call("MAIN", &[]), "0x0");
    assert_eq!(port_journal(&laboratory), [""; 0]);
    let terms = "OperationRegion (REGI, SystemIO, 0, 8)
        Field (REGI, ByteAcc, NoLock, Preserve) {NONE, 0}";
    assert_eq!(run_with(terms, "Return (NONE = 5)"), "0x5");
}

#[test]
fn wide_fields_use_the_widest_access_that_divides_them() {
    let accesses = |bits: u32| {
        let mut laboratory = Laboratory::from_source(&format!(
            "OperationRegion (REGI, SystemMemory, 0x100, 0x40)
            Field (REGI, AnyAcc, NoLock, Preserve) {{FLD0, {bits}}}
            Method (MAIN) {{Return (FLD0)}}"
        ));
        laboratory.host.is_recording = true;
        laboratory.call("MAIN", &[]);
        let journal = laboratory.host.journal[1..].iter();
        let widths = journal.map(|entry| entry.split(' ').nth(6).unwrap().to_owned());
        widths.collect::<Vec<_>>()
    };
    assert_eq!(accesses(128), ["QuadWord"; 2]);
    assert_eq!(accesses(96), ["DoubleWord"; 3]);
    assert_eq!(accesses(80), ["Word"; 5]);
    assert_eq!(accesses(72), ["Byte"; 9]);
    assert_eq!(accesses(65), ["Byte"; 9]);
    assert_eq!(accesses(64), ["QuadWord"]);
    assert_eq!(accesses(33), ["QuadWord"]);
}

#[test]
fn numbers_turn_into_buffers_beyond_their_width() {
    let read = |revision, bits| {
        let mut laboratory = Laboratory::with_revision(
            revision,
            (
                region("REGI", AddressSpace::SystemMemory, 0x100, 0x20),
                Operation::Field.of((
                    "REGI",
                    flags(AccessType::Byte, false, PRESERVE),
                    unit("FLD0", bits),
                )),
                method("MAIN", 0, give(path("FLD0"))),
            ),
        );
        laboratory.host.store(0x100, &[0x11; 9]);
        laboratory.call("MAIN", &[])
    };
    assert_eq!(read(2, 64), "0x1111111111111111");
    assert_eq!(read(2, 65), "Buffer([11, 11, 11, 11, 11, 11, 11, 11, 01])");
    assert_eq!(read(1, 32), "0x11111111");
    assert_eq!(read(1, 33), "Buffer([11, 11, 11, 11, 01])");
}

#[test]
fn index_fields_use_the_width_of_their_data_register() {
    let journal = |access: &str, data: u32| {
        let terms = format!(
            "OperationRegion (REGI, SystemIO, 0x80, 8)
            Field (REGI, {access}, NoLock, Preserve) {{INDX, {data}, DATA, {data}}}
            IndexField (INDX, DATA, AnyAcc, NoLock, Preserve) {{, 8, FLD0, 8}}"
        );
        trace(&terms, "Return (FLD0)").1
    };
    assert_eq!(
        journal("ByteAcc", 8),
        [
            "write Port { address: 128 } Byte = 0x1",
            "read Port { address: 129 } Byte = 0x0"
        ]
    );
    assert_eq!(
        journal("WordAcc", 16),
        [
            "write Port { address: 128 } Word = 0x0",
            "read Port { address: 130 } Word = 0x0"
        ]
    );
    assert_eq!(
        journal("DWordAcc", 32),
        [
            "write Port { address: 128 } DoubleWord = 0x0",
            "read Port { address: 132 } DoubleWord = 0x0"
        ]
    );
}

#[test]
fn data_registers_may_be_wider_than_numbers() {
    let terms = compile(
        "OperationRegion (REGI, SystemMemory, 0x100, 0x10)
        Field (REGI, QWordAcc, NoLock, Preserve) {INDX, 64, DATA, 64}
        IndexField (INDX, DATA, QWordAcc, NoLock, Preserve) {FLD0, 64, FLD1, 12}
        Method (MAIN) {
            Local0 = FLD1
            FLD1 = 0xFEDC
            Local1 = FLD0
            Local2 = FLD1
            Return (Package () {Local1, Local0, Local2})
        }",
    );
    for (revision, whole) in [
        (1, "Buffer([01, 02, 03, 04, 05, 06, 07, 08])"),
        (2, "0x807060504030201"),
    ] {
        let mut laboratory = Laboratory::from_code(revision, &terms);
        laboratory.host.store(0x108, &[1, 2, 3, 4, 5, 6, 7, 8]);
        let outcome = laboratory.call("MAIN", &[]);
        let whole = whole.replace("01, 02", "DC, 0E").replace("0201", "0EDC");
        assert_eq!(outcome, format!("Package[{whole}, 0x201, 0xEDC]"));
    }
}

#[test]
fn natural_accesses_cover_their_field_inside_the_region() {
    let accesses = |space: &str, size: u32, gap: u32, bits: u32| {
        let terms = format!(
            "OperationRegion (REGI, {space}, 0x100, {size})
            Field (REGI, AnyAcc, NoLock, Preserve) {{, {gap}, FLD0, {bits}}}"
        );
        let (_, journal) = trace(&terms, "Return (FLD0)");
        let access = |entry: &String| {
            let words: Vec<_> = entry.split(' ').collect();
            let address: u32 = words[4].parse().unwrap();
            format!("{} {}", address - 0x100, words[6])
        };
        journal.iter().map(access).collect::<Vec<_>>().join(", ")
    };
    for (space, size, gap, bits, expected) in [
        ("SystemIO", 8, 28, 8, "3 Byte, 4 Byte"),
        ("SystemIO", 3, 12, 8, "1 Byte, 2 Byte"),
        ("SystemIO", 4, 12, 8, "0 DoubleWord"),
        ("SystemIO", 2, 4, 8, "0 Word"),
        ("SystemIO", 1, 4, 8, ""),
        ("SystemIO", 1, 4, 4, "0 Byte"),
        ("SystemIO", 8, 0, 1, "0 Byte"),
        ("SystemIO", 8, 7, 1, "0 Byte"),
        ("SystemIO", 8, 16, 16, "2 Word"),
        ("SystemIO", 8, 32, 32, "4 DoubleWord"),
        ("SystemIO", 8, 0, 64, "0 DoubleWord, 4 DoubleWord"),
        ("SystemMemory", 8, 28, 8, "0 QuadWord"),
        ("SystemMemory", 7, 28, 8, "3 Byte, 4 Byte"),
        ("SystemMemory", 15, 92, 8, "11 Byte, 12 Byte"),
        ("SystemMemory", 16, 92, 8, "8 QuadWord"),
        ("SystemMemory", 8, 0, 64, "0 QuadWord"),
        ("EmbeddedControl", 8, 0, 16, "0 Byte, 1 Byte"),
    ] {
        assert_eq!(
            accesses(space, size, gap, bits),
            expected,
            "{space} {size} {gap} {bits}"
        );
    }
}

#[test]
fn transfers_release_only_their_own_lock() {
    for (address, space, rule, failure) in [
        ("1 / 0", "PCI_Config", "Lock", Error::DivisionByZero),
        ("0", "SystemIO", "NoLock", Error::DeviceFailure),
    ] {
        let mut laboratory = Laboratory::from_source(&format!(
            "Device (DEV0) {{
                Method (_ADR) {{Return ({address})}}
                OperationRegion (REGI, {space}, 0, 8)
                Field (REGI, ByteAcc, {rule}, Preserve) {{FLD0, 8}}
            }}
            Method (HOLD) {{
                Acquire (\\_GL, 0xFFFF)
                Sleep (10)
                Debug = \"held\"
                Release (\\_GL)
            }}
            Method (FAIL) {{Return (\\DEV0.FLD0)}}"
        ));
        laboratory.host.is_recording = true;
        let (mut machine, host) = laboratory.boot();
        host.journal.clear();
        host.failure = Some(Error::DeviceFailure);
        let [hold, fail] = ["HOLD", "FAIL"].map(|name| {
            let node = machine.find(Node::ROOT, name).unwrap();
            machine.spawn(node, &[]).unwrap()
        });
        while let Some(time) = machine.run(host) {
            host.idle(time);
        }
        assert!(machine.outcome(hold).is_ok());
        assert_eq!(machine.outcome(fail), Err(failure));
        assert_eq!(host.journal, ["lock", "debug \"held\"", "unlock"]);
    }
}

#[test]
fn buffer_fields_keep_their_neighbors() {
    let ones = ["0xFF"; 20].join(", ");
    let terms = format!(
        "Name (BUFF, Buffer () {{{ones}}})
        CreateField (BUFF, 0, 72, WIDE)
        CreateField (BUFF, 75, 3, TINY)
        CreateField (BUFF, 80, 80, LAST)"
    );
    let run = |body| run_with(&terms, body);
    assert_eq!(
        run("BUFF [0] = 0x81 Return (WIDE)"),
        "Buffer([81, FF, FF, FF, FF, FF, FF, FF, FF])"
    );
    assert_eq!(run("TINY = 0 Return (DerefOf (BUFF [9]))"), "0xC7");
    assert_eq!(run("TINY = 2 Return (TINY)"), "Buffer([02])");
    assert_eq!(
        run("LAST = 0x0201 Return (LAST)"),
        "Buffer([01, 02, 00, 00, 00, 00, 00, 00, 00, 00])"
    );
    assert_eq!(run("LAST = 0 Return (TINY)"), "Buffer([07])");
    let odd = "CreateField (BUFF, 3, 70, FLDA) Return (FLDA)";
    assert_eq!(run(odd), "Buffer([FF, FF, FF, FF, FF, FF, FF, FF, 3F])");
}

#[test]
fn slices_of_buffers_are_buffers_whatever_their_length() {
    let run = |revision: u8, bits: u32, body: &str| {
        let terms = format!(
            "Name (BUFF, Buffer (16) {{0x10, 0x32, 0x54, 0x76, 0x98, 0xBA, 0xDC, 0xFE, 1}})
            CreateField (BUFF, 4, {bits}, BITS)
            Method (KIND, 1) {{Return (ObjectType (Arg0) << 8 | SizeOf (Arg0))}}
            Method (GIVE) {{Return (BITS)}}
            Method (MAIN) {{{body}}}"
        );
        let mut laboratory = Laboratory::from_code(revision, &compile(&terms));
        laboratory.call("MAIN", &[])
    };
    for (bits, kind) in [
        (1, "0x301"),
        (8, "0x301"),
        (31, "0x304"),
        (32, "0x304"),
        (33, "0x305"),
        (63, "0x308"),
        (64, "0x308"),
        (65, "0x309"),
    ] {
        for revision in [1, 2] {
            for (body, expected) in [
                ("Return (KIND (BITS))", kind),
                ("Return (KIND (GIVE ()))", kind),
                ("Local0 = BITS Return (KIND (Local0))", kind),
                ("CopyObject (BITS, Local0) Return (KIND (Local0))", kind),
                ("Return (ObjectType (BITS))", "0xE"),
                ("Return (BITS & 1)", "0x1"),
                ("If (BITS) {Return (1)} Return (0)", "0x1"),
            ] {
                assert_eq!(run(revision, bits, body), expected, "{bits} {body}");
            }
        }
    }
    for (body, expected) in [
        ("Return (BITS)", "Buffer([21, 43, 65, 87])"),
        ("Return (BITS + 0)", "0x87654321"),
        ("Return (ToInteger (BITS))", "0x87654321"),
        (
            "Return (BITS == Buffer () {0x21, 0x43, 0x65, 0x87})",
            "0xFFFFFFFFFFFFFFFF",
        ),
        (
            "Return (Concatenate (BITS, 1))",
            "Buffer([21, 43, 65, 87, 01, 00, 00, 00, 00, 00, 00, 00])",
        ),
        ("BITS++ Return (BITS)", "Buffer([22, 43, 65, 87])"),
        ("BITS = 5 Return (BITS)", "Buffer([05, 00, 00, 00])"),
    ] {
        assert_eq!(run(2, 32, body), expected, "{body}");
    }
    let numbers = "Name (BUFF, Buffer (16) {1, 2, 3, 4, 5, 6, 7, 8})
        CreateBitField (BUFF, 0, BIT0)
        CreateByteField (BUFF, 0, BYT0)
        CreateWordField (BUFF, 0, WRD0)
        CreateDWordField (BUFF, 0, DWD0)
        CreateQWordField (BUFF, 0, QWD0)
        Method (KIND, 1) {Return (ObjectType (Arg0) << 4 | SizeOf (Arg0))}";
    for (name, wide, narrow) in [
        ("BIT0", "0x18", "0x14"),
        ("BYT0", "0x18", "0x14"),
        ("WRD0", "0x18", "0x14"),
        ("DWD0", "0x18", "0x14"),
        ("QWD0", "0x18", "0x38"),
    ] {
        for (revision, expected) in [(2, wide), (1, narrow)] {
            let terms = format!("{numbers} Method (MAIN) {{Return (KIND ({name}))}}");
            let mut laboratory = Laboratory::from_code(revision, &compile(&terms));
            assert_eq!(laboratory.call("MAIN", &[]), expected, "{name}");
        }
    }
}

#[test]
fn wide_buffer_fields_cost_their_size() {
    let store = |bits: u32| {
        price(&format!(
            "Name (BUFF, Buffer (16000) {{}})
            CreateField (BUFF, 0, {bits}, WIDE)
            Method (MAIN) {{WIDE = 1}}"
        ))
    };
    let difference = store(128_000) - store(64);
    assert!((1999..2010).contains(&difference), "{difference}");
}

#[test]
fn serial_fields_hold_the_global_lock() {
    let terms = "OperationRegion (SERI, GenericSerialBus, 0, 0x100)
        Field (SERI, BufferAcc, Lock, Preserve) {
            Connection (RawDataBuffer () {1}), AccessAs (BufferAcc, AttribByte), FLD0, 8
        }
        Method (READ) {Return (FLD0)}
        Method (SEND) {Return (FLD0 = Buffer (3) {})}";
    let read = "Read GenericSerialBus address 0x0 offset 0 bits 8 Byte length 0 connection [1] \
        buffer [0, 0, 0]";
    let write = read.replace("Read", "Write");
    for (path, entry) in [("READ", read), ("SEND", write.as_str())] {
        for (pending, is_locked, failure) in [
            (0, false, None),
            (3, false, None),
            (0, true, None),
            (0, false, Some(Error::DeviceFailure)),
        ] {
            let mut laboratory = Laboratory::from_source(terms);
            laboratory.host.is_recording = true;
            let (mut machine, host) = laboratory.boot();
            host.journal.clear();
            (host.pending, host.is_locked_by_firmware) = (pending, is_locked);
            host.failure = failure;
            let node = machine.find(Node::ROOT, path).unwrap();
            let task = machine.spawn(node, &[]).unwrap();
            let is_waiting = machine.run(host).is_some();
            assert_eq!(is_waiting, pending != 0 || is_locked);
            assert!(!is_locked || host.journal.is_empty());
            host.is_locked_by_firmware = false;
            while machine.run(host).is_some() {}
            if let Some(error) = failure {
                assert_eq!(machine.outcome(task), Err(error));
                assert_eq!(host.journal, ["lock", "unlock"]);
            } else {
                let answer = machine.outcome(task).unwrap().unwrap();
                assert_eq!(answer, acpi::Object::Buffer(&[1, 1, 1]));
                assert_eq!(host.journal, ["lock", entry, "unlock"]);
            }
        }
    }
}
