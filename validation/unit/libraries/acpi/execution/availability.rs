// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of address space availability: who hears about which space, when, and how often.

use std::collections::BTreeSet;
use std::mem::take;

use acpi::Machine;
use acpi::foundation::address::AddressSpace;
use acpi::machine::definition::Definition;
use acpi::machine::namespace::Node;
use acpi::machine::object::Object;
use acpi::machine::state::Limits;

use crate::machine::host::Simulator;
use crate::machine::namespace::colliding;
use crate::{
    Laboratory, Randomness, compile, locate, price_of, run_with, seal, used_memory, without_limits,
};

const HANDLER: &str = "Method (_REG, 2) {Debug = (Arg0 << 8) + Arg1}";

fn table(terms: &str) -> Vec<u8> {
    seal(*b"SSDT", 2, &compile(terms))
}

fn announcements(host: &mut Simulator) -> String {
    let entries = take(&mut host.journal);
    entries.join(" ").replace("debug ", "")
}

fn start(machine: &mut Machine<'_>, host: &mut Simulator) -> String {
    machine.initialize(host).unwrap();
    announcements(host)
}

#[test]
fn regions_are_announced_before_the_devices_start() {
    let mut laboratory = Laboratory::from_source(&format!(
        "Device (DEV0) {{
            OperationRegion (MEMO, SystemMemory, 0, 1)
            {HANDLER}
            Method (_INI) {{Debug = \"started\"}}
        }}
        Device (DEV1) {{OperationRegion (PORT, SystemIO, 0, 1) {HANDLER}}}
        Device (DEV2) {{OperationRegion (CONF, PCI_Config, 0, 1) {HANDLER}}}
        Device (DEV3) {{OperationRegion (EMBE, EmbeddedControl, 0, 1) {HANDLER}}}
        Device (DEV4) {{{HANDLER}}}
        Device (DEV5) {{Name (_BBN, 0) OperationRegion (CONF, PCI_Config, 0, 1) {HANDLER}}}"
    ));
    let (mut machine, host) = laboratory.boot();
    assert_eq!(start(&mut machine, host), "0x201 \"started\"");
    let [controller, orphan] = ["DEV3", "DEV4"].map(|name| locate(&machine, name));
    for (scope, is_available, expected) in [
        (controller, true, "0x301"),
        (controller, false, "0x300"),
        (Node::ROOT, true, "0x301"),
        (orphan, true, "0x301"),
    ] {
        let space = AddressSpace::EmbeddedController;
        machine.connect(host, scope, space, is_available).unwrap();
        assert_eq!(announcements(host), expected);
    }
}

#[test]
fn spaces_that_never_vanish_are_not_announced() {
    let spaces = [
        "SystemMemory",
        "SystemIO",
        "PCI_Config",
        "EmbeddedControl",
        "SMBus",
        "SystemCMOS",
        "PciBarTarget",
        "IPMI",
        "GeneralPurposeIo",
        "GenericSerialBus",
        "PCC",
        "PlatformRtMechanism",
        "FFixedHW",
        "0x80",
    ];
    let regions: String = (0..)
        .zip(spaces)
        .fold(String::new(), |regions, (index, space)| {
            regions + &format!("OperationRegion (R{index:03}, {space}, 1, 8) ")
        });
    let mut laboratory = Laboratory::from_source(&format!("Device (DEV0) {{{regions} {HANDLER}}}"));
    let (mut machine, host) = laboratory.boot();
    machine.initialize(host).unwrap();
    assert_eq!(host.journal, ["debug 0x201"]);
    host.journal.clear();
    let device = machine.find(Node::ROOT, "DEV0").unwrap();
    let task = machine.spawn_initialization().unwrap();
    assert_eq!(machine.run(host), None);
    assert_eq!(machine.outcome(task), Ok(Some(Object::Uninitialized)));
    host.journal.clear();
    for (space, scope) in [
        (AddressSpace::SystemMemory, device),
        (AddressSpace::SystemMemory, Node::ROOT),
        (AddressSpace::PlatformCommunicationsChannel, device),
        (AddressSpace::FixedHardware, device),
        (AddressSpace::FixedHardware, Node::ROOT),
        (AddressSpace::from(0x81), Node::ROOT),
        (AddressSpace::from(0x81), device),
    ] {
        machine.connect(host, scope, space, true).unwrap();
    }
    assert_eq!(
        host.journal,
        [
            "debug 0xA01",
            "debug 0x7F01",
            "debug 0x7F01",
            "debug 0x8101"
        ]
    );
}

