// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that every contradiction is reported where it stands, and nothing else is.

use acpi::bytecode::assembly::Buffer;
use acpi::bytecode::operation::Operation;
use acpi::language::document::diagnostic::{Diagnostic, Problem};
use acpi::language::document::program::Program;

use crate::{Chaos, assemble, block, findings, give, name, path, seal, used_memory};

#[test]
fn correct_programs_are_silent() {
    findings! {
        r#"
        External (\_SB.PCI1, DeviceObj)
        External (HELP, MethodObj, IntObj, {IntObj})
        Mutex (LOCK)
        Event (BELL)
        Scope (\_SB) {
            Device (PCI0) {
                Name (_HID, EisaId ("PNP0A08"))
                Name (_UID, "first")
                Name (_CRS, ResourceTemplate () { IO (Decode16, 0, 0, 1, 1) })
                Name (_PRT, Package () { Package () {0xFFFF, 0, PCI0, 0} })
                Method (_STA) { Return (0x0F) }
                Method (_INI) { HELP (1) }
                OperationRegion (REGS, SystemMemory, 0x1000, 0x10)
                Field (REGS, DWordAcc, NoLock, Preserve) { AAAA, 32, Offset (0x0C), BBBB, 32 }
                IndexField (AAAA, BBBB, ByteAcc, NoLock, Preserve) { CCCC, 8 }
                Device (CHLD) { Name (_ADR, 0x001F0000) }
            }
            PowerResource (PWR0, 0, 0) {
                Method (_STA) { Return (AAAA) }
                Method (_ON) { AAAA = 1 }
                Method (_OFF) { AAAA = 0 }
                Name (AAAA, 1)
            }
            Method (_DSM, 4, Serialized) {
                If (Arg0 == ToUUID ("e5c937d0-3553-4d7a-9117-ea4d19c3434d")) {
                    Switch (ToInteger (Arg2)) {
                        Case (0) { Return (Buffer () {0x03}) }
                        Case (1) { Acquire (LOCK, 0xFFFF) Release (LOCK) Return (Package () {}) }
                    }
                }
                Return (Buffer () {0})
            }
        }
        Method (_WAK, 1) { Notify (\_SB.PCI0, 0) Return (Package () {0, 0}) }
        Method (_GPE._L1D) { Notify (\_SB.PCI1, 2) Wait (BELL, 0xFFFF) }
        Method (FULL, 1) {
            Local0 = Arg0 Local1 = 1 Local2 = 1 Local3 = 1
            Local4 = 1 Local5 = 1 Local6 = 1 Local7 = 1
            Switch (Local0 + Local7) { Case (1) { Local1 = 2 } Case (2) { Local1 = 3 } }
        }
        "# => ;
    }
}

#[test]
fn undefined_names_are_found() {
    findings! {
        "Method (MINE) { Debug = DATA }" => ["DATA" UndefinedName];
        "Method (MINE) { DATA () }" => ["DATA" UndefinedName];
        "Method (MINE) { Debug = DATA } Name (DATA, 1)" => ;
        "Method (MINE) { If (CondRefOf (DATA, Local0)) { Debug = DerefOf (Local0) } }" => ;
        "Method (MINE) { If (CondRefOf (DATA, GONE)) { } }" => ["GONE" UndefinedName];
        "Scope (\\_SB.PCI0) { }" => ["\\_SB.PCI0" UndefinedName];
        "External (\\_SB.PCI0) Scope (\\_SB.PCI0) { }" => ;
        "External (\\_SB.PCI0.LPC0) Scope (\\_SB.PCI0) { }" => ;
        "Scope (\\_SB.PCI0) { } External (\\_SB.PCI0.LPC0)" => ["\\_SB.PCI0" UndefinedName];
        "Name (LIST, Package () {ELEM, 1})" => ["ELEM" UndefinedName];
        "Name (LIST, Package () {LIST, 1})" => ;
        "Debug = \\_OSI (\"Windows\") Debug = _REV Debug = \\_OS" => ;
        "Method (MINE) { Name (DATA, 1) } Method (YOUR) { Debug = DATA }" =>
            ["DATA" UndefinedName];
        "Method (MINE) { Name (DATA, 1) } Method (YOUR) { Debug = MINE.DATA }" =>
            ["MINE.DATA" UndefinedName];
        "Method (MINE) { Name (DATA, 1) } Method (YOUR) { Debug = ^MINE.DATA }" => ;
    }
}

