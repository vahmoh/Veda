// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that machine code survives the way through the syntax tree, calls included.

use acpi::Error;
use acpi::bytecode::assembly::{Package, Term};
use acpi::bytecode::attribute::MethodFlags;
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token;
use acpi::language::document::diagnostic::Problem;
use acpi::language::document::program::Program;

use crate::{
    Chaos, Laboratory, assemble, block, compile, device, give, inspect, invoke, method, name, path,
    print, print_terms, rewrite, seal, store, translate, unit, used_memory,
};

#[test]
fn calls_are_told_apart_from_names() {
    let calls = (
        give(invoke("LATE", (1_u8, 2_u8))),
        store(Token::Debug, path("DATA")),
        invoke("NONE", ()),
    );
    let terms = (
        method("MAIN", 0, calls),
        name("DATA", 1_u8),
        method("NONE", 0, ()),
        method("LATE", 2, give(invoke("LATE", (invoke("NONE", ()), 5_u8)))),
    );
    let table = seal(*b"DSDT", 2, &assemble(&terms));
    assert_eq!(rewrite(&table, &()).as_ref(), Ok(&table));
    let expected = "\
Method (MAIN) {
    Return (LATE (1, 2))
    DATA = Debug
    NONE ()
}

Name (DATA, 1)

Method (NONE) {}

Method (LATE, 2) {
    Return (LATE (NONE (), 5))
}";
    assert_eq!(print_terms(&terms), expected);
}

#[test]
fn names_in_places_of_objects_are_no_calls() {
    let name = || path("FUNC");
    let terms = (
        method("FUNC", 1, ()),
        give(Operation::ReferenceOf.of((name(),))),
        give(Operation::ObjectType.of((name(),))),
        Operation::Name.of((path("LIST"), Package((name(), 1_u8)))),
    );
    let expected = "\
Method (FUNC, 1) {}

Return (RefOf (FUNC))
Return (ObjectType (FUNC))
Name (LIST, Package () {FUNC, 1})";
    assert_eq!(print_terms(&terms), expected);
}

#[test]
fn module_code_only_knows_what_came_before() {
    let call = || invoke("FUNC", (2_u8,));
    let expected = "FUNC\n2\n\nMethod (FUNC, 1) {}\n\nFUNC (2)";
    assert_eq!(
        print_terms(&(call(), method("FUNC", 1, ()), call())),
        expected
    );
}

#[test]
fn other_tables_lend_their_names() {
    let library = (
        device("\\_SB.DEV0", (method("HELP", 3, ()), name("DATA", 1_u8))),
        method("TOOL", 1, ()),
    );
    let mut laboratory = Laboratory::new(library);
    let (machine, _) = laboratory.boot();
    let numbers = || (1_u8, 2_u8, 3_u8);
    let calls = (
        invoke("HELP", numbers()),
        invoke("TOOL", (4_u8,)),
        invoke("\\_SB.DEV0.HELP", numbers()),
        invoke("^^HELP", numbers()),
        invoke("NICK", numbers()),
        give(path("DATA")),
    );
    let inner = Operation::Device.of((path("DEV1"), (method("MAIN", 0, calls),)));
    let alias = Operation::Alias.of((path("HELP"), path("NICK")));
    let terms = Operation::Scope.of((path("\\_SB.DEV0"), (alias, inner)));
    let table = seal(*b"SSDT", 2, &assemble(terms));
    assert_eq!(rewrite(&table, &machine).as_ref(), Ok(&table));
    let text = print(&table, &machine);
    for call in [
        "    HELP (1, 2, 3)\n",
        "    TOOL (4)\n",
        "    \\_SB.DEV0.HELP (1, 2, 3)\n",
        "    ^^HELP (1, 2, 3)\n",
        "    NICK (1, 2, 3)\n",
        "    Return (DATA)\n",
    ] {
        assert!(text.contains(call), "{call} is missing in {text}");
    }
}