#[test]
fn hosts_reach_handlers_directly() {
    let mut laboratory = Laboratory::from_source(&format!(
        "Device (DEV0) {{{HANDLER} Device (DEV1) {{{HANDLER}}}}}
        Device (DEV2) {{Name (_BBN, 0) {HANDLER}}}"
    ));
    let (mut machine, host) = laboratory.boot();
    assert_eq!(start(&mut machine, host), "");
    let [device, bus] = ["DEV0", "DEV2"].map(|name| locate(&machine, name));
    for (scope, space, expected) in [
        (device, AddressSpace::EmbeddedController, 1),
        (device, AddressSpace::PeripheralConfiguration, 1),
        (device, AddressSpace::SystemMemory, 0),
        (device, AddressSpace::SystemPort, 0),
        (bus, AddressSpace::EmbeddedController, 1),
        (bus, AddressSpace::PeripheralConfiguration, 0),
        (Node::ROOT, AddressSpace::EmbeddedController, 0),
    ] {
        machine.connect(host, scope, space, true).unwrap();
        assert_eq!(host.journal.len(), expected, "{space:?}");
        host.journal.clear();
    }
}

#[test]
fn looking_for_regions_costs_every_child() {
    let start = |children: usize| {
        let names = (0..children)
            .map(|index| format!("Name (N{index:03}, 0) "))
            .collect::<Vec<_>>()
            .concat();
        let terms = format!("Device (DEV0) {{{names} Method (_REG, 2) {{}}}}");
        price_of(&terms, |machine, host| {
            machine.initialize(host).unwrap_or_default();
        })
    };
    let difference = start(200) - start(100);
    assert!((500..=520).contains(&difference), "{difference}");
}

#[test]
fn regions_of_tables_are_declared_without_a_search() {
    let regions = (0..100)
        .map(|index| format!("OperationRegion (R{index:03}, SystemMemory, 0, 1) "))
        .collect::<Vec<_>>()
        .concat();
    let prices = [
        format!("{HANDLER} {regions}"),
        format!("{regions} {HANDLER}"),
    ]
    .map(|terms| {
        let table = listing(&format!("Device (DEV0) {{{terms}}}"));
        let terms = format!("Name (TABL, {table}) Method (WORK) {{Load (TABL)}}");
        price_of(&terms, |machine, host| {
            let _ = machine.call(host, Node::ROOT, "WORK", &[]);
        })
    });
    assert_eq!(prices[0], prices[1]);
}

#[test]
fn looking_for_handlers_and_connections_costs_their_chains() {
    let declare = |names: &[String]| {
        let names: Vec<_> = names
            .iter()
            .map(|name| format!("Name ({name}, 1)"))
            .collect();
        let terms = format!(
            "Device (DEV0) {{Method (_REG, 2) {{}}}}
            {}
            Method (HERE) {{OperationRegion (\\REGI, EmbeddedControl, 0, 1)}}
            Method (MAIN) {{OperationRegion (\\DEV0.REGI, EmbeddedControl, 0, 1)}}",
            names.join(" ")
        );
        ["HERE", "MAIN"].map(|name| {
            price_of(&terms, |machine, host| {
                without_limits(machine, |machine| {
                    let device = locate(machine, "DEV0");
                    let space = AddressSpace::EmbeddedController;
                    machine.connect(host, device, space, true).unwrap();
                    machine.initialize(host).unwrap();
                });
                let _ = machine.call(host, Node::ROOT, name, &[]);
            })
        })
    };
    let distinct: Vec<_> = (0..16).map(|number| format!("N{number:03}")).collect();
    let distinct = declare(&distinct);
    let handler = declare(&colliding("_REG", 16))[0] - distinct[0];
    let connection = declare(&colliding("DEV0", 16))[1] - distinct[1];
    assert!((12..=20).contains(&handler), "{handler}");
    assert!((28..=40).contains(&connection), "{connection}");
}

#[test]
fn looking_for_a_connection_costs_the_way_to_its_scope() {
    const DEPTH: usize = 100;
    let names: Vec<_> = (0..DEPTH).map(|level| format!("D{level:03}")).collect();
    let opening: Vec<_> = names
        .iter()
        .map(|name| format!("Device ({name}) {{"))
        .collect();
    let terms = format!(
        "{} Method (_REG, 2) {{}} Method (MAIN) {{OperationRegion (^REGI, SMBus, 0, 1)}} {}",
        opening.concat(),
        "}".repeat(DEPTH)
    );
    let call = |distance: usize| {
        price_of(&terms, |machine, host| {
            let scope = names[..DEPTH - distance].join(".");
            let method = locate(machine, &(names.join(".") + ".MAIN"));
            without_limits(machine, |machine| {
                let scope = locate(machine, &scope);
                let space = AddressSpace::SystemManagementBus;
                machine.connect(host, scope, space, true).unwrap();
                machine.initialize(host).unwrap();
            });
            let _ = machine.evaluate(host, method, &[]);
        })
    };
    let difference = call(90) - call(10);
    assert!((80..=90).contains(&difference), "{difference}");
}

