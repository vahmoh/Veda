// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the registry of loaded definition blocks.

use acpi::bytecode::token::Token::Debug;
use acpi::foundation::error::Error;
use acpi::machine::namespace::Node;
use acpi::machine::object::Object;
use acpi::machine::state::Machine;

use crate::machine::host::Simulator;
use crate::{
    Laboratory, assemble, compile, name, price_of, price_of_unloading, seal, store, used_memory,
    without_limits,
};

#[test]
fn loaded_tables_can_be_listed_and_read_back() {
    let mut laboratory = Laboratory::new(name("NUM0", 1_u64));
    let (mut machine, host) = laboratory.boot();
    let tables =
        ["NUM1", "NUM2", "NUM3"].map(|text| seal(*b"SSDT", 2, &assemble(name(text, 1_u64))));
    let handles = tables
        .each_ref()
        .map(|table| machine.load(host, table).unwrap());
    let listed: Vec<_> = machine.definitions().collect();
    assert_eq!(listed[1..], handles);
    for (handle, table) in handles.iter().zip(&tables) {
        assert_eq!(machine.table(*handle).unwrap(), table);
    }
    machine.unload(host, handles[1]).unwrap();
    assert_eq!(machine.table(handles[1]), Err(Error::StaleHandle));
    assert_eq!(machine.definitions().count(), 3);
    machine.unload(host, handles[0]).unwrap();
    machine.unload(host, handles[2]).unwrap();
    assert_eq!(machine.definitions().count(), 1);
    assert_eq!(host.faults, []);
}

#[test]
fn nodes_know_the_table_they_come_from() {
    let mut laboratory = Laboratory::from_source(
        "Device (DEV0) {Name (NUMB, 1)}
        Method (WAIT) {Name (TEMP, 1) Sleep (10)}",
    );
    let (mut machine, host) = laboratory.boot();
    let extension = compile("External (DEV0, DeviceObj) Name (DEV0.MORE, 1)");
    let first = machine.definitions().next().unwrap();
    let second = machine.load(host, &seal(*b"SSDT", 2, &extension)).unwrap();
    let waiting = machine.find(Node::ROOT, "WAIT").unwrap();
    machine.spawn(waiting, &[]).unwrap();
    machine.run(host);
    machine
        .define(Node::ROOT, "HOST", &Object::Integer(1))
        .unwrap();
    for (path, origin) in [
        ("DEV0", Some(first)),
        ("DEV0.NUMB", Some(first)),
        ("DEV0.MORE", Some(second)),
        ("WAIT.TEMP", None),
        ("HOST", None),
        ("\\_SB", None),
        ("\\", None),
    ] {
        let node = machine.find(Node::ROOT, path).unwrap();
        assert_eq!(machine.origin(node), Ok(origin), "{path}");
    }
    let removed = machine.find(Node::ROOT, "DEV0.MORE").unwrap();
    machine.unload(host, second).unwrap();
    assert_eq!(machine.origin(removed), Err(Error::StaleHandle));
}

#[test]
fn the_registry_starts_empty_whatever_happened_before() {
    let mut memory = used_memory(1 << 16);
    let mut machine = Machine::new(&mut memory).unwrap();
    for number in 0..100 {
        machine
            .define(Node::ROOT, &format!("N{number}"), &Object::Integer(number))
            .unwrap();
    }
    machine.compact();
    machine
        .define(
            Node::ROOT,
            "LAST",
            &Object::from("reuse the first block of the memory"),
        )
        .unwrap();
    let mut laboratory = Laboratory::new(());
    let table = seal(*b"DSDT", 2, &assemble(name("NUMB", 1_u64)));
    let handle = machine.load(&mut laboratory.host, &table).unwrap();
    assert_eq!(machine.definitions().collect::<Vec<_>>(), [handle]);
}

#[test]
fn a_new_table_does_not_inherit_the_handle_of_another() {
    let mut laboratory = Laboratory::new(());
    laboratory.memory = used_memory(1 << 15);
    let (mut machine, host) = laboratory.boot();
    let table = seal(*b"SSDT", 2, &assemble(name("NUMB", 1_u64)));
    let mut previous = Vec::new();
    for _ in 0..200 {
        let handle = machine.load(host, &table).unwrap();
        assert!(!previous.contains(&handle));
        previous.push(handle);
        for old in previous.iter().rev().skip(1).take(3) {
            assert_eq!(machine.table(*old), Err(Error::StaleHandle));
            assert_eq!(machine.unload(host, *old), Err(Error::StaleHandle));
        }
        machine.unload(host, handle).unwrap();
        machine.compact();
    }
}

