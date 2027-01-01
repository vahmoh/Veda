// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of stores, copies, references and dereferences, the subtlest corner of the language.

use std::cell::RefCell;
use std::mem::discriminant;
use std::rc::Rc;

use acpi::bytecode::assembly::{Buffer, Invocation, Package};
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token::{self, Argument, Local};
use acpi::foundation::error::Error;
use acpi::machine::namespace::Node;
use acpi::machine::object::Object;

use crate::{
    Laboratory, Randomness, climb, describe, evaluate, give, invoke, locate, method, name,
    outcomes, path, price, run_with, runs, store, trace,
};

#[test]
fn stores_into_named_objects_convert_to_their_type() {
    let convert = |initial: &'static str| {
        evaluate((
            name("TEXT", initial),
            store(0x41_u64, "TEXT"),
            give(path("TEXT")),
        ))
    };
    assert_eq!(convert("abc"), "\"0000000000000041\"");
    let body = (name("NUMB", 0_u64), store("1F", "NUMB"), give(path("NUMB")));
    assert_eq!(evaluate(body), "0x1F");
    let body = (
        name("DATA", Buffer(&[9, 9, 9, 9])),
        store("ab", "DATA"),
        give(path("DATA")),
    );
    assert_eq!(evaluate(body), "Buffer([61, 62, 00, 00])");
    let body = (
        name("DATA", Buffer(&[9, 9])),
        store(0x0102_0304_u64, "DATA"),
        give(path("DATA")),
    );
    assert_eq!(evaluate(body), "Buffer([04, 03])");
    let body = (
        name("PACK", Package((1_u64,))),
        store(1_u64, "PACK"),
        give(path("PACK")),
    );
    assert_eq!(evaluate(body), "UnexpectedType");
    let body = (
        name("PACK", Package((1_u64,))),
        store(Package(("x", "y")), "PACK"),
        give(path("PACK")),
    );
    assert_eq!(evaluate(body), "Package[\"x\", \"y\"]");
}

#[test]
fn copies_replace_the_type() {
    let body = (
        name("NUMB", 0_u64),
        Operation::CopyObject.of(("abc", "NUMB")),
        give(path("NUMB")),
    );
    assert_eq!(evaluate(body), "\"abc\"");
}

#[test]
fn stores_into_variables_never_convert() {
    let body = (
        store(1_u64, Local(0)),
        store("abc", Local(0)),
        give(Local(0)),
    );
    assert_eq!(evaluate(body), "\"abc\"");
}

#[test]
fn stores_copy_their_source() {
    let body = (
        name("DATA", Buffer(&[1, 2, 3])),
        store(path("DATA"), Local(0)),
        store(9_u64, Operation::Index.of((Local(0), 0_u64))),
        give(path("DATA")),
    );
    assert_eq!(evaluate(body), "Buffer([01, 02, 03])");
}

#[test]
fn indexed_stores_change_the_original() {
    let body = (
        name("DATA", Buffer(&[1, 2, 3])),
        store(0x1FF_u64, Operation::Index.of((path("DATA"), 1_u64))),
        give(path("DATA")),
    );
    assert_eq!(evaluate(body), "Buffer([01, FF, 03])");
    let body = (
        name("PACK", Package((1_u64, 2_u64))),
        store("two", Operation::Index.of((path("PACK"), 1_u64))),
        give(path("PACK")),
    );
    assert_eq!(evaluate(body), "Package[0x1, \"two\"]");
    let body = (
        name("TEXT", "abc"),
        store(0x58_u64, Operation::Index.of((path("TEXT"), 2_u64))),
        give(path("TEXT")),
    );
    assert_eq!(evaluate(body), "\"abX\"");
}

#[test]
fn indexes_stay_inside_their_object() {
    outcomes! {
        Operation::Index.of((Buffer(&[1, 2]), 2_u64)) => "IndexOutOfBounds",
        Operation::Index.of((Package((1_u64,)), u64::MAX)) => "IndexOutOfBounds",
        Operation::Index.of(("", 0_u64)) => "IndexOutOfBounds",
        Operation::Index.of((1_u64, 0_u64)) => "UnexpectedType",
        Operation::Dereference.of((Operation::Index.of((Buffer(&[7]), 0_u64)),)) => "0x7",
        Operation::Dereference.of((1_u64,)) => "UnexpectedType",
        Operation::Dereference.of(("NONE",)) => "UndefinedName",
    }
}

#[test]
fn arguments_holding_references_write_through() {
    let terms = (
        method("SETS", 2, store(Argument(1), Argument(0))),
        method(
            "MAIN",
            0,
            (
                name("NUMB", 1_u64),
                store(2_u64, Local(0)),
                Invocation {
                    method: path("SETS"),
                    arguments: (Operation::ReferenceOf.of(("NUMB",)), 77_u64),
                },
                Invocation {
                    method: path("SETS"),
                    arguments: (Operation::ReferenceOf.of((Local(0),)), 88_u64),
                },
                Invocation {
                    method: path("SETS"),
                    arguments: (Local(0), 99_u64),
                },
                give(Operation::Add.of((path("NUMB"), Operation::ShiftLeft.of((Local(0), 8_u64))))),
            ),
        ),
    );
    assert_eq!(
        Laboratory::new(terms).call("MAIN", &[]),
        format!("{:#X}", 77 + (88 << 8))
    );
}

