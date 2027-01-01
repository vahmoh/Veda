// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of named object declarations, their scopes and their lifetimes.

use acpi::bytecode::assembly::Buffer;
use acpi::bytecode::attribute::{AccessType, UpdateRule};
use acpi::bytecode::field::FieldEntry::Gap;
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token::Local;
use acpi::foundation::address::AddressSpace;
use acpi::foundation::error::Error;
use acpi::foundation::name::Segment;
use acpi::foundation::platform::Platform;
use acpi::machine::namespace::Node;
use acpi::machine::object::{Object, ObjectType};

use crate::{
    Laboratory, child_names, climb, compile, evaluate, flags, give, locate, method, name, path,
    price, region, run_with, seal, store, trace, unit,
};

#[test]
fn every_declaration_creates_its_object() {
    let terms = (
        Operation::Device.of(("\\_SB.DEV0", name("NUMB", 1_u64))),
        Operation::Processor.of(("CPU0", 1_u8, 0x410_u32, 6_u8, name("NUMB", 2_u64))),
        Operation::PowerResource.of(("PWR0", 1_u8, 2_u16, ())),
        Operation::ThermalZone.of(("ZONE", ())),
        Operation::Mutex.of(("LOCK", 3_u8)),
        Operation::Event.of(("EVNT",)),
        Operation::Alias.of(("\\_SB.DEV0.NUMB", "SAME")),
        Operation::External.of(("FARR", 8_u8, 0_u8)),
        Operation::Scope.of(("\\_SB.DEV0", name("MORE", 3_u64))),
        method("METH", 2, ()),
    );
    let mut laboratory = Laboratory::new(terms);
    let (machine, _) = laboratory.boot();
    let kind = |name: &str| {
        machine
            .find(Node::ROOT, name)
            .and_then(|node| machine.kind(node))
    };
    assert_eq!(kind("\\_SB.DEV0"), Ok(ObjectType::Device));
    assert_eq!(kind("CPU0"), Ok(ObjectType::Processor));
    assert_eq!(kind("CPU0.NUMB"), Ok(ObjectType::Integer));
    assert_eq!(kind("PWR0"), Ok(ObjectType::PowerResource));
    assert_eq!(kind("ZONE"), Ok(ObjectType::ThermalZone));
    assert_eq!(kind("LOCK"), Ok(ObjectType::Mutex));
    assert_eq!(kind("EVNT"), Ok(ObjectType::Event));
    assert_eq!(kind("SAME"), Ok(ObjectType::Integer));
    assert_eq!(kind("METH"), Ok(ObjectType::Method));
    assert_eq!(kind("\\_SB.DEV0.MORE"), Ok(ObjectType::Integer));
    assert_eq!(kind("FARR"), Err(Error::UndefinedName));
}

#[test]
fn levels_of_mutexes_ignore_their_reserved_bits() {
    let order = |first: &'static str, second: &'static str| {
        evaluate((
            Operation::Mutex.of(("LOW0", 0xF1_u8)),
            Operation::Mutex.of(("HIGH", 0x12_u8)),
            Operation::Acquire.of((first, u16::MAX)),
            Operation::Acquire.of((second, u16::MAX)),
            give(1_u64),
        ))
    };
    assert_eq!(order("LOW0", "HIGH"), "0x1");
    assert_eq!(order("HIGH", "LOW0"), "MutexOrder");
}

#[test]
fn temporary_objects_vanish_with_their_method() {
    let terms = (
        method(
            "MAKE",
            0,
            (
                name("TEMP", 5_u64),
                give(Operation::Add.of((path("TEMP"), 1_u64))),
            ),
        ),
        method(
            "FIND",
            0,
            give(Operation::ConditionalReferenceOf.of(("MAKE.TEMP", Local(0)))),
        ),
    );
    let mut laboratory = Laboratory::new(terms);
    let (mut machine, host) = laboratory.boot();
    for _ in 0..3 {
        assert_eq!(
            machine
                .call(host, Node::ROOT, "MAKE", &[])
                .unwrap()
                .integer(),
            Ok(6)
        );
        assert_eq!(
            machine
                .call(host, Node::ROOT, "FIND", &[])
                .unwrap()
                .integer(),
            Ok(0)
        );
    }
}