#[test]
fn tables_are_recognized_wherever_their_scope_lies() {
    let devices: Vec<_> = (0..16)
        .map(|index| {
            let size = index * 16 + 1;
            format!("Device (DEV{index:X}) {{Name (DATA, Buffer ({size}) {{}})}}")
        })
        .collect();
    let mut laboratory = Laboratory::from_source(&format!(
        "{} Method (MAIN, 1) {{LoadTable (\"SSDT\", \"\", \"\", Concatenate (\"DEV\", Arg0))}}",
        devices.concat()
    ));
    let guest = seal(*b"SSDT", 2, &compile("Method (_INI) {Debug = \"started\"}"));
    laboratory.host.store(0x2000, &guest);
    let length = u32::try_from(guest.len()).unwrap();
    let entry = ("SSDT".to_owned(), 0x2000, length);
    laboratory.host.tables.push(entry);
    let (mut machine, host) = laboratory.boot();
    for _ in 0..3 {
        for index in 0..16 {
            let name = format!("{index:X}");
            let arguments = [Object::from(name.as_str())];
            machine.call(host, Node::ROOT, "MAIN", &arguments).unwrap();
        }
        assert_eq!(machine.definitions().count(), 17);
        machine.initialize(host).unwrap();
    }
    assert_eq!(host.journal, ["debug \"started\""; 16]);
    assert_eq!(host.faults, []);
}

#[test]
fn tables_are_recognized_whatever_they_went_through() {
    let mut laboratory = Laboratory::from_source(
        "Name (MORE, Buffer (0) {}) Method (WORK, 1) {CopyObject (Arg0, MORE) Load (MORE)}",
    );
    let (mut machine, host) = laboratory.boot();
    let table = seal(
        *b"SSDT",
        2,
        &compile("Device (DEV0) {Method (_INI) {Sleep (10)}}"),
    );
    let handle = machine.load(host, &table).unwrap();
    let mut others = (0..).map(|index| {
        let content = assemble(name(&format!("N{index:03}"), 1_u64));
        seal(*b"SSDT", 2, &content)
    });
    let mut assert_recognized = |machine: &mut Machine<'_>, host: &mut Simulator| {
        let other = others.next().unwrap();
        let arguments = [Object::Buffer(&other)];
        machine.call(host, Node::ROOT, "WORK", &arguments).unwrap();
        assert_eq!(machine.load(host, &table), Ok(handle));
    };
    assert_recognized(&mut machine, host);
    let starts = [(); 2].map(|()| machine.spawn_initialization().unwrap());
    machine.run(host);
    assert_recognized(&mut machine, host);
    for start in starts {
        machine.dismiss(host, start).unwrap();
        assert_recognized(&mut machine, host);
    }
    machine.initialize(host).unwrap();
    assert_recognized(&mut machine, host);
    machine.initialize(host).unwrap();
    assert_recognized(&mut machine, host);
}

#[test]
fn starting_nothing_costs_every_table() {
    let start = |count: usize| {
        price_of("", |machine, host| {
            without_limits(machine, |machine| {
                for index in 0..count {
                    let content = assemble(name(&format!("N{index:03}"), 1_u64));
                    machine.load(host, &seal(*b"SSDT", 2, &content)).unwrap();
                }
                machine.initialize(host).unwrap();
            });
            machine.initialize(host).unwrap_or_default();
        })
    };
    assert_eq!(start(150) - start(50), 2 * 100);
}

#[test]
fn every_loaded_table_costs_a_little() {
    let table = |length: usize| seal(*b"SSDT", 2, &[0xA3].repeat(length));
    let numbered = |number: u16| {
        let content = assemble(store(number, Debug));
        assert_eq!(content.len(), if number < 0x100 { 5 } else { 6 });
        seal(*b"SSDT", 2, &content)
    };
    let load = |tables: Vec<Vec<u8>>, last: &[u8]| {
        price_of("", |machine, host| {
            without_limits(machine, |machine| {
                for table in &tables {
                    machine.load(host, table).unwrap();
                }
            });
            let _ = machine.load(host, last);
        })
    };
    let different = |count: usize| load((1..=count).map(table).collect(), &table(0));
    assert_eq!(different(500) - different(200), 300 * 2);
    let similar = |count: u16| {
        load(
            (0x100..0x100 + count).map(numbered).collect(),
            &numbered(0xFFF),
        )
    };
    assert_eq!(similar(500) - similar(200), 300 * (2 + 3));
    let unload = |count: usize| {
        let tables: Vec<_> = (0..count).map(table).collect();
        price_of_unloading(&tables, count - 1)
    };
    assert_eq!(unload(500) - unload(200), 300);
    let tables: Vec<_> = (0..500).map(table).collect();
    assert_eq!(price_of_unloading(&tables, 199), unload(200));
}

#[test]
fn locating_a_fault_costs_the_tables_before_it() {
    let locate = |count: usize| {
        price_of("", |machine, host| {
            without_limits(machine, |machine| {
                for number in 0..count {
                    let table = seal(
                        *b"SSDT",
                        2,
                        &assemble(name(&format!("N{number:03}"), 1_u64)),
                    );
                    machine.load(host, &table).unwrap();
                }
                let table = seal(*b"SSDT", 2, &compile("Method (MAIN) {ToInteger (\"x\")}"));
                machine.load(host, &table).unwrap();
            });
            let _ = machine.call(host, Node::ROOT, "MAIN", &[]);
        })
    };
    assert_eq!(locate(150) - locate(50), 100);
}
