// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of definition blocks that arrive at run time: validation, removal and recovery.

use acpi::bytecode::assembly::{Buffer, Term};
use acpi::bytecode::attribute::{AccessType, UpdateRule};
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token::{Debug, Local};
use acpi::foundation::address::AddressSpace;
use acpi::foundation::error::Error;
use acpi::foundation::platform::Platform;
use acpi::machine::namespace::Node;
use acpi::machine::object::Object;
use acpi::machine::state::{Limits, Machine};

use crate::{
    Laboratory, assemble, compile, describe, evaluate, flags, give, locate, method, name, path,
    region, run_with, scorch, seal, store, unit, used_memory,
};

fn secondary(terms: impl Term) -> Vec<u8> {
    seal(*b"SSDT", 2, &assemble(terms))
}

fn secondary_from(source: &str) -> Vec<u8> {
    seal(*b"SSDT", 2, &compile(source))
}

#[test]
fn tables_extend_each_other() {
    let mut laboratory = Laboratory::new(Operation::Device.of(("\\_SB.DEV0", ())));
    laboratory.tables.push(secondary(
        Operation::Scope.of(("\\_SB.DEV0", name("NUMB", 5_u64))),
    ));
    let (machine, _) = laboratory.boot();
    let node = machine.find(Node::ROOT, "\\_SB.DEV0.NUMB").unwrap();
    assert_eq!(machine.object(node).unwrap().integer(), Ok(5));
    assert_eq!(machine.definitions().count(), 2);
}

#[test]
fn damaged_tables_are_refused() {
    let mut laboratory = Laboratory::new(());
    let (mut machine, host) = laboratory.boot();
    let good = secondary(name("NUMB", 5_u64));
    for position in 0..8 {
        let mut bad = good.clone();
        bad[position] ^= 0x10;
        assert!(machine.load(host, &bad).is_err(), "byte {position}");
    }
    for length in 0..good.len() {
        assert!(
            machine.load(host, &good[..length]).is_err(),
            "length {length}"
        );
    }
    assert_eq!(
        machine.load(host, &seal(*b"FACP", 1, &[])),
        Err(Error::SignatureMismatch)
    );
    assert_eq!(machine.definitions().count(), 1);
    assert!(machine.load(host, &good).is_ok());
}

#[test]
fn wrong_checksums_are_reported_but_cost_no_table() {
    let good = secondary(name("NUMB", 5_u64));
    for position in 8..good.len() {
        let mut bad = good.clone();
        bad[position] ^= 0x10;
        let mut laboratory = Laboratory::new(());
        laboratory.host.is_recording = true;
        let (mut machine, host) = laboratory.boot();
        host.journal.clear();
        let definition = machine.load(host, &bad).unwrap();
        assert_eq!(machine.table(definition), Ok(&bad[..]), "byte {position}");
        assert_eq!(machine.definitions().count(), 2);
        let fault = host.faults.pop().unwrap();
        assert_eq!(fault.error, Error::ChecksumMismatch, "byte {position}");
        assert_eq!(fault.definition, Some(definition));
        assert_eq!((fault.method, fault.offset), (None, 9));
        assert_eq!(host.journal.len(), 1);
        if position < 36 {
            assert!(host.faults.is_empty(), "byte {position}");
            let number = locate(&machine, "NUMB");
            assert_eq!(machine.object(number).unwrap().integer(), Ok(5));
        }
        assert_eq!(machine.load(host, &bad), Ok(definition));
        machine.unload(host, definition).unwrap();
        assert_eq!(machine.definitions().count(), 1);
    }
}

#[test]
fn unloading_removes_exactly_the_objects_of_the_table() {
    let mut laboratory = Laboratory::new(Operation::Device.of(("\\_SB.DEV0", name("KEEP", 1_u64))));
    let (mut machine, host) = laboratory.boot();
    let table = secondary((
        Operation::Scope.of(("\\_SB.DEV0", name("GONE", 5_u64))),
        Operation::Device.of(("DEV1", name("GONE", 6_u64))),
    ));
    let before = machine.descendants(Node::ROOT).count();
    for _ in 0..50 {
        let handle = machine.load(host, &table).unwrap();
        let node = machine.find(Node::ROOT, "\\_SB.DEV0.GONE").unwrap();
        machine.unload(host, handle).unwrap();
        assert_eq!(machine.unload(host, handle), Err(Error::StaleHandle));
        assert_eq!(machine.object(node).unwrap_err(), Error::StaleHandle);
        assert_eq!(
            machine.find(Node::ROOT, "\\_SB.DEV0.GONE"),
            Err(Error::UndefinedName)
        );
        assert_eq!(machine.descendants(Node::ROOT).count(), before);
    }
    assert!(machine.find(Node::ROOT, "\\_SB.DEV0.KEEP").is_ok());
}

