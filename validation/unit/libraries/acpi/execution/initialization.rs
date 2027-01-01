// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the initialization walk: which methods run, their order and their failures.

use std::mem::take;

use acpi::bytecode::assembly::Term;
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token::Debug;
use acpi::foundation::address::AddressSpace;
use acpi::machine::namespace::Node;
use acpi::machine::object::Object;
use acpi::machine::state::Limits;
use acpi::{Error, Machine, Platform};

use crate::machine::host::Simulator;
use crate::{
    Laboratory, compile, device, give, method, name, price_of, seal, store, used_memory,
    without_limits,
};

fn speaker(name: &'static str, text: &'static str) -> impl Term {
    method(name, 0, store(text, Debug))
}

fn table(terms: &str) -> Vec<u8> {
    seal(*b"SSDT", 2, &compile(terms))
}

fn listing(terms: &str) -> String {
    let bytes: Vec<_> = table(terms).iter().map(u8::to_string).collect();
    format!("Buffer () {{{}}}", bytes.join(", "))
}

#[test]
fn devices_start_in_the_specified_order() {
    let mut laboratory = Laboratory::new((
        speaker("_INI", "root"),
        Operation::Scope.of((
            "\\_SB",
            (
                speaker("_INI", "system bus"),
                device(
                    "DEV0",
                    (
                        speaker("_INI", "plain"),
                        device("DEV1", speaker("_INI", "nested")),
                    ),
                ),
                device(
                    "DEV2",
                    (
                        name("_STA", 0_u64),
                        speaker("_INI", "absent"),
                        device("DEV3", speaker("_INI", "child of absent")),
                    ),
                ),
                device(
                    "DEV4",
                    (
                        method("_STA", 0, give(8_u64)),
                        speaker("_INI", "functioning only"),
                        device("DEV5", speaker("_INI", "child of functioning")),
                    ),
                ),
                device("DEV6", (name("_STA", 0xF_u64), speaker("_INI", "present"))),
                device("DEV7", (name("_STA", 1_u64), speaker("_INI", "disabled"))),
                device("DEV8", (name("_STA", 2_u64), speaker("_INI", "impossible"))),
            ),
        )),
    ));
    let (mut machine, host) = laboratory.boot();
    machine.initialize(host).unwrap();
    assert_eq!(
        host.journal,
        [
            "root",
            "system bus",
            "plain",
            "nested",
            "child of functioning",
            "present",
            "disabled"
        ]
        .map(|text| format!("debug \"{text}\""))
    );
    assert_eq!(host.faults, []);
}