#[test]
fn looking_for_those_concerned_costs_every_name_and_table() {
    let crowd = |count: usize| {
        let names: Vec<_> = (0..count)
            .map(|index| format!("Name (N{index:03}, 0)"))
            .collect();
        table(&names.join(" "))
    };
    let start = |tables: usize, names: usize, is_connected: bool| {
        let tables: Vec<_> = (0..tables)
            .map(|index| table(&format!("Name (T{index:03}, 0)")))
            .collect();
        let late = crowd(names);
        price_of("", |machine, host| {
            without_limits(machine, |machine| {
                for table in &tables {
                    machine.load(host, table).unwrap();
                }
                machine.initialize(host).unwrap();
                let space = AddressSpace::SystemManagementBus;
                machine
                    .connect(host, Node::ROOT, space, is_connected)
                    .unwrap();
                machine.load(host, &late).unwrap();
            });
            machine.initialize(host).unwrap_or_default();
        })
    };
    let search = |tables, names| start(tables, names, true) - start(tables, names, false);
    let names = search(1, 200) - search(1, 100);
    assert!((100..=110).contains(&names), "{names}");
    let tables = search(60, 1) - search(10, 1);
    assert!((50..=55).contains(&tables), "{tables}");
}

#[test]
fn announcements_that_lose_their_place_pay_for_finding_it() {
    let announce = |count: usize, body: &str| {
        let names: Vec<_> = (0..count)
            .map(|index| format!("Name (N{index:03}, 0)"))
            .collect();
        let terms = format!("Name (HAND, 0) {}", names.join(" "));
        let vanishing = table(&format!(
            "External (HAND)
            Device (DEV0) {{
                OperationRegion (REGI, SMBus, 0, 1)
                Method (_REG, 2) {{{body}}}
            }}"
        ));
        price_of(&terms, |machine, host| {
            without_limits(machine, |machine| {
                let handle = machine.load(host, &vanishing).unwrap();
                machine.load(host, &table("Name (LAST, 0)")).unwrap();
                machine.initialize(host).unwrap();
                machine.remove(locate(machine, "HAND")).unwrap();
                let handle = Object::Definition(handle);
                machine.define(Node::ROOT, "HAND", &handle).unwrap();
            });
            let space = AddressSpace::SystemManagementBus;
            machine
                .connect(host, Node::ROOT, space, true)
                .unwrap_or_default();
        })
    };
    let growth = |body| announce(200, body) - announce(100, body);
    let difference = growth("Unload (\\HAND)") - growth("");
    assert!((100..=110).contains(&difference), "{difference}");
}

#[test]
fn connections_are_told_when_a_table_starts() {
    let mut laboratory = Laboratory::from_source(&format!(
        "Scope (\\_SB) {{
            Method (_INI) {{Debug = 1}}
            Device (DEV0) {{
                OperationRegion (REG0, EmbeddedControl, 0, 1)
                OperationRegion (REG1, IPMI, 0, 1)
                OperationRegion (REG2, EmbeddedControl, 1, 1)
                OperationRegion (REG3, PCI_Config, 1, 1)
                {HANDLER}
                Method (_INI) {{Debug = 2}}
            }}
            Device (DEV1) {{OperationRegion (REG0, IPMI, 0, 1) {HANDLER}}}
        }}"
    ));
    let (mut machine, host) = laboratory.boot();
    let device = locate(&machine, "\\_SB.DEV0");
    let connect = |machine: &mut Machine<'_>, host: &mut Simulator, scope, space| {
        machine.connect(host, scope, space, true).unwrap();
        announcements(host)
    };
    for (scope, space) in [
        (device, AddressSpace::IntelligentPlatformManagement),
        (Node::ROOT, AddressSpace::EmbeddedController),
        (device, AddressSpace::IntelligentPlatformManagement),
    ] {
        assert_eq!(connect(&mut machine, host, scope, space), "");
    }
    assert_eq!(start(&mut machine, host), "0x1 0x201 0x701 0x301 0x2");
    assert_eq!(start(&mut machine, host), "");
    let extension = table(&format!(
        "External (\\_SB.DEV0, DeviceObj)
        Scope (\\_SB.DEV0) {{
            OperationRegion (REG4, EmbeddedControl, 2, 1)
            OperationRegion (REG5, SMBus, 0, 1)
            OperationRegion (REG6, 0x80, 0, 1)
        }}
        Device (\\_SB.DEV0.DEV2) {{
            {HANDLER}
            OperationRegion (REG0, IPMI, 0, 1)
            OperationRegion (REG1, 0x80, 0, 1)
        }}"
    ));
    machine.load(host, &extension).unwrap();
    let vendor = AddressSpace::from(0x80);
    assert_eq!(connect(&mut machine, host, Node::ROOT, vendor), "");
    assert_eq!(start(&mut machine, host), "0x701 0x8001 0x8001");
    assert_eq!(
        connect(&mut machine, host, Node::ROOT, vendor),
        "0x8001 0x8001"
    );
    assert_eq!(start(&mut machine, host), "");
    assert_eq!(host.faults, []);
}