#[test]
fn the_nearest_name_wins() {
    let outside = (
        method("FUNC", 1, ()),
        device("\\_SB.DEV0", (method("FUNC", 2, ()), device("DEV1", ()))),
    );
    let mut laboratory = Laboratory::new(outside);
    let (machine, _) = laboratory.boot();
    for (scope, expected) in [
        ("\\_SB.DEV0.DEV1", "FUNC (2, 3)\n"),
        ("\\_SB.DEV0", "FUNC (2, 3)\n"),
        ("\\_SB", "FUNC (2, 3, 4)\n"),
        ("\\", "FUNC (2, 3, 4)\n"),
    ] {
        let call = (path("FUNC"), 2_u8, 3_u8, 4_u8);
        let terms = (
            method("\\FUNC", 3, ()),
            Operation::Scope.of((path(scope), method("MAIN", 0, call))),
        );
        let table = seal(*b"SSDT", 2, &assemble(&terms));
        let text = print(&table, &machine);
        assert!(text.contains(expected), "{scope}: {text}");
    }
}

fn is_called_after(declaration: impl Term) -> bool {
    let call = invoke("FUNC", (2_u8, 3_u8));
    let terms = (method("\\FUNC", 2, ()), device("DEV0", (declaration, call)));
    let text = print_terms(&terms);
    let is_called = text.ends_with("    FUNC (2, 3)\n}");
    assert!(
        is_called || text.ends_with("    FUNC\n    2\n    3\n}"),
        "{text}"
    );
    is_called
}

#[test]
fn objects_hide_methods_that_lie_further_out() {
    let data = || path("DATA");
    let field = |name| Operation::Field.of((data(), 0_u8, unit(name, 8)));
    assert!(is_called_after(name("DATA", 1_u8)));
    assert!(is_called_after(field("UNIT")));
    assert!(!is_called_after(name("FUNC", 1_u8)));
    assert!(!is_called_after(field("FUNC")));
    assert!(!is_called_after(Operation::CreateByteField.of((
        data(),
        0_u8,
        path("FUNC")
    ))));
    assert!(!is_called_after(Operation::Mutex.of((path("FUNC"), 0_u8))));
    assert!(!is_called_after(device("FUNC", ())));
}

#[test]
fn only_scopes_change_the_place_of_names() {
    let inner = Operation::Scope.of((path("DEV0"), method("FUNC", 1, ())));
    let terms = (
        device("DEV0", ()),
        Operation::Scope.of((path("\\DEV0"), inner)),
        invoke("\\DEV0.FUNC", (7_u8,)),
    );
    let text = print_terms(&terms);
    assert!(text.ends_with("\n\\DEV0.FUNC (7)"), "{text}");
    let start = invoke("^FUNC", (1_u8,));
    let region = Operation::OperationRegion.of((path("REG0"), 0_u8, start, 4_u8));
    let text = print_terms(&(method("FUNC", 1, ()), device("DEV0", region)));
    let expected = "OperationRegion (REG0, SystemMemory, ^FUNC (1), 4)";
    assert!(text.contains(expected), "{text}");
}

#[test]
fn equal_names_in_different_scopes_are_told_apart() {
    let nested = (method("FUNC", 3, ()), invoke("FUNC", (3_u8, 4_u8, 5_u8)));
    let inner = (
        method("FUNC", 2, ()),
        invoke("FUNC", (1_u8, 2_u8)),
        method("MAIN", 0, (nested, invoke("^FUNC", (6_u8, 7_u8)))),
        device("DEV1", invoke("^^FUNC", (8_u8,))),
    );
    let terms = (
        method("FUNC", 1, ()),
        device("DEV0", inner),
        invoke("FUNC", (9_u8,)),
    );
    let expected = "\
Method (FUNC, 1) {}

Device (DEV0) {
    Method (FUNC, 2) {}

    FUNC (1, 2)

    Method (MAIN) {
        Method (FUNC, 3) {}

        FUNC (3, 4, 5)
        ^FUNC (6, 7)
    }

    Device (DEV1) {
        ^^FUNC (8)
    }
}

FUNC (9)";
    assert_eq!(print_terms(&terms), expected);
}