#[test]
fn duplicate_names_are_refused() {
    assert_eq!(
        evaluate((name("TWIN", 1_u64), name("TWIN", 2_u64))),
        "DuplicateName"
    );
    assert_eq!(evaluate(name("\\_SB", 2_u64)), "DuplicateName");
    assert_eq!(evaluate(name("\\", 2_u64)), "DuplicateName");
    assert_eq!(evaluate(name("\\ABSE.NAME", 2_u64)), "UndefinedName");
}

#[test]
fn names_belong_to_the_activation_that_declared_them() {
    let terms = "
        Method (NEST, 1) {
            Name (KEEP, Arg0)
            If (Arg0) {NEST (Arg0 - 1)}
            KEEP += 0x10
            Debug = KEEP
        }
        Method (ROOT, 1) {
            Name (\\KEEP, Arg0)
            If (Arg0) {ROOT (Arg0 - 1)}
            Debug = \\KEEP
        }
        Method (WRAP, 1) {
            Name (LEVL, Arg0)
            Method (SHOW, 1) {Return (LEVL + Arg0)}
            If (Arg0) {WRAP (Arg0 - 1)}
            Debug = SHOW (0x20)
        }
        Method (PING, 1) {
            Name (\\_SB.BALL, Arg0)
            If (Arg0) {PONG (Arg0 - 1)}
            Debug = \\_SB.BALL
        }
        Method (PONG, 1) {
            Name (\\_SB.BALL, Arg0 + 0x100)
            PING (Arg0)
            Debug = \\_SB.BALL
        }";
    let journal = |body: &str| {
        let (outcome, journal) = trace(terms, body);
        assert!(!outcome.starts_with("Dup"), "{body}: {outcome}");
        journal
    };
    let expected = ["debug 0x10", "debug 0x11", "debug 0x12"];
    assert_eq!(journal("NEST (2)"), expected);
    assert_eq!(journal("ROOT (2)"), ["debug 0x0", "debug 0x1", "debug 0x2"]);
    let expected = ["debug 0x20", "debug 0x21", "debug 0x22"];
    assert_eq!(journal("WRAP (2)"), expected);
    let expected = [
        "debug 0x0",
        "debug 0x100",
        "debug 0x1",
        "debug 0x101",
        "debug 0x2",
    ];
    assert_eq!(journal("PING (2)"), expected);
}

#[test]
fn names_of_other_tasks_are_waited_for_whoever_came_first() {
    let mut laboratory = Laboratory::from_source(
        "Method (WORK, 1) {
            Sleep (Arg0)
            Name (\\TEMP, Arg0)
            Sleep (50)
            Return (\\TEMP)
        }",
    );
    let (mut machine, host) = laboratory.boot();
    let method = locate(&machine, "WORK");
    let tasks = [50_u64, 10].map(|delay| machine.spawn(method, &[delay.into()]).unwrap());
    while let Some(time) = machine.run(host) {
        host.idle(time);
    }
    assert_eq!(host.faults, []);
    let results = tasks.map(|task| machine.outcome(task));
    let expected = [50, 10].map(|delay| Ok(Some(Object::Integer(delay))));
    assert_eq!(results, expected);
}

#[test]
fn one_activation_declares_a_name_once() {
    let terms = "
        Name (HERE, 0)
        Method (ONCE, 1) {
            Name (KEEP, 1)
            If (Arg0) {
                Debug = ONCE (0)
                Name (KEEP, 2)
            }
            Return (KEEP)
        }
        Method (OVER) {Name (\\HERE, 1)}
        Method (SELF) {Name (\\SELF, 1)}
        Method (TWIC) {ONCE (0) ONCE (0) Name (KEEP, 5) ONCE (0) Return (KEEP)}";
    let outcome = |body: &str| trace(terms, body);
    let (answer, journal) = outcome("Return (ONCE (1))");
    assert_eq!((answer.as_str(), journal.len()), ("DuplicateName", 1));
    assert_eq!(outcome("OVER ()").0, "DuplicateName");
    assert_eq!(outcome("SELF ()").0, "DuplicateName");
    assert_eq!(outcome("Return (TWIC ())").0, "0x5");
}