#[test]
fn code_loads_tables_from_buffers_regions_and_fields() {
    let table = secondary(Operation::Scope.of(("\\", name("NEWS", 0x77_u64))));
    let length = u64::try_from(table.len()).unwrap();
    let bits = u32::try_from(table.len() * 8).unwrap();
    let terms = |body: Vec<u8>| {
        let mut code = assemble((
            name("DATA", Buffer(&table)),
            region("REGI", AddressSpace::SystemMemory, 0x1003, length),
            region("PORT", AddressSpace::SystemPort, 0, 8),
            Operation::Field.of((
                "REGI",
                flags(AccessType::Byte, false, UpdateRule::Preserve),
                unit("FLDS", bits),
            )),
            name("HAND", 0_u64),
        ));
        code.extend(body);
        code
    };
    for source in ["DATA", "REGI", "FLDS"] {
        let body = method(
            "MAIN",
            0,
            (
                store(Operation::Load.of((source, "HAND")), Local(0)),
                Operation::If.of((Operation::LogicalNot.of((Local(0),)), give("failed"))),
                store(path("\\NEWS"), Local(1)),
                Operation::Unload.of(("HAND",)),
                Operation::If.of((
                    Operation::ConditionalReferenceOf.of(("\\NEWS", Local(2))),
                    give("not removed"),
                )),
                give(Local(1)),
            ),
        );
        let mut laboratory = Laboratory::from_code(2, &terms(assemble(body)));
        laboratory.host.store(0x1003, &table);
        assert_eq!(laboratory.call("MAIN", &[]), "0x77", "{source}");
    }
    let fail = |source: &'static str| {
        let code = terms(assemble(method(
            "MAIN",
            0,
            Operation::Load.of((source, Local(0))),
        )));
        Laboratory::from_code(2, &code).call("MAIN", &[])
    };
    assert_eq!(fail("PORT"), "UnexpectedType");
    assert_eq!(fail("HAND"), "UnexpectedType");
}

#[test]
fn failing_loads_are_answered_and_reported() {
    let good = secondary(name("\\NEWS", 0x77_u64));
    let mut damaged = good.clone();
    damaged[9] ^= 1;
    let report = [Error::ChecksumMismatch];
    let mut endless = good.clone();
    endless[4] += 1;
    let mut tiny = good.clone();
    tiny[4] = 35;
    let run = |bytes: &[u8], body: &str| {
        let mut laboratory = Laboratory::from_source(&format!(
            "Name (DATA, {})
            Name (HAND, 0x55)
            OperationRegion (REGI, SystemMemory, 0x2000, 0x100)
            OperationRegion (NOTE, SystemMemory, 0x3000, 1)
            Field (NOTE, ByteAcc, NoLock, Preserve) {{FLD0, 8}}
            Method (MAIN) {{{body}}}",
            listing(bytes)
        ));
        laboratory.host.store(0x2000, bytes);
        laboratory.host.store(0x3000, &[0x55]);
        laboratory
            .host
            .tables
            .push(("SSDT".to_owned(), 0x2000, 0x100));
        let outcome = laboratory.call("MAIN", &[]);
        let host = &laboratory.host;
        let errors: Vec<_> = host.faults.iter().map(|fault| fault.error).collect();
        (outcome, errors, host.load(0x3000, 1)[0])
    };
    for bytes in [&endless, &tiny] {
        for (body, note) in [
            ("Return (Load (DATA))", 0x55),
            ("Local0 = 5 Load (DATA, Local0) Return (Local0)", 0x55),
            ("Load (DATA, HAND) Return (HAND)", 0x55),
            ("Return (Load (DATA, FLD0))", 0),
            ("Return (Load (REGI))", 0x55),
            ("Return (LoadTable (\"SSDT\", \"\", \"\"))", 0x55),
        ] {
            if bytes == &endless && !body.contains("DATA") {
                continue;
            }
            let expected = ("0x0".to_owned(), vec![Error::ValueOutOfRange], note);
            assert_eq!(run(bytes, body), expected, "{body}");
        }
    }
    let ones = "0xFFFFFFFFFFFFFFFF".to_owned();
    for (body, note) in [
        ("Return (Load (DATA))", 0x55),
        ("Load (DATA, HAND) Return (HAND & Ones)", 0x55),
        ("Return (Load (DATA, FLD0))", 0xFF),
        ("Return (Load (REGI))", 0x55),
    ] {
        assert_eq!(run(&good, body), (ones.clone(), vec![], note), "{body}");
        let (outcome, errors, noted) = run(&damaged, body);
        assert_eq!((outcome, noted), (ones.clone(), note), "{body}");
        assert_eq!(errors, report, "{body}");
    }
    let body = "Local0 = LoadTable (\"SSDT\", \"\", \"\") Return (ObjectType (Local0))";
    let expected = ("0xF".to_owned(), report.to_vec(), 0x55);
    assert_eq!(run(&damaged, body), expected);
}