#[test]
fn machine_code_is_judged_like_its_source() {
    for (terms, count) in [
        (
            "Method (MAIN) {Name (\\DATA, 1)} Method (USER) {Debug = DATA}",
            0,
        ),
        (
            "Method (MAIN) {Debug = DATA} Method (USER) {Name (\\DATA, 1)}",
            1,
        ),
        (
            "Method (MAIN) {Method (USER) {Name (\\DATA, 1)} Name (\\DATA, 2)} Debug = DATA",
            2,
        ),
        ("Debug = LATE Name (LATE, 1) Debug = LATE", 1),
        (
            "Name (LIST, Package () {LATE, GONE, LOST}) Name (LATE, 1)",
            2,
        ),
        (
            "Name (LIST, Package () {LATE, Package () {LATE}}) Method (LATE, 1) {}",
            0,
        ),
        (
            "ThermalZone (AAAA) {Name (LIST, Package () {LATE}) Name (LATE, 1)} Debug = LATE",
            1,
        ),
        (
            "Method (MAIN) {Local0 = Package (LATE) {1} Name (LATE, 2) Debug = Local0}",
            1,
        ),
        ("Alias (LATE, SAME) Name (LATE, 1) Debug = SAME", 1),
        ("Name (DATA, 1) Mutex (DATA) Method (DATA) {}", 2),
        (
            "External (AAAA.BBBB.CCCC) Scope (AAAA) {} Scope (AAAA.BBBB) {}",
            0,
        ),
        (
            "Name (AAAA.BBBB, 1) External (AAAA.CCCC) Name (AAAA.DDDD, 1)",
            1,
        ),
        ("External (MTH0, IntObj) Method (MTH0, 1) {} MTH0 (1)", 1),
    ] {
        let expected: Vec<_> = inspect(terms)
            .into_iter()
            .map(|(_, problem)| problem)
            .collect();
        assert_eq!(expected.len(), count, "{terms}: {expected:?}");
        let table = seal(*b"SSDT", 2, &compile(terms));
        let mut memory = used_memory(1 << 14);
        let program = Program::decode(&table, &(), &mut memory).unwrap();
        let found: Vec<_> = program.inspect().map(|found| found.problem).collect();
        assert_eq!(found, expected, "{terms}");
    }
}

#[test]
fn external_declarations_help_when_nobody_knows() {
    let source = block(
        "External (HELP, MethodObj, , {IntObj, IntObj})
        Method (MAIN) { Return (HELP (HELP (1, 2), 3)) }",
    );
    let table = translate(&source).unwrap();
    assert_eq!(rewrite(&table, &()).as_ref(), Ok(&table));
}

