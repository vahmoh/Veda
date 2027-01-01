// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the scheduler: spawning, waiting, dismissing and the faults that tasks report.

use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token::{Argument, Debug};
use acpi::foundation::error::Error;
use acpi::foundation::platform::{Function, Location, Platform};
use acpi::machine::host::Fault;
use acpi::machine::namespace::Node;
use acpi::machine::object::Object;
use acpi::machine::state::{Limits, Machine};

use crate::machine::host::{Pendulum, Simulator};
use crate::{
    Laboratory, compile, describe, give, invoke, method, name, price, price_of, scorch, seal,
    store, used_memory,
};

const AMPLE: usize = 1 << 18;

fn attempt(table: &[u8], size: usize, is_hesitant: bool) -> (Result<String, Error>, Vec<String>) {
    let mut host = Simulator {
        is_recording: true,
        pending: is_hesitant.into(),
        react: is_hesitant.then_some(|simulator, _, _| simulator.pending = 1),
        ..Simulator::default()
    };
    let distant = seal(*b"SSDT", 2, &compile("Name (FAR0, \"far\")"));
    host.store(0x9000, &distant);
    let entry = ("SSDT".to_owned(), 0x9000, distant.len().try_into().unwrap());
    host.tables.push(entry);
    let settings = [(4, 3, 0, 0x0E, 1), (4, 3, 0, 0x19, 7), (7, 2, 1, 0, 0x8086)];
    for (bus, device, function, offset, value) in settings {
        let function = Function {
            segment: 0,
            bus,
            device,
            function,
        };
        *host.register(Location::Configuration { function, offset }) = value;
    }
    let mut memory = used_memory(size);
    let outcome = Machine::new(&mut memory).and_then(|mut machine| {
        machine.load(&mut host, table)?;
        for space in 0x80..0x85_u8 {
            machine.connect(&mut host, Node::ROOT, space.into(), true)?;
        }
        machine.initialize(&mut host)?;
        let answer = machine.call(&mut host, Node::ROOT, "MAIN", &[])?;
        Ok(format!("{answer:?}"))
    });
    let without_handle = |entry: &String| entry.split(" { block").next().map(str::to_owned);
    let journal = host.journal.iter().filter_map(without_handle);
    let notifications = host.notifications.iter();
    let notifications = notifications.map(|(_, value)| format!("notify {value}"));
    (outcome, journal.chain(notifications).collect())
}

fn assert_restartable(terms: &str, expected: &str) {
    sweep(terms, expected, 16, 300);
}

fn sweep(terms: &str, expected: &str, step: usize, sufficient: usize) {
    let table = seal(*b"DSDT", 2, &compile(terms));
    let (outcome, journal) = attempt(&table, AMPLE, false);
    assert_eq!(outcome.as_deref(), Ok(expected), "{journal:#?}");
    let mut successes = 0;
    for size in (0..AMPLE).step_by(step) {
        for is_hesitant in [false, true] {
            let (outcome, trace) = attempt(&table, size, is_hesitant);
            if let Err(error) = outcome {
                assert_eq!(error, Error::MemoryExhausted, "{size} {is_hesitant}");
            } else {
                assert_eq!(outcome.as_deref(), Ok(expected), "{size} {is_hesitant}");
                assert_eq!(trace, journal, "{size} {is_hesitant}");
                successes += 1;
            }
        }
        if successes > sufficient {
            return;
        }
    }
    panic!("the program never succeeded often enough");
}

#[test]
fn tasks_keep_their_results_until_they_are_dismissed() {
    let mut laboratory =
        Laboratory::new((method("ECHO", 1, give(Argument(0))), name("NUMB", 9_u64)));
    let (mut machine, host) = laboratory.boot();
    let node = machine.find(Node::ROOT, "ECHO").unwrap();
    let tasks: Vec<_> = (0..5)
        .map(|value| machine.spawn(node, &[Object::Integer(value)]).unwrap())
        .collect();
    assert!(machine.outcome(tasks[0]).unwrap().is_none());
    assert_eq!(machine.run(host), None);
    machine.compact();
    for (value, task) in (0..5).zip(&tasks) {
        assert_eq!(
            machine.outcome(*task).unwrap().unwrap().integer(),
            Ok(value)
        );
    }
    for position in [2, 0, 4, 1, 3] {
        machine.dismiss(host, tasks[position]).unwrap();
        assert_eq!(
            machine.dismiss(host, tasks[position]),
            Err(Error::StaleHandle)
        );
    }
    let number = machine.find(Node::ROOT, "NUMB").unwrap();
    assert_eq!(
        machine.evaluate(host, number, &[]).unwrap().integer(),
        Ok(9)
    );
    assert_eq!(
        machine
            .evaluate(host, number, &[1.into()])
            .unwrap()
            .integer(),
        Ok(9)
    );
}

#[test]
fn argument_counts_are_tolerated() {
    let mut laboratory = Laboratory::new((
        method("NONE", 0, give(1_u64)),
        method("WANT", 1, give(Argument(0))),
    ));
    let (mut machine, host) = laboratory.boot();
    let excess = [Object::Integer(5); 7];
    assert_eq!(
        machine
            .call(host, Node::ROOT, "NONE", &excess)
            .unwrap()
            .integer(),
        Ok(1)
    );
    assert_eq!(
        machine.call(host, Node::ROOT, "WANT", &[]),
        Ok(Object::Integer(0))
    );
    let excess = [Object::Integer(5); 8];
    assert_eq!(
        machine.call(host, Node::ROOT, "NONE", &excess).unwrap_err(),
        Error::IndexOutOfBounds
    );
}