#[test]
fn inner_activations_extend_the_scopes_of_outer_ones() {
    let terms = "
        External (\\DEV0.NUMB, IntObj)
        External (\\DEV0.MORE, IntObj)
        Method (OUTR) {
            Device (\\DEV0) {Name (NUMB, 1)}
            INNR ()
            Debug = CondRefOf (\\DEV0.MORE)
            Return (\\DEV0.NUMB)
        }
        Method (INNR) {
            Scope (\\DEV0) {Name (NUMB, 2) Name (MORE, 3)}
            Debug = \\DEV0.NUMB + \\DEV0.MORE
        }";
    let (outcome, journal) = trace(terms, "Return (OUTR ())");
    assert_eq!(outcome, "0x1");
    assert_eq!(journal, ["debug 0x5", "debug 0x0"]);
}

#[test]
fn choices_with_temporary_names_may_recurse() {
    let terms = "
        Method (FACT, 1) {
            Local1 = Local2 = Local3 = Local4 = Local5 = Local6 = Local7 = 1
            Switch (ToInteger (Arg0)) {
                Case (0) {Local0 = Local1}
                Case (1) {Local0 = Local2 * Local3}
                Default {Local0 = FACT (Arg0 - 1) * Arg0}
            }
            Return (Local0 * Local4 * Local5 * Local6 * Local7)
        }";
    assert!(compile(terms).windows(4).any(|name| name == b"_T_0"));
    assert_eq!(run_with(terms, "Return (FACT (5))"), "0x78");
}

#[test]
fn loaded_tables_may_hide_the_names_of_their_loader() {
    let table = seal(*b"SSDT", 2, &compile("Name (\\MAIN.TEMP, 2)"));
    let listing: Vec<_> = table.iter().map(u8::to_string).collect();
    let terms = format!(
        "Name (DATA, Buffer () {{{}}}) Method (READ) {{Return (\\MAIN.TEMP)}}",
        listing.join(", ")
    );
    let body =
        "Name (TEMP, 1) Local0 = Load (DATA) Return (Package () {!Local0, TEMP, READ () + 0})";
    assert_eq!(run_with(&terms, body), "Package[0x0, 0x2, 0x2]");
}

#[test]
fn hidden_names_stay_reachable_for_the_host() {
    let declare = |number| format!("Name (N{number:03}, {number}) ");
    let names = (0..200).map(declare).collect::<Vec<_>>().concat();
    let terms = format!(
        "Event (EVNT)
        Method (WAKE) {{Signal (EVNT)}}
        Method (FILL) {{{names} Wait (EVNT, 0xFFFF) Debug = N199}}
        Method (NEST, 1) {{
            Name (KEEP, Arg0)
            If (Arg0) {{NEST (Arg0 - 1)}} Else {{FILL ()}}
            Debug = KEEP
        }}"
    );
    let mut laboratory = Laboratory::from_source(&terms);
    let (mut machine, host) = laboratory.boot();
    host.journal.clear();
    let nest = locate(&machine, "NEST");
    let task = machine.spawn(nest, &[2_u64.into()]).unwrap();
    assert_eq!(machine.run(host), Some(u64::MAX));
    let hidden: Vec<Node> = machine.children(nest).collect();
    let values = hidden.iter().map(|node| {
        assert_eq!(machine.path(*node).to_string(), "\\NEST.KEEP");
        assert_eq!(machine.parent(*node), Some(nest));
        machine.object(*node).unwrap().integer().unwrap()
    });
    assert_eq!(values.collect::<Vec<_>>(), [2, 1, 0]);
    assert_eq!(locate(&machine, "NEST.KEEP"), hidden[2]);
    machine.write(host, hidden[0], &Object::from(7)).unwrap();
    machine.call(host, Node::ROOT, "WAKE", &[]).unwrap();
    assert_eq!(machine.run(host), None);
    machine.dismiss(host, task).unwrap();
    let expected = ["debug 0xC7", "debug 0x0", "debug 0x1", "debug 0x7"];
    assert_eq!(host.journal, expected);
    for node in hidden {
        assert_eq!(machine.object(node).err(), Some(Error::StaleHandle));
    }
    assert_eq!(machine.children(nest).count(), 0);
}