#[test]
fn compiled_programs_survive() {
    let code = compile(
        "Scope (\\_SB) {
            Device (PCI0) {
                Name (_HID, EisaId (\"PNP0A08\"))
                OperationRegion (CFG0, PCI_Config, 0, 0x100)
                Field (CFG0, DWordAcc, Lock, WriteAsZeros) {
                    VEND, 16, , 8, Offset (0x10), BAR0, 32, AccessAs (ByteAcc, AttribQuick), LAST, 3
                }
                IndexField (VEND, BAR0, ByteAcc) { A, 1 }
                BankField (CFG0, VEND, 3, ByteAcc) { B, 1 }
                Method (TEST, 7, Serialized, 5) {
                    If (Arg0 == Arg6) { Return (^TEST (1, 2, 3, 4, 5, 6, 7)) }
                    ElseIf (Arg1) { While (Local0--) { Break } }
                    Else { Continue }
                    Return (Package (Local0) { ^TEST, \"text\", Package () {} })
                }
                PowerResource (PWR0, 1, 2) { Method (_ON) {} }
                Processor (CPU0, 1, 0x410, 6) {}
                ThermalZone (THRM) { Mutex (MTX0, 7) Event (EVT0) }
                Name (_CRS, ResourceTemplate () { IRQNoFlags () {1, 2} })
                Field (CFG0) { Connection (I2cSerialBusV2 (1, , 2, , \"\\\\_SB\")), C, 8 }
            }
        }",
    );
    let table = seal(*b"DSDT", 2, &code);
    assert_eq!(rewrite(&table, &()), Ok(table));
}

#[test]
fn chaotic_programs_reach_a_normal_form() {
    let mut unchanged = 0;
    for seed in 0..2000 {
        let table = seal(*b"DSDT", 2, &Chaos::new(seed).code(120));
        let Ok(normal) = rewrite(&table, &()) else {
            continue;
        };
        assert_eq!(rewrite(&normal, &()).as_ref(), Ok(&normal), "seed {seed}");
        unchanged += usize::from(normal == table);
    }
    assert!(unchanged > 100, "{unchanged}");
}

#[test]
fn damage_is_located() {
    let decode = |table: &[u8]| rewrite(table, &()).unwrap_err();
    let table = seal(*b"DSDT", 2, &[0xA3, 0xFE]);
    let diagnostic = decode(&table);
    assert_eq!(diagnostic.position, 37);
    assert_eq!(
        diagnostic.problem,
        Problem::Invalid(Error::InvalidStructure { position: 37 })
    );
    let body = assemble(method("MAIN", 0, ()));
    let mut damaged = seal(*b"DSDT", 2, &body);
    damaged.push(0x02);
    damaged[37] += 1;
    damaged[4] += 1;
    assert_eq!(decode(&damaged).position, 43);
    assert_eq!(
        decode(&damaged[..40]).problem,
        Problem::Invalid(Error::UnexpectedEnd { position: 0 })
    );
    let mut short = table.clone();
    short[4] = 35;
    assert_eq!(
        decode(&short).problem,
        Problem::Invalid(Error::InvalidStructure { position: 0 })
    );
    let mut nameless = table;
    nameless[2] = 0;
    let diagnostic = decode(&nameless);
    assert_eq!(diagnostic.position, 0);
    assert_eq!(
        diagnostic.problem,
        Problem::Invalid(Error::SignatureMismatch)
    );
}

#[test]
fn reserved_bits_vanish() {
    let mutex = |level: u8| assemble(Operation::Mutex.of((path("MTX0"), level)));
    let region = path("REG0");
    let field = |bits: u8| assemble(Operation::Field.of((region, bits, ())));
    let index = |bits: u8| assemble(Operation::IndexField.of((region, region, bits, ())));
    let bank = |bits: u8| assemble(Operation::BankField.of((region, region, 0xFF_u8, bits, ())));
    for (before, after) in [
        (mutex(0xF5), mutex(5)),
        (field(0x91), field(0x11)),
        (index(0x91), index(0x11)),
        (bank(0x91), bank(0x11)),
    ] {
        let table = seal(*b"DSDT", 2, &before);
        assert_eq!(rewrite(&table, &()).unwrap()[36..], after);
    }
}

#[test]
fn memory_runs_out_where_more_was_needed() {
    let table = seal(*b"DSDT", 2, &assemble(name("DATA", 0x1234_u16)));
    let outcomes = (0..8000).map(|length| {
        let mut memory = vec![0x5A; length];
        Program::decode(&table, &(), &mut memory).map(|_| ())
    });
    let mut positions: Vec<usize> = outcomes
        .filter_map(Result::err)
        .inspect(|diagnostic| assert_eq!(diagnostic.problem, Problem::OutOfMemory))
        .map(|diagnostic| diagnostic.position)
        .collect();
    positions.dedup();
    assert_eq!(positions, [0, 8, 10, 16, 24, 36, 37, 41, 37]);
}

#[test]
fn every_amount_of_memory_is_survived() {
    let flags = MethodFlags {
        arguments: 1,
        is_serialized: false,
        level: 0,
    };
    let body = give(Package((1_u8, Package((2_u8, "text")))));
    let table = seal(
        *b"DSDT",
        2,
        &assemble(Operation::Method.of((path("MAIN"), flags, body))),
    );
    let mut results = (0..8000).map(|length| {
        let mut memory = vec![0x5A; length];
        Program::decode(&table, &(), &mut memory)
            .map(|_| ())
            .map_err(|diagnostic| diagnostic.problem)
    });
    assert!(results.any(|result| result.is_ok()));
    assert!(results.all(|result| result.is_ok()));
}