#[test]
fn dismissed_tasks_clean_up() {
    let mut laboratory = Laboratory::new((
        Operation::Mutex.of(("LOCK", 0_u8)),
        method(
            "HOLD",
            0,
            (
                name("TEMP", 1_u64),
                Operation::Acquire.of(("LOCK", 0_u16)),
                Operation::Sleep.of((1000_u64,)),
            ),
        ),
        method("TEST", 0, give(Operation::Acquire.of(("LOCK", 0_u16)))),
    ));
    let (mut machine, host) = laboratory.boot();
    let task = machine
        .spawn(machine.find(Node::ROOT, "HOLD").unwrap(), &[])
        .unwrap();
    assert!(machine.run(host).is_some());
    assert!(machine.find(Node::ROOT, "HOLD.TEMP").is_ok());
    machine.dismiss(host, task).unwrap();
    assert!(machine.find(Node::ROOT, "HOLD.TEMP").is_err());
    assert_eq!(
        machine
            .call(host, Node::ROOT, "TEST", &[])
            .unwrap()
            .integer(),
        Ok(0)
    );
}

#[test]
fn faults_point_at_the_failing_code() {
    let mut laboratory = Laboratory::new((
        method("DEEP", 0, Operation::Divide.of((1_u64, 0_u64))),
        method(
            "MAIN",
            0,
            (
                store("before", Debug),
                invoke("DEEP", ()),
                store("after", Debug),
            ),
        ),
    ));
    let (mut machine, host) = laboratory.boot();
    assert_eq!(
        machine.call(host, Node::ROOT, "MAIN", &[]).unwrap_err(),
        Error::DivisionByZero
    );
    assert_eq!(host.journal, ["debug \"before\""]);
    let fault = host.faults[0];
    assert_eq!(fault.method, machine.find(Node::ROOT, "DEEP").ok());
    assert_eq!(fault.definition, machine.definitions().next());
    let table = machine.table(fault.definition.unwrap()).unwrap();
    assert!(table[fault.offset..].starts_with(&[0x78, 1, 0, 0, 0]));
}

#[test]
fn the_machine_survives_a_frozen_clock() {
    let mut laboratory = Laboratory::new((
        Operation::Event.of(("EVNT",)),
        method("MAIN", 0, Operation::Wait.of(("EVNT", 5_u64))),
    ));
    laboratory.limits = Some(Limits {
        operations: 10_000,
        ..Limits::default()
    });
    let (mut machine, host) = laboratory.boot();
    host.is_frozen = true;
    assert_eq!(
        machine.call(host, Node::ROOT, "MAIN", &[]).unwrap_err(),
        Error::OperationsExhausted
    );
}

#[test]
fn the_machine_survives_a_clock_that_swings_back_and_forth() {
    let mut memory = used_memory(1 << 16);
    let mut machine = Machine::new(&mut memory).unwrap();
    machine.set_limits(Limits {
        operations: 10_000,
        ..Limits::default()
    });
    let mut host = Pendulum::default();
    let table = seal(*b"DSDT", 2, &compile("Method (MAIN) {Sleep (5)}"));
    machine.load(&mut host, &table).unwrap();
    assert_eq!(
        machine.call(&mut host, Node::ROOT, "MAIN", &[]),
        Err(Error::OperationsExhausted)
    );
}

#[test]
fn hosts_load_only_tables_that_hold_definitions() {
    let mut laboratory = Laboratory::new(());
    let (mut machine, host) = laboratory.boot();
    for signature in [*b"DSDT", *b"SSDT", *b"PSDT", *b"OSDT", *b"OEM0", *b"OEMX"] {
        let table = seal(signature, 2, &[]);
        assert!(machine.load(host, &table).is_ok(), "{signature:?}");
    }
    let count = machine.definitions().count();
    for signature in [
        *b"FACP", *b"DSDS", *b"SSDU", *b"PSDS", *b"OSDU", *b"OENX", *b"ssdt", [0; 4],
    ] {
        let table = seal(signature, 2, &[]);
        let outcome = machine.load(host, &table);
        assert_eq!(outcome, Err(Error::SignatureMismatch), "{signature:?}");
    }
    for start in ["", "S", "SSD", "OE"] {
        let outcome = machine.load(host, start.as_bytes());
        assert_eq!(outcome, Err(Error::SignatureMismatch), "{start}");
    }
    assert!(machine.load(host, b"SSDT").is_err());
    assert_eq!(machine.definitions().count(), count);
}

#[test]
fn tables_stay_until_they_are_loaded() {
    let mut laboratory = Laboratory::from_source(
        "Name (DATA, 0) Method (LOAD, 1) {CopyObject (Arg0, DATA) Load (DATA, Local0) Return (Local0)}",
    );
    let (mut machine, host) = laboratory.boot();
    let table = seal(*b"SSDT", 2, &compile("Name (NEWS, 1) Sleep (1000)"));
    let node = machine.find(Node::ROOT, "LOAD").unwrap();
    let task = machine.spawn(node, &[Object::Buffer(&table)]).unwrap();
    assert!(machine.run(host).is_some());
    let definition = machine.definitions().last().unwrap();
    assert_eq!(machine.unload(host, definition), Err(Error::Pending));
    assert_eq!(
        machine.complete(host, task),
        Ok(Object::Definition(definition))
    );
    assert_eq!(machine.unload(host, definition), Ok(()));
    assert_eq!(machine.unload(host, definition), Err(Error::StaleHandle));
}

#[test]
fn refused_accesses_are_repeated_by_the_next_run() {
    let mut laboratory = Laboratory::from_source(
        "OperationRegion (REGI, SystemIO, 0, 1)
        Field (REGI, ByteAcc, NoLock, Preserve) {FLD0, 8}
        Method (MAIN) {Return (FLD0)}",
    );
    let (mut machine, host) = laboratory.boot();
    host.pending = 2;
    let node = machine.find(Node::ROOT, "MAIN").unwrap();
    let task = machine.spawn(node, &[]).unwrap();
    assert!(machine.run(host).is_some());
    assert_eq!(machine.outcome(task), Ok(None));
    assert_eq!(machine.run(host), None);
    assert_eq!(machine.outcome(task), Ok(Some(Object::Integer(0))));
}