#[test]
fn vanishing_devices_do_not_stop_the_walk() {
    let mut laboratory = Laboratory::from_source(
        "Name (HAND, 0)
        Method (KEEP, 1) {CopyObject (Arg0, HAND)}
        Device (DEV0) {Method (_INI) {Debug = \"first\"}}",
    );
    laboratory.memory = used_memory(1 << 14);
    let (mut machine, host) = laboratory.boot();
    let vanishing = table(
        "External (\\HAND)
        Device (DEV1) {
            Device (DEV2) {
                Method (_INI) {
                    Unload (\\HAND)
                    Local0 = 100
                    While (Local0--) {Local1 = Buffer (1000) {}}
                    Debug = \"vanished\"
                }
            }
            Device (DEV3) {Method (_INI) {Debug = \"never\"}}
        }
        Device (DEV4) {Method (_INI) {Debug = \"never\"}}",
    );
    let vanishing = Object::Definition(machine.load(host, &vanishing).unwrap());
    let last = table("Device (DEV5) {Method (_INI) {Debug = \"last\"}}");
    machine.load(host, &last).unwrap();
    machine
        .call(host, Node::ROOT, "KEEP", &[vanishing])
        .unwrap();
    machine.initialize(host).unwrap();
    host.journal.retain(|entry| entry.starts_with("debug"));
    assert_eq!(
        host.journal,
        ["first", "vanished", "last"].map(|text| format!("debug \"{text}\""))
    );
    assert_eq!(host.faults, []);
}

#[test]
fn failures_do_not_stop_the_walk() {
    let mut laboratory = Laboratory::new((
        method("_INI", 0, store(1_u64, "GONE")),
        device(
            "DEV0",
            method("_INI", 0, Operation::Divide.of((1_u64, 0_u64))),
        ),
        device(
            "DEV1",
            (
                method("_STA", 0, give("text")),
                speaker("_INI", "strange"),
                device("DEV2", speaker("_INI", "deep")),
            ),
        ),
        device(
            "DEV3",
            (
                method("_STA", 0, Operation::Divide.of((1_u64, 0_u64))),
                speaker("_INI", "unknown"),
            ),
        ),
        device("DEV4", speaker("_INI", "last")),
    ));
    let (mut machine, host) = laboratory.boot();
    machine.initialize(host).unwrap();
    assert_eq!(host.journal, ["debug \"last\""]);
    assert_eq!(host.faults.len(), 3);
}

#[test]
fn initialization_shares_one_budget() {
    let forever = || method("_INI", 0, Operation::While.of((1_u64, ())));
    let mut laboratory = Laboratory::new((device("DEV0", forever()), device("DEV1", forever())));
    laboratory.limits = Some(Limits {
        operations: 10_000,
        ..Limits::default()
    });
    let (mut machine, host) = laboratory.boot();
    assert_eq!(machine.initialize(host), Err(Error::OperationsExhausted));
    assert_eq!(host.faults.len(), 1);
}

#[test]
fn only_devices_have_a_status() {
    let mut laboratory = Laboratory::from_source(
        "Device (DEV0) {
            Method (_STA) {Return (15)}
            Method (_INI) {Debug = \"present\"}
        }
        Device (DEV1) {
            Method (_STA) {Return (1 / 0)}
            Method (_INI) {Debug = \"unknown\"}
        }
        PowerResource (PWR0, 0, 0) {
            Method (_STA) {Debug = \"power\" Return (1)}
            Method (_INI) {Debug = \"started power\"}
        }
        ThermalZone (THRM) {Method (_INI) {Debug = \"thermal zone\"}}
        Processor (CPU0, 0, 0, 0) {Method (_INI) {Debug = \"processor\"}}
        Method (_STA) {Debug = \"root\" Return (0)}",
    );
    let (mut machine, host) = laboratory.boot();
    machine.initialize(host).unwrap();
    assert_eq!(
        host.journal,
        [
            "debug \"present\"",
            "debug \"thermal zone\"",
            "debug \"processor\""
        ]
    );
    assert_eq!(host.faults.len(), 1);
}

#[test]
fn devices_that_cannot_answer_keep_their_children() {
    let mut laboratory = Laboratory::from_source(
        "External (GONE, MethodObj)
        Device (DEV0) {Name (_STA, 0) Device (DEV1) {Method (_INI) {Debug = 1}}}
        Device (DEV2) {
            Method (_STA) {GONE () Return (0)}
            Method (_INI) {Debug = 2}
            Device (DEV3) {Method (_INI) {Debug = 3}}
        }",
    );
    let (mut machine, host) = laboratory.boot();
    machine.initialize(host).unwrap();
    assert_eq!(host.journal, ["debug 0x3"]);
}

#[test]
fn every_table_starts_once() {
    let mut laboratory = Laboratory::from_source(
        "Method (_INI) {Debug = 1}
        Device (DEV0) {
            Method (_STA) {Debug = 2 Return (15)}
            Method (_INI) {Debug = 3}
            Device (DEV1) {Method (_STA) {Debug = 4 Return (15)}}
        }
        Device (DEV2) {Name (_STA, 0)}
        Device (DEV5) {Method (_STA) {Debug = 5 Return (15)}}",
    );
    let (mut machine, host) = laboratory.boot();
    let start = |machine: &mut Machine<'_>, host: &mut Simulator| {
        machine.initialize(host).unwrap();
        take(&mut host.journal).join(" ").replace("debug ", "")
    };
    assert_eq!(start(&mut machine, host), "0x1 0x2 0x3 0x4 0x5");
    assert_eq!(start(&mut machine, host), "");
    let extension = table(
        "External (DEV0, DeviceObj)
        External (DEV2, DeviceObj)
        External (DEV5, DeviceObj)
        Scope (DEV0) {Device (DEV3) {Method (_INI) {Debug = 6}}}
        Scope (DEV2) {Device (DEV4) {Method (_INI) {Debug = 7}}}
        Scope (DEV5) {Method (_INI) {Debug = 8}}
        Scope (\\_SB) {Method (_INI) {Debug = 9}}",
    );
    let extension = machine.load(host, &extension).unwrap();
    assert_eq!(start(&mut machine, host), "0x9 0x2 0x6 0x5 0x8");
    assert_eq!(start(&mut machine, host), "");
    machine.unload(host, extension).unwrap();
    assert_eq!(start(&mut machine, host), "");
    assert_eq!(host.faults, []);
}

#[test]
fn devices_that_appear_later_stay_unprepared() {
    let mut laboratory = Laboratory::from_source(
        "Name (STAT, 0)
        Device (DEV0) {
            Method (_STA) {Return (STAT)}
            Method (_INI) {Debug = \"never\"}
            Device (DEV1) {Method (_INI) {Debug = \"never\"}}
        }",
    );
    let (mut machine, host) = laboratory.boot();
    machine.initialize(host).unwrap();
    let status = machine.find(Node::ROOT, "STAT").unwrap();
    machine.write(host, status, &Object::Integer(15)).unwrap();
    machine.initialize(host).unwrap();
    assert_eq!(host.journal, Vec::<String>::new());
}

#[test]
fn tables_loaded_by_the_walk_start_with_it() {
    let loading = |device: &str, body: &str, terms: &str| {
        format!(
            "Name ({device}, {}) Device (D{device}) {{Method (_INI) {{Load ({device}) {body}}}}}",
            listing(terms)
        )
    };
    let last = "Device (LAST) {Method (_INI) {Debug = \"third\"}}";
    let middle = loading("TB1", "Debug = \"second\"", last);
    let first = loading("TB0", "Debug = \"first\"", &middle);
    let more = listing("Device (MORE) {Method (_INI) {Debug = \"fourth\"}}");
    let mut laboratory = Laboratory::from_source(&format!(
        "{first} Name (TB2, {more}) Method (METH) {{Load (TB2)}}"
    ));
    let (mut machine, host) = laboratory.boot();
    machine.initialize(host).unwrap();
    host.journal.retain(|entry| entry.starts_with("debug"));
    assert_eq!(
        take(&mut host.journal),
        ["first", "second", "third"].map(|text| format!("debug \"{text}\""))
    );
    machine.call(host, Node::ROOT, "METH", &[]).unwrap();
    assert_eq!(take(&mut host.journal), Vec::<String>::new());
    machine.initialize(host).unwrap();
    assert_eq!(host.journal, ["debug \"fourth\""]);
    assert_eq!(host.faults, []);
}

#[test]
fn tables_loaded_by_the_first_walk_hear_at_once() {
    let guest = listing(
        "Device (DEV1) {
            OperationRegion (REGI, EmbeddedControl, 0, 1)
            Method (_REG, 2) {Debug = Arg0}
        }",
    );
    let mut laboratory = Laboratory::from_source(&format!(
        "Name (DATA, {guest}) Device (DEV0) {{Method (_INI) {{Load (DATA) Debug = \"loaded\"}}}}"
    ));
    let (mut machine, host) = laboratory.boot();
    let space = AddressSpace::EmbeddedController;
    machine.connect(host, Node::ROOT, space, true).unwrap();
    machine.initialize(host).unwrap();
    assert_eq!(host.journal, ["debug 0x3", "debug \"loaded\""]);
}

#[test]
fn interrupted_walks_start_again() {
    let mut laboratory = Laboratory::from_source(
        "Name (WORK, 5000)
        Method (_INI) {Debug = \"root\"}
        Device (DEV0) {Method (_INI) {Local0 = WORK While (Local0--) {} Debug = \"device\"}}",
    );
    laboratory.limits = Some(Limits {
        operations: 10_000,
        ..Limits::default()
    });
    let (mut machine, host) = laboratory.boot();
    assert_eq!(machine.initialize(host), Err(Error::OperationsExhausted));
    assert_eq!(take(&mut host.journal), ["debug \"root\""]);
    machine.set_limits(Limits::default());
    machine.initialize(host).unwrap();
    assert_eq!(
        take(&mut host.journal),
        ["debug \"root\"", "debug \"device\""]
    );
    machine.initialize(host).unwrap();
    assert_eq!(host.journal, Vec::<String>::new());
}

#[test]
fn walks_wait_for_each_other() {
    let boot = || {
        Laboratory::from_source("Device (DEV0) {Method (_INI) {Debug = 1 Sleep (10) Debug = 2}}")
    };
    let mut laboratory = boot();
    let (mut machine, host) = laboratory.boot();
    let tasks = [(); 3].map(|()| machine.spawn_initialization().unwrap());
    while let Some(time) = machine.run(host) {
        host.idle(time);
    }
    assert_eq!(host.journal, ["debug 0x1", "debug 0x2"]);
    for task in tasks {
        assert_eq!(machine.outcome(task), Ok(Some(Object::Uninitialized)));
    }
    let mut laboratory = boot();
    let (mut machine, host) = laboratory.boot();
    let [first, second] = [(); 2].map(|()| machine.spawn_initialization().unwrap());
    machine.run(host);
    machine.dismiss(host, first).unwrap();
    machine.complete(host, second).unwrap();
    assert_eq!(host.journal, ["debug 0x1", "debug 0x1", "debug 0x2"]);
    assert_eq!(host.faults.len(), 1);
    let mut laboratory = boot();
    let (mut machine, host) = laboratory.boot();
    let [first, second] = [(); 2].map(|()| machine.spawn_initialization().unwrap());
    machine.run(host);
    machine.dismiss(host, second).unwrap();
    machine.complete(host, first).unwrap();
    machine.initialize(host).unwrap();
    assert_eq!(host.journal, ["debug 0x1", "debug 0x2"]);
}

#[test]
fn tables_that_arrive_during_the_walk_start_after_it() {
    let late = |name: &str| {
        table(&format!(
            "Device ({name}) {{
                OperationRegion (REG0, EmbeddedControl, 0, 1)
                OperationRegion (REG1, SMBus, 0, 1)
                Method (_REG, 2) {{Debug = Arg0}}
                Method (_INI) {{Sleep (10) Debug = \"{name}\"}}
            }}"
        ))
    };
    let mut laboratory = Laboratory::from_source("Method (_INI) {Sleep (10) Debug = \"root\"}");
    let (mut machine, host) = laboratory.boot();
    for space in [
        AddressSpace::EmbeddedController,
        AddressSpace::SystemManagementBus,
    ] {
        machine.connect(host, Node::ROOT, space, true).unwrap();
    }
    let start = machine.spawn_initialization().unwrap();
    let mut arrivals = ["DEV0", "DEV1", "DEV2"].map(late).into_iter();
    while let Some(time) = machine.run(host) {
        if let Some(table) = arrivals.next() {
            machine.load(host, &table).unwrap();
        }
        host.idle(time);
    }
    assert_eq!(machine.outcome(start), Ok(Some(Object::Uninitialized)));
    host.journal.retain(|entry| entry.starts_with("debug"));
    let told = ["0x3", "0x4"];
    let expected = [
        &["\"root\""][..],
        &told,
        &["\"DEV0\""],
        &told,
        &["\"DEV1\""],
        &told,
        &["\"DEV2\""],
    ];
    let expected = expected.concat().join(" ");
    assert_eq!(host.journal.join(" ").replace("debug ", ""), expected);
}

#[test]
fn looking_for_newcomers_costs_every_name() {
    let late = table("Device (DEV1) {}");
    let start = |count: usize| {
        let names: Vec<_> = (0..count)
            .map(|index| format!("Name (N{index:03}, 0)"))
            .collect();
        let terms = format!("Device (DEV0) {{{}}}", names.join(" "));
        price_of(&terms, |machine, host| {
            without_limits(machine, |machine| {
                machine.initialize(host).unwrap();
                machine.load(host, &late).unwrap();
            });
            machine.initialize(host).unwrap_or_default();
        })
    };
    let difference = start(200) - start(100);
    assert!((100..=120).contains(&difference), "{difference}");
}
