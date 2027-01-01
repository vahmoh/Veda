// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that types follow from declarations and operators, without any false alarm.

use acpi::language::document::diagnostic::Problem;

use crate::{findings, inspect};

const TYPES: &str = "IntObj StrObj BuffObj PkgObj FieldUnitObj DeviceObj EventObj MutexObj
    OpRegionObj PowerResObj ProcessorObj ThermalZoneObj BuffFieldObj DDBHandleObj";
const NUMBERS: &str = "IntObj StrObj BuffObj FieldUnitObj BuffFieldObj";
const BUFFERS: &str = "BuffObj FieldUnitObj BuffFieldObj";
const SEQUENCES: &str = "StrObj BuffObj PkgObj FieldUnitObj BuffFieldObj";
const VARIABLES: &str = "IntObj StrObj BuffObj PkgObj FieldUnitObj BuffFieldObj DDBHandleObj";

const OPERANDS: [(&str, &str); 48] = [
    ("Acquire (ABCD, 0xFFFF)", "MutexObj"),
    ("Release (ABCD)", "MutexObj"),
    ("Signal (ABCD)", "EventObj"),
    ("Reset (ABCD)", "EventObj"),
    ("Wait (ABCD, 0xFFFF)", "EventObj"),
    ("Notify (ABCD, 1)", "DeviceObj ProcessorObj ThermalZoneObj"),
    (
        "Scope (ABCD) {}",
        "DeviceObj ProcessorObj ThermalZoneObj PowerResObj",
    ),
    ("Field (ABCD) {}", "OpRegionObj"),
    ("BankField (ABCD, DATA, 1) {}", "OpRegionObj"),
    ("BankField (REGI, ABCD, 1) {}", "FieldUnitObj BuffFieldObj"),
    ("IndexField (ABCD, DATA) {}", "FieldUnitObj BuffFieldObj"),
    ("IndexField (DATA, ABCD) {}", "FieldUnitObj BuffFieldObj"),
    ("Debug = SizeOf (ABCD)", SEQUENCES),
    ("Debug = Index (ABCD, 1)", SEQUENCES),
    ("Debug = Match (ABCD, MTR, 0, MTR, 0, 0)", "PkgObj"),
    ("CreateBitField (ABCD, 1, EFGH)", BUFFERS),
    ("CreateByteField (ABCD, 1, EFGH)", BUFFERS),
    ("CreateWordField (ABCD, 1, EFGH)", BUFFERS),
    ("CreateDWordField (ABCD, 1, EFGH)", BUFFERS),
    ("CreateQWordField (ABCD, 1, EFGH)", BUFFERS),
    ("CreateField (ABCD, 1, 2, EFGH)", BUFFERS),
    ("Debug = ConcatenateResTemplate (ABCD, DATA)", BUFFERS),
    ("Debug = ConcatenateResTemplate (DATA, ABCD)", BUFFERS),
    ("ABCD++", NUMBERS),
    ("ABCD--", NUMBERS),
    ("Debug = ABCD + 1", NUMBERS),
    ("Debug = 1 - ABCD", NUMBERS),
    ("Debug = ~ABCD", NUMBERS),
    ("Debug = ABCD && 1", NUMBERS),
    ("Debug = Index (DATA, ABCD)", NUMBERS),
    ("Debug = Match (LIST, MEQ, ABCD, MTR, 0, 0)", NUMBERS),
    ("CreateField (DATA, ABCD, 2, EFGH)", NUMBERS),
    ("If (ABCD) {}", NUMBERS),
    ("While (ABCD) {}", NUMBERS),
    ("Sleep (ABCD)", NUMBERS),
    ("Fatal (1, 2, ABCD)", NUMBERS),
    ("OperationRegion (EFGH, SystemIO, ABCD, 1)", NUMBERS),
    ("Notify (_SB, ABCD)", NUMBERS),
    ("ABCD = 1", VARIABLES),
    ("ABCD += 1", NUMBERS),
    ("CopyObject (1, ABCD)", VARIABLES),
    ("Add (1, 2, ABCD)", VARIABLES),
    ("Debug = ABCD", TYPES),
    ("Debug = RefOf (ABCD)", TYPES),
    ("Debug = DerefOf (ABCD)", TYPES),
    ("Debug = ObjectType (ABCD)", TYPES),
    ("Debug = Concatenate (ABCD, 1)", TYPES),
    ("Name (LAST, Package () {ABCD})", TYPES),
];

#[test]
fn operands_accept_exactly_what_suits_them() {
    let known =
        "External (DATA, FieldUnitObj) External (REGI, OpRegionObj) External (LIST, PkgObj)";
    for (term, accepted) in OPERANDS {
        for kind in TYPES.split_whitespace().chain(["UnknownObj", "MethodObj"]) {
            let found = inspect(&format!("{known} External (ABCD, {kind}) {term}"));
            let is_refused = found.iter().any(|(word, problem)| {
                word.starts_with("ABCD")
                    && matches!(problem, Problem::WrongType | Problem::NotAssignable)
            });
            let is_accepted = accepted.split_whitespace().any(|suited| suited == kind);
            let is_open = matches!(kind, "UnknownObj" | "MethodObj");
            assert_eq!(
                is_refused,
                !(is_accepted || is_open),
                "{term}: {kind} {found:?}"
            );
        }
    }
}