#[test]
fn code_loads_tables_of_any_signature() {
    for signature in [*b"SSDT", *b"OEM7", *b"DSDT", *b"ABCD", [0; 4]] {
        let table = seal(signature, 2, &assemble(name("NEWS", 0x77_u64)));
        let terms = format!("External (NEWS, IntObj) Name (DATA, {})", listing(&table));
        assert_eq!(run_with(&terms, "Load (DATA) Return (NEWS)"), "0x77");
        let mut laboratory = Laboratory::from_source(
            "External (NEWS, IntObj)
            Method (MAIN, 1) {LoadTable (Arg0, \"\", \"\") Return (NEWS)}",
        );
        laboratory.host.store(0x2000, &table);
        let length = u32::try_from(table.len()).unwrap();
        let entry = ("ABCD".to_owned(), 0x2000, length);
        laboratory.host.tables.push(entry);
        let name = Object::from("ABCD");
        assert_eq!(laboratory.call("MAIN", &[name]), "0x77", "{signature:?}");
    }
}

#[test]
fn equal_tables_are_loaded_once() {
    let mut laboratory = Laboratory::from_source("Device (DEV0) {}");
    let (mut machine, host) = laboratory.boot();
    host.is_recording = true;
    let table = secondary((name("NEWS", 0x77_u64), store(1_u64, Debug)));
    let similar = secondary((name("NEWS", 0x78_u64), store(2_u64, Debug)));
    let first = machine.load(host, &table).unwrap();
    assert_eq!(machine.load(host, &table), Ok(first));
    assert_eq!(machine.definitions().count(), 2);
    let loaded = format!("loaded {first:?}");
    assert_eq!(host.journal, ["debug 0x1".to_owned(), loaded]);
    assert_eq!(host.faults, []);
    let second = machine.load(host, &similar).unwrap();
    assert_ne!(first, second);
    assert_eq!(host.faults.len(), 1);
    machine.unload(host, first).unwrap();
    let third = machine.load(host, &table).unwrap();
    assert!(third != first && third != second);
    assert_eq!(machine.load(host, &table), Ok(third));
    assert_eq!(machine.definitions().count(), 3);
}

#[test]
fn equal_tables_may_extend_different_scopes() {
    let table = secondary(name("NEWS", 0x77_u64));
    let mut laboratory = Laboratory::from_source(
        "Device (DEV0) {}
        Device (DEV1) {}
        Method (MAIN, 1) {Return (LoadTable (\"SSDT\", \"\", \"\", Arg0))}",
    );
    laboratory.memory = used_memory(1 << 15);
    laboratory.host.store(0x2000, &table);
    let length = u32::try_from(table.len()).unwrap();
    let entry = ("SSDT".to_owned(), 0x2000, length);
    laboratory.host.tables.push(entry);
    let (mut machine, host) = laboratory.boot();
    let mut load = |machine: &mut Machine<'_>, scope: &str| {
        let scope = Object::from(scope);
        match machine.call(host, Node::ROOT, "MAIN", &[scope]).unwrap() {
            Object::Definition(definition) => definition,
            other => panic!("{other:?} is no handle"),
        }
    };
    let [first, second] = ["\\DEV0", "\\DEV1"].map(|scope| load(&mut machine, scope));
    assert_ne!(first, second);
    assert_eq!(load(&mut machine, "DEV0"), first);
    assert_eq!(load(&mut machine, "\\DEV1"), second);
    let device = locate(&machine, "DEV0");
    machine.remove(device).unwrap();
    scorch(&mut machine);
    let object = Object::Integer(0);
    machine.define(Node::ROOT, "LATE", &object).unwrap();
    let third = load(&mut machine, "");
    assert!(third != first && third != second);
    assert_eq!(machine.definitions().count(), 4);
    for scope in ["", "\\DEV1"] {
        let name = format!("{scope}\\NEWS").replace("1\\", "1.");
        assert!(machine.find(Node::ROOT, &name).is_ok(), "{name}");
    }
}

#[test]
fn tables_may_load_themselves() {
    let terms = "OperationRegion (SELF, SystemMemory, 0x2000, 0x100)
        Name (NEWS, 0x77)
        Name (HAND, 0)
        Debug = Load (SELF, HAND)
        Debug = LoadTable (\"SSDT\", \"\", \"\")";
    let table = seal(*b"SSDT", 2, &compile(terms));
    let mut laboratory = Laboratory::from_source("");
    laboratory.host.store(0x2000, &table);
    let length = u32::try_from(table.len()).unwrap();
    let entry = ("SSDT".to_owned(), 0x2000, length);
    laboratory.host.tables.push(entry);
    let (mut machine, host) = laboratory.boot();
    let definition = machine.load(host, &table).unwrap();
    assert_eq!(machine.definitions().count(), 2);
    assert_eq!(host.faults, []);
    assert_eq!(
        host.journal,
        [
            "debug 0xFFFFFFFFFFFFFFFF".to_owned(),
            format!("debug {definition:?}")
        ]
    );
}

#[test]
fn loading_again_and_again_needs_no_memory() {
    let table = secondary(name("\\NEWS", 0x77_u64));
    let terms = format!(
        "Name (DATA, {}) Name (HAND, 0) Method (MAIN) {{Return (Load (DATA, HAND))}}",
        listing(&table)
    );
    let mut laboratory = Laboratory::from_source(&terms);
    let (mut machine, host) = laboratory.boot();
    machine.call(host, Node::ROOT, "MAIN", &[]).unwrap();
    let available = machine.compact();
    for _ in 0..100 {
        machine.call(host, Node::ROOT, "MAIN", &[]).unwrap();
    }
    assert_eq!(machine.compact(), available);
    assert_eq!(machine.definitions().count(), 2);
    assert_eq!(host.faults, []);
}

#[test]
fn searches_accept_only_fitting_texts() {
    let run = |arguments: &str| {
        let body = format!("Return (LoadTable ({arguments}))");
        run_with("", &body)
    };
    for arguments in [
        "\"SSDTX\", \"\", \"\"",
        "\"SSDT\", \"VENDORS\", \"\"",
        "\"SSDT\", \"\", \"LONGMODEL\"",
    ] {
        assert_eq!(run(arguments), "InvalidText", "{arguments}");
    }
    assert_eq!(run("\"SSDT\", \"VENDOR\", \"LONGMODE\""), "0x0");
}

#[test]
fn searches_convert_their_texts() {
    let terms = "
        Name (NUMB, 0x1234)
        Name (DATA, Buffer () {0x41, 0x42})
        Name (LONG, Buffer (3) {})
        Name (LIST, Package () {})
        DataTableRegion (REGI, \"OEM1\", DATA, NUMB)
        LoadTable (\"SSDT\", RefOf (DATA), NUMB)
        LoadTable (\"SSDT\", LONG, 0)
        LoadTable (\"SSDT\", 0, 0, LIST)
        DataTableRegion (REGJ, \"OEM1\", 0, LIST)";
    let mut laboratory = Laboratory::from_code(1, &compile(terms));
    laboratory.host.is_recording = true;
    let (_, host) = laboratory.boot();
    let query = |signature: &str| {
        format!(
            "TableQuery {{ signature: \"{signature}\", manufacturer: \"41 42\", product: \"00001234\" }}"
        )
    };
    assert_eq!(host.journal[..2], [query("OEM1"), query("SSDT")]);
    let errors: Vec<_> = host.faults.iter().map(|fault| fault.error).collect();
    let expected = [
        Error::UndefinedName,
        Error::InvalidText,
        Error::UnexpectedType,
        Error::UnexpectedType,
    ];
    assert_eq!(errors, expected);
}

#[test]
fn installed_tables_load_by_their_names() {
    let table = secondary((name("SPOT", 1_u64), name("NEWS", 2_u64)));
    let load = |signature: &'static str, scope: &'static str| {
        let mut laboratory = Laboratory::new((
            Operation::Device.of(("\\_SB.DEV0", ())),
            method(
                "MAIN",
                0,
                (
                    store(
                        Operation::LoadTable
                            .of((signature, "TESTER", "HARNESS", scope, "SPOT", 0x55_u64)),
                        Local(0),
                    ),
                    Operation::If.of((
                        Operation::LogicalNot.of((Operation::ObjectType.of((Local(0),)),)),
                        give("nothing"),
                    )),
                    give(Operation::ObjectType.of((Local(0),))),
                ),
            ),
        ));
        laboratory.host.store(0x2000, &table);
        laboratory.host.tables.push((
            "SSDT".to_owned(),
            0x2000,
            u32::try_from(table.len()).unwrap(),
        ));
        let (mut machine, host) = laboratory.boot();
        let outcome = describe(machine.call(host, Node::ROOT, "MAIN", &[]));
        let prefix = if scope.is_empty() {
            "\\"
        } else {
            "\\_SB.DEV0."
        };
        let spot = machine.find(Node::ROOT, &format!("{prefix}SPOT"));
        (
            outcome,
            spot.and_then(|node| machine.object(node)?.integer()),
        )
    };
    assert_eq!(load("SSDT", "\\_SB.DEV0"), ("0xF".to_owned(), Ok(0x55)));
    assert_eq!(load("SSDT", ""), ("0xF".to_owned(), Ok(0x55)));
    assert_eq!(
        load("OEM1", ""),
        ("0x1".to_owned(), Err(Error::UndefinedName))
    );
}

#[test]
fn tables_beyond_the_end_of_memory_are_refused() {
    let terms = "Method (MAIN) {Return (LoadTable (\"SSDT\", \"\", \"\"))}";
    for address in [u64::MAX, u64::MAX - 4, u64::MAX - 8, u64::MAX - 40] {
        let mut laboratory = Laboratory::from_source(terms);
        let length = [0_u8, 1, 0, 0];
        for (position, byte) in (4..8).zip(length) {
            if let Some(address) = address.checked_add(position) {
                laboratory.host.memory.insert(address, byte);
            }
        }
        let entry = ("SSDT".to_owned(), address, 0x100);
        laboratory.host.tables.push(entry);
        assert_eq!(laboratory.call("MAIN", &[]), "0x0");
        let [fault] = laboratory.host.faults[..] else {
            panic!("one report is expected")
        };
        assert_eq!(fault.error, Error::ValueOutOfRange);
    }
}

#[test]
fn broken_statements_do_not_stop_a_table() {
    let mut laboratory = Laboratory::new((
        name("NUM0", 1_u64),
        name("NUM0", 2_u64),
        store(Operation::Divide.of((1_u64, 0_u64)), "NUM0"),
        Operation::Device.of((
            "\\_SB.DEV0",
            (
                name("NUM1", 1_u64),
                name("\\GONE.NUM1", 1_u64),
                name("NUM2", 3_u64),
            ),
        )),
        Operation::If.of((path("GONE"), name("NUM3", 1_u64))),
        name("NUM4", 4_u64),
    ));
    let (machine, host) = laboratory.boot();
    let errors: Vec<_> = host.faults.iter().map(|fault| fault.error).collect();
    assert_eq!(
        errors,
        [
            Error::DuplicateName,
            Error::DivisionByZero,
            Error::UndefinedName,
            Error::UndefinedName
        ]
    );
    assert!(
        host.faults
            .iter()
            .all(|fault| fault.definition.is_some() && fault.offset > 36)
    );
    for name in ["NUM0", "\\_SB.DEV0.NUM1", "\\_SB.DEV0.NUM2", "NUM4"] {
        assert!(machine.find(Node::ROOT, name).is_ok(), "{name}");
    }
    assert!(machine.find(Node::ROOT, "NUM3").is_err());
}

#[test]
fn conditional_declarations_run_at_load_time() {
    let mut laboratory = Laboratory::new((
        Operation::If.of((1_u64, name("YES0", 1_u64))),
        Operation::If.of((0_u64, name("NOPE", 1_u64))),
        Operation::Else.of((name("YES1", 1_u64),)),
        Operation::If.of((1_u64, name("YES2", 1_u64))),
        Operation::Else.of((name("NOPE", 1_u64),)),
    ));
    let (machine, host) = laboratory.boot();
    assert_eq!(host.faults, []);
    for name in ["YES0", "YES1", "YES2"] {
        assert!(machine.find(Node::ROOT, name).is_ok());
    }
    assert!(machine.find(Node::ROOT, "NOPE").is_err());
}

#[test]
fn unload_accepts_only_handles() {
    assert_eq!(
        evaluate((store(1_u64, Local(0)), Operation::Unload.of((Local(0),)))),
        "UnexpectedType"
    );
}

fn listing(table: &[u8]) -> String {
    let bytes: Vec<_> = table.iter().map(u8::to_string).collect();
    format!("Buffer () {{{}}}", bytes.join(", "))
}

fn leftovers(terms: &str, arguments: &str, is_started: bool) -> (Vec<Error>, usize, usize) {
    let mut laboratory = Laboratory::from_source(&format!(
        "{terms}
        Name (NUMB, 1)
        OperationRegion (REGI, SystemMemory, 0x100, 8)
        Field (REGI, ByteAcc, NoLock, Preserve) {{FLD0, 8}}
        Device (DEV0) {{
            Name (NUMB, 2)
            Device (DEV1) {{
                Name (NUMB, 3)
                Method (MAIN) {{LoadTable (\"SSDT\", \"\", \"\", {arguments}) Return (1)}}
            }}
        }}
        Method (MAIN) {{
            \\DEV0.DEV1.MAIN ()
            Return (Package () {{\\NUMB, \\DEV0.NUMB, \\DEV0.DEV1.NUMB}})
        }}"
    ));
    let table = secondary(name("NEWS", 0x77_u64));
    laboratory.host.store(0x2000, &table);
    let length = u32::try_from(table.len()).unwrap();
    laboratory
        .host
        .tables
        .push(("SSDT".to_owned(), 0x2000, length));
    laboratory.host.is_recording = true;
    let (mut machine, host) = laboratory.boot();
    if is_started {
        machine.initialize(host).unwrap();
    }
    machine
        .call(host, Node::ROOT, "MAIN", &[])
        .unwrap_or_default();
    let removals = host.journal.iter();
    let removals = removals.filter(|entry| entry.starts_with("unloaded"));
    let faults = host.faults.iter().map(|fault| fault.error).collect();
    (faults, removals.count(), machine.definitions().count())
}

#[test]
fn failing_statements_leave_no_table_behind() {
    for is_started in [false, true] {
        for (arguments, failure) in [
            ("\"\", \"GONE\", 1", Error::UndefinedName),
            ("\"\", \"\\\\DEV0\", 1", Error::UnexpectedType),
            ("\"\", \"NUMB\", Package () {1}", Error::UnexpectedType),
            ("\"\", \"FLD0\", Package () {1}", Error::UnexpectedType),
            ("\"\", \"FLD0\", RefOf (DEV0)", Error::UnexpectedType),
        ] {
            let leftovers = |terms| leftovers(terms, arguments, is_started);
            assert_eq!(leftovers(""), (vec![failure], 1, 1), "{arguments}");
            let earlier = "LoadTable (\"SSDT\", \"\", \"\", \"\", \"\", 0)";
            assert_eq!(leftovers(earlier), (vec![failure], 0, 2), "{arguments}");
        }
        let terms = "LoadTable (\"SSDT\", \"\", \"\", \"\", \"GONE\", 1)";
        let (faults, removals, count) = leftovers(terms, "\"\", \"NEWS\", 2", is_started);
        assert_eq!(faults, [Error::UndefinedName]);
        assert_eq!((removals, count), (1, 2));
    }
}

#[test]
fn interrupted_statements_leave_no_table_behind() {
    let tables = ["AAAA", "BBBB", "CCCC"].map(|text| secondary(name(text, 1_u64)));
    let [first, second, third] = &tables;
    let terms = format!(
        "Name (DAT0, {}) Name (DAT1, {})
        OperationRegion (REGI, SystemMemory, 0x100, 4)
        Field (REGI, ByteAcc, NoLock, Preserve) {{FLD0, 32}}
        Method (MAIN) {{
            Load (DAT0, Local0)
            Load (DAT1)
            LoadTable (\"SSDT\", \"\", \"\", \"\", \"\\\\FLD0\", 1)
            Return (1)
        }}",
        listing(first),
        listing(second)
    );
    for is_started in [false, true] {
        let mut previous = 0;
        for operations in 0.. {
            let mut laboratory = Laboratory::from_source(&terms);
            laboratory.host.is_recording = true;
            laboratory.host.store(0x2000, third);
            let length = u32::try_from(third.len()).unwrap();
            let entry = ("SSDT".to_owned(), 0x2000, length);
            laboratory.host.tables.push(entry);
            let (mut machine, host) = laboratory.boot();
            if is_started {
                machine.initialize(host).unwrap();
            }
            host.journal.clear();
            machine.set_limits(Limits {
                operations,
                ..Limits::default()
            });
            let outcome = machine.call(host, Node::ROOT, "MAIN", &[]).map(drop);
            let names = ["AAAA", "BBBB", "CCCC"].map(|name| machine.find(Node::ROOT, name).is_ok());
            let count = names.iter().filter(|is_present| **is_present).count();
            assert!(
                names.is_sorted_by(|left, right| left >= right),
                "{operations}"
            );
            assert_eq!(machine.definitions().count(), count + 1, "{operations}");
            let entries = |kind: &str| {
                let entries = host.journal.iter();
                entries.filter(|entry| entry.starts_with(kind)).count()
            };
            assert_eq!(entries("loaded"), entries("unloaded") + count);
            assert!(count >= previous, "{operations}");
            previous = count;
            if outcome.is_ok() {
                break;
            }
            assert_eq!(outcome, Err(Error::OperationsExhausted));
        }
        assert_eq!(previous, 3);
    }
}

#[test]
fn tables_are_unloaded_once() {
    let table = secondary_from(
        "External (\\DATA) External (\\HAND)
        Device (DEV0) {
            OperationRegion (REGI, SMBus, 0, 1)
            Method (_REG, 2) {Load (\\DATA, \\HAND) Unload (\\HAND)}
        }",
    );
    let mut laboratory = Laboratory::from_source(&format!(
        "Name (DATA, {}) Name (HAND, 0) Device (NONE) {{}}
        Method (MAIN) {{Load (DATA, NONE)}}",
        listing(&table)
    ));
    laboratory.host.is_recording = true;
    let (mut machine, host) = laboratory.boot();
    machine.initialize(host).unwrap();
    let space = AddressSpace::SystemManagementBus;
    machine.connect(host, Node::ROOT, space, true).unwrap();
    host.journal.clear();
    let outcome = machine.call(host, Node::ROOT, "MAIN", &[]);
    assert_eq!(outcome.unwrap_err(), Error::UnexpectedType);
    let kinds: Vec<_> = host
        .journal
        .iter()
        .filter_map(|entry| entry.split(' ').next())
        .collect();
    assert_eq!(kinds, ["loaded", "unloaded"]);
    assert_eq!(machine.definitions().count(), 1);
}

#[test]
fn parameters_are_found_from_the_right_place() {
    let table = secondary(name("NEWS", 0x77_u64));
    for (root, parameter, expected) in [
        ("", "NUMB", "Package[0x9, 0x2, 0x3, 0x77]"),
        ("\\\\DEV0", "NUMB", "Package[0x1, 0x9, 0x3, 0x77]"),
        ("^^", "DEV1.NUMB", "Package[0x1, 0x2, 0x9, 0x77]"),
        ("\\\\DEV0", "^NUMB", "Package[0x1, 0x2, 0x9, 0x77]"),
        ("\\\\DEV0", "^^NUMB", "Package[0x1, 0x9, 0x3, 0x77]"),
        ("\\\\DEV0", "\\\\NUMB", "Package[0x9, 0x2, 0x3, 0x77]"),
        ("", "NEWS", "Package[0x1, 0x2, 0x3, 0x9]"),
        ("\\\\DEV0", "NEWS", "Package[0x1, 0x2, 0x3, 0x9]"),
    ] {
        let mut laboratory = Laboratory::from_source(&format!(
            "Name (NUMB, 1)
            Device (DEV0) {{
                Name (NUMB, 2)
                Device (DEV1) {{
                    Name (NUMB, 3)
                    Method (WORK) {{LoadTable (\"SSDT\", \"\", \"\", \"{root}\", \"{parameter}\", 9)}}
                }}
            }}
            Method (MAIN) {{
                \\DEV0.DEV1.WORK ()
                If (CondRefOf (\\NEWS, Local0)) {{}} Else {{CondRefOf (\\DEV0.NEWS, Local0)}}
                Return (Package () {{
                    \\NUMB + 0, \\DEV0.NUMB + 0, \\DEV0.DEV1.NUMB + 0, DerefOf (Local0) + 0
                }})
            }}"
        ));
        laboratory.host.store(0x2000, &table);
        let length = u32::try_from(table.len()).unwrap();
        let entry = ("SSDT".to_owned(), 0x2000, length);
        laboratory.host.tables.push(entry);
        assert_eq!(laboratory.call("MAIN", &[]), expected, "{root} {parameter}");
    }
}

#[test]
fn handles_live_in_variables() {
    let table = secondary(name("\\NEWS", 0x77_u64));
    let run = |body: &str| {
        let mut laboratory = Laboratory::from_source(&format!(
            "Name (DATA, {})
            Name (HAND, 0)
            OperationRegion (REGI, SystemMemory, 0x2000, 8)
            Field (REGI, ByteAcc, NoLock, Preserve) {{FLD0, 8}}
            Method (GIVE) {{Return (HAND)}}
            Method (MAIN) {{{body}}}",
            listing(&table)
        ));
        laboratory.call("MAIN", &[])
    };
    assert_eq!(
        run("Load (DATA, Local0) Unload (Local0) Return (CondRefOf (\\NEWS))"),
        "0x0"
    );
    assert_eq!(
        run("Load (DATA, HAND) Unload (GIVE ()) Return (CondRefOf (\\NEWS))"),
        "0x0"
    );
    assert_eq!(
        run("Load (DATA, HAND) Unload (HAND) Unload (HAND)"),
        "StaleHandle"
    );
    assert_eq!(run("Return (Load (DATA))"), "0xFFFFFFFFFFFFFFFF");
}

#[test]
fn installed_tables_accept_every_kind_of_parameter() {
    let table = "OperationRegion (REGI, SystemMemory, 0x100, 8)
        Field (REGI, ByteAcc, NoLock, Preserve) {FLD0, 16}
        Name (NEWS, 0)";
    let table = seal(*b"SSDT", 2, &compile(table));
    let run = |arguments: &str, result: &str| {
        let mut laboratory = Laboratory::from_source(&format!(
            "Device (DEV0) {{}}
            External (NEWS, IntObj)
            Method (MAIN) {{
                Local0 = LoadTable (\"SSDT\", \"TESTER\", \"HARNESS\"{arguments})
                If (ObjectType (Local0) != 15) {{Return (\"no handle\")}}
                Return ({result})
            }}"
        ));
        laboratory.host.store(0x2000, &table);
        let length = u32::try_from(table.len()).unwrap();
        laboratory
            .host
            .tables
            .push(("SSDT".to_owned(), 0x2000, length));
        let outcome = laboratory.call("MAIN", &[]);
        (outcome, laboratory.host.load(0x100, 2))
    };
    let untouched = vec![0, 0];
    for arguments in ["", ", \"\"", ", \"\\\\\"", ", , \"\"", ", \"\", \"\", 5"] {
        assert_eq!(
            run(arguments, "NEWS"),
            ("0x0".to_owned(), untouched.clone()),
            "{arguments}"
        );
    }
    assert_eq!(run(", , \"NEWS\", 7", "NEWS").0, "0x7");
    assert_eq!(run(", , \"\\\\NEWS\", 7", "NEWS").0, "0x7");
    assert_eq!(run(", , \"FLD0\", 0x1234", "NEWS").1, [0x34, 0x12]);
    assert_eq!(run(", \"DEV0\", \"NEWS\", 7", "\\DEV0.NEWS").0, "0x7");
    assert_eq!(run(", \"GONE\"", "NEWS").0, "UndefinedName");
    assert_eq!(run(", , \"GONE\", 7", "NEWS").0, "UndefinedName");
    assert_eq!(run(", Buffer () {1}", "NEWS").0, "InvalidText");
}

fn installed(terms: &str, body: &str) -> (String, usize) {
    let table = secondary((name("NEWS", 0x77_u64), name("\\MARK", 0x55_u64)));
    let mut laboratory = Laboratory::from_source(&format!(
        "Device (DEV0) {{}} {terms} Method (MAIN) {{{body}}}"
    ));
    laboratory.host.store(0x2000, &table);
    let length = u32::try_from(table.len()).unwrap();
    let entry = ("SSDT".to_owned(), 0x2000, length);
    laboratory.host.tables.push(entry);
    let (mut machine, host) = laboratory.boot();
    let outcome = describe(machine.call(host, Node::ROOT, "MAIN", &[]));
    (outcome, machine.definitions().count())
}

#[test]
fn names_supply_every_argument_of_a_search() {
    let terms = "
        External (\\DEV0.NEWS, IntObj)
        Name (SIGN, \"SSDT\")
        Name (NONE, \"\")
        Name (PLAC, \"\\\\DEV0\")
        Name (SPOT, \"NEWS\")
        Name (DATA, \"1F\")
        Method (GIVE, 1) {Return (Arg0)}";
    for (arguments, expected) in [
        ("SIGN, NONE, NONE, PLAC, SPOT, DATA", "0x1F"),
        ("SIGN, NONE, NONE, PLAC, SPOT, 5", "0x5"),
        ("SIGN, NONE, NONE, PLAC, NONE, 5", "0x77"),
        (
            "GIVE (SIGN), GIVE (NONE), NONE, GIVE (PLAC), GIVE (SPOT), GIVE (DATA)",
            "0x1F",
        ),
        (
            "SIGN, NONE, NONE, Concatenate (\"\\\\\", \"DEV0\"), Mid (SPOT, 0, 4), 6 + 1",
            "0x7",
        ),
    ] {
        let body = format!("LoadTable ({arguments}) Return (\\DEV0.NEWS)");
        let expected = (expected.to_owned(), 2);
        assert_eq!(installed(terms, &body), expected, "{arguments}");
    }
}

#[test]
fn only_handles_unload_their_table() {
    let terms = "
        Name (HAND, 0)
        Name (PACK, Package (2) {})
        Method (GIVE) {Return (LoadTable (\"SSDT\", \"\", \"\"))}
        Method (DROP, 1) {Unload (DerefOf (Arg0))}
        Method (TAKE, 1) {Unload (Arg0)}";
    for (body, expected, count) in [
        ("Unload (GIVE ())", "0x0", 1),
        ("Local0 = GIVE () TAKE (Local0)", "0x0", 1),
        ("CopyObject (GIVE (), HAND) TAKE (HAND)", "0x0", 1),
        ("CopyObject (GIVE (), HAND) DROP (RefOf (HAND))", "0x0", 1),
        ("PACK[1] = GIVE () Unload (DerefOf (PACK[1]))", "0x0", 1),
        ("PACK[1] = GIVE () DROP (RefOf (PACK))", "UnexpectedType", 2),
        ("PACK[1] = GIVE () TAKE (PACK)", "UnexpectedType", 2),
        (
            "Local0 = GIVE () Unload (Local0) Unload (Local0)",
            "StaleHandle",
            1,
        ),
    ] {
        let expected = (expected.to_owned(), count);
        let outcome = installed(terms, &format!("{body} Return (0)"));
        assert_eq!(outcome, expected, "{body}");
    }
}

#[test]
fn searches_name_every_identity() {
    let run = |body: &str| {
        let terms = format!("Method (MAIN) {{{body}}}");
        let mut laboratory = Laboratory::from_source(&terms);
        laboratory.host.is_recording = true;
        let outcome = laboratory.call("MAIN", &[]);
        (outcome, laboratory.host.journal[1].clone())
    };
    assert_eq!(
        run("Return (LoadTable (\"OEM1\", \"VENDOR\", \"MODEL\"))"),
        (
            "0x0".to_owned(),
            "TableQuery { signature: \"OEM1\", manufacturer: \"VENDOR\", product: \"MODEL\" }"
                .to_owned()
        )
    );
}

#[test]
fn tables_are_copied_with_few_accesses() {
    let read = |table: &[u8], address: u64, body: &str| {
        let length = u32::try_from(table.len()).unwrap();
        let mut laboratory = Laboratory::from_source(&format!("Method (MAIN) {{{body}}}"));
        laboratory.host.is_recording = true;
        laboratory.host.store(address, table);
        let entry = ("SSDT".to_owned(), address, length);
        laboratory.host.tables.push(entry);
        let (mut machine, host) = laboratory.boot();
        let outcome = machine.call(host, Node::ROOT, "MAIN", &[]).map(drop);
        assert_eq!(outcome, Ok(()));
        assert_eq!(host.faults, []);
        assert_eq!(machine.definitions().count(), 2);
        let accesses = host
            .journal
            .iter()
            .filter(|entry| entry.starts_with("read"));
        let access = |entry: &String| {
            let words: Vec<_> = entry.split(' ').collect();
            let position = words[4].parse::<u64>().unwrap() - address;
            format!("{position}{}", &words[6][..1])
        };
        accesses.map(access).collect::<Vec<_>>().join(" ")
    };
    let load = "LoadTable (\"SSDT\", \"\", \"\")";
    let empty = seal(*b"SSDT", 2, &[]);
    assert_eq!(empty.len(), 36);
    assert_eq!(
        read(&empty, 0x2000, load),
        "4D 0Q 8Q 16Q 24Q 32B 33B 34B 35B"
    );
    let table = seal(*b"SSDT", 2, &[0xA3; 4]);
    assert_eq!(read(&table, 0x2000, load), "4D 0Q 8Q 16Q 24Q 32Q");
    let table = secondary(name("NEWS", 5_u64));
    assert_eq!(table.len(), 43);
    let expected = "4D 0B 1B 2B 3B 4B 5Q 13Q 21Q 29Q 37B 38B 39B 40B 41B 42B";
    assert_eq!(read(&table, 0x2003, load), expected);
    let nested = format!(
        "While (One) {{While (One) {{If (One) {{While (One) {{Break}}}} Break}} Break}} {load}"
    );
    assert_eq!(read(&table, 0x2003, &nested), expected);
}

#[test]
fn the_first_table_decides_about_the_width() {
    let terms = "Method (MAIN) {Return (Ones)}";
    let width = |tables: &[([u8; 4], u8)]| {
        let mut memory = used_memory(1 << 16);
        let mut machine = Machine::new(&mut memory).unwrap();
        let host = &mut crate::machine::host::Simulator::default();
        let code = compile(terms);
        for (position, (signature, revision)) in tables.iter().enumerate() {
            let code = if position == 0 { &code[..] } else { &[] };
            machine
                .load(host, &seal(*signature, *revision, code))
                .unwrap();
        }
        describe(machine.call(host, Node::ROOT, "MAIN", &[]))
    };
    let (narrow, wide) = ("0xFFFFFFFF", "0xFFFFFFFFFFFFFFFF");
    assert_eq!(width(&[(*b"DSDT", 1)]), narrow);
    assert_eq!(width(&[(*b"DSDT", 2)]), wide);
    assert_eq!(width(&[(*b"SSDT", 1)]), wide);
    assert_eq!(width(&[(*b"DSDT", 1), (*b"SSDT", 2)]), narrow);
    assert_eq!(width(&[(*b"DSDT", 2), (*b"SSDT", 1)]), wide);
    assert_eq!(width(&[(*b"DSDT", 2), (*b"DSDT", 1)]), wide);
}

#[test]
fn handles_belong_to_one_table() {
    let mut laboratory = Laboratory::from_source("");
    let (mut machine, host) = laboratory.boot();
    let table = secondary(name("NEWS", 5_u64));
    let first = machine.load(host, &table).unwrap();
    host.is_recording = true;
    machine.unload(host, first).unwrap();
    assert_eq!(host.journal, [format!("unloaded {first:?}")]);
    machine.compact();
    let second = machine.load(host, &table).unwrap();
    assert_ne!(first, second);
    assert_eq!(machine.unload(host, first), Err(Error::StaleHandle));
    assert!(machine.find(Node::ROOT, "NEWS").is_ok());
    assert_eq!(machine.unload(host, second), Ok(()));
}

#[test]
fn objects_in_use_outlive_their_table() {
    let mut laboratory = Laboratory::from_source(
        "External (MUTE, MutexObj)
        Method (HOLD) {Acquire (MUTE, 0xFFFF) Sleep (10) Return (1)}
        Method (WAIT) {Acquire (MUTE, 0xFFFF) Return (2)}",
    );
    let (mut machine, host) = laboratory.boot();
    let table = seal(*b"SSDT", 2, &compile("Mutex (MUTE, 0)"));
    let definition = machine.load(host, &table).unwrap();
    let [hold, wait] = ["HOLD", "WAIT"].map(|name| {
        let node = machine.find(Node::ROOT, name).unwrap();
        machine.spawn(node, &[]).unwrap()
    });
    assert!(machine.run(host).is_some());
    machine.unload(host, definition).unwrap();
    machine.compact();
    assert!(machine.find(Node::ROOT, "MUTE").is_err());
    while let Some(time) = machine.run(host) {
        host.idle(time);
    }
    assert_eq!(machine.outcome(hold), Ok(Some(Object::Integer(1))));
    assert_eq!(machine.outcome(wait), Ok(Some(Object::Integer(2))));
}

#[test]
fn lengths_must_be_plausible() {
    let mut laboratory = Laboratory::from_source("");
    let (mut machine, host) = laboratory.boot();
    let mut table = secondary(name("NEWS", 5_u64));
    table.push(0);
    assert_eq!(machine.load(host, &table), Err(Error::ValueOutOfRange));
    let tiny = [b'S', b'S', b'D', b'T', 8, 0, 0, 0xBA];
    assert_eq!(
        tiny.iter().fold(0_u8, |sum, byte| sum.wrapping_add(*byte)),
        0
    );
    assert_eq!(machine.load(host, &tiny), Err(Error::ValueOutOfRange));
    table.truncate(20);
    for bytes in [&table[..], &table[..7], &tiny, &[]] {
        let terms = format!("Name (DATA, {})", listing(bytes));
        assert_eq!(run_with(&terms, "Return (Load (DATA))"), "0x0");
    }
}