const PLACES: &str = "Name (NUMB, 5)
    Name (TEXT, \"abc\")
    Name (DATA, Buffer () {1, 2})
    Name (PACK, Package () {1, NUMB, \"x\"})
    Name (LINK, 0)
    CreateByteField (DATA, 1, PART)
    OperationRegion (REGI, SystemMemory, 0x1000, 8)
    Field (REGI, ByteAcc, NoLock, Preserve) {FLD0, 8, FLD1, 8}
    Device (DEV0) {}
    Method (SETS, 2) {Arg0 = Arg1}
    Method (COPY, 2) {CopyObject (Arg1, Arg0)}
    Method (PASS, 2) {SETS (Arg0, Arg1)}
    Method (OVER, 1) {RefOf (Arg0) = 7 Return (Arg0)}
    Method (THRU, 2) {DerefOf (RefOf (Arg0)) = Arg1}
    Method (RING, 1) {Arg0 = RefOf (Arg0) Arg0 = 5}";

#[test]
fn places_of_one_type_receive_the_value_behind_a_reference() {
    for (body, expected) in [
        ("NUMB = RefOf (TEXT) Return (NUMB)", "0xABC"),
        ("TEXT = RefOf (NUMB) Return (TEXT)", "\"0000000000000005\""),
        ("DATA = RefOf (TEXT) Return (DATA)", "Buffer([61, 62])"),
        (
            "PACK = RefOf (PACK) Return (PACK)",
            "Package[0x1, 0x5, \"x\"]",
        ),
        ("PACK = RefOf (NUMB)", "UnexpectedType"),
        ("PART = RefOf (NUMB) Return (DATA)", "Buffer([01, 05])"),
        ("FLD0 = RefOf (NUMB) Return (FLD0)", "0x5"),
        ("FLD0 = RefOf (DEV0)", "UnexpectedType"),
        ("DATA [0] = RefOf (NUMB) Return (DATA)", "Buffer([05, 02])"),
        ("DATA [1] = PACK [0] Return (DATA)", "Buffer([01, 01])"),
        ("LINK = RefOf (NUMB) NUMB = 6 Return (LINK)", "0x5"),
        ("LINK = RefOf (DEV0)", "UnexpectedType"),
        ("LINK = RefOf (Local0)", "UninitializedValue"),
        (
            "Local0 = RefOf (NUMB) Local1 = RefOf (Local0) LINK = Local1 Return (LINK)",
            "0x5",
        ),
        (
            "CopyObject (RefOf (NUMB), PART) Return (DATA)",
            "Buffer([01, 05])",
        ),
        (
            "CopyObject (RefOf (NUMB), LINK) NUMB = 6 Return (DerefOf (LINK))",
            "0x6",
        ),
        (
            "Local0 = RefOf (NUMB) NUMB = 6 Return (DerefOf (Local0))",
            "0x6",
        ),
        (
            "PACK [0] = RefOf (NUMB) NUMB = 6 Return (DerefOf (DerefOf (PACK [0])))",
            "0x6",
        ),
    ] {
        assert_eq!(run_with(PLACES, body), expected, "{body}");
    }
    let (_, journal) = trace(PLACES, "FLD0 = RefOf (FLD1)");
    assert_eq!(
        journal,
        [
            "read Memory { address: 4097 } Byte = 0x0",
            "write Memory { address: 4096 } Byte = 0x0",
        ]
    );
}

#[test]
fn bytes_receive_the_first_byte() {
    for (body, expected) in [
        ("DATA [0] = 0x1234", "Buffer([34, 02])"),
        ("DATA [0] = \"text\"", "Buffer([74, 02])"),
        ("DATA [0] = \"\"", "Buffer([00, 02])"),
        ("DATA [1] = Buffer () {9, 8}", "Buffer([01, 09])"),
        ("DATA [1] = Buffer (0) {}", "Buffer([01, 00])"),
        ("DATA [1] = Package () {1}", "UnexpectedType"),
    ] {
        let body = format!("{body} Return (DATA)");
        assert_eq!(run_with(PLACES, &body), expected, "{body}");
    }
    assert_eq!(
        run_with(PLACES, "TEXT [2] = \"xyz\" Return (TEXT)"),
        "\"abx\""
    );
}

#[test]
fn stores_into_arguments_overwrite_what_their_reference_leads_to() {
    for (body, expected) in [
        ("SETS (NUMB, 9) Return (NUMB)", "0x5"),
        ("SETS (RefOf (NUMB), \"text\") Return (NUMB)", "\"text\""),
        ("SETS (RefOf (TEXT), 7) Return (TEXT)", "0x7"),
        ("SETS (RefOf (PACK), 7) Return (PACK)", "0x7"),
        (
            "SETS (PACK [0], \"text\") Return (PACK)",
            "Package[\"text\", 0x5, \"x\"]",
        ),
        (
            "SETS (PACK [1], 9) Return (PACK)",
            "Package[0x1, 0x9, \"x\"]",
        ),
        ("SETS (DATA [0], 9) Return (DATA)", "Buffer([09, 02])"),
        ("SETS (RefOf (Local0), 9) Return (Local0)", "0x9"),
        ("PASS (RefOf (NUMB), 9) Return (NUMB)", "0x9"),
        ("SETS (RefOf (FLD0), 0x12) Return (FLD0)", "0x12"),
        ("SETS (RefOf (FLD0), \"AB\") Return (FLD0)", "0x42"),
        (
            "SETS (RefOf (PART), 0x12) Return (DATA)",
            "Buffer([01, 12])",
        ),
        ("SETS (RefOf (DEV0), 1)", "UnexpectedType"),
        ("SETS (RefOf (NUMB), RefOf (TEXT)) Return (NUMB)", "\"abc\""),
        ("COPY (RefOf (NUMB), \"text\") Return (NUMB)", "\"text\""),
        (
            "COPY (RefOf (NUMB), RefOf (TEXT)) TEXT = \"def\" Return (DerefOf (NUMB))",
            "\"def\"",
        ),
        (
            "Local0 = RefOf (NUMB) SETS (RefOf (Local0), 9) Return (NUMB + DerefOf (Local0))",
            "0x12",
        ),
        ("OVER (RefOf (NUMB)) Return (NUMB)", "0x5"),
        ("Return (OVER (RefOf (NUMB)))", "0x7"),
        ("THRU (RefOf (NUMB), 9) Return (NUMB)", "0x9"),
        ("THRU (DATA [1], 9) Return (DATA)", "Buffer([01, 09])"),
        ("RING (1)", "UnexpectedType"),
        (
            "Local0 = RefOf (Local1) Local1 = RefOf (Local0) SETS (Local0, 1)",
            "UnexpectedType",
        ),
    ] {
        assert_eq!(run_with(PLACES, body), expected, "{body}");
    }
}

#[test]
fn long_chains_of_references_are_followed_to_their_end() {
    let chain = |length: usize| {
        let methods: Vec<_> = (0..length)
            .map(|level| {
                format!(
                    "Method (L{level:03}, 2) {{L{:03} (RefOf (Arg0), Arg1)}} ",
                    level + 1
                )
            })
            .collect();
        let terms = format!(
            "Name (NUMB, 5) {} Method (L{length:03}, 2) {{Arg0 = Arg1}}",
            methods.concat()
        );
        run_with(&terms, "L000 (RefOf (NUMB), 9) Return (NUMB)")
    };
    assert_eq!(chain(1), "0x9");
    assert_eq!(chain(200), "0x9");
    assert_eq!(chain(300), "UnexpectedType");
}

#[test]
fn debug_output_can_be_referred_to() {
    for (body, expected, journal) in [
        (
            "Local0 = RefOf (Debug) DerefOf (Local0) = \"text\"",
            "\"text\"",
            vec!["debug \"text\""],
        ),
        (
            "SETS (RefOf (Debug), 5) Return (1)",
            "0x1",
            vec!["debug 0x5"],
        ),
        (
            "Local0 = RefOf (Debug) SETS (RefOf (Local0), 5) DerefOf (RefOf (Local0)) = 6",
            "0x6",
            vec!["debug 0x5", "debug 0x6"],
        ),
        ("COPY (RefOf (Debug), 5)", "0x5", vec!["debug 0x5"]),
        ("Increment (RefOf (Debug))", "UnexpectedType", vec![]),
        (
            "Local0 = RefOf (Debug) Return (Local0 + 1)",
            "UnexpectedType",
            vec![],
        ),
        ("Return (ObjectType (RefOf (Debug)))", "0x10", vec![]),
        (
            "Return (CondRefOf (Debug, Local0))",
            "0xFFFFFFFFFFFFFFFF",
            vec![],
        ),
        ("Debug = RefOf (NUMB)", "Node", vec!["debug Node"]),
    ] {
        let (outcome, output) = trace(PLACES, body);
        let shorten = |text: String| text.split(" {").next().unwrap().to_owned();
        assert_eq!(shorten(outcome), expected, "{body}");
        let output: Vec<_> = output.into_iter().map(shorten).collect();
        assert_eq!(output, journal, "{body}");
    }
}

#[test]
fn references_to_variables_survive_their_method() {
    let terms = (
        method(
            "MAKE",
            0,
            (
                store(5_u64, Local(3)),
                give(Operation::ReferenceOf.of((Local(3),))),
            ),
        ),
        method(
            "MAIN",
            0,
            (
                store(
                    Invocation {
                        method: path("MAKE"),
                        arguments: (),
                    },
                    Local(0),
                ),
                store(
                    Operation::Add.of((Operation::Dereference.of((Local(0),)), 1_u64)),
                    Local(1),
                ),
                give(Local(1)),
            ),
        ),
    );
    assert_eq!(Laboratory::new(terms).call("MAIN", &[]), "0x6");
}

#[test]
fn boxed_variables_stay_shared() {
    let body = (
        store(1_u64, Local(0)),
        store(Operation::ReferenceOf.of((Local(0),)), Local(1)),
        store(2_u64, Local(0)),
        store(3_u64, Operation::Dereference.of((Local(1),))),
        give(Local(0)),
    );
    assert_eq!(evaluate(body), "0x3");
}

#[test]
fn conditional_references_report_presence() {
    let body = |target: &'static str| {
        (
            name("HERE", 6_u64),
            Operation::If.of((
                Operation::ConditionalReferenceOf.of((target, Local(0))),
                give(Operation::Dereference.of((Local(0),))),
            )),
            give("absent"),
        )
    };
    assert_eq!(evaluate(body("HERE")), "0x6");
    assert_eq!(evaluate(body("GONE")), "\"absent\"");
}

#[test]
fn names_given_as_text_are_dereferenced() {
    let body = (
        name("NUMB", 6_u64),
        give(Operation::Dereference.of(("NUMB",))),
    );
    assert_eq!(evaluate(body), "0x6");
    let body = (
        name("NUMB", 6_u64),
        give(Operation::Dereference.of(("\\MAIN.NUMB",))),
    );
    assert_eq!(evaluate(body), "0x6");
}

#[test]
fn constants_swallow_stores() {
    let terms = [
        0x70, 0x0A, 5, 0x00, 0x70, 0x0A, 5, 0x01, 0x70, 0x0A, 5, 0xFF, 0xA4, 0x0A, 3,
    ];
    let mut code = vec![0x14, 6 + u8::try_from(terms.len()).unwrap()];
    code.extend(b"MAIN\0");
    code.extend(terms);
    assert_eq!(Laboratory::from_code(2, &code).call("MAIN", &[]), "0x3");
}

#[test]
fn objects_without_values_refuse_stores() {
    let refuse =
        |declaration: Operation| evaluate((declaration.of(("THIN", ())), store(1_u64, "THIN")));
    assert_eq!(refuse(Operation::Device), "UnexpectedType");
    assert_eq!(refuse(Operation::ThermalZone), "UnexpectedType");
    assert_eq!(
        evaluate((Operation::Event.of(("THIN",)), store(1_u64, "THIN"))),
        "UnexpectedType"
    );
    assert_eq!(
        evaluate((Operation::Mutex.of(("THIN", 0_u8)), store(1_u64, "THIN"))),
        "UnexpectedType"
    );
}

const OBJECTS: &str = "
    Device (DEV0) {Name (NUMB, 5)}
    Event (EVNT)
    Method (METH, 1) {Return (Arg0 + 1)}
    Method (SERI, 1, Serialized, 3) {Return (Arg0 + 2)}
    Mutex (MUTX, 3)
    OperationRegion (REGI, SystemMemory, 0x100, 8)
    Field (REGI, ByteAcc, NoLock, Preserve) {FLDA, 8}
    PowerResource (POWR, 1, 2) {}
    Processor (CPU0, 1, 0x410, 6) {}
    ThermalZone (ZONE) {}
    Name (HOLD, 0)
    Method (COPY, 2) {CopyObject (Arg1, Arg0)}
    Method (GIVE, 2) {Arg0 = Arg1}";

#[test]
fn copies_replace_objects_of_every_kind() {
    let names = [
        "DEV0", "EVNT", "METH", "SERI", "MUTX", "REGI", "POWR", "CPU0", "ZONE", "COPY", "MAIN",
        "\\_SB", "\\_OSI", "\\_GL", "\\",
    ];
    for name in names {
        let copies = [
            format!("CopyObject (\"abc\", {name})"),
            format!("COPY (RefOf ({name}), \"abc\")"),
        ];
        for copy in copies {
            let terms = format!(
                "{OBJECTS} Method (MAIN) {{
                    {copy}
                    Return (Package () {{ObjectType ({name}), DerefOf (RefOf ({name}))}})
                }}"
            );
            let mut laboratory = Laboratory::from_source(&terms);
            let outcome = laboratory.call("MAIN", &[]);
            assert_eq!(outcome, "Package[0x2, \"abc\"]", "{copy}");
            let faults = laboratory.host.faults.iter().map(|fault| fault.error);
            assert_eq!(
                faults.collect::<Vec<_>>(),
                [Error::UnexpectedType],
                "{copy}"
            );
        }
        let refused = run_with(OBJECTS, &format!("GIVE (RefOf ({name}), 1)"));
        assert_eq!(refused, "UnexpectedType", "{name}");
    }
}