#[test]
fn operators_have_results() {
    findings! {
        "Method (_STR) { Return (ToBuffer (1)) }" => ;
        "Method (_STR) { Return (ToHexString (1)) }" => ["ToHexString" WrongType];
        "Method (_SUB) { Return (ToHexString (1)) }" => ;
        "Method (_SUB) { Return (Concatenate (1, 2)) }" => ;
        "Method (_STA) { Return (Concatenate (1, 2)) }" => ["Concatenate" WrongType];
        "Method (_STA) { Return (ToInteger (\"1\")) }" => ;
        "Method (_STA) { Return (Local0 = 1) }" => ;
        "Method (_STA) { Return (Timer) }" => ;
        "Method (_STA) { Return (RefOf (_STA)) }" => ["RefOf" WrongType];
        "Method (_STA) { Return (DerefOf (RefOf (_STA))) }" => ;
        "Method (_PRT) { Return (Package (Timer) {}) }" => ;
        "Method (_STA) { Return (Debug) }" => ["Debug" WrongType];
        "Method (MINE) { Local0 = Debug + 1 }" => ["Debug" WrongType];
    }
}

#[test]
fn declarations_have_types() {
    findings! {
        "External (DATA) Method (_STA) { Return (DATA) }" => ;
        "External (DATA, IntObj) Method (_STA) { Return (DATA) }" => ;
        "External (DATA, FieldUnitObj) Method (_STA) { Return (DATA) }" => ;
        "External (DATA, BuffFieldObj) Method (_CRS) { Return (DATA) }" => ;
        "External (DATA, StrObj) Method (_STA) { Return (DATA) }" => ["DATA" WrongType];
        "External (DATA, 0x44) Method (_STA) { Return (DATA) }" => ;
        "External (DATA) Method (_PRT) { Return (DATA) }" => ;
        "External (HELP, MethodObj) Method (_STA) { Return (HELP) }" => ;
        "External (HELP, MethodObj) Method (_PRT) { Return (HELP) }" => ;
        "External (DATA, StrObj) External (DATA, IntObj) Method (_STA) { Return (DATA) }" =>
            ["DATA" WrongType];
        "Method (HELP) { Return (\"\") } Method (_STA) { Return (HELP ()) }" => ;
        "Method (HELP) { Return (\"\") } Method (_STA) { Return (HELP) }" => ;
        "Name (DATA, 1) Alias (DATA, SAME) Method (_STA) { Return (SAME) }" => ;
        "Name (DATA, \"\") Alias (DATA, SAME) Method (_STA) { Return (SAME) }" =>
            ["SAME" WrongType];
        "Mutex (LOCK) Method (_STA) { Return (LOCK) }" => ["LOCK" WrongType];
        "Event (BELL) Method (_STA) { Return (BELL) }" => ["BELL" WrongType];
        "Device (DEV0) { Name (_ADR, 0) } Method (_STA) { Return (DEV0) }" => ["DEV0" WrongType];
        "ThermalZone (WARM) { } Method (_STA) { Return (WARM) }" => ["WARM" WrongType];
        "PowerResource (PWR0, 0, 0) { } Method (_STA) { Return (PWR0) }" => ["PWR0" WrongType];
        "Processor (CPU0, 0) { } Method (_STA) { Return (CPU0) }" => ["CPU0" WrongType];
        "OperationRegion (REGS, SystemIO, 0, 1) Method (_STA) { Return (REGS) }" =>
            ["REGS" WrongType];
        "OperationRegion (REGS, SystemIO, 0, 1) Field (REGS) { AAAA, 1 }
         Method (_STA) { Return (AAAA) }" => ;
        "OperationRegion (REGS, SystemIO, 0, 1) Field (REGS) { AAAA, 1 }
         Method (_PRT) { Return (AAAA) }" => ["AAAA" WrongType];
        "Name (DATA, Buffer () {1}) CreateField (DATA, 0, 3, AAAA)
         Method (_PRT) { Return (AAAA) }" => ["AAAA" WrongType];
    }
}

#[test]
fn chains_of_names_stay_unknown() {
    findings! {
        "Name (AAAA, BBBB) Name (BBBB, AAAA) Method (_STA) { Return (AAAA) }" =>
            ["BBBB" UndefinedName] ["BBBB" NotConstant] ["AAAA" NotConstant];
    }
}

#[test]
fn every_operation_knows_what_it_works_on() {
    findings! {
        "Mutex (LOCK) Method (MINE) { Signal (LOCK) Reset (LOCK) Wait (LOCK, 0xFFFF) }" =>
            ["LOCK" WrongType] ["LOCK" WrongType] ["LOCK" WrongType];
        "Name (DATA, 1) IndexField (DATA, DATA) { AAAA, 8 }" =>
            ["DATA" WrongType] ["DATA" WrongType];
        "OperationRegion (REGI, SystemIO, 0, 1) Name (DATA, 1)
         BankField (REGI, DATA, 1) { AAAA, 8 }" => ["DATA" WrongType];
        "Name (DATA, 1) Method (MINE) { Debug = Match (DATA, MTR, 0, MTR, 0, 0) }" =>
            ["DATA" WrongType];
        "Name (DATA, Package () {}) Method (MINE) { DATA++ DATA-- }" =>
            ["DATA" WrongType] ["DATA" WrongType];
    }
}