#[test]
fn faults_know_the_end_of_their_table() {
    let mut laboratory = Laboratory::from_code(2, &[0x70]);
    let (machine, host) = laboratory.boot();
    let definition = machine.definitions().next();
    let error = Error::UnexpectedEnd { position: 37 };
    let expected = Fault {
        error,
        method: None,
        definition,
        offset: 37,
    };
    assert_eq!(host.faults, [expected]);
}

#[test]
fn faults_know_their_table_after_it_was_unloaded() {
    let mut laboratory = Laboratory::new(());
    let (mut machine, host) = laboratory.boot();
    let noise = seal(*b"SSDT", 2, &compile("Name (NOIS, \"noise\")"));
    let noise = machine.load(host, &noise).unwrap();
    let table = seal(
        *b"SSDT",
        2,
        &compile("Method (LATE) {Sleep (1) Return (1 / 0)}"),
    );
    let definition = machine.load(host, &table).unwrap();
    let method = machine.find(Node::ROOT, "LATE").unwrap();
    let task = machine.spawn(method, &[]).unwrap();
    let time = machine.run(host).unwrap();
    machine.unload(host, definition).unwrap();
    machine.unload(host, noise).unwrap();
    machine.compact();
    host.idle(time);
    assert_eq!(machine.run(host), None);
    assert_eq!(machine.outcome(task), Err(Error::DivisionByZero));
    let [fault] = host.faults[..] else {
        panic!("one fault is expected");
    };
    assert_eq!(fault.definition, Some(definition));
    assert_eq!(fault.method, Some(method));
    assert_eq!(table[fault.offset..], [0x78, 1, 0, 0, 0][..]);
}