#[test]
fn copied_objects_replace_the_name_and_nothing_else() {
    let run = |body: &str| run_with(OBJECTS, body);
    let cases = [
        ("DEV0", "0x6"),
        ("EVNT", "0x7"),
        ("DerefOf (RefOf (METH))", "0x8"),
        ("MUTX", "0x9"),
        ("REGI", "0xA"),
        ("POWR", "0xB"),
        ("CPU0", "0xC"),
        ("ZONE", "0xD"),
    ];
    for (object, kind) in cases {
        let body = format!(
            "CopyObject ({object}, HOLD)
            Local0 = ObjectType (HOLD)
            CopyObject (7, HOLD)
            Return (Package () {{Local0, HOLD, ObjectType ({object})}})"
        );
        assert_eq!(run(&body), format!("Package[{kind}, 0x7, {kind}]"));
        let body = format!("CopyObject ({object}, HOLD) GIVE (RefOf (HOLD), 7)");
        assert_eq!(run(&body), "UnexpectedType", "{object}");
    }
    let body = "CopyObject (DEV0, HOLD) CopyObject (7, HOLD) Return (\\DEV0.NUMB)";
    assert_eq!(run(body), "0x5");
}

#[test]
fn copied_objects_share_what_they_stand_for() {
    let run = |body: &str| run_with(OBJECTS, body);
    let cases = [
        (
            "CopyObject (EVNT, HOLD) Signal (HOLD) Return (Wait (EVNT, 0))",
            "0x0",
        ),
        (
            "CopyObject (EVNT, HOLD) CopyObject (0, EVNT) Signal (HOLD) Return (Wait (HOLD, 0))",
            "0x0",
        ),
        (
            "CopyObject (EVNT, HOLD) Signal (EVNT) Reset (HOLD) Return (Wait (EVNT, 0))",
            "0xFFFFFFFFFFFFFFFF",
        ),
        (
            "CopyObject (MUTX, HOLD) Acquire (HOLD, 0) Release (MUTX) Release (HOLD)",
            "MutexNotOwned",
        ),
        (
            "CopyObject (MUTX, HOLD) CopyObject (0, MUTX) Acquire (HOLD, 0) Release (HOLD) Return (4)",
            "0x4",
        ),
        (
            "CopyObject (REGI, HOLD) Field (HOLD, ByteAcc, NoLock, Preserve) {FLDB, 8} FLDB = 9 Return (FLDA)",
            "0x9",
        ),
        (
            "CopyObject (REGI, HOLD) CopyObject (0, REGI) Field (HOLD, ByteAcc, NoLock, Preserve) {FLDB, 8} FLDB = 9 Return (FLDA)",
            "0x9",
        ),
        (
            "FLDA = 1 CopyObject (FLDA, REGI) FLDA = 2 Return ((FLDA << 8) | DerefOf (RefOf (REGI)))",
            "0x201",
        ),
    ];
    for (body, expected) in cases {
        assert_eq!(run(body), expected, "{body}");
    }
}