fn listing(terms: &str) -> String {
    let bytes: Vec<_> = table(terms).iter().map(u8::to_string).collect();
    format!("Buffer () {{{}}}", bytes.join(", "))
}

fn handler(name: &str) -> String {
    format!(
        "Method (_REG, 2) {{
            Debug = Concatenate (\"{name} \", ToDecimalString (Arg0 * 10 + Arg1))
        }}"
    )
}

fn extension() -> String {
    let [first, second, third, fourth] = ["OLD1", "NEW0", "NEW1", "NEW2"].map(handler);
    listing(&format!(
        "External (\\OLD0, DeviceObj)
        External (\\OLD1, DeviceObj)
        External (\\OLD2, DeviceObj)
        Scope (\\OLD0) {{OperationRegion (REG0, EmbeddedControl, 0, 1)}}
        Scope (\\OLD1) {{{first}}}
        Scope (\\OLD2) {{OperationRegion (REG1, SMBus, 1, 1)}}
        Device (\\NEW0) {{
            OperationRegion (REG0, SMBus, 0, 1)
            OperationRegion (REG1, SystemMemory, 0, 1)
            {second}
            Method (_INI) {{Debug = \"started\"}}
            Device (NEW1) {{{third} OperationRegion (REG0, IPMI, 0, 1)}}
        }}
        Device (\\NEW2) {{{fourth}}}"
    ))
}

fn extensible(terms: &str) -> Laboratory {
    let [first, third] = ["OLD0", "OLD2"].map(handler);
    Laboratory::from_source(&format!(
        "Device (OLD0) {{{first}}}
        Device (OLD1) {{OperationRegion (REG0, SMBus, 0, 1)}}
        Device (OLD2) {{{third} OperationRegion (REG0, SMBus, 0, 1)}}
        Name (TABL, {})
        {terms}",
        extension()
    ))
}

#[test]
fn tables_loaded_by_a_method_hear_at_once() {
    let mut laboratory = extensible("Method (WORK) {Load (TABL) Debug = \"loaded\"}");
    let (mut machine, host) = laboratory.boot();
    let connect = |machine: &mut Machine<'_>, host: &mut Simulator, space, is_available| {
        machine
            .connect(host, Node::ROOT, space, is_available)
            .unwrap();
        announcements(host)
    };
    let work = |machine: &mut Machine<'_>, host: &mut Simulator| {
        machine.call(host, Node::ROOT, "WORK", &[]).unwrap();
        announcements(host)
    };
    let bus = AddressSpace::SystemManagementBus;
    connect(&mut machine, host, AddressSpace::EmbeddedController, true);
    connect(&mut machine, host, bus, true);
    assert_eq!(start(&mut machine, host), "\"OLD2 41\"");
    assert_eq!(
        work(&mut machine, host),
        "\"OLD0 31\" \"OLD1 41\" \"NEW0 41\" \"loaded\""
    );
    let message = AddressSpace::IntelligentPlatformManagement;
    assert_eq!(connect(&mut machine, host, message, true), "\"NEW1 71\"");
    assert_eq!(start(&mut machine, host), "\"started\"");
    assert_eq!(work(&mut machine, host), "\"loaded\"");
    assert_eq!(start(&mut machine, host), "");
    assert_eq!(
        connect(&mut machine, host, bus, false),
        "\"OLD1 40\" \"OLD2 40\" \"NEW0 40\""
    );
    assert_eq!(host.faults, []);
}

#[test]
fn every_table_of_a_method_hears_about_every_space() {
    let [first, second] = ["NEW0", "NEW1"].map(|name| {
        listing(&format!(
            "Device (\\{name}) {{{} OperationRegion (REGI, SMBus, 0, 1)}}",
            handler(name)
        ))
    });
    let mut laboratory = Laboratory::from_source(&format!(
        "Name (TAB0, {first})
        Name (TAB1, {second})
        Method (WORK) {{Load (TAB0) Load (TAB1)}}"
    ));
    let (mut machine, host) = laboratory.boot();
    let space = AddressSpace::SystemManagementBus;
    machine.connect(host, Node::ROOT, space, true).unwrap();
    assert_eq!(start(&mut machine, host), "");
    machine.call(host, Node::ROOT, "WORK", &[]).unwrap();
    assert_eq!(announcements(host), "\"NEW0 41\" \"NEW1 41\"");
}

