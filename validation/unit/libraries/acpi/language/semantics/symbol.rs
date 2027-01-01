// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that names are found in their scopes: deep ones, aliases and very many.

use acpi::language::document::diagnostic::Problem;
use acpi::language::document::program::Program;

use crate::{Laboratory, block, findings, inspect, translate, used_memory, write};

#[test]
fn some_names_are_known_from_the_start() {
    findings! {
        "Scope (_GPE) {} Scope (_PR) {} Scope (_SB) {} Scope (_SI) {} Scope (_TZ) {}
            Acquire (_GL, 0xFFFF) Debug = _OS Debug = _REV Debug = _OSI (\"\")" => ;
        "Scope (_GPE.AAAA) {} Debug = _OSX" =>
            ["_GPE.AAAA" UndefinedName] ["_OSX" UndefinedName];
    }
    for name in ["_GPE", "_PR", "_SB", "_SI", "_TZ", "_GL", "_OS", "_REV"] {
        let found = inspect(&format!("Name (\\{name}, 1)"));
        let word = format!("\\{name}");
        assert!(found.contains(&(word, Problem::DuplicateName)), "{name}");
    }
    assert_eq!(
        translate(&block("Debug = _OSI (1, 2)"))
            .unwrap_err()
            .problem,
        Problem::WrongArgumentCount
    );
}

#[test]
fn deep_scopes_are_followed_and_too_deep_ones_refused() {
    let nest = |depth: usize| {
        let open: String = (0..depth).map(|_| "Device (DEEP) {").collect();
        let close = "}".repeat(depth);
        format!(
            "DefinitionBlock (\"\", \"SSDT\", 2, \"\", \"\", 1) {{ {open} Name (LEAF, 1) {close} }}"
        )
    };
    assert!(translate(&nest(254)).is_ok());
    for depth in [255, 256, 300] {
        let problem = translate(&nest(depth)).unwrap_err().problem;
        assert_eq!(problem, Problem::NestedTooDeeply);
    }
}

#[test]
fn aliases_lead_to_their_original() {
    findings! {
        "ThermalZone (DEV0) {ThermalZone (DEV1) {Name (INNR, 1)}}
            Alias (DEV0.DEV1, SHOR)
            Debug = SHOR.INNR" => ;
        "ThermalZone (OUTR) {Name (INNR, 1)}
            ThermalZone (DEV0) {Alias (OUTR, SHOR) Debug = SHOR.INNR}" => ;
        "ThermalZone (DEV0) {Name (INNR, 1)}
            Alias (DEV0, SHOR)
            Alias (SHOR, LAST)
            Scope (LAST) {Debug = INNR Name (NEWS, 1)}
            Debug = DEV0.NEWS" => ;
        "ThermalZone (DEV0) {} Alias (DEV0, SHOR) Debug = SHOR.INNR" => ["SHOR.INNR" UndefinedName];
        "Alias (GONE, SHOR) Debug = SHOR" => ["GONE" UndefinedName];
        "Name (AAAA, 1) Name (BBBB, 2) Alias (AAAA, SAME) Alias (BBBB, SAME)
            Alias (AAAA, AAAA)" => ["SAME" DuplicateName] ["AAAA" DuplicateName];
        "External (AAAA) Alias (AAAA, SAME) Name (SAME, 1)" => ["SAME" DuplicateName];
    }
}

#[test]
fn scopes_open_the_nearest_name() {
    findings! {
        "ThermalZone (AAAA) {Name (ONEE, 1)}
            ThermalZone (BBBB) {Scope (AAAA) {Debug = ONEE}}" => ;
        "ThermalZone (AAAA) {Name (ONEE, 1)}
            ThermalZone (BBBB) {ThermalZone (CCCC) {Scope (^^AAAA) {Debug = ONEE}}}" => ;
        "ThermalZone (AAAA) {Name (ONEE, 1)}
            ThermalZone (BBBB) {ThermalZone (AAAA) {} Scope (AAAA) {Debug = ONEE}}" => ["ONEE" UndefinedName];
    }
}

#[test]
fn machine_code_calls_what_surrounds_it() {
    let terms = "Method (MTH0, 1) {} Device (DEV0) {Method (MTH1, 2) {}}";
    let mut laboratory = Laboratory::from_source(terms);
    let (machine, _) = laboratory.boot();
    for source in [
        "Name (\\MTH0.INNR, 1) Method (MAIN) {MTH0 (5)}",
        "External (MTH0, MethodObj) Method (MAIN) {MTH0 (5)}",
        "Alias (\\DEV0.MTH1, SHOR) Method (MAIN) {SHOR (1, 2)}",
        "Alias (\\DEV0, SHOR) Method (MAIN) {\\SHOR.MTH1 (1, 2)}",
        "Alias (\\DEV0, SHOR) Scope (SHOR) {MTH1 (1, 2)}",
    ] {
        let source = block(source);
        let mut memory = used_memory(1 << 14);
        let program = Program::parse(&source, &machine, &mut memory).unwrap();
        assert!(
            !program
                .inspect()
                .any(|found| found.problem == Problem::UndefinedName),
            "{source}"
        );
        let table = write(&program);
        let mut memory = used_memory(1 << 14);
        let again = Program::decode(&table, &machine, &mut memory).unwrap();
        assert_eq!(again.to_string(), program.to_string());
    }
    let wrong = block("Alias (\\DEV0.MTH1, SHOR) SHOR (1)");
    let mut memory = used_memory(1 << 14);
    let program = Program::parse(&wrong, &machine, &mut memory);
    assert_eq!(program.unwrap_err().problem, Problem::WrongArgumentCount);
}

#[test]
fn many_names_cost_little_each() {
    let names = (0..20_000_u32).map(|number| {
        let letter = char::from(b'A' + u8::try_from(number / 1000).unwrap());
        format!("{letter}{:03}", number % 1000)
    });
    let declarations = names.clone().map(|name| format!("Name ({name}, 1)\n"));
    let uses = names.map(|name| format!("{name} = 2\n"));
    let source = block(&format!(
        "Method (MAIN) {{{}}} {}",
        uses.collect::<String>(),
        declarations.collect::<String>()
    ));
    let mut memory = used_memory(1 << 23);
    let program = Program::parse(&source, &(), &mut memory).unwrap();
    assert_eq!(program.inspect().count(), 0);
}