#[test]
fn copied_methods_can_be_called() {
    let call = |original: &'static str, target: &'static str| {
        let code = (
            method("METH", 1, give(Operation::Add.of((Argument(0), 1_u64, ())))),
            name("HOLD", 0_u64),
            method(
                "MAIN",
                0,
                (
                    Operation::CopyObject.of((
                        Operation::Dereference.of((Operation::ReferenceOf.of((original,)),)),
                        target,
                    )),
                    give(invoke(target, (5_u64,))),
                ),
            ),
        );
        Laboratory::new(code).call("MAIN", &[])
    };
    assert_eq!(call("METH", "HOLD"), "0x6");
    assert_eq!(call("METH", "METH"), "0x6");
}

#[test]
fn methods_may_replace_themselves() {
    let terms = "
        Method (ONCE) {CopyObject (\"later\", ONCE) Return (\"now\")}
        Method (NEXT, 1, Serialized, 2) {Return (Arg0 + 1)}
        Method (SERI, 1, Serialized, 1) {
            CopyObject (DerefOf (RefOf (NEXT)), SERI)
            Return (SERI (Arg0) + 0x10)
        }";
    let body = "Local0 = ONCE () Return (Concatenate (Local0, DerefOf (RefOf (ONCE))))";
    assert_eq!(run_with(terms, body), "\"nowlater\"");
    let body =
        "Local0 = SERI (1) Local0 = (Local0 << 8) | SERI (1) Return ((Local0 << 8) | SERI (2))";
    assert_eq!(run_with(terms, body), "0x120203");
}

#[test]
fn copies_of_a_running_method_do_not_run() {
    let mut laboratory = Laboratory::from_source(
        "Event (EVNT)
        Name (COPY, 0)
        Method (SERI, 1, Serialized) {
            If (Arg0) {
                CopyObject (DerefOf (RefOf (SERI)), COPY)
                Wait (EVNT, 0xFFFF)
            }
            Return (7)
        }",
    );
    let (mut machine, host) = laboratory.boot();
    let original = locate(&machine, "SERI");
    let holder = machine.spawn(original, &[1.into()]).unwrap();
    assert_eq!(machine.run(host), Some(u64::MAX));
    machine.dismiss(host, holder).unwrap();
    let holder = machine.spawn(original, &[1.into()]).unwrap();
    assert_eq!(machine.run(host), Some(u64::MAX));
    for _ in 0..3 {
        let answer = machine.call(host, Node::ROOT, "COPY", &[0.into()]);
        assert_eq!(answer, Ok(Object::Integer(7)));
    }
    assert_eq!(machine.outcome(holder), Ok(None));
}

#[test]
fn callers_waiting_for_a_replaced_method_are_released() {
    for (replacement, expected) in [("5", "StaleHandle"), ("DerefOf (RefOf (OTHR))", "0x9")] {
        let mut laboratory = Laboratory::from_source(&format!(
            "Event (EVNT)
            Method (OTHR) {{Return (9)}}
            Method (SERI, 0, Serialized) {{Wait (EVNT, 0xFFFF) Return (3)}}
            Method (DROP) {{CopyObject ({replacement}, SERI)}}
            Method (WAKE) {{Signal (EVNT)}}"
        ));
        let (mut machine, host) = laboratory.boot();
        let node = locate(&machine, "SERI");
        let [holder, waiting] = [(); 2].map(|()| machine.spawn(node, &[]).unwrap());
        assert_eq!(machine.run(host), Some(u64::MAX));
        assert_eq!(machine.outcome(waiting), Ok(None));
        machine.call(host, Node::ROOT, "DROP", &[]).unwrap();
        machine.run(host);
        let outcome = machine.outcome(waiting);
        assert_eq!(describe(outcome.map(Option::unwrap)), expected);
        assert_eq!(machine.outcome(holder), Ok(None));
        machine.call(host, Node::ROOT, "WAKE", &[]).unwrap();
        machine.run(host);
        assert_eq!(machine.outcome(holder), Ok(Some(Object::Integer(3))));
    }
}

#[test]
fn storing_an_unset_variable_stores_zero() {
    let body = (store(Local(0), Local(1)), give(Local(1)));
    assert_eq!(evaluate(body), "0x0");
    let body = (
        name("NUMB", 5_u64),
        store(Local(0), "NUMB"),
        give(path("NUMB")),
    );
    assert_eq!(evaluate(body), "0x0");
}

#[test]
fn reference_cycles_end_in_an_error() {
    let body = (
        name("PACK", Package((1_u64,))),
        store(
            Operation::ReferenceOf.of((Operation::Index.of((path("PACK"), 0_u64)),)),
            Operation::Index.of((path("PACK"), 0_u64)),
        ),
        give(Operation::SizeOf.of((Operation::Index.of((path("PACK"), 0_u64)),))),
    );
    assert_eq!(evaluate(body), "UninitializedValue");
}

#[test]
fn debug_output_reaches_the_host() {
    let body = (
        store("hello", Token::Debug),
        store(Package((1_u64,)), Token::Debug),
    );
    let mut laboratory = Laboratory::new(method("MAIN", 0, body));
    laboratory.call("MAIN", &[]);
    assert_eq!(
        laboratory.host.journal,
        ["debug \"hello\"", "debug Package[0x1]"]
    );
}

#[test]
fn results_reach_fields_one_after_the_other() {
    let mut laboratory = Laboratory::from_source(
        "OperationRegion (REGI, SystemMemory, 0x100, 8)
        Field (REGI, ByteAcc, NoLock, Preserve) {QUOT, 8, REST, 8}
        Method (MAIN) {
            Local0 = Divide (17, 5, REST, QUOT)
            Return ((Local0 << 16) | (QUOT << 8) | REST)
        }",
    );
    assert_eq!(laboratory.call("MAIN", &[]), "0x30302");
}

#[test]
fn empty_buffers_take_the_size_of_their_first_value() {
    runs! {
        "Name (DATA, Buffer (0) {}) DATA = Buffer () {1, 2, 3} Return (DATA)" => {
            "Buffer([01, 02, 03])"
        },
        "Name (DATA, Buffer (0) {}) Local0 = Buffer () {1, 2} DATA = Local0 DATA [0] = 9
        Return (Package () {Local0, DATA + 0})" => "Package[Buffer([01, 02]), 0x209]",
    }
}

#[test]
fn results_of_methods_can_be_places() {
    let run = |result: &str, body: &str| {
        let terms =
            format!("Name (NUMB, 1) Method (GIVE) {{Return ({result})}} Method (MAIN) {{{body}}}");
        Laboratory::from_source(&terms).call("MAIN", &[])
    };
    assert_eq!(
        run("RefOf (NUMB)", "Store (5, GIVE ()) Return (NUMB)"),
        "0x5"
    );
    assert_eq!(run("Buffer () {1}", "Store (5, GIVE ())"), "UnexpectedType");
    assert_eq!(run("1", "Store (5, GIVE ())"), "UnexpectedType");
}

#[test]
fn names_inside_packages_are_followed() {
    let run = |body: &str| {
        let terms = format!(
            "Device (DEV0) {{Name (NUMB, 5)}}
            Name (TEXT, \"abc\")
            Name (PACK, Package () {{DEV0, TEXT, DEV0.NUMB, GONE}})
            Name (LINK, 0)
            Method (MAIN) {{{body}}}"
        );
        let mut laboratory = Laboratory::from_source(&terms);
        let outcome = laboratory.call("MAIN", &[]);
        (outcome, laboratory.host.notifications.len())
    };
    let give = |body: &str| run(&format!("Return ({body})")).0;
    assert_eq!(give("ObjectType (PACK [0])"), "0x6");
    assert_eq!(give("SizeOf (PACK [1])"), "0x3");
    assert_eq!(give("DerefOf (PACK [2]) + 1"), "0x6");
    assert_eq!(give("DerefOf (RefOf (DerefOf (PACK [2]))) + 1"), "0x6");
    let store = "DerefOf (PACK [2]) = 1 + 2 Return (\\DEV0.NUMB)";
    assert_eq!(run(store).0, "0x3");
    assert_eq!(give("SizeOf (PACK [3])"), "UndefinedName");
    assert_eq!(give("DerefOf (PACK [3])"), "UndefinedName");
    assert_eq!(run("Notify (DerefOf (PACK [0]), 1)").1, 1);
    assert_eq!(run("Notify (PACK [0], 1)").1, 1);
    assert_eq!(run("Notify (PACK [3], 1)").0, "UndefinedName");
    assert_eq!(run("Notify (PACK [1], 1)").0, "UnexpectedType");
    assert_eq!(run("CopyObject (RefOf (DEV0), LINK) Notify (LINK, 1)").1, 1);
    assert_eq!(run("Local0 = RefOf (DEV0) Notify (Local0, 1)").1, 1);
}

#[test]
fn names_that_refer_to_something_can_be_redirected() {
    let terms = "Name (AAAA, 1) Name (BBBB, 2) Name (LINK, 0) Device (DEV0) {}";
    for (reference, expected) in [
        ("RefOf (BBBB)", "Package[0x2, 0x1, 0x2]"),
        ("RefOf (Local1)", "Package[0x9, 0x1, 0x2]"),
        ("Local2 [1]", "Package[0x8, 0x1, 0x2]"),
    ] {
        let body = format!(
            "Local1 = 9
            Local2 = Package () {{7, 8}}
            CopyObject (RefOf (AAAA), LINK)
            LINK = {reference}
            Return (Package () {{DerefOf (LINK) + 0, AAAA + 0, BBBB + 0}})"
        );
        assert_eq!(run_with(terms, &body), expected, "{reference}");
    }
}

#[test]
fn fields_cannot_hold_references() {
    let mut laboratory = Laboratory::from_source(
        "OperationRegion (REGI, SystemMemory, 0x100, 8)
        Field (REGI, ByteAcc, NoLock, Preserve) {FLD0, 8}
        Method (MAIN) {Return (CondRefOf (REGI, FLD0))}",
    );
    assert_eq!(laboratory.call("MAIN", &[]), "UnexpectedType");
}

#[test]
fn circular_references_end() {
    runs! {
        "Local0 = RefOf (Local1) Local1 = RefOf (Local0) Return (DerefOf (Local0) + 1)" => {
            "UnexpectedType"
        },
        "Local0 = RefOf (Local1) Local1 = RefOf (Local0) Notify (Local0, 1)" => "UnexpectedType",
        "Local0 = RefOf (Local1) Local1 = RefOf (Local0) Return (SizeOf (Local0))" => {
            "UninitializedValue"
        },
        "Local0 = RefOf (Local1) Local1 = RefOf (Local0) Return (ObjectType (Local0))" => "0x0",
        "Local0 = Package (1) {} Local0[0] = Local0[0] Return (ObjectType (Local0[0]))" => "0x0",
        "Local0 = RefOf (Local0) Return (Concatenate (Local0, 1))" => "UnexpectedType",
    }
}

#[test]
fn both_results_of_a_division_find_their_places() {
    runs! {
        "Local2 = Divide (10, 3, Local0, Local1) Return (Local2)" => "0x3",
        "Divide (10, 3, Local0, Local1) Return (Local0)" => "0x1",
        "Divide (10, 3, Local0, Local1) Return (Local1)" => "0x3",
    }
}

#[test]
fn arguments_are_variables() {
    let terms = "Method (WORK, 1) {Arg0 = 5 Return (Arg0)}
        Method (NEXT, 1) {Arg0++ Return (Arg0)}
        Method (SELF, 1) {Local0 = RefOf (Arg0) Local0 = 9 Return (Local0)}
        Method (LINK, 1) {
            Local0 = RefOf (Arg0)
            DerefOf (Local0) = 9
            Return (Arg0)
        }
        Method (LAST, 7) {Arg6++ Return (Arg6)}
        Method (SIZE, 7) {Return (SizeOf (Arg6))}
        Method (KIND, 7) {Return (ObjectType (Arg6))}
        Method (LOCK, 7) {Return (Acquire (Arg6, 0))}
        Method (OWNN, 7) {Local7 = RefOf (Arg6) DerefOf (Local7) = 8 Return (Arg6)}
        Mutex (MUTE, 0)
        Name (NUMB, 0)";
    assert_eq!(run_with(terms, "Return (WORK (1))"), "0x5");
    assert_eq!(run_with(terms, "Return (NEXT (1))"), "0x2");
    assert_eq!(run_with(terms, "Return (SELF (1))"), "0x9");
    assert_eq!(run_with(terms, "Return (LINK (1))"), "0x9");
    for (body, expected) in [
        ("Return (LAST (0, 1, 2, 3, 4, 5, 6))", "0x7"),
        ("Return (SIZE (0, 1, 2, 3, 4, 5, \"seven\"))", "0x5"),
        ("Return (KIND (0, 1, 2, 3, 4, 5, \"seven\"))", "0x2"),
        ("Return (LOCK (0, 1, 2, 3, 4, 5, RefOf (MUTE)))", "0x0"),
        ("Return (OWNN (0, 1, 2, 3, 4, 5, 6))", "0x8"),
        ("Local7 = 6 Local7++ Return (Local7)", "0x7"),
        ("Local7 = \"seven\" Return (SizeOf (Local7))", "0x5"),
        ("Local7 = \"seven\" Return (ObjectType (Local7))", "0x2"),
        ("Local7 = RefOf (MUTE) Return (Acquire (Local7, 0))", "0x0"),
        (
            "Local7 = 1 Local6 = RefOf (Local7) DerefOf (Local6) = 5 Return (Local7)",
            "0x5",
        ),
        (
            "Local0 = RefOf (NUMB) Local1 = RefOf (Local0) DerefOf (Local1) = 5 Return (NUMB)",
            "0x5",
        ),
        (
            "Local0 = 5 Local1 = RefOf (Local0) Return (ObjectType (Local1))",
            "0x1",
        ),
        (
            "Local0 = \"four\" Local1 = RefOf (Local0) Return (SizeOf (Local1))",
            "0x4",
        ),
        (
            "Local0 = 5 Local1 = RefOf (Local0) Return (DerefOf (Local1))",
            "0x5",
        ),
    ] {
        assert_eq!(run_with(terms, body), expected, "{body}");
    }
}

#[test]
fn buffers_are_changed_and_texts_are_replaced() {
    let terms = "Name (TEXT, \"abcd\")
        Name (BUFF, Buffer (2) {1, 2})
        Name (NEXT, Buffer (4) {3, 4, 5, 6})
        Method (KEEP, 1) {TEXT = Arg0 Return (TEXT)}";
    let run = |body: &str| run_with(terms, body);
    for text in ["", "xyz", "wxyz", "0123456789012345678901234567"] {
        let body = format!("Local0 = TEXT [1] TEXT = \"{text}\" Return (DerefOf (Local0))");
        assert_eq!(run(&body), "0x62", "{text}");
        let body = format!("Local0 = TEXT TEXT = \"{text}\" Return (Concatenate (Local0, TEXT))");
        assert_eq!(run(&body), format!("\"abcd{text}\""));
    }
    assert_eq!(run("Return (KEEP (TEXT))"), "\"abcd\"");
    assert_eq!(run("TEXT = TEXT TEXT[0] = 0x41 Return (TEXT)"), "\"Abcd\"");
    assert_eq!(
        run("Local0 = BUFF [1] BUFF = \"0123456789012345678901234567\" Return (DerefOf (Local0))"),
        "0x31"
    );
    assert_eq!(
        run("BUFF = \"0123456789012345678901234567\" Return (BUFF)"),
        "Buffer([30, 31])"
    );
    assert_eq!(
        run("BUFF = \"0123456789012345678901234567\" Return (NEXT)"),
        "Buffer([03, 04, 05, 06])"
    );
    assert_eq!(run("BUFF = 7 Return (BUFF)"), "Buffer([07, 00])");
}

#[test]
fn buffers_keep_their_size() {
    let long = ["1"; 200].join(", ");
    let terms = "Name (TINY, Buffer (2) {1, 2})
        Name (NEXT, Buffer (4) {3, 4, 5, 6})
        Name (HUGE, Buffer (40) {})";
    let body = format!(
        "Local0 = Buffer () {{{long}}}
        TINY = Local0
        HUGE = Local0
        Local1 = Buffer (3) {{7, 8, 9}}
        Local2 = Buffer (40) {{0xFF, 0xFF}}
        HUGE = Local1
        Return (Package () {{TINY, NEXT, HUGE}})"
    );
    let rest = ", 00".repeat(37);
    assert_eq!(
        run_with(terms, &body),
        format!("Package[Buffer([01, 01]), Buffer([03, 04, 05, 06]), Buffer([07, 08, 09{rest}])]")
    );
}

#[test]
fn elements_lead_to_their_places() {
    let terms = "Name (ABCD, 1)
        Name (PACK, Package (3) {0, ABCD})";
    let run = |body| run_with(terms, body);
    assert_eq!(
        run("PACK [0] = RefOf (ABCD) DerefOf (PACK [0]) = 5 Return (ABCD)"),
        "0x5"
    );
    assert_eq!(run("DerefOf (PACK [1]) = 6 Return (ABCD)"), "0x6");
    assert_eq!(
        run("PACK [2] = RefOf (Local0) DerefOf (PACK [2]) = 7 Return (Local0)"),
        "0x7"
    );
    assert_eq!(
        run("PACK [2] = 1 DerefOf (PACK [2]) = 8 Return (DerefOf (PACK [2]))"),
        "0x8"
    );
}

#[test]
fn references_name_objects() {
    let terms = "Device (DEV0) {}
        Mutex (MUTE, 0)
        Event (EVNT)
        Name (PACK, Package () {DEV0, MUTE})
        Method (TELL, 1) {Notify (Arg0, 3)}
        Method (LOCK, 1) {Return (Acquire (Arg0, 0))}
        Method (KIND, 1) {Return (ObjectType (Arg0))}";
    let notified = |body: &str| {
        let terms = format!("{terms} Method (MAIN) {{{body}}}");
        let mut laboratory = Laboratory::from_source(&terms);
        laboratory.call("MAIN", &[]);
        laboratory.host.notifications.len()
    };
    assert_eq!(notified("Local0 = RefOf (DEV0) Notify (Local0, 3)"), 1);
    assert_eq!(notified("TELL (RefOf (DEV0))"), 1);
    assert_eq!(notified("Notify (DerefOf (PACK [0]), 3)"), 1);
    assert_eq!(
        notified("Local0 = PACK [0] Notify (DerefOf (Local0), 3)"),
        1
    );
    assert_eq!(notified("Local0 = RefOf (Local1) Notify (Local0, 3)"), 0);
    let run = |body| run_with(terms, body);
    assert_eq!(run("Return (LOCK (RefOf (MUTE)))"), "0x0");
    assert_eq!(
        run("Local0 = RefOf (MUTE) Return (Acquire (Local0, 0))"),
        "0x0"
    );
    assert_eq!(run("Return (LOCK (5))"), "UnexpectedType");
    assert_eq!(run("Return (KIND (RefOf (EVNT)))"), "0x7");
    assert_eq!(run("Local0 = PACK [1] Return (ObjectType (Local0))"), "0x9");
    assert_eq!(run("Local0 = \"text\" Return (ObjectType (Local0))"), "0x2");
}

#[test]
fn elements_have_the_type_of_what_they_name() {
    let terms = "Processor (CPU0, 1, 0, 0) {}
        OperationRegion (REGI, SystemMemory, 4000, 8)
        Field (REGI, ByteAcc, NoLock, Preserve) {FLD0, 8}
        PowerResource (POWR, 0, 0) {}
        Event (EVNT)
        Mutex (MUTX)
        Device (DEV0) {}
        ThermalZone (THRM) {}
        Method (METH) {}
        Name (BUFF, Buffer () {1, 2})
        CreateByteField (BUFF, 0, BYTE)
        Name (PACK, Package (18) {
            CPU0, REGI, POWR, EVNT, MUTX, DEV0, THRM, METH, BUFF, BYTE, FLD0, PACK,
            5, \"abc\", Buffer () {1}, Package () {1}, BUFF + 1
        })";
    let body = "Local0 = Buffer (18) {}
        For (Local1 = 0, Local1 < 18, Local1++) {Local0 [Local1] = ObjectType (PACK [Local1])}
        Return (Local0)";
    assert_eq!(
        run_with(terms, body),
        "Buffer([0C, 0A, 0B, 07, 09, 06, 0D, 08, 03, 0E, 05, 04, 01, 02, 03, 04, 01, 00])"
    );
}

#[test]
fn sizes_and_types_of_dereferenced_fields_are_those_of_their_content() {
    let terms = "OperationRegion (REGI, SystemMemory, 0x1000, 16)
        Field (REGI, ByteAcc, NoLock, Preserve) {THIN, 32, WIDE, 72}
        Name (BUFF, Buffer (16) {})
        CreateField (BUFF, 0, 12, SLIC)
        CreateDWordField (BUFF, 4, NUMB)
        Name (PACK, Package (2) {\"text\"})
        Method (SIZE, 1) {Return (SizeOf (DerefOf (Arg0)))}
        Method (TYPE, 1) {Local0 = ObjectType (DerefOf (Arg0)) Return (Local0)}";
    for (place, size, kind) in [
        ("RefOf (THIN)", "0x8", "0x1"),
        ("RefOf (WIDE)", "0x9", "0x3"),
        ("RefOf (SLIC)", "0x2", "0x3"),
        ("RefOf (NUMB)", "0x8", "0x1"),
        ("RefOf (BUFF)", "0x10", "0x3"),
        ("PACK [0]", "0x4", "0x2"),
        ("PACK [1]", "UninitializedValue", "0x0"),
        ("RefOf (SIZE)", "UnexpectedType", "0x8"),
    ] {
        let answer = |method| run_with(terms, &format!("Return ({method} ({place}))"));
        assert_eq!(answer("SIZE"), size, "{place}");
        assert_eq!(answer("TYPE"), kind, "{place}");
    }
    assert_eq!(run_with(terms, "Return (SizeOf (WIDE))"), "UnexpectedType");
    assert_eq!(run_with(terms, "Return (ObjectType (WIDE))"), "0x5");
    assert_eq!(run_with(terms, "Return (ObjectType (SLIC))"), "0xE");
}

#[test]
fn bytes_behind_an_index_are_buffer_fields() {
    let terms = "Name (TEXT, \"abc\")
        Name (BUFF, Buffer () {5, 6})
        Name (NAME, 0)
        Method (KIND, 1) {Return (ObjectType (Arg0))}
        Method (SIZE, 1) {Return (SizeOf (Arg0))}";
    for (body, expected) in [
        ("Return (ObjectType (TEXT [0]))", "0xE"),
        ("Return (ObjectType (BUFF [1]))", "0xE"),
        ("Return (KIND (BUFF [1]))", "0xE"),
        ("Return (SIZE (BUFF [1]))", "UnexpectedType"),
        (
            "Local0 = TEXT [2] Local1 = RefOf (Local0) Return (ObjectType (Local1))",
            "0xE",
        ),
        (
            "CopyObject (BUFF [1], NAME) Return (ObjectType (NAME))",
            "0xE",
        ),
        ("Local0 = BUFF [1] Return (DerefOf (Local0) + 1)", "0x7"),
        ("Local0 = BUFF [1] Return (Local0 + 1)", "0x7"),
        (
            "Return (Concatenate (\"6\", TEXT [0]))",
            "\"60000000000000061\"",
        ),
    ] {
        assert_eq!(run_with(terms, body), expected, "{body}");
    }
}

#[test]
fn references_need_something_to_refer_to() {
    let run = |body| run_with("External (GONE)", body);
    assert_eq!(run("Return (DerefOf (Local0))"), "UnexpectedType");
    assert_eq!(run("Local0 = RefOf (GONE)"), "UndefinedName");
    assert_eq!(run("Return (CondRefOf (GONE))"), "0x0");
}

#[test]
fn storing_costs_its_size() {
    let fill = |size| {
        price(&format!(
            "Name (BUFF, Buffer ({size}) {{}}) Method (MAIN) {{BUFF = 1}}"
        ))
    };
    assert!(fill(16_000) > fill(1) + 900);
    let names: Vec<_> = (0..200).map(|level| format!("D{level:03}")).collect();
    let distant = climb(&format!("Local0 = DerefOf (\"\\\\{}\")", names.join(".")));
    assert!(distant > climb("Local0 = DerefOf (\"D199\")") + 1_000);
    assert!(climb("Local0 = DerefOf (\"ABCD\")") > climb("Local0 = DerefOf (\"D199\")") + 190);
}

#[test]
fn following_references_costs_every_step() {
    let chain = |length: u32, end: &str, body: &str| {
        let declarations = (0..length)
            .map(|link| format!("Name (N{link:03}, 0) "))
            .collect::<Vec<_>>()
            .concat();
        let links = (0..length)
            .map(|link| format!("CopyObject (RefOf (N{:03}), N{link:03}) ", link + 1))
            .collect::<Vec<_>>()
            .concat();
        let end = end.replace("LAST", &format!("N{length:03}"));
        price(&format!(
            "{declarations} {end} {links}
            Method (GIVE, 1) {{Arg0 = 6}}
            Method (MAIN) {{{body}}}"
        ))
    };
    for (end, body) in [
        ("Device (LAST) {}", "Local0 = ObjectType (N000)"),
        ("Device (LAST) {}", "Notify (N000, 1)"),
        ("Name (LAST, 5)", "Local0 = N000 + 1"),
        ("Name (LAST, 5)", "GIVE (RefOf (N000))"),
        ("Name (LAST, 5)", "N000++"),
    ] {
        let growth = chain(200, end, body) - chain(1, end, body);
        assert!(growth > 190, "{body}: {growth}");
    }
    let declare = "Name (PACK, Package () {LATE}) Device (\\LATE) {}";
    for body in ["ObjectType (PACK [0])", "Notify (DerefOf (PACK [0]), 1)"] {
        let search = climb(&format!("{declare} {body}"));
        assert!(search > climb(declare) + 200, "{body}");
    }
}

#[test]
fn arguments_keep_their_value_when_a_copy_changes() {
    let terms = "
        Name (KEPT, 0)
        Method (VARY, 1) {Local0 = Arg0 Local0 [1] = 0x42 Return (Arg0)}
        Method (HOLD, 1) {CopyObject (Arg0, KEPT) KEPT [1] = 0x42 Return (Arg0)}
        Method (LIST, 1) {Local0 = Package () {Arg0} DerefOf (Local0 [0]) [1] = 0x42 Return (Arg0)}
        Method (PASS, 1) {VARY (Arg0) Return (Arg0)}";
    for (value, expected) in [
        ("\"abc\"", "\"abc\""),
        ("Buffer () {1, 2, 3}", "Buffer([01, 02, 03])"),
        ("Package () {1, 2, 3}", "Package[0x1, 0x2, 0x3]"),
    ] {
        for method in ["VARY", "HOLD", "LIST", "PASS"] {
            let body = format!("Return ({method} ({value}))");
            assert_eq!(run_with(terms, &body), expected, "{body}");
        }
    }
}

struct Style {
    list: [&'static str; 2],
    bytes: [&'static str; 2],
    prefix: &'static str,
}

const SOURCE: Style = Style {
    list: ["Package () {", "}"],
    bytes: ["Buffer () {", "}"],
    prefix: "0x",
};
const OUTPUT: Style = Style {
    list: ["Package[", "]"],
    bytes: ["Buffer([", "])"],
    prefix: "",
};

type Shared = Rc<RefCell<Data>>;

#[derive(Clone)]
enum Data {
    Number(u8),
    Text(Vec<u8>),
    Bytes(Vec<u8>),
    List(Vec<Shared>),
}

impl Data {
    fn invent(randomness: &mut Randomness, depth: usize) -> Self {
        let length = randomness.below(3) + 1;
        let kind = randomness.below(if depth == 0 { 3 } else { 5 });
        if kind > 2 {
            let elements = (0..length).map(|_| Self::invent(randomness, depth - 1));
            return Self::List(elements.map(Self::share).collect());
        }
        let mut letters = (0..length).map(|_| randomness.byte() % 26 + 0x61);
        match kind {
            0 => Self::Number(letters.next().unwrap()),
            1 => Self::Text(letters.collect()),
            _ => Self::Bytes(letters.collect()),
        }
    }

    fn share(self) -> Shared {
        Rc::new(RefCell::new(self))
    }

    fn copy(&self) -> Self {
        match self {
            Self::List(elements) => {
                let elements = elements.iter().map(|element| element.borrow().copy());
                Self::List(elements.map(Self::share).collect())
            }
            simple => simple.clone(),
        }
    }

    fn size(&self) -> usize {
        match self {
            Self::List(elements) => {
                let elements = elements.iter().map(|element| element.borrow().size());
                elements.sum::<usize>() + 1
            }
            _ => 1,
        }
    }

    fn length(&self) -> usize {
        match self {
            Self::Number(_) => 0,
            Self::Text(letters) | Self::Bytes(letters) => letters.len(),
            Self::List(elements) => elements.len(),
        }
    }

    fn element(&self, position: usize) -> Shared {
        match self {
            Self::Number(_) => unreachable!(),
            Self::Text(letters) | Self::Bytes(letters) => Self::Number(letters[position]).share(),
            Self::List(elements) => Rc::clone(&elements[position]),
        }
    }

    fn replace(&mut self, position: usize, value: Self) -> bool {
        match (self, value) {
            (Self::List(elements), value) => elements[position] = value.share(),
            (Self::Text(letters) | Self::Bytes(letters), Self::Number(letter)) => {
                letters[position] = letter;
            }
            (
                Self::Text(letters) | Self::Bytes(letters),
                Self::Text(value) | Self::Bytes(value),
            ) => {
                letters[position] = value[0];
            }
            _ => return false,
        }
        true
    }

    fn absorb(&mut self, value: &Self) -> bool {
        let (Self::Bytes(numbers), Self::Bytes(value)) = (self, value) else {
            return false;
        };
        for (position, number) in numbers.iter_mut().enumerate() {
            *number = value.get(position).copied().unwrap_or_default();
        }
        true
    }

    fn print(&self, style: &Style) -> String {
        let enclose = |[opening, closing]: [&str; 2], parts: Vec<String>| {
            format!("{opening}{}{closing}", parts.join(", "))
        };
        match self {
            Self::Number(number) => format!("0x{number:X}"),
            Self::Text(letters) => format!("{:?}", String::from_utf8_lossy(letters)),
            Self::Bytes(numbers) => {
                let numbers = numbers.iter();
                let parts = numbers.map(|number| format!("{}{number:02X}", style.prefix));
                enclose(style.bytes, parts.collect())
            }
            Self::List(elements) => {
                let parts = elements.iter().map(|element| element.borrow().print(style));
                enclose(style.list, parts.collect())
            }
        }
    }
}

struct Model {
    randomness: Randomness,
    places: Vec<(&'static str, Shared)>,
    references: Vec<(&'static str, Shared, usize)>,
    statements: Vec<String>,
}

impl Model {
    fn new(seed: u64) -> Self {
        let mut model = Self {
            randomness: Randomness::new(seed),
            places: Vec::new(),
            references: Vec::new(),
            statements: Vec::new(),
        };
        for name in ["Local0", "Local1", "Local2", "NAM0", "NAM1", "NAM2"] {
            let value = Data::invent(&mut model.randomness, 2);
            let term = value.print(&SOURCE);
            model
                .statements
                .push(format!("CopyObject ({term}, {name})"));
            model.places.push((name, value.share()));
        }
        for name in ["Local6", "Local7"] {
            let statement = format!("Store (Index (\"abc\", 1), {name})");
            model.statements.push(statement);
            model
                .references
                .push((name, Data::Text(b"abc".to_vec()).share(), 1));
        }
        model
    }

    fn source(&mut self) -> (String, Shared) {
        let (term, value) = match self.randomness.below(8) {
            0 => {
                let (term, object, position) = self.element();
                let element = object.borrow().element(position);
                (format!("DerefOf ({term})"), element)
            }
            1 => {
                let (term, value) = self.source();
                (format!("KEEP ({term})"), value)
            }
            2 => {
                let (term, value) = self.source();
                let mut copy = value.borrow().copy();
                if copy.length() > 0 {
                    copy.replace(0, Data::Number(0x42));
                }
                (format!("VARY ({term})"), copy.share())
            }
            3 => {
                let (name, value) = &self.places[self.randomness.below(self.places.len())];
                let element = value.borrow().copy().share();
                let term = format!("Package () {{DerefOf (RefOf ({name}))}}");
                (term, Data::List(vec![element]).share())
            }
            choice => {
                let place = self
                    .places
                    .get(choice.wrapping_sub(4) * 2 + self.randomness.below(2));
                place.map_or_else(
                    || {
                        let value = Data::invent(&mut self.randomness, 2);
                        (value.print(&SOURCE), value.share())
                    },
                    |(name, value)| (String::from(*name), Rc::clone(value)),
                )
            }
        };
        if value.borrow().size() > 20 {
            return self.source();
        }
        (term, value)
    }

    fn element(&mut self) -> (String, Shared, usize) {
        if let Some((name, object, position)) = self.references.get(self.randomness.below(8)) {
            return (String::from(*name), Rc::clone(object), *position);
        }
        let (term, object) = self.source();
        let length = object.borrow().length();
        if length == 0 {
            return self.element();
        }
        let position = self.randomness.below(length);
        (format!("Index ({term}, {position})"), object, position)
    }

    fn refer(&mut self) {
        let (term, object, position) = self.element();
        let (name, ..) = self.references.remove(0);
        self.statements.push(format!("Store ({term}, {name})"));
        self.references.push((name, object, position));
    }

    fn overwrite(&mut self) {
        let (term, value) = self.source();
        let value = value.borrow().copy();
        let place = self.randomness.below(self.places.len());
        let (name, object) = &mut self.places[place];
        let is_variable = name.starts_with("Local");
        let is_alike = discriminant(&*object.borrow()) == discriminant(&value);
        let statement = match self.randomness.below(3) {
            0 => format!("SETS (RefOf ({name}), {term})"),
            1 if is_variable || is_alike => format!("Store ({term}, {name})"),
            _ => format!("CopyObject ({term}, {name})"),
        };
        if is_variable || !statement.starts_with("Store") || !object.borrow_mut().absorb(&value) {
            *object = value.share();
        }
        self.statements.push(statement);
    }

    fn change(&mut self) {
        let (term, value) = self.source();
        let value = value.borrow().copy();
        let (target, object, position) = self.element();
        if object.borrow_mut().replace(position, value) {
            let is_direct = self.randomness.below(2) == 0 && target.starts_with("Index");
            self.statements.push(if is_direct {
                format!("Store ({term}, {target})")
            } else {
                format!("SETS ({target}, {term})")
            });
        }
    }
}

#[test]
fn values_follow_a_simple_model() {
    let terms = "
        Name (NAM0, 0) Name (NAM1, 0) Name (NAM2, 0)
        Method (KEEP, 1) {VARY (Arg0) COVE (0, Arg0) Return (Arg0)}
        Method (SETS, 2) {Arg0 = Arg1}
        Method (COVE, 2) {Arg0 = Arg1 VARY (Arg0) If (ObjectType (Arg0) != 1) {Arg0 [0] = 0x42}}
        Method (VARY, 1) {
            Local0 = Arg0
            If (ObjectType (Arg0) != 1) {Local0 [0] = 0x42}
            Return (Local0)
        }";
    for seed in 0..400 {
        let mut model = Model::new(seed);
        for _ in 0..40 {
            match model.randomness.below(8) {
                0 => model.refer(),
                1..4 => model.overwrite(),
                _ => model.change(),
            }
        }
        let mut statements = model.statements;
        let mut expected = Vec::new();
        for (name, value) in model.places {
            statements.push(format!("Debug = {name}"));
            expected.push(format!("debug {}", value.borrow().print(&OUTPUT)));
        }
        let body = statements.join(" ");
        assert_eq!(trace(terms, &body).1, expected, "{body}");
    }
}