#[test]
fn any_number_of_spaces_may_be_served() {
    let devices = ["DEV0", "DEV1", "DEV2", "DEV3"];
    let terms = devices.map(|name| format!("Device ({name}) {{{HANDLER}}}"));
    let mut laboratory = Laboratory::from_source(&terms.concat());
    let (mut machine, host) = laboratory.boot();
    for name in devices {
        let scope = locate(&machine, name);
        for space in 0x80..=0xFF_u8 {
            machine.connect(host, scope, space.into(), true).unwrap();
        }
    }
    assert_eq!(announcements(host), "");
    let told = start(&mut machine, host);
    let expected = devices.map(|_| (0x80..=0xFF).map(|space| format!("0x{space:X}01")));
    let expected: Vec<_> = expected.into_iter().flatten().collect();
    assert_eq!(told, expected.join(" "));
}

#[test]
fn tables_loaded_before_the_start_hear_with_the_others() {
    let mut laboratory = extensible("Load (TABL) Debug = \"loaded\"");
    let (mut machine, host) = laboratory.boot();
    assert_eq!(announcements(host), "\"loaded\"");
    let space = AddressSpace::SystemManagementBus;
    machine.connect(host, Node::ROOT, space, true).unwrap();
    assert_eq!(announcements(host), "");
    assert_eq!(
        start(&mut machine, host),
        "\"OLD1 41\" \"OLD2 41\" \"NEW0 41\" \"started\""
    );
    assert_eq!(host.faults, []);
}

#[test]
fn handlers_of_a_loaded_table_may_fail() {
    for (body, expected, definitions) in [
        ("Debug = 1 / 0", "Ok(\"loaded\")", 2),
        ("While (1) {}", "Err(OperationsExhausted)", 1),
    ] {
        let extension = listing(&format!(
            "Device (DEV0) {{
                OperationRegion (REGI, SMBus, 0, 1)
                Method (_REG, 2) {{{body}}}
            }}"
        ));
        let mut laboratory = Laboratory::from_source(&format!(
            "Name (TABL, {extension})
            Method (WORK) {{Load (TABL) Return (\"loaded\")}}"
        ));
        laboratory.limits = Some(Limits {
            operations: 50_000,
            ..Limits::default()
        });
        let (mut machine, host) = laboratory.boot();
        machine.initialize(host).unwrap();
        let space = AddressSpace::SystemManagementBus;
        machine.connect(host, Node::ROOT, space, true).unwrap();
        let outcome = machine.call(host, Node::ROOT, "WORK", &[]);
        assert_eq!(format!("{outcome:?}"), expected, "{body}");
        assert_eq!(host.faults.len(), 1, "{body}");
        assert_eq!(machine.definitions().count(), definitions, "{body}");
    }
}

#[test]
fn disconnected_spaces_are_forgotten() {
    let terms = |name: &str| {
        format!("Device ({name}) {{{HANDLER} OperationRegion (REGI, EmbeddedControl, 0, 1)}}")
    };
    let mut laboratory = Laboratory::from_source(&terms("DEV0"));
    let (mut machine, host) = laboratory.boot();
    let space = AddressSpace::EmbeddedController;
    machine.connect(host, Node::ROOT, space, true).unwrap();
    machine.connect(host, Node::ROOT, space, false).unwrap();
    assert_eq!(start(&mut machine, host), "");
    machine.connect(host, Node::ROOT, space, false).unwrap();
    assert_eq!(announcements(host), "0x300");
    machine.connect(host, Node::ROOT, space, true).unwrap();
    assert_eq!(announcements(host), "0x301");
    machine.load(host, &table(&terms("DEV1"))).unwrap();
    machine.connect(host, Node::ROOT, space, false).unwrap();
    assert_eq!(announcements(host), "0x300");
    assert_eq!(start(&mut machine, host), "");
}

#[test]
fn connections_end_with_their_scope() {
    let mut laboratory = Laboratory::from_source("");
    laboratory.memory = used_memory(1 << 13);
    let (mut machine, host) = laboratory.boot();
    let terms = format!(
        "Device (DEV0) {{
            {HANDLER} OperationRegion (REGI, EmbeddedControl, 0, 1)
            Device (DEV1) {{{HANDLER} OperationRegion (REGI, SMBus, 0, 1)}}
        }}"
    );
    let table = table(&terms);
    let spaces = [
        AddressSpace::EmbeddedController,
        AddressSpace::SystemManagementBus,
    ];
    for _ in 0..500 {
        let definition = machine.load(host, &table).unwrap();
        let scope = locate(&machine, "DEV0");
        for space in spaces {
            machine.connect(host, scope, space, true).unwrap();
        }
        assert_eq!(start(&mut machine, host), "0x301 0x401 0x401");
        machine.unload(host, definition).unwrap();
        let stale = machine.connect(host, scope, spaces[0], true);
        assert_eq!(stale, Err(acpi::Error::StaleHandle));
    }
    assert_eq!(host.faults, []);
}