#[test]
fn duplicate_names_are_found() {
    findings! {
        "Name (DATA, 1) Name (DATA, 2)" => ["DATA" DuplicateName];
        "Name (DATA, 1) Scope (\\) { Name (DATA, 2) }" => ["DATA" DuplicateName];
        "Name (\\, 1) ThermalZone (DEV0) {Name (^, 1) Alias (\\, ^DEV0)}" =>
            ["\\" DuplicateName] ["^" DuplicateName] ["^DEV0" DuplicateName];
        "Name (_SB, 1) Mutex (_GL, 0) Method (_OSI, 1) {Return (One)}" =>
            ["_SB" DuplicateName] ["_GL" DuplicateName] ["_OSI" DuplicateName];
        "External (\\) External (_SB) External (_OSI, MethodObj) Scope (_SB) {}" => ;
        "Name (DATA, 1) Scope (_SB) { Name (DATA, 2) }" => ;
        "External (DATA) Name (DATA, 2) External (DATA)" => ;
        "Mutex (DATA) Alias (DATA, SAME) Event (SAME)" => ["SAME" DuplicateName];
        "OperationRegion (REGS, SystemIO, 0, 1) Field (REGS) { AAAA, 1, AAAA, 1 }" =>
            ["AAAA" DuplicateName];
        "Name (LIST, ResourceTemplate () { IRQNoFlags (AAAA) {1} IRQNoFlags (AAAA) {2} })" =>
            ["IRQNoFlags" DuplicateName];
        "Name (AAAA, ResourceTemplate () { IRQNoFlags (AAAA) {1} })" =>
            ["IRQNoFlags" DuplicateName];
        "External (AAAA) Name (LIST, ResourceTemplate () { IRQNoFlags (AAAA) {1} })" => ;
        "Name (LIST, ResourceTemplate () { IRQNoFlags (AAAA) {1} }) External (AAAA)" => ;
    }
}

#[test]
fn externals_agree_with_what_they_announce() {
    findings! {
        "External (MTH0, MethodObj, , {IntObj}) Method (MTH0, 2) {}" => ["MTH0" WrongArgumentCount];
        "Method (MTH0, 2) {} External (MTH0, MethodObj, , {IntObj, IntObj})" => ;
        "Method (MTH0, 2) {} External (MTH0, MethodObj)" => ;
        "Method (MTH0, 2) {} External (MTH0)" => ;
        "Method (MTH0) {} External (MTH0, IntObj)" => ["MTH0" WrongType];
        "Name (DATA, 1) External (DATA, MethodObj, , {IntObj})" => ["DATA" WrongType];
        "Name (DATA, 1) External (DATA, MethodObj)" => ["DATA" WrongType];
        "Name (DATA, 1) External (DATA)" => ;
        "External (MTH0, MethodObj, , {IntObj}) External (MTH0, MethodObj, , {})" =>
            ["MTH0" WrongArgumentCount];
        "External (MTH0, IntObj) External (MTH0, StrObj)" => ;
        "External (MTH0, MethodObj, , {IntObj, IntObj, IntObj, IntObj, IntObj, IntObj, IntObj, IntObj})
            Method (MAIN) {MTH0 (1, 2, 3, 4, 5, 6, 7)}" => ["MTH0" WrongArgumentCount];
        "External (MTH0) Debug = MTH0 External (MTH0, MethodObj, , {}) External (MTH0, IntObj)" => ;
        "External (MTH0) Debug = MTH0 External (MTH0, MethodObj, , {IntObj})" =>
            ["MTH0" WrongArgumentCount];
    }
}