#[test]
fn names_of_every_activation_cost_the_same() {
    let declare = |number| format!("Name (N{number:03}, {number}) ");
    let names = (0..50).map(declare).collect::<Vec<_>>().concat();
    let price = |depth: u32| {
        price(&format!(
            "Method (NEST, 1) {{{names} If (Arg0) {{NEST (Arg0 - 1)}}}}
            Method (MAIN) {{NEST ({depth})}}"
        ))
    };
    let [few, more, many] = [20, 40, 160].map(price);
    let levels = [(more - few) / 20, (many - more) / 120];
    assert!(levels[1] < levels[0] * 5 / 4, "{levels:?}");
}

#[test]
fn buffer_fields_read_and_write_any_bits() {
    let declarations = (
        name("DATA", Buffer(&[0; 16])),
        Operation::CreateBitField.of((path("DATA"), 3_u64, "BITF")),
        Operation::CreateByteField.of((path("DATA"), 1_u64, "BYTF")),
        Operation::CreateWordField.of((path("DATA"), 2_u64, "WORF")),
        Operation::CreateDoubleWordField.of((path("DATA"), 4_u64, "DWOF")),
        Operation::CreateQuadWordField.of((path("DATA"), 8_u64, "QWOF")),
        Operation::CreateField.of((path("DATA"), 4_u64, 7_u64, "ODDF")),
    );
    let stores = (
        store(1_u64, "BITF"),
        store(0x80_u64, "BYTF"),
        store(0x1122_u64, "WORF"),
        store(0x3344_5566_u64, "DWOF"),
        store(0x7788_99AA_BBCC_DDEE_u64, "QWOF"),
        store(0x7F_u64, "ODDF"),
        give(path("DATA")),
    );
    assert_eq!(
        evaluate((declarations, stores)),
        "Buffer([F8, 87, 22, 11, 66, 55, 44, 33, EE, DD, CC, BB, AA, 99, 88, 77])"
    );
}

#[test]
fn wide_buffer_fields_yield_buffers() {
    let body = (
        name("DATA", Buffer(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10])),
        Operation::CreateField.of((path("DATA"), 4_u64, 72_u64, "WIDE")),
        give(path("WIDE")),
    );
    assert_eq!(
        evaluate(body),
        "Buffer([20, 30, 40, 50, 60, 70, 80, 90, A0])"
    );
    let body = (
        name("DATA", Buffer(&[0xFF; 10])),
        Operation::CreateField.of((path("DATA"), 4_u64, 72_u64, "WIDE")),
        store(Buffer(&[1, 2]), "WIDE"),
        give(path("DATA")),
    );
    assert_eq!(
        evaluate(body),
        "Buffer([1F, 20, 00, 00, 00, 00, 00, 00, 00, F0])"
    );
}

#[test]
fn buffer_fields_stay_inside_their_buffer() {
    let create = |start: u64, length: u64| {
        evaluate((
            name("DATA", Buffer(&[0; 4])),
            Operation::CreateField.of((path("DATA"), start, length, "FIEL")),
            give(1_u64),
        ))
    };
    assert_eq!(create(0, 32), "0x1");
    assert_eq!(create(1, 32), "IndexOutOfBounds");
    assert_eq!(create(32, 1), "IndexOutOfBounds");
    assert_eq!(create(u64::MAX, 1), "IndexOutOfBounds");
    assert_eq!(create(1, u64::MAX), "IndexOutOfBounds");
    assert_eq!(create(33, 0), "IndexOutOfBounds");
    let body = (
        name("DATA", Buffer(&[0; 4])),
        Operation::CreateQuadWordField.of((path("DATA"), u64::MAX, "FIEL")),
    );
    assert_eq!(evaluate(body), "IndexOutOfBounds");
    assert_eq!(
        evaluate(Operation::CreateByteField.of((1_u64, 0_u64, "FIEL"))),
        "UnexpectedType"
    );
}

#[test]
fn buffer_fields_without_bits_hold_nothing() {
    let mut laboratory = Laboratory::from_source(
        "Name (DATA, Buffer () {1, 2})
        Method (MAIN) {
            Local1 = 0
            CreateField (DATA, 8, Local1, FIEL)
            Local0 = FIEL
            FIEL = 0xFF
            FIEL = \"text\"
            Return (Package () {Local0, ObjectType (RefOf (FIEL)), DerefOf (RefOf (DATA))})
        }",
    );
    assert_eq!(
        laboratory.call("MAIN", &[]),
        "Package[Buffer([]), 0xE, Buffer([01, 02])]"
    );
    let faults = laboratory.host.faults.iter();
    assert_eq!(
        faults.map(|fault| fault.error).collect::<Vec<_>>(),
        [Error::ValueOutOfRange]
    );
}