#[test]
fn methods_hear_about_their_own_regions() {
    let terms = format!(
        "Device (DEV0) {{
            {HANDLER}
            Name (_BBN, 0)
            OperationRegion (REG0, SMBus, 0, 1)
        }}
        Method (OWN0, 2) {{
            {HANDLER}
            OperationRegion (REGI, EmbeddedControl, 0, 1)
            OperationRegion (REGJ, EmbeddedControl, 1, 1)
            OperationRegion (REGK, 0x80, 1, 1)
            OperationRegion (REGL, SystemMemory, 1, 1)
            OperationRegion (REGM, IPMI, 1, 1)
            Return (\"own\")
        }}
        Method (THEI) {{
            OperationRegion (\\DEV0.REGI, EmbeddedControl, 0, 1)
            OperationRegion (\\DEV0.REGJ, EmbeddedControl, 1, 1)
            OperationRegion (\\DEV0.REGK, SMBus, 1, 1)
            OperationRegion (\\DEV0.REGL, PCI_Config, 1, 1)
            OperationRegion (REGM, EmbeddedControl, 1, 1)
        }}"
    );
    let mut laboratory = Laboratory::from_source(&terms);
    let (mut machine, host) = laboratory.boot();
    let [own, their] = ["OWN0", "THEI"].map(|name| locate(&machine, name));
    let vendor = AddressSpace::from(0x80);
    for (scope, space) in [
        (Node::ROOT, AddressSpace::EmbeddedController),
        (Node::ROOT, AddressSpace::SystemManagementBus),
        (own, vendor),
        (their, AddressSpace::IntelligentPlatformManagement),
    ] {
        machine.connect(host, scope, space, true).unwrap();
    }
    let mut call = |method, host: &mut Simulator| {
        let answer = machine.evaluate(host, method, &[]).unwrap();
        (format!("{answer:?}"), announcements(host))
    };
    let answer = "\"own\"".to_owned();
    assert_eq!(call(own, host), (answer.clone(), "0x301 0x8001".to_owned()));
    assert_eq!(call(own, host), (answer, "0x301 0x8001".to_owned()));
    assert_eq!(call(their, host), ("0x0".to_owned(), String::new()));
    machine.initialize(host).unwrap();
    assert_eq!(announcements(host), "0x401");
    let waiting = table(
        "External (\\DEV0, DeviceObj)
        Scope (\\DEV0) {OperationRegion (WAIT, EmbeddedControl, 0, 1)}",
    );
    for expected in ["0x301", "0x301", ""] {
        machine.evaluate(host, their, &[]).unwrap();
        assert_eq!(announcements(host), expected);
        if machine.definitions().count() > 1 {
            machine.initialize(host).unwrap();
            announcements(host);
        }
        machine.load(host, &waiting).unwrap();
    }
    assert_eq!(host.faults, []);
}

#[test]
fn spaces_that_never_vanish_are_no_news_to_methods() {
    let mut laboratory = Laboratory::from_source(&format!(
        "Method (MAIN) {{
            {HANDLER}
            OperationRegion (MEMO, SystemMemory, 0, 1)
            OperationRegion (PORT, SystemIO, 0, 1)
        }}"
    ));
    let (mut machine, host) = laboratory.boot();
    for space in [AddressSpace::SystemMemory, AddressSpace::SystemPort] {
        machine.connect(host, Node::ROOT, space, true).unwrap();
    }
    machine.call(host, Node::ROOT, "MAIN", &[]).unwrap();
    assert_eq!(announcements(host), "");
}

#[test]
fn devices_hear_about_the_regions_of_their_own_start() {
    let mut laboratory = Laboratory::from_source(&format!(
        "Device (DEV0) {{
            {HANDLER}
            Method (_INI) {{
                OperationRegion (\\DEV0.REGI, EmbeddedControl, 0, 1)
                Debug = \"started\"
            }}
        }}
        Device (DEV1) {{
            {HANDLER}
            OperationRegion (REGI, EmbeddedControl, 0, 1)
            Method (_INI) {{
                OperationRegion (\\DEV1.REGJ, EmbeddedControl, 0, 1)
                Debug = \"no news\"
            }}
        }}"
    ));
    let (mut machine, host) = laboratory.boot();
    let space = AddressSpace::EmbeddedController;
    machine.connect(host, Node::ROOT, space, true).unwrap();
    assert_eq!(
        start(&mut machine, host),
        "0x301 0x301 \"started\" \"no news\""
    );
}