#[test]
fn constants_are_demanded() {
    findings! {
        "Method (MINE) { Name (DATA, Local0) }" => ["Local0" NotConstant] ["Local0" MissingValue];
        "Name (DATA, 1) Name (MORE, DATA)" => ["DATA" NotConstant];
        "Method (MINE) { Local0 = Package () {Package () {Local0}} }" => ["Local0" NotConstant];
        "Name (DATA, 1) Name (LIST, Package () {DATA, DATA + 1})" => ["+" NotConstant];
        "Name (LIST, Package () {Revision, 1 + 2})" => ;
    }
}

#[test]
fn forbidden_constants_are_found() {
    findings! {
        "Name (DATA, Buffer (2) {}) CreateField (DATA, 0, 0, AAAA) CreateField (DATA, 0, 1, BBBB)" =>
            ["0" ValueOutOfRange];
        "Method (MINE, 1) { CreateField (Arg0, 1, SizeOf (Arg0), AAAA) }" => ;
        "Method (MINE, 1) { Divide (Arg0, 0, Local0, Local1) Arg0 /= 2 }" => ["0" ValueOutOfRange];
        "Method (MINE, 1) { Return (Arg0 % 0) }" => ["0" ValueOutOfRange];
        "Method (MINE, 1) { Return (0 % Arg0) }" => ;
        "Method (MINE) { Stall (100) Stall (101) Sleep (101) }" => ["101" ValueOutOfRange];
        "Method (MINE, 1) { Stall (Arg0) }" => ;
        "Method (MINE) { Local0 = FromBCD (0x90) Local0 = FromBCD (0x9A) }" => ["0x9A" ValueOutOfRange];
        "Method (MINE) { Local0 = ToBCD (9999999999999999) Local0 = ToBCD (10000000000000000) }" =>
            ["10000000000000000" ValueOutOfRange];
        "Method (MINE, 1) { Local0 = FromBCD (Arg0) Local0 = ToBCD (Arg0) }" => ;
        "Name (DATA, Package (2) {1, 2, 3}) Name (MORE, Package (3) {1, 2, 3, Package (0) {4}})" =>
            ["2" ValueOutOfRange]
            ["3" ValueOutOfRange]
            ["0" ValueOutOfRange];
        "Name (DATA, Package (4) {1, 2, 3}) Name (MORE, Package () {1, 2, 3})" => ;
        "Method (MINE, 1) { Local0 = Package (Arg0) {1, 2} Local1 = Package (1) {1, 2} }" =>
            ["1" ValueOutOfRange];
        "Method (MINE) {
            LoadTable (\"OEM1\", \"ABCDEF\", \"ABCDEFGH\", \"\\\\_SB.PCI0\", \"\\\\_SB.DATA\", 0)
        }" => ;
        "Device (DEV0) { Name (_ADR, 0) Name (SIGN, \"OEM1\") }
        Method (MINE) { LoadTable (\\DEV0.SIGN, ^DEV0.SIGN, \"\") }" => ;
        "Method (MINE) { LoadTable (\"OEM12\", \"ABCDEFG\", \"ABCDEFGHI\", \"\", \"\", 0) }" =>
            ["\"OEM12\"" ValueOutOfRange]
            ["\"ABCDEFG\"" ValueOutOfRange]
            ["\"ABCDEFGHI\"" ValueOutOfRange];
    }
}

#[test]
fn operands_and_destinations_are_checked() {
    findings! {
        "Name (DATA, 1) Method (MINE) { Acquire (DATA, 0xFFFF) }" => ["DATA" WrongType];
        "Event (BELL) Method (MINE) { Release (BELL) Signal (BELL) }" => ["BELL" WrongType];
        "Name (DATA, 1) Method (MINE) { DATA[0] = 1 }" => ["DATA" WrongType];
        "Name (DATA, 1) Method (MINE) { Debug = SizeOf (DATA) }" => ["DATA" WrongType];
        "Name (DATA, Package () {}) Method (MINE) { Debug = DATA + 1 }" => ["DATA" WrongType];
        "Name (DATA, Package () {}) Method (MINE) { If (DATA) { } }" => ["DATA" WrongType];
        "Mutex (LOCK) Method (MINE) { LOCK = 1 }" => ["LOCK" NotAssignable];
        "Mutex (LOCK) Method (MINE) { Debug = Add (1, 2, LOCK) }" => ["LOCK" NotAssignable];
        "Mutex (LOCK) Method (MINE) { CopyObject (1, LOCK) }" => ["LOCK" NotAssignable];
        "Method (MINE) { Debug = Add (1, 2, One) }" => ["One" NotAssignable];
        "Method (MINE) { Debug = Add (1, 2, Zero) }" => ;
        "Name (DATA, 1) Method (MINE) { Notify (DATA, 1) }" => ["DATA" WrongType];
        "Name (DATA, 1) Scope (DATA) { }" => ["DATA" WrongType];
        "Name (DATA, 1) Field (DATA) { AAAA, 1 }" => ["DATA" WrongType];
        "Name (DATA, 1) CreateByteField (DATA, 0, AAAA)" => ["DATA" WrongType];
        "Name (DATA, Buffer () {1}) CreateByteField (DATA, 0, AAAA) AAAA = 1" => ;
        "Method (MINE) { Local0 = Buffer () {1} Local0[0] = 2 Local0 += 5 }" => ;
    }
}

#[test]
fn problems_of_deep_terms_keep_their_places() {
    let depth = 20_000;
    let (open, close) = ("(".repeat(depth), ") [1] + 1".repeat(depth));
    let source = block(&format!(
        "Method (MINE, 1) {{ Return ({open}Arg0 + 1{close}) }}"
    ));
    let mut memory = used_memory(1 << 23);
    let program = Program::parse(&source, &(), &mut memory).unwrap();
    let mut places = Vec::new();
    for finding in program.inspect() {
        assert_eq!(finding.problem, Problem::WrongType);
        places.push(finding.position);
    }
    places.reverse();
    let signs = source.match_indices('+').map(|(position, _)| position);
    assert!(signs.take(depth).eq(places));
}

#[test]
fn terms_out_of_place_are_found() {
    findings! {
        "Return (1)" => ["Return" MisplacedTerm];
        "Method (MINE) { Continue }" => ["Continue" MisplacedBreak];
        "Method (MINE) { If (1) { } Debug = 1 Else { } }" => ["Else" MisplacedElse];
        "Method (MINE) { If (1) { } Else { } Else { } }" => ["Else" MisplacedElse];
    }
}

#[test]
fn unused_results_are_found() {
    findings! {
        "Name (DATA, 1) DATA" => ["DATA" UnusedResult];
        "Name (DATA, 1) Scope (\\_SB) {DATA}" => ["DATA" UnusedResult];
        "Method (MTH0) {} Scope (\\_SB) {MTH0}" => ;
        "Method (MINE) { 5 \"text\" Local0 Timer }" =>
            ["5" UnusedResult] ["\"text\"" UnusedResult] ["Local0" UnusedResult]
            ["Timer" UnusedResult];
        "Method (MINE) { Add (1, 2) Add (1, 2, Local0) }" => ["Add" UnusedResult];
        "Method (MINE) { 5 + Local1 = 3 Local0 = 5 + Local1 = 3 }" => ["+" UnusedResult];
        "Method (MINE) { Divide (1, 2) Divide (1, 2, Local0) Divide (1, 2, , Local0) }" =>
            ["Divide" UnusedResult];
        "Mutex (LOCK) Method (MINE) { Acquire (LOCK, 100) }" => ["Acquire" UnusedResult];
        "Mutex (LOCK) Method (MINE) { If (Acquire (LOCK, 100)) { } }" => ;
        "Event (BELL) Method (MINE) { Wait (BELL, 0) }" => ["Wait" UnusedResult];
        "Event (BELL) Method (MINE) { Local0 = 1 Wait (BELL, Local0++) }" => ;
        "OperationRegion (REGS, SystemIO, 0, 1) Field (REGS) { AAAA, 1 } AAAA" => ;
        "Method (MINE) { Local0 = 1 Local0++ CopyObject (1, Local1) MINE () Noop }" => ;
        "Method (MINE) { } Method (YOUR) { MINE }" => ;
        "External (MINE, MethodObj) External (YOUR) MINE YOUR" => ;
        "External (DATA, StrObj) DATA" => ["DATA" UnusedResult];
    }
}

#[test]
fn devices_are_identified_once() {
    findings! {
        "Device (DEV0) { }" => ["Device" WrongIdentity];
        "Device (DEV0) { Name (_ADR, 1) }" => ;
        "Device (DEV0) { Method (_HID) { Return (\"ACPI0001\") } }" => ;
        "Device (DEV0) { Name (_ADR, 1) Name (_HID, \"ACPI0001\") }" => ["Device" WrongIdentity];
        "Device (DEV0) { } Name (DEV0._ADR, 1)" => ;
        "Device (DEV0) { Name (_HID, \"PNP0A08\") }" => ;
        "Device (DEV0) { Name (_HID, \"*PNP0A0\") }" => ["\"" InvalidIdentifier];
        "Device (DEV0) { Name (_HID, \"PNP0A0\") }" => ["\"PNP0A0\"" InvalidIdentifier];
        "Device (DEV0) { Name (_HID, \"pnp0a08\") }" => ["\"pnp0a08\"" InvalidIdentifier];
        "Device (DEV0) { Name (_HID, \"80860F0A\") }" => ;
        "Device (DEV0) { Name (_HID, \"8080F0A\") }" => ["\"8080F0A\"" InvalidIdentifier];
        "Device (DEV0) { Name (_HID, \"ACPI00XY\") }" => ["\"ACPI00XY\"" InvalidIdentifier];
        "Device (DEV0) { Name (_HID, \"AB0A08\") }" => ["\"AB0A08\"" InvalidIdentifier];
        "Device (DEV0) { Name (_HID, \"ABCDE0A08\") }" => ["\"ABCDE0A08\"" InvalidIdentifier];
        "Device (DEV0) { Name (_HID, \"\") }" => ["\"\"" InvalidIdentifier];
        "Device (DEV0) { Name (_HID, \"0A08\") }" => ["\"0A08\"" InvalidIdentifier];
        "Device (DEV0) { Name (_HID, \"abCD0A08\") }" => ["\"abCD0A08\"" InvalidIdentifier];
        "Device (DEV0) { Name (_HID, \"A1B0A08\") }" => ["\"A1B0A08\"" InvalidIdentifier];
    }
}

#[test]
fn fields_respect_their_regions() {
    findings! {
        "OperationRegion (REGS, SystemIO, 0, 2) Field (REGS) { AAAA, 16 }" => ;
        "OperationRegion (REGS, SystemIO, 0, 2) Field (REGS) { AAAA, 16, , 8 }" => ;
        "OperationRegion (REGS, SystemIO, 0, 2) Field (REGS) { AAAA, 16, , 8, BBBB, 1, CCCC, 1 }" =>
            ["BBBB" OutsideRegion];
        "OperationRegion (REGS, SystemIO, 0, 2) Field (REGS) { AAAA, 17 }" =>
            ["AAAA" OutsideRegion];
        "OperationRegion (REGS, SystemIO, 0, Timer) Field (REGS) { AAAA, 17 }" => ;
        "OperationRegion (REGS, GeneralPurposeIo, 0, 1) Field (REGS, ByteAcc) { AAAA, 17 }" => ;
        "OperationRegion (REGS, EmbeddedControl, 0, 1) Field (REGS, WordAcc) { AAAA, 1 }" =>
            ["WordAcc" WrongAccess];
        "OperationRegion (REGS, EmbeddedControl, 0, 1) Field (REGS, ByteAcc) { AAAA, 1 }" => ;
        "OperationRegion (REGS, GenericSerialBus, 0, 1) Field (REGS, BufferAcc) { AAAA, 8 }" => ;
        "OperationRegion (REGS, SMBus, 0, 1) Field (REGS, ByteAcc) { AAAA, 8 }" =>
            ["ByteAcc" WrongAccess];
        "OperationRegion (REGS, SystemMemory, 0, 1) Field (REGS) { AAAA, 8 }
         BankField (REGS, AAAA, 1) { BBBB, 9 }" => ["BBBB" OutsideRegion];
    }
}

#[test]
fn resources_obey_the_specification() {
    findings! {
        "Name (_CRS, ResourceTemplate () {
            Interrupt (, Level, ActiveLow, Shared) {5, 6}
            WordBusNumber (, MinFixed, MaxFixed, , 0, 0, 0xFF, 0, 0x0100)
            GpioInt (Edge, ActiveHigh, Exclusive, PullUp, 0, \"GPIO\") {7}
            GpioIo (Shared, PullUp, 0, 0, , \"GPIO\") {7, 8}
            Register (PCC, 8, 0, 0x100, 9)
            IRQNoFlags () {}
            DMA (TypeB, NotBusMaster, Transfer8) {}
            DWordMemory (, , MinFixed, MaxFixed, , , 0, 0, 0, 0, 0)
        })" => ;
        "Name (_PRS, ResourceTemplate () {
            StartDependentFn (0, 2) {IO (Decode16, 1, 0, 1, 1)}
            StartDependentFn (3, 0) {FixedIO (0x0400, 1)}
            EndDependentFn ()
            Memory32 (, 2, 1, 1, 1)
            Interrupt (, Level, ActiveLow, Shared) {5, 6, 5}
            Interrupt (, Level, ActiveLow, Shared) {}
            DWordMemory (, , MinFixed, MaxNotFixed, , , 0, 0, 0xFF, 0, 0x0100)
            GpioInt (Edge, ActiveHigh, Exclusive, PullUp, 0, \"GPIO\") {7, 8}
            GpioIo (Shared, PullUp, 0, 0, , \"GPIO\") {}
            PinFunction (Shared, PullUp, 0, \"GPIO\") {}
            PinConfig (Shared, 0, 0, \"GPIO\") {}
            PinGroup (\"GROUP\") {}
            Register (SystemMemory, 8, 0, 0x100, 5)
        })" =>
            ["IO" WrongResource]
            ["StartDependentFn" WrongResource]
            ["FixedIO" WrongResource]
            ["Memory32" WrongResource]
            ["Interrupt" WrongResource]
            ["Interrupt" WrongResource]
            ["DWordMemory" WrongResource]
            ["GpioInt" WrongResource]
            ["GpioIo" WrongResource]
            ["PinFunction" WrongResource]
            ["PinConfig" WrongResource]
            ["PinGroup" WrongResource]
            ["Register" WrongResource];
        "Name (_PRS, ResourceTemplate () {FixedIO (1, 1) EndDependentFn ()})" =>
            ["EndDependentFn" MisplacedEnd];
        "Name (_PRS, ResourceTemplate () {
            StartDependentFn (0, 1) {}
            EndDependentFn ()
            StartDependentFn (0, 1) {}
            StartDependentFnNoPri () {FixedIO (1, 1)}
        })" => ["StartDependentFnNoPri" MissingEnd];
        "Name (AAAA, Buffer () {0x89, 0x02, 0x00, 0x01, 0x00, 0x79, 0x01})" => ;
        "Name (AAAA, Buffer () {0x89, 0x02, 0x00, 0x01, 0x00, 0x79, 0x00, 0x79, 0x00})" => ;
        "Name (AAAA, Buffer () {0x89, 0x02, 0x00, 0x01, 0x00, 0x79})" => ;
        "Name (AAAA, Buffer () {0x38, 0x01}) Name (BBBB, Buffer () {0x30, 0x79})" => ;
    }
}

#[test]
fn long_templates_are_judged_as_quickly_as_short_ones() {
    let descriptors = "FixedIO (1, 1) ".repeat(20_000);
    let source = format!(
        "DefinitionBlock (\"\", \"SSDT\", 2, \"\", \"\", 0) {{
            Name (AAAA, ResourceTemplate () {{{descriptors} EndDependentFn ()}})
        }}"
    );
    let mut memory = used_memory(1 << 24);
    let program = Program::parse(&source, &(), &mut memory).unwrap();
    let problems: Vec<_> = program.inspect().map(|finding| finding.problem).collect();
    assert_eq!(problems, [Problem::MisplacedEnd]);
}

#[test]
fn resources_in_machine_code_are_judged_in_place() {
    let judge = |bytes: &[u8]| -> Vec<_> {
        let table = seal(*b"SSDT", 2, &assemble(name("AAAA", Buffer(bytes))));
        let start = table.windows(bytes.len()).position(|part| part == bytes);
        let mut memory = used_memory(1 << 12);
        let program = Program::decode(&table, &(), &mut memory).unwrap();
        let findings = program.inspect();
        let place = |finding: Diagnostic| (finding.position - start.unwrap(), finding.problem);
        findings.map(place).collect()
    };
    let wrong = [0x22, 1, 0, 0x89, 2, 0, 1, 0, 0x89, 2, 0, 1, 0, 0x79, 0];
    assert_eq!(judge(&wrong), [(3, Problem::WrongResource)]);
    let endless = [0x22, 1, 0, 0x30, 0x22, 2, 0, 0x79, 0];
    assert_eq!(judge(&endless), [(3, Problem::MissingEnd)]);
    let ended = [0x22, 1, 0, 0x30, 0x38, 0x22, 2, 0, 0x38, 0x79, 0];
    assert_eq!(judge(&ended), [(8, Problem::MisplacedEnd)]);
    assert_eq!(judge(&ended[..8]), []);
}

#[test]
fn machine_code_is_judged_as_well() {
    let terms = (
        Operation::Break.of(()),
        Operation::Scope.of((path("\\_SB.PCI0"), Operation::Else.of(((),)))),
        give(1_u8),
    );
    let table = seal(*b"SSDT", 2, &assemble(terms));
    let mut memory = used_memory(1 << 12);
    let program = Program::decode(&table, &(), &mut memory).unwrap();
    let findings: Vec<_> = program.inspect().collect();
    let finding = |position, problem| Diagnostic { position, problem };
    assert_eq!(
        findings,
        [
            finding(36, Problem::MisplacedBreak),
            finding(39, Problem::UndefinedName),
            finding(49, Problem::MisplacedElse),
            finding(51, Problem::MisplacedTerm),
        ]
    );
}

#[test]
fn chaos_can_be_inspected() {
    for seed in 0..500 {
        let table = seal(*b"DSDT", 2, &Chaos::new(seed).code(80));
        let mut memory = used_memory(1 << 16);
        let Ok(program) = Program::decode(&table, &(), &mut memory) else {
            continue;
        };
        for diagnostic in program.inspect() {
            assert!((36..table.len()).contains(&diagnostic.position));
        }
    }
    let source = block("Name (AAAA, 1)");
    let mut memory = used_memory(1 << 12);
    let program = Program::parse(&source, &(), &mut memory).unwrap();
    assert_eq!(program.inspect().count(), 0);
}