#[test]
fn calculations_survive_exhausted_memory() {
    assert_restartable(
        "Name (NUMB, 5)
        Name (HEAP, \"0123456789\")
        Name (TEXT, \"\")
        Method (DEEP, 1) {
            If (Arg0) {Return (DEEP (Arg0 - 1) + 1)}
            Return (0)
        }
        Method (SWAP, 2, Serialized) {
            Local0 = DerefOf (Arg0)
            Arg0 = DerefOf (Arg1)
            Arg1 = Local0
        }
        Method (MAIN) {
            Local0 = 0
            Local1 = 7
            While (One) {
                Local2 = Concatenate (HEAP, HEAP)
                Local0++
                If (Local0 == 3) {Continue}
                ElseIf (Local0 > 6) {Break}
                Else {NUMB += (Local0 << 2) ^ ~Local1}
                NUMB = (NUMB & 0xFFFF) | (Local0 * 3)
                Divide (NUMB, 7, Local3, Local4)
                Divide (NUMB, 9, TEXT, Debug)
                NUMB = Local3 + (Local4 % 1000)
                SWAP (RefOf (Local1), RefOf (NUMB))
                NUMB--
            }
            Local7 = Package (5) {}
            Local7[0] = NUMB
            Local7[1] = Local1
            Local7[2] = DEEP (9)
            Local7[3] = Local2
            Local7[4] = FindSetLeftBit (NUMB)
            Return (Local7)
        }",
        "Package[0x8, 0x2E, 0x9, \"01234567890123456789\", 0x4]",
    );
}

#[test]
fn texts_and_packages_survive_exhausted_memory() {
    assert_restartable(
        "Name (TEXT, \"text\")
        Name (BUFF, Buffer (24) {1, 2, 3})
        Name (LIST, Package (6) {1, \"two\", Buffer () {3, 4}, Package () {5, \"six\"}, TEXT})
        CreateWordField (BUFF, 4, WRD0)
        CreateField (BUFF, 41, 77, BITS)
        Method (SPEL, 1) {Return (Concatenate (ToHexString (Arg0), ToDecimalString (Arg0)))}
        Method (MAIN) {
            WRD0 = 0xABCD
            BITS = Buffer () {0xFF, 0xEE, 0xDD, 0xCC, 0xBB, 0xAA, 0x99, 0x88, 0x77, 0x66}
            For (Local0 = 0, Local0 < 3, Local0++) {
                TEXT = Concatenate (TEXT, Local0)
                LIST[5] = Mid (TEXT, 2, 12)
                LIST[3] = Package (2) {}
                DerefOf (LIST[3])[1] = SPEL (BUFF)
                CopyObject (LIST, Local1)
                Local1[0] = SizeOf (DerefOf (DerefOf (Local1[3])[1]))
                Local2 = Concatenate (ToBuffer (TEXT), BITS)
                DerefOf (LIST[2])[1] = DerefOf (Local2[Local0])
                Local3 = ToString (Local2, 9)
            }
            Local4 = Match (Package () {4, 8, 15, 16}, MGT, 8, MLT, 16, 0)
            Local7 = Package (5) {}
            Local7[0] = DerefOf (Local1[0])
            Local7[1] = DerefOf (LIST[5])
            Local7[2] = Local3
            Local7[3] = Local4
            Local7[4] = TEXT < \"z\"
            Return (Local7)
        }",
        "Package[0xB8, \"xt0000000000\", \"text00000\", 0x2, 0xFFFFFFFFFFFFFFFF]",
    );
}

#[test]
fn hardware_access_survives_exhausted_memory() {
    assert_restartable(
        "OperationRegion (REGI, SystemIO, 0x80, 0x40)
        Field (REGI, ByteAcc, Lock, Preserve) {LOWB, 3, HIGH, 5, INDX, 8, DATA, 8, BANK, 8, WIDE, 96}
        IndexField (INDX, DATA, ByteAcc, NoLock, WriteAsOnes) {, 12, INNR, 9}
        BankField (REGI, BANK, 2, WordAcc, NoLock, WriteAsZeros) {Offset (32), BNK0, 20}
        OperationRegion (SERI, GenericSerialBus, 0, 0x100)
        Field (SERI, BufferAcc, NoLock, Preserve) {
            Connection (RawDataBuffer () {1, 2}), AccessAs (BufferAcc, AttribByte), FLD0, 8
        }
        Device (DEV0) {Method (_REG, 2) {Debug = Arg0}}
        Device (PCI0) {
            Method (_HID) {Return (Concatenate (\"PNP0\", \"A08\"))}
            Method (_BBN) {Return (4)}
            Device (BRDG) {
                Method (_ADR) {Return (0x00030000)}
                Device (DEV1) {
                    Name (_ADR, 0x00020001)
                    OperationRegion (CONF, PCI_Config, 0, 8)
                    Field (CONF, WordAcc, NoLock, Preserve) {VEND, 16}
                }
            }
        }
        Mutex (MUTE, 1)
        Event (EVNT)
        Method (MAIN) {
            Local0 = Buffer (34) {}
            Acquire (MUTE, 0xFFFF)
            For (Local1 = 1, Local1 < 4, Local1++) {
                HIGH = Local1 + LOWB
                LOWB++
                WIDE = Concatenate (\"wide\", Local1)
                INNR = 0x155 * Local1
                BNK0 = INNR
                Debug = WIDE
                Local0[2] = Local1
                Local2 = (FLD0 = Local0)
                Notify (DEV0, Local1)
                Stall (Local1)
                Signal (EVNT)
            }
            Release (MUTE)
            Sleep (5)
            Local7 = Package (7) {}
            Local7[0] = HIGH
            Local7[1] = LOWB
            Local7[2] = INNR
            Local7[3] = BNK0
            Local7[4] = Wait (EVNT, 100)
            Local7[5] = DerefOf (Local2[2])
            Local7[6] = \\PCI0.BRDG.DEV1.VEND
            Return (Local7)
        }",
        "Package[0x5, 0x3, 0x1FF, 0x1FF, 0x0, 0x4, 0x8086]",
    );
}

#[test]
fn tables_and_names_survive_exhausted_memory() {
    let table = seal(*b"SSDT", 2, &compile("Method (NEAR) {Return (\"near\")}"));
    let bytes: Vec<_> = table.iter().map(ToString::to_string).collect();
    let terms = format!(
        "OperationRegion (REGI, SystemMemory, 0x9000, 0x1000)
        Name (CODE, Buffer () {{{}}})
        External (NEAR, MethodObj)
        External (FAR0)
        DataTableRegion (TABL, \"SSDT\", \"\", \"\")
        Field (TABL, DWordAcc, NoLock, Preserve) {{SIGN, 32, SIZE, 32}}
        Device (DEV0) {{
            Name (_ADR, 1)
            Name (SEEN, \"\")
            Method (_STA) {{Return (15)}}
            Method (_INI) {{SEEN = Concatenate (\"seen\", _ADR)}}
        }}
        Method (MAKE, 1) {{
            Name (LOC0, Arg0)
            Name (LOC1, Package () {{1, \"two\"}})
            OperationRegion (LOC2, SystemIO, Arg0, 8)
            Field (LOC2, ByteAcc, NoLock, Preserve) {{LOC3, 8}}
            LOC3 = LOC0
            Return (Concatenate (DerefOf (LOC1[1]), LOC3))
        }}
        Method (MAIN) {{
            Local0 = 0
            While (Local0 < 2) {{
                Load (CODE, Local1)
                Load (REGI, Local2)
                Local3 = Concatenate (NEAR (), FAR0)
                Unload (Local1)
                Unload (Local2)
                Local2 = LoadTable (\"SSDT\", \"\", \"\")
                Local3 = Concatenate (Local3, FAR0)
                Unload (Local2)
                Local4 = MAKE (Local0 + 7)
                Local0++
            }}
            Local7 = Package (5) {{}}
            Local7[0] = Local3
            Local7[1] = Local4
            Local7[2] = \\DEV0.SEEN
            Local7[3] = CondRefOf (NEAR)
            Local7[4] = SIZE
            Return (Local7)
        }}",
        bytes.join(", ")
    );
    assert_restartable(
        &terms,
        "Package[\"nearfarfar\", \"two0000000000000008\", \"seen0000000000000001\", 0x0, 0x2E]",
    );
}

#[test]
fn every_effect_happens_exactly_once() {
    let statements = [
        "Divide (Local0, 3, TEXT, Debug)",
        "Divide (Local0, 3, Debug, TEXT)",
        "Debug = Concatenate (TEXT, Local0)",
        "TEXT = Local0 Debug = TEXT",
        "FIND ()",
        "FLD0 = Local0",
        "Local1 = FLD0",
        "WIDE = Local0",
        "Local1 = WIDE",
        "Debug = Concatenate (WIDE, FLD0)",
        "SHRD = Concatenate (TEXT, Local0)",
        "Debug = SHRD",
        "Local1 = Concatenate (TEXT, Local0) Notify (DEV0, SizeOf (Local1))",
        "Load (REGM, Local1) Unload (Local1)",
        "Local1 = LoadTable (\"SSDT\", \"\", \"\") Unload (Local1)",
        "Debug = \\PCI0.BRDG.READ ()",
        "Acquire (\\_GL, 0xFFFF) TEXT = Local0 Release (\\_GL)",
        "Local1 = _OSI (Concatenate (\"Windows \", 2015))",
    ];
    let assert_statement = |statement: &str| {
        let terms = format!(
            "Name (TEXT, \"\")
            Device (DEV0) {{}}
            OperationRegion (REGI, SystemIO, 0x80, 0x40)
            Field (REGI, ByteAcc, Lock, Preserve) {{, 4, WIDE, 72}}
            OperationRegion (REGM, SystemMemory, 0x9000, 0x1000)
            OperationRegion (SERI, GenericSerialBus, 0, 0x100)
            Field (SERI, BufferAcc, NoLock, Preserve) {{
                Connection (RawDataBuffer () {{1, 2}}), AccessAs (BufferAcc, AttribByte), FLD0, 8
            }}
            OperationRegion (CHAN, PCC, 1, 32)
            Field (CHAN, ByteAcc, NoLock, Preserve) {{SHRD, 256}}
            Method (FIND) {{DataTableRegion (TABL, \"SSDT\", \"\", \"\")}}
            Device (PCI0) {{
                Name (_HID, \"PNP0A08\")
                Name (_BBN, 4)
                Device (BRDG) {{
                    Name (_ADR, 0x00030000)
                    Method (READ) {{
                        OperationRegion (CONF, PCI_Config, 0, 8)
                        Field (CONF, WordAcc, NoLock, Preserve) {{VEND, 16}}
                        Return (VEND)
                    }}
                }}
            }}
            Method (MAIN) {{
                For (Local0 = 0, Local0 < 20, Local0++) {{{statement}}}
                Return (Local0)
            }}"
        );
        assert_restartable(&terms, "0x14");
    };
    std::thread::scope(|scope| {
        for statement in statements {
            scope.spawn(move || assert_statement(statement));
        }
    });
}

#[test]
fn the_stack_grows_wherever_it_must() {
    let calls = [
        ("HELP (3, 4)", "0x7"),
        ("\\PCI0.BRDG.CARD.READ ()", "0x8086"),
        ("LAZY ()", "0x2"),
        ("LEND ()", "0x6"),
    ];
    let expressions = [
        ("BIT2 = 5", "0x5"),
        ("IDX1 = 6", "0x6"),
        ("BIT2 + IDX1", "0x0"),
        ("BNK1 = 7", "0x7"),
        ("BIT2 = BNK1++", "0x1"),
        ("Divide (23, 7, BIT2, IDX1)", "0x3"),
        ("DerefOf (Local2 [1])", "0x9"),
        ("SizeOf (Local2)", "0x2"),
        ("_OSI (\"Windows 2015\")", "0xFFFFFFFFFFFFFFFF"),
        ("CondRefOf (HELP, Local3)", "0xFFFFFFFFFFFFFFFF"),
        ("Match (PACK, MEQ, 9, MTR, 0, 0)", "0x1"),
        ("(PLAC = Local3) + 0", "0x8"),
        ("Load (TABL)", "0xFFFFFFFFFFFFFFFF"),
    ];
    let table = "Device (DEV0) {
            OperationRegion (REG0, 0x80, 0, 1)
            OperationRegion (REG1, 0x81, 0, 1)
            OperationRegion (REG2, 0x82, 0, 1)
            OperationRegion (REG3, 0x83, 0, 1)
            OperationRegion (REG4, 0x84, 0, 1)
            OperationRegion (REG5, PCI_Config, 0, 1)
            Method (_REG, 2) {Debug = Arg0}
        }";
    let table = seal(*b"SSDT", 2, &compile(table));
    let table: Vec<_> = table.iter().map(u8::to_string).collect();
    let table = &table.join(", ");
    let assert_nested = |expression: &str, expected: &str, depth: usize| {
        let (opening, closing) = ("ToInteger (".repeat(depth), ")".repeat(depth));
        let terms = format!(
            "OperationRegion (REGI, SystemIO, 0x80, 0x40)
            Field (REGI, ByteAcc, Lock, Preserve) {{BANK, 8, INDX, 8, DATA, 8, , 3, BIT2, 2, BIT3, 3}}
            BankField (REGI, BANK, 3, ByteAcc, NoLock, Preserve) {{Offset (8), , 4, BNK1, 12}}
            IndexField (INDX, DATA, ByteAcc, NoLock, Preserve) {{, 6, IDX1, 13}}
            Name (PACK, Package () {{LATE, 9}})
            Name (LATE, 8)
            Name (PLAC, 0)
            Name (TABL, Buffer () {{{table}}})
            Device (DEV1) {{Method (_REG, 2) {{Debug = Arg0}}}}
            Method (LEND) {{
                OperationRegion (\\DEV1.REG0, 0x80, 0, 1)
                OperationRegion (\\DEV1.REG1, 0x84, 0, 1)
                Return (6)
            }}
            Method (HELP, 2) {{Return (Arg0 + Arg1)}}
            Method (LAZY, 0, Serialized) {{
                Name (TEMP, 0)
                Switch (DerefOf (PACK [0]) + 1) {{
                    Case (9) {{Local0 = 2 While (TEMP < Local0) {{TEMP++}} Return (TEMP)}}
                }}
                Return (0)
            }}
            Device (PCI0) {{
                Name (_HID, \"PNP0A08\")
                Name (_BBN, 4)
                Device (BRDG) {{
                    Name (_ADR, 0x00030000)
                    Device (CARD) {{
                        Name (_ADR, 0x00020001)
                        Method (READ) {{
                            OperationRegion (CONF, PCI_Config, 0, 8)
                            Field (CONF, WordAcc, NoLock, Preserve) {{VEND, 16}}
                            Return (VEND)
                        }}
                    }}
                }}
            }}
            Method (MAIN) {{
                Local2 = PACK
                Local3 = RefOf (LATE)
                Local0 = 30
                While (Local0--) {{Local1 = Buffer (100) {{}}}}
                Return ({opening}{expression}{closing})
            }}"
        );
        sweep(&terms, expected, 256, 26);
    };
    let assert_nested = &assert_nested;
    std::thread::scope(|scope| {
        for (expressions, depths) in [
            (&expressions[..], 0..32),
            (&calls[..], 0..24),
            (&calls[..], 44..72),
        ] {
            for (expression, expected) in expressions {
                let depths = depths.clone();
                scope.spawn(move || {
                    depths.for_each(|depth| assert_nested(expression, expected, depth));
                });
            }
        }
    });
}

fn start(machine: &mut Machine<'_>, name: &str) -> acpi::machine::task::Task {
    let node = machine.find(Node::ROOT, name).unwrap();
    machine.spawn(node, &[]).unwrap()
}

#[test]
fn every_task_has_its_own_result() {
    let terms = "Method (FIVE) {5 + 0 Sleep (10)}
        Method (SIX0) {6 + 0 Sleep (5) Sleep (10)}
        Method (LONG) {Concatenate (\"seven\", \"\") Sleep (7)}";
    let mut laboratory = Laboratory::from_source(terms);
    let (mut machine, host) = laboratory.boot();
    let tasks = ["FIVE", "SIX0", "LONG"].map(|name| start(&mut machine, name));
    while let Some(time) = machine.run(host) {
        host.idle(time);
    }
    let outcomes = tasks.map(|task| describe(machine.outcome(task).map(Option::unwrap)));
    assert_eq!(outcomes, ["0x5", "0x6", "\"seven\""]);
}

#[test]
fn every_task_has_its_own_budget() {
    let mut laboratory = Laboratory::from_source(
        "Method (MAIN) {Local0 = 100 While (Local0) {Local0--} Return (Local0)}",
    );
    laboratory.limits = Some(Limits {
        operations: 2_000,
        ..Limits::default()
    });
    let (mut machine, host) = laboratory.boot();
    let tasks = [(); 5].map(|()| start(&mut machine, "MAIN"));
    assert_eq!(machine.run(host), None);
    for task in tasks {
        assert_eq!(machine.outcome(task), Ok(Some(Object::Integer(0))));
    }
}

#[test]
fn waiting_tasks_fail_where_they_wait() {
    let mut laboratory = Laboratory::from_source(
        "Event (EVNT)
        Method (MAIN) {Debug = \"text\" Wait (EVNT, 0xFFFF) Debug = \"more\"}",
    );
    let (mut machine, host) = laboratory.boot();
    let outcome = machine.call(host, Node::ROOT, "MAIN", &[]).map(drop);
    assert_eq!(outcome, Err(Error::Deadlock));
    let task = start(&mut machine, "MAIN");
    machine.run(host);
    machine.dismiss(host, task).unwrap();
    let errors: Vec<_> = host.faults.iter().map(|fault| fault.error).collect();
    assert_eq!(errors, [Error::Deadlock, Error::Cancelled]);
    for fault in &host.faults {
        let table = machine.table(fault.definition.unwrap()).unwrap();
        assert!(table[fault.offset..].starts_with(b"\x5B\x25EVNT\x0B\xFF\xFF"));
    }
}

#[test]
fn the_first_step_may_need_memory() {
    let table = seal(
        *b"DSDT",
        2,
        &compile(
            "OperationRegion (REGI, SystemMemory, 0, 0x400)
            Field (REGI, AnyAcc, NoLock, Preserve) {FLD0, 8192}",
        ),
    );
    let mut memory = used_memory(1 << 13);
    let mut machine = Machine::new(&mut memory).unwrap();
    let mut host = Simulator::default();
    machine.load(&mut host, &table).unwrap();
    let node = machine.find(Node::ROOT, "FLD0").unwrap();
    for _ in 0..100 {
        let object = machine.evaluate(&mut host, node, &[]).unwrap();
        assert_eq!(object, Object::Buffer(&[0; 0x400]));
    }
}

#[test]
fn hesitating_hosts_are_asked_at_once() {
    let mut laboratory = Laboratory::from_source(
        "OperationRegion (REGI, SystemIO, 0, 1)
        Field (REGI, ByteAcc, NoLock, Preserve) {FLD0, 8}
        Method (MAIN) {Local0 = FLD0 Sleep (5) Return (Local0)}",
    );
    let (mut machine, host) = laboratory.boot();
    (host.is_frozen, host.clock, host.pending) = (true, 700, 2);
    let task = start(&mut machine, "MAIN");
    assert_eq!(machine.run(host), Some(700));
    assert_eq!(machine.run(host), Some(50_700));
    assert_eq!(machine.run(host), Some(50_700));
    host.clock = 50_700;
    assert_eq!(machine.run(host), None);
    assert_eq!(machine.outcome(task), Ok(Some(Object::Integer(0))));
    host.pending = 5;
    host.clock = 0;
    let outcome = machine.call(host, Node::ROOT, "FLD0", &[]);
    assert_eq!(outcome, Ok(Object::Integer(0)));
}

#[test]
fn waiting_costs_nothing() {
    let mut laboratory = Laboratory::from_source(
        "Event (BELL)
        Method (MAIN) {Sleep (10) Return (1)}
        Method (RING) {Signal (BELL)}",
    );
    laboratory.limits = Some(Limits {
        operations: 200,
        ..Limits::default()
    });
    let (mut machine, host) = laboratory.boot();
    (host.is_frozen, host.clock) = (true, 0);
    let task = start(&mut machine, "MAIN");
    assert_eq!(machine.run(host), Some(100_000));
    machine.call(host, Node::ROOT, "RING", &[]).unwrap();
    for _ in 0..1000 {
        assert_eq!(machine.run(host), Some(100_000));
    }
    host.clock = 100_000;
    assert_eq!(machine.run(host), None);
    assert_eq!(machine.outcome(task), Ok(Some(Object::Integer(1))));
}

#[test]
fn failing_tasks_let_the_others_proceed() {
    let mut laboratory = Laboratory::from_source(
        "Mutex (MUTE, 0)
        Method (FRST) {Sleep (1) Acquire (MUTE, 0xFFFF) Return (1)}
        Method (SCND) {Acquire (MUTE, 0xFFFF) Sleep (2) Return (1 / 0)}",
    );
    let (mut machine, host) = laboratory.boot();
    (host.is_frozen, host.clock) = (true, 0);
    let [first, second] = ["FRST", "SCND"].map(|name| start(&mut machine, name));
    assert_eq!(machine.run(host), Some(10_000));
    host.clock = 10_000;
    assert_eq!(machine.run(host), Some(20_000));
    host.clock = 20_000;
    assert_eq!(machine.run(host), None);
    assert_eq!(machine.outcome(first), Ok(Some(Object::Integer(1))));
    assert_eq!(machine.outcome(second), Err(Error::DivisionByZero));
}

#[test]
fn waiting_tasks_survive_every_collection() {
    let mut laboratory = Laboratory::from_source(
        "Name (TEXT, \"abc\")
        Method (REST, 1) {
            Local0 = Package () {\"one\", Buffer () {1, 2}, Package () {\"two\"}}
            Local1 = Concatenate (TEXT, Arg0)
            Name (TEMP, Buffer () {7, 8, 9})
            Sleep (10)
            Return (Package () {1, 2, 3, 4, 5})
        }
        Method (WAIT, 1) {
            Local0 = Package (3) {}
            Local0 [0] = Concatenate (TEXT, Arg0)
            Local0 [1] = Buffer () {1, 2}
            Local2 = RefOf (Local1)
            Local1 = \"seen\"
            Sleep (10)
            Local0 [2] = DerefOf (Local2)
            Return (Local0)
        }",
    );
    laboratory.memory.truncate(1 << 14);
    let (mut machine, host) = laboratory.boot();
    let node = machine.find(Node::ROOT, "WAIT").unwrap();
    let task = machine.spawn(node, &["def".into()]).unwrap();
    let time = machine.run(host).unwrap();
    let text = "x".repeat(2_000);
    for _ in 0..50 {
        let node = machine
            .define(Node::ROOT, "NEWS", &Object::from(text.as_str()))
            .unwrap();
        machine.remove(node).unwrap();
        let node = machine.find(Node::ROOT, "TEXT").unwrap();
        machine.evaluate(host, node, &[]).unwrap();
    }
    machine.compact();
    host.idle(time);
    assert_eq!(machine.run(host), None);
    assert_eq!(
        describe(machine.outcome(task).map(Option::unwrap)),
        "Package[\"abcdef\", Buffer([01, 02]), \"seen\"]"
    );
}

#[test]
fn the_clock_is_asked_rarely() {
    let mut laboratory =
        Laboratory::from_source("Method (MAIN) {Local0 = 50000 While (Local0) {Local0--}}");
    let (mut machine, host) = laboratory.boot();
    let start = host.clock;
    machine.call(host, Node::ROOT, "MAIN", &[]).unwrap();
    assert!((20..200).contains(&(host.clock - start)), "{}", host.clock);
}

#[test]
fn time_runs_out_exactly_at_its_limit() {
    let mut laboratory = Laboratory::from_source("Method (MAIN) {Sleep (10)}");
    laboratory.limits = Some(Limits {
        time: 500,
        ..Limits::default()
    });
    let (mut machine, host) = laboratory.boot();
    (host.is_frozen, host.clock) = (true, 1_000);
    let task = start(&mut machine, "MAIN");
    assert_eq!(machine.run(host), Some(1_500));
    host.clock = 1_499;
    assert_eq!(machine.run(host), Some(1_500));
    assert_eq!(machine.outcome(task), Ok(None));
    host.clock = 1_500;
    assert_eq!(machine.run(host), None);
    assert_eq!(machine.outcome(task), Err(Error::TimeExhausted));
}

#[test]
fn every_failure_is_diagnosed() {
    let mut laboratory = Laboratory::from_source(
        "External (GONE)
        Name (NUMB, 4)
        While (NUMB--) {GONE = 1}",
    );
    let (_, host) = laboratory.boot();
    let errors: Vec<_> = host.faults.iter().map(|fault| fault.error).collect();
    assert_eq!(errors, [Error::UndefinedName; 3]);
    let code = [0x70, b'G', b'O', b'N', b'E', 0x02];
    let mut laboratory = Laboratory::from_code(2, &code);
    let (machine, host) = laboratory.boot();
    let faults: Vec<_> = host
        .faults
        .iter()
        .map(|fault| (fault.error, fault.offset))
        .collect();
    let first = (Error::UndefinedName, 37);
    let second = (Error::InvalidStructure { position: 41 }, 41);
    assert_eq!(faults, [first, second]);
    assert_eq!(machine.definitions().count(), 1);
}

#[test]
fn evaluations_leave_nothing_behind() {
    let mut laboratory = Laboratory::from_source(
        "Method (MAIN, 1) {
            Name (TEMP, Package () {1, \"two\"})
            Local0 = Concatenate (DerefOf (TEMP [1]), Arg0)
            Return (Package () {1, 2})
        }
        Method (FAIL) {Name (TEMP, \"text\") Return (1 / 0)}",
    );
    let (mut machine, host) = laboratory.boot();
    let argument = [Object::from("argument")];
    machine.call(host, Node::ROOT, "MAIN", &argument).unwrap();
    machine
        .call(host, Node::ROOT, "MAIN", &[1.into()])
        .map(drop)
        .unwrap();
    let node = machine.find(Node::ROOT, "MAIN").unwrap();
    let measure = |machine: &mut Machine<'_>, host: &mut Simulator| {
        machine.evaluate(host, Node::ROOT, &[]).map(drop).unwrap();
        machine.compact()
    };
    let before = measure(&mut machine, host);
    for _ in 0..100 {
        machine.evaluate(host, node, &argument).unwrap();
        let outcome = machine.call(host, Node::ROOT, "FAIL", &[]).map(drop);
        assert_eq!(outcome, Err(Error::DivisionByZero));
        let task = machine.spawn(node, &argument).unwrap();
        machine.dismiss(host, task).unwrap();
    }
    assert_eq!(measure(&mut machine, host), before);
}

#[test]
fn dismissing_one_task_leaves_the_others() {
    for position in 0..4 {
        let mut laboratory = Laboratory::from_source("Method (MAIN, 1) {Sleep (1) Return (Arg0)}");
        let (mut machine, host) = laboratory.boot();
        host.is_frozen = true;
        let node = machine.find(Node::ROOT, "MAIN").unwrap();
        let tasks = [0, 1, 2, 3].map(|value: u64| machine.spawn(node, &[value.into()]).unwrap());
        let time = machine.run(host).unwrap();
        machine.dismiss(host, tasks[position]).unwrap();
        host.clock = time;
        assert_eq!(machine.run(host), None);
        for (value, task) in (0..).zip(tasks) {
            let outcome = machine.outcome(task);
            if usize::try_from(value) == Ok(position) {
                assert_eq!(outcome, Err(Error::StaleHandle));
            } else {
                assert_eq!(outcome, Ok(Some(Object::Integer(value))));
            }
        }
    }
}

#[test]
fn the_very_first_task_vanishes_as_well() {
    let mut memory = used_memory(1 << 14);
    let mut machine = Machine::new(&mut memory).unwrap();
    let mut host = Simulator::default();
    let number = machine.define(Node::ROOT, "NUMB", &Object::Integer(9));
    let before = machine.compact();
    for _ in 0..3 {
        let task = machine.spawn(number.unwrap(), &[]).unwrap();
        assert_eq!(machine.complete(&mut host, task), Ok(Object::Integer(9)));
        assert_eq!(machine.outcome(task), Err(Error::StaleHandle));
        assert_eq!(machine.compact(), before);
    }
}

#[test]
fn dismissed_tasks_never_write_again() {
    let mut laboratory = Laboratory::from_source("Method (WORK) {Sleep (100)}");
    laboratory.memory = used_memory(1 << 14);
    let (mut machine, host) = laboratory.boot();
    let task = start(&mut machine, "WORK");
    assert!(machine.run(host).is_some());
    machine.dismiss(host, task).unwrap();
    machine.compact();
    let content = Object::Buffer(&[0x5A; 48]);
    let nodes = (0..).map_while(|number| {
        let name = format!("K{number:03}");
        machine.define(Node::ROOT, &name, &content).ok()
    });
    let nodes: Vec<_> = nodes.collect();
    assert!(nodes.len() > 50);
    machine.compact();
    for node in nodes {
        assert_eq!(machine.object(node), Ok(content));
    }
}

#[test]
fn exhausted_budgets_leave_nothing_behind() {
    let terms = "Mutex (MUTE, 0)
        Name (COUN, 0)
        Method (WORK, 2, Serialized, 1) {
            If (Arg1) {Return (WORK (Arg0, Arg1 - 1))}
            Name (TEMP, Package () {1, \"two\"})
            Local0 = Concatenate (DerefOf (TEMP [1]), Arg0)
            Return (Local0)
        }
        Method (MAIN) {
            Acquire (MUTE, 0)
            Local0 = WORK (\"text\", 3)
            Release (MUTE)
            Return (Local0)
        }";
    let mut laboratory = Laboratory::from_source(terms);
    laboratory.memory = used_memory(1 << 16);
    let (mut machine, host) = laboratory.boot();
    let fresh = machine.compact();
    let mut run = |operations| {
        machine.set_limits(Limits {
            operations,
            ..Limits::default()
        });
        let outcome = describe(machine.call(host, Node::ROOT, "MAIN", &[]));
        machine.set_limits(Limits::default());
        let complete = describe(machine.call(host, Node::ROOT, "MAIN", &[]));
        assert_eq!(complete, "\"twotext\"", "after {operations} operations");
        assert_eq!(scorch(&mut machine), fresh);
        outcome
    };
    let mut operations = 0;
    while run(operations) == "OperationsExhausted" {
        operations += 1;
    }
    assert!((500..1000).contains(&operations), "{operations}");
}

#[test]
fn the_offset_of_a_deadlock_belongs_to_its_task() {
    let mut laboratory = Laboratory::from_source(
        "Event (EVNT)
        Method (FRST) {Wait (EVNT, 0xFFFF)}
        Method (SCND) {Local0 = 5 Local0 += 6 Wait (EVNT, 0xFFFF)}",
    );
    let (mut machine, host) = laboratory.boot();
    let tasks = ["FRST", "SCND"].map(|name| start(&mut machine, name));
    machine.run(host);
    assert_eq!(machine.complete(host, tasks[0]), Err(Error::Deadlock));
    assert_eq!(machine.complete(host, tasks[1]), Err(Error::Deadlock));
    let offsets: Vec<_> = host.faults.iter().map(|fault| fault.offset).collect();
    let table = laboratory.tables[0].as_slice();
    let waits = table.windows(9).enumerate();
    let waits = waits.filter(|(_, window)| window == b"\x5B\x25EVNT\x0B\xFF\xFF");
    assert_eq!(
        offsets,
        waits.map(|(position, _)| position).collect::<Vec<_>>()
    );
}

#[test]
fn small_failures_cost_little() {
    let failure = price("Method (MAIN) {Local0 = 1 / 0}");
    assert!(failure < 64 + 20, "{failure}");
    let failures = |count: usize| {
        let table = seal(*b"SSDT", 2, &compile(&"Local0 = 1 / 0 ".repeat(count)));
        price_of("", |machine, host| {
            let _ = machine.load(host, &table);
        })
    };
    let each = (failures(300) - failures(100)) / 200;
    assert!(each < 15, "{each}");
    let bytes = "0, ".repeat(20_000);
    let mut code = compile(&format!("Name (DATA, Buffer () {{{bytes}}})"));
    code.push(0xA3);
    let mut load = |ending| {
        *code.last_mut().unwrap() = ending;
        let table = seal(*b"SSDT", 2, &code);
        price_of("", |machine, host| {
            let _ = machine.load(host, &table);
        })
    };
    let (readable, unreadable) = (load(0xA3), load(0x02));
    assert!(unreadable < readable + 30, "{unreadable} {readable}");
}