#[test]
fn repeated_names_do_not_take_the_other_fields_with_them() {
    let field = "Field (REGI, ByteAcc, NoLock, Preserve) {AAAA, 8, BBBB, 8, AAAA, 8, CCCC, 8}";
    let region = "OperationRegion (REGI, SystemMemory, 0x1000, 8)";
    let mut laboratory = Laboratory::from_source(&format!(
        "Name (BBBB, 1)
        {region}
        {field}
        Method (MAIN) {{CCCC = 5 Return (AAAA)}}"
    ));
    laboratory.host.is_recording = true;
    assert_eq!(laboratory.call("MAIN", &[]), "0x0");
    let journal = &laboratory.host.journal;
    assert_eq!(
        journal[journal.len() - 2..],
        [
            "write Memory { address: 4099 } Byte = 0x5",
            "read Memory { address: 4096 } Byte = 0x0",
        ]
    );
    let faults = laboratory.host.faults.iter();
    assert_eq!(
        faults.map(|fault| fault.error).collect::<Vec<_>>(),
        [Error::DuplicateName; 2]
    );
    let method = Laboratory::from_source(&format!("Method (MAIN) {{{region} {field}}}"));
    let mut method = method;
    assert_eq!(method.call("MAIN", &[]), "DuplicateName");
}

#[test]
fn buffer_fields_follow_the_buffer_of_a_variable() {
    let body = (
        store(Buffer(&[1, 2]), Local(0)),
        Operation::CreateByteField.of((Local(0), 1_u64, "SECO")),
        store(7_u64, "SECO"),
        give(Local(0)),
    );
    assert_eq!(evaluate(body), "Buffer([01, 07])");
}

#[test]
fn statements_are_not_values() {
    let mut code = vec![0x14, 0x0C];
    code.extend(b"MAIN\0");
    code.extend([0xA4, 0x08, b'A', b'B', b'C', b'D', 0x01]);
    assert_eq!(
        Laboratory::from_code(2, &code).call("MAIN", &[]),
        "InvalidInstruction"
    );
}

#[test]
fn table_regions_show_the_bytes_of_a_table() {
    let mut laboratory = Laboratory::from_source(
        "DataTableRegion (REGI, \"OEM1\", \"\", \"\")
        Field (REGI, AnyAcc, NoLock, Preserve) {SIGN, 32, Offset (0x22), LAST, 16, OVER, 8}
        DataTableRegion (REG1, \"OEM2\", \"\", \"\")
        Method (MAIN) {Return (ToString (ToBuffer (SIGN)))}
        Method (FAIL) {Return (OVER)}",
    );
    laboratory.host.store(0x2000, b"OEM1");
    laboratory.host.tables.push(("OEM1".to_owned(), 0x2000, 36));
    assert_eq!(laboratory.call("MAIN", &[]), "\"OEM1\"");
    let errors: Vec<_> = laboratory
        .host
        .faults
        .iter()
        .map(|fault| fault.error)
        .collect();
    assert_eq!(errors, [Error::UndefinedName]);
    assert_eq!(laboratory.call("FAIL", &[]), "IndexOutOfBounds");
}

#[test]
fn only_buffers_describe_connections() {
    let mut laboratory = Laboratory::from_source(
        "Name (NUMB, 1)
        OperationRegion (REGI, GeneralPurposeIo, 0, 1)
        Field (REGI, ByteAcc, NoLock, Preserve) {Connection (NUMB), PIN0, 1}",
    );
    laboratory.boot();
    assert_eq!(laboratory.host.faults[0].error, Error::UnexpectedType);
}

#[test]
fn names_of_unset_variables_hold_zero() {
    let body = (name("ABCD", Local(0)), give(path("ABCD")));
    assert_eq!(evaluate(body), "0x0");
}

#[test]
fn buffer_fields_have_exactly_their_width() {
    let buffer = "Local0 = Buffer (9) {255, 255, 255, 255, 255, 255, 255, 255, 255}";
    let read = |field: &str| crate::run(&format!("{buffer} {field} Return (FLD0)"));
    assert_eq!(read("CreateBitField (Local0, 3, FLD0)"), "0x1");
    assert_eq!(read("CreateByteField (Local0, 1, FLD0)"), "0xFF");
    assert_eq!(read("CreateWordField (Local0, 1, FLD0)"), "0xFFFF");
    assert_eq!(read("CreateDWordField (Local0, 1, FLD0)"), "0xFFFFFFFF");
    assert_eq!(
        read("CreateQWordField (Local0, 1, FLD0)"),
        "0xFFFFFFFFFFFFFFFF"
    );
}

#[test]
fn scopes_that_do_not_open_leave_no_trace() {
    let mut laboratory = Laboratory::from_source(
        "Device (DEV0) {
            Scope (GONE) {Name (LOST, 1)}
            Name (NEXT, 2)
        }
        Name (LAST, 3)",
    );
    let (machine, host) = laboratory.boot();
    assert_eq!(host.faults.len(), 1);
    let names = |node| {
        let names = child_names(&machine, node);
        names.iter().map(Segment::to_string).collect::<Vec<_>>()
    };
    assert_eq!(names(locate(&machine, "DEV0")), ["NEXT"]);
    assert!(names(Node::ROOT).ends_with(&["DEV0".to_owned(), "LAST".to_owned()]));
}