#[test]
fn failing_handlers_do_not_stop_the_method() {
    let terms = "Method (MAIN) {
            Method (_REG, 2) {Debug = 1 / 0}
            OperationRegion (REGI, EmbeddedControl, 0, 1)
            Debug = \"still running\"
            Return (Arg0)
        }";
    let mut laboratory = Laboratory::from_source(terms);
    let (mut machine, host) = laboratory.boot();
    let space = AddressSpace::EmbeddedController;
    machine.connect(host, Node::ROOT, space, true).unwrap();
    machine.call(host, Node::ROOT, "MAIN", &[]).unwrap();
    assert_eq!(announcements(host), "\"still running\"");
    assert_eq!(host.faults[0].error, acpi::Error::DivisionByZero);
    let body = "Name (_REG, 5) OperationRegion (REGI, PCI_Config, 0, 1) Return (ObjectType (REGI))";
    assert_eq!(run_with("", body), "0xA");
}

const SPACES: [(&str, u8); 4] = [
    ("PCI_Config", 2),
    ("EmbeddedControl", 3),
    ("SMBus", 4),
    ("IPMI", 7),
];

const SCOPES: [(&str, &[usize]); 4] = [
    ("\\", &[0, 1, 2, 3]),
    ("\\DEV0.", &[1, 2]),
    ("\\DEV0.DEV1.", &[2]),
    ("\\DEV2.", &[3]),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Progress {
    Waiting,
    Arriving,
    Settled,
}

struct Extension {
    definition: Definition,
    progress: Progress,
    scope: usize,
    space: Option<usize>,
    is_handling: bool,
}

struct Audience {
    extensions: Vec<Extension>,
    connections: BTreeSet<(usize, usize)>,
}

impl Audience {
    fn of_the_configuration_space() -> Self {
        Self {
            extensions: Vec::new(),
            connections: BTreeSet::from([(0, 0)]),
        }
    }

    fn handler(&self, scope: usize) -> Option<Progress> {
        let mut extensions = self.extensions.iter();
        let handler =
            extensions.find(|extension| extension.scope == scope && extension.is_handling);
        handler.map(|extension| extension.progress)
    }

    fn has_region(&self, scope: usize, space: usize, progress: Progress) -> bool {
        self.extensions.iter().any(|extension| {
            extension.scope == scope
                && extension.space == Some(space)
                && extension.progress == progress
        })
    }

    fn told(scope: usize, space: usize, is_available: bool) -> String {
        let number = SPACES[space].1 * 10 + u8::from(is_available);
        format!("debug \"H{scope} {number}\"")
    }

    fn connect(&mut self, root: usize, space: usize, is_available: bool) -> Vec<String> {
        if is_available {
            self.connections.insert((root, space));
        } else {
            self.connections.remove(&(root, space));
        }
        let scopes = SCOPES[root].1.iter().filter(|scope| {
            let is_direct = **scope == root && root != 0;
            self.handler(**scope) == Some(Progress::Settled)
                && (is_direct || self.has_region(**scope, space, Progress::Settled))
        });
        scopes
            .map(|scope| Self::told(*scope, space, is_available))
            .collect()
    }

    fn start(&mut self) -> Vec<String> {
        for extension in &mut self.extensions {
            if extension.progress == Progress::Waiting {
                extension.progress = Progress::Arriving;
            }
        }
        self.introduce()
    }

    fn introduce(&mut self) -> Vec<String> {
        let mut announcements = Vec::new();
        for &(root, space) in &self.connections {
            for &scope in SCOPES[root].1 {
                let is_direct = scope == root && root != 0;
                let is_known = self.has_region(scope, space, Progress::Settled);
                let is_new = self.has_region(scope, space, Progress::Arriving);
                let is_told = match self.handler(scope) {
                    Some(Progress::Arriving) => is_direct || is_known || is_new,
                    Some(Progress::Settled) => !is_direct && !is_known && is_new,
                    _ => false,
                };
                if is_told {
                    announcements.push(Self::told(scope, space, true));
                }
            }
        }
        for extension in &mut self.extensions {
            if extension.progress == Progress::Arriving {
                extension.progress = Progress::Settled;
            }
        }
        announcements
    }

    fn borrow(&self, scope: usize, space: usize) -> Vec<String> {
        let is_told = self.handler(scope) == Some(Progress::Settled)
            && !self.has_region(scope, space, Progress::Settled)
            && self
                .connections
                .iter()
                .any(|(root, served)| *served == space && SCOPES[*root].1.contains(&scope));
        let announcement = is_told.then(|| Self::told(scope, space, true));
        announcement.into_iter().collect()
    }
}

fn borrower(scope: usize, space: usize) -> String {
    format!("\\OWN{:X}", scope * SPACES.len() + space)
}

fn borrowers() -> String {
    let places =
        (0..SCOPES.len()).flat_map(|scope| (0..SPACES.len()).map(move |space| (scope, space)));
    let borrowers = places.map(|(scope, space)| {
        let (name, path, served) = (borrower(scope, space), SCOPES[scope].0, SPACES[space].0);
        format!("Method ({name}) {{OperationRegion ({path}TEMP, {served}, 0, 1)}}")
    });
    borrowers.collect()
}

fn load_by_statement(machine: &mut Machine<'_>, host: &mut Simulator, table: &[u8]) -> Definition {
    let content = Object::Buffer(table);
    let node = machine.define(Node::ROOT, "TABL", &content).unwrap();
    let answer = machine.call(host, Node::ROOT, "WORK", &[]);
    let Ok(Object::Definition(definition)) = answer else {
        panic!("{answer:?}");
    };
    machine.remove(node).unwrap();
    definition
}

#[test]
fn handlers_hear_exactly_about_what_changes_for_them() {
    let mut randomness = Randomness::new(29);
    let terms = format!(
        "Device (DEV0) {{Device (DEV1) {{}}}} Device (DEV2) {{}}
        External (TABL)
        Method (WORK) {{Name (HAND, 0) Load (TABL, HAND) Return (HAND)}}
        {}",
        borrowers()
    );
    for _ in 0..200 {
        let mut laboratory = Laboratory::from_source(&terms);
        let (mut machine, host) = laboratory.boot();
        let mut audience = Audience::of_the_configuration_space();
        let mut is_started = false;
        for step in 0..50 {
            let (scope, space) = (
                randomness.below(SCOPES.len()),
                randomness.below(SPACES.len()),
            );
            let mut expected = match randomness.below(9) {
                0 => {
                    machine.initialize(host).unwrap();
                    is_started = true;
                    audience.start()
                }
                1 | 2 => {
                    let is_available = randomness.below(3) > 0;
                    let node = locate(&machine, SCOPES[scope].0.trim_end_matches('.'));
                    let served = AddressSpace::from(SPACES[space].1);
                    machine.connect(host, node, served, is_available).unwrap();
                    audience.connect(scope, space, is_available)
                }
                3 => {
                    let method = locate(&machine, &borrower(scope, space));
                    machine.evaluate(host, method, &[]).unwrap();
                    audience.borrow(scope, space)
                }
                4 if !audience.extensions.is_empty() => {
                    let extension = randomness.below(audience.extensions.len());
                    let extension = audience.extensions.swap_remove(extension);
                    machine.unload(host, extension.definition).unwrap();
                    Vec::new()
                }
                choice => {
                    let is_handling = randomness.below(2) == 0 && audience.handler(scope).is_none();
                    let space = (randomness.below(4) > 0).then_some(space);
                    let path = SCOPES[scope].0;
                    let handler = if is_handling {
                        handler(&format!("H{scope}")).replace("_REG", &format!("{path}_REG"))
                    } else {
                        String::new()
                    };
                    let region = space.map_or_else(String::new, |space| {
                        let (space, _) = SPACES[space];
                        format!("OperationRegion ({path}R{step:03}, {space}, 0, 1)")
                    });
                    let borrowed = (
                        randomness.below(SCOPES.len()),
                        randomness.below(SPACES.len()),
                    );
                    let call = if randomness.below(3) == 0 {
                        borrower(borrowed.0, borrowed.1) + " ()"
                    } else {
                        String::new()
                    };
                    let table = table(&format!(
                        "{region} {handler} Name ({path}N{step:03}, 0) {call}"
                    ));
                    let mut expected = if call.is_empty() {
                        Vec::new()
                    } else {
                        audience.borrow(borrowed.0, borrowed.1)
                    };
                    let is_loaded_by_host = choice < 7;
                    let definition = if is_loaded_by_host {
                        machine.load(host, &table).unwrap()
                    } else {
                        load_by_statement(&mut machine, host, &table)
                    };
                    let is_introduced = is_started && !is_loaded_by_host;
                    audience.extensions.push(Extension {
                        definition,
                        progress: if is_introduced {
                            Progress::Arriving
                        } else {
                            Progress::Waiting
                        },
                        scope,
                        space,
                        is_handling,
                    });
                    expected.extend(audience.introduce());
                    expected
                }
            };
            expected.sort_unstable();
            host.journal.sort_unstable();
            assert_eq!(take(&mut host.journal), expected);
        }
        assert_eq!(host.faults, []);
    }
}