#[test]
fn fields_end_before_the_bits_run_out() {
    let gap = Gap { bits: 0x0FFF_FFFF };
    let gaps = (gap, gap, gap, gap, gap, gap, gap, gap);
    let entries = (gaps, gaps, unit("LAST", 15), unit("OVER", 1));
    let mut laboratory = Laboratory::new((
        region("REGI", AddressSpace::SystemMemory, 0, u64::MAX),
        Operation::Field.of((
            "REGI",
            flags(AccessType::Byte, false, UpdateRule::Preserve),
            entries,
        )),
    ));
    let (machine, host) = laboratory.boot();
    assert_eq!(host.faults.len(), 1);
    assert_eq!(host.faults[0].error, Error::ValueOutOfRange);
    assert!(machine.find(Node::ROOT, "LAST").is_ok());
    assert!(machine.find(Node::ROOT, "OVER").is_err());
}

#[test]
fn table_regions_ask_for_all_names_of_their_table() {
    let mut laboratory = Laboratory::from_source(
        "DataTableRegion (REG0, \"OEM1\", \"VENDOR\", \"MODEL\")
        DataTableRegion (REG1, \"OEM1\", 0, 0)",
    );
    laboratory.host.is_recording = true;
    let entry = ("OEM1".to_owned(), 0x1000, 36);
    laboratory.host.tables.push(entry);
    let (machine, host) = laboratory.boot();
    assert_eq!(
        host.journal[..2],
        [
            "TableQuery { signature: \"OEM1\", manufacturer: \"VENDOR\", product: \"MODEL\" }",
            "TableQuery { signature: \"OEM1\", manufacturer: \"\", product: \"\" }",
        ]
    );
    assert!(machine.find(Node::ROOT, "REG0").is_ok());
    assert!(machine.find(Node::ROOT, "REG1").is_ok());
}

#[test]
fn declarations_cost_their_search() {
    let names: Vec<_> = (0..200).map(|level| format!("D{level:03}")).collect();
    let distant = format!("Name (\\{}.NEWS, 1)", names.join("."));
    assert!(climb(&distant) > climb("Name (NEWS, 1)") + 200);
    let field = |connection: &str| {
        climb(&format!(
            "OperationRegion (REGI, GeneralPurposeIo, 0, 16)
            Field (REGI, ByteAcc, NoLock, Preserve) {{{connection} FLD0, 8}}"
        ))
    };
    assert!(field("Connection (ABCD),") > field("") + 200);
    for statement in [
        "Alias (NAME, NEWS)",
        "Scope (NAME) {}",
        "CreateByteField (NAME, 0, NEWS)",
    ] {
        let place = |name| {
            let statement = statement.replace("NAME", name);
            climb(&format!("Name (NEAR, Buffer (1) {{5}}) {statement}"))
        };
        assert!(place("ABCD") > place("NEAR") + 200, "{statement}");
    }
}
