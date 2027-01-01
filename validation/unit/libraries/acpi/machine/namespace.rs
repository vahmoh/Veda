// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of name lookup, tree navigation and handles whose nodes no longer exist.

use acpi::bytecode::decoder::Resolver;
use acpi::bytecode::operation::Operation;
use acpi::foundation::error::Error;
use acpi::foundation::name::Segment;
use acpi::machine::namespace::{Node, Walk};
use acpi::machine::object::Object;
use acpi::machine::state::{Limits, Machine};

use crate::{Laboratory, compile, name, price_of, price_of_unloading, seal, used_memory};

fn build() -> Laboratory {
    Laboratory::new((
        Operation::Device.of((
            "\\_SB.DEV0",
            (
                name("ONE", 1_u64),
                Operation::Device.of(("DEV1", (name("TWO", 2_u64), name("ONE", 3_u64)))),
                Operation::Device.of(("DEV2", ())),
            ),
        )),
        name("ONE", 4_u64),
        Operation::Alias.of(("\\_SB.DEV0", "SHOR")),
    ))
}

#[test]
fn lookups_follow_the_search_rules() {
    let mut laboratory = build();
    let (machine, _) = laboratory.boot();
    let value = |scope: Node, path: &str| {
        machine
            .find(scope, path)
            .and_then(|node| machine.object(node)?.integer())
    };
    let inner = machine.find(Node::ROOT, "\\_SB.DEV0.DEV1").unwrap();
    let outer = machine.find(Node::ROOT, "\\_SB.DEV0").unwrap();
    assert_eq!(value(inner, "ONE"), Ok(3));
    assert_eq!(value(inner, "^ONE"), Ok(1));
    assert_eq!(value(inner, "\\ONE"), Ok(4));
    assert_eq!(value(outer, "ONE"), Ok(1));
    assert_eq!(value(outer, "DEV1.ONE"), Ok(3));
    assert_eq!(value(outer, "TWO"), Err(Error::UndefinedName));
    assert_eq!(value(inner, "^^^^^ONE"), Err(Error::UndefinedName));
    assert_eq!(value(Node::ROOT, "SHOR.DEV1.TWO"), Ok(2));
    assert_eq!(machine.find(outer, ""), Ok(outer));
    assert_eq!(machine.find(outer, "\\"), Ok(Node::ROOT));
    assert_eq!(machine.find(outer, "^"), Ok(machine.parent(outer).unwrap()));
    assert_eq!(machine.find(outer, "bad name"), Err(Error::InvalidText));
}

#[test]
fn trees_can_be_navigated() {
    let mut laboratory = build();
    let (machine, _) = laboratory.boot();
    let device = machine.find(Node::ROOT, "\\_SB.DEV0").unwrap();
    let names = |nodes: Vec<Node>| -> Vec<String> {
        nodes
            .into_iter()
            .map(|node| machine.path(node).to_string())
            .collect()
    };
    assert_eq!(
        names(machine.children(device).collect()),
        ["\\_SB.DEV0.ONE", "\\_SB.DEV0.DEV1", "\\_SB.DEV0.DEV2"]
    );
    assert_eq!(
        names(machine.descendants(device).collect()),
        [
            "\\_SB.DEV0.ONE",
            "\\_SB.DEV0.DEV1",
            "\\_SB.DEV0.DEV1.TWO",
            "\\_SB.DEV0.DEV1.ONE",
            "\\_SB.DEV0.DEV2"
        ]
    );
    let mut walk = Walk::new(device);
    let mut visited = Vec::new();
    while let Some(node) = walk.next(&machine) {
        visited.push(node);
        if machine.name(node) == Segment::parse("DEV1").ok() {
            walk.skip_children();
        }
    }
    assert_eq!(
        names(visited),
        ["\\_SB.DEV0.ONE", "\\_SB.DEV0.DEV1", "\\_SB.DEV0.DEV2"]
    );
    assert_eq!(machine.path(Node::ROOT).to_string(), "\\");
    assert_eq!(machine.name(Node::ROOT), None);
    assert_eq!(machine.parent(Node::ROOT), None);
    assert_eq!(
        machine.child(device, Segment::parse("DEV2").unwrap()),
        machine.find(device, "DEV2").ok()
    );
    assert_eq!(machine.child(device, Segment::parse("GONE").unwrap()), None);
}

#[test]
fn stale_handles_are_detected() {
    let mut laboratory = build();
    let (mut machine, _) = laboratory.boot();
    let device = machine.find(Node::ROOT, "\\_SB.DEV0").unwrap();
    let inner = machine.find(device, "DEV1.TWO").unwrap();
    machine.remove(device).unwrap();
    for node in [device, inner] {
        assert_eq!(machine.kind(node), Err(Error::StaleHandle));
        assert_eq!(machine.object(node).unwrap_err(), Error::StaleHandle);
        assert_eq!(machine.remove(node), Err(Error::StaleHandle));
        assert_eq!(machine.find(node, "ONE"), Err(Error::StaleHandle));
        assert_eq!(machine.path(node).to_string(), "?");
        assert_eq!(machine.children(node).count(), 0);
        assert_eq!(machine.descendants(node).count(), 0);
    }
    machine.compact();
    for position in 0..20 {
        let name = format!("NEW{:X}", position % 16);
        let _ = machine.define(Node::ROOT, &name, &Object::Integer(1));
    }
    assert_eq!(machine.kind(device), Err(Error::StaleHandle));
    assert_eq!(machine.remove(Node::ROOT), Err(Error::UnexpectedType));
}

#[test]
fn forged_nodes_are_not_believed() {
    let victim = Segment::parse("VICT").unwrap();
    let resident = Segment::parse("ONE").unwrap();
    for (name, is_own_parent) in [
        (victim, false),
        (victim, true),
        (resident, false),
        (resident, true),
    ] {
        for rotation in 0..4 {
            let mut laboratory = build();
            let (mut machine, _) = laboratory.boot();
            machine.compact();
            let first = machine.define(Node::ROOT, "PADD", &Object::Integer(1));
            let node = machine
                .define(Node::ROOT, "VICT", &Object::Integer(2))
                .unwrap();
            let handle = Resolver::child(&machine, 0, victim).unwrap();
            let [slot, identity] = [handle, handle >> 32]
                .map(|bits| u32::try_from(bits & u64::from(u32::MAX)).unwrap());
            let root = Resolver::parent(&machine, handle).unwrap();
            let root = u32::try_from(root & u64::from(u32::MAX)).unwrap();
            let name = u32::from_le_bytes(name.bytes());
            let parent = if is_own_parent { slot } else { root };
            let mut cells = [
                [identity, 0x118, 0, 4],
                [name, parent, slot, slot],
                [0; 4],
                [slot, slot, slot, slot],
            ];
            cells.rotate_left(rotation);
            let image: Vec<u8> = cells
                .as_flattened()
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect();
            machine.remove(node).unwrap();
            machine.remove(first.unwrap()).unwrap();
            machine.compact();
            machine
                .define(Node::ROOT, "FAKE", &Object::Buffer(&image.repeat(8)))
                .unwrap();
            assert_eq!(machine.kind(node), Err(Error::StaleHandle));
            assert_eq!(machine.object(node).unwrap_err(), Error::StaleHandle);
            assert_eq!(machine.remove(node), Err(Error::StaleHandle));
            assert_eq!(machine.find(node, "ONE"), Err(Error::StaleHandle));
            assert_eq!(machine.parent(node), None);
            assert_eq!(machine.path(node).to_string(), "?");
            assert_eq!(machine.children(node).count(), 0);
            assert_eq!(machine.descendants(node).count(), 0);
            assert_eq!(Walk::new(node).next(&machine), None);
        }
    }
}

#[test]
fn many_names_stay_quick_and_correct() {
    let mut memory = used_memory(1 << 22);
    let mut machine = Machine::new(&mut memory).unwrap();
    let spell = |number: u32| format!("N{number:03X}");
    for number in 0..4096 {
        machine
            .define(Node::ROOT, &spell(number), &Object::Integer(number.into()))
            .unwrap();
    }
    for number in (0..4096).step_by(2) {
        let node = machine.find(Node::ROOT, &spell(number)).unwrap();
        machine.remove(node).unwrap();
    }
    machine.compact();
    for number in 0..4096 {
        let found = machine
            .find(Node::ROOT, &spell(number))
            .and_then(|node| machine.object(node)?.integer());
        let expected = if number % 2 == 0 {
            Err(Error::UndefinedName)
        } else {
            Ok(number.into())
        };
        assert_eq!(found, expected);
    }
}

#[test]
fn nesting_is_limited_to_what_a_path_can_express() {
    let mut memory = used_memory(1 << 20);
    let mut machine = Machine::new(&mut memory).unwrap();
    let mut scope = Node::ROOT;
    for _ in 0..255 {
        scope = machine.define(scope, "DEEP", &Object::Integer(0)).unwrap();
    }
    assert_eq!(
        machine.define(scope, "DEEP", &Object::Integer(0)),
        Err(Error::ValueOutOfRange)
    );
    assert_eq!(machine.path(scope).to_string().len(), 255 * 5);
    assert_eq!(
        machine.find(scope, "_SB"),
        machine.find(Node::ROOT, "\\_SB")
    );
}

#[test]
fn paths_are_displayed_and_debugged_alike() {
    let mut laboratory = build();
    let (machine, _) = laboratory.boot();
    let node = machine.find(Node::ROOT, "\\_SB.DEV0.DEV1").unwrap();
    assert_eq!(machine.path(node).to_string(), "\\_SB.DEV0.DEV1");
    assert_eq!(format!("{:?}", machine.path(node)), "\\_SB.DEV0.DEV1");
    assert_eq!(machine.path(Node::ROOT).to_string(), "\\");
}

#[test]
fn walks_can_pass_over_children() {
    let mut laboratory = build();
    let (machine, _) = laboratory.boot();
    let device = machine.find(Node::ROOT, "\\_SB.DEV0").unwrap();
    let mut names = Vec::new();
    let mut descendants = machine.descendants(device);
    while let Some(node) = descendants.next() {
        let name = machine.name(node).unwrap();
        if name == Segment::parse("DEV1").unwrap() {
            descendants.skip_children();
        }
        names.push(name.to_string());
    }
    assert_eq!(names, ["ONE", "DEV1", "DEV2"]);
}

#[test]
fn crowded_memory_keeps_names_findable() {
    let mut memory = used_memory(1 << 14);
    let mut machine = Machine::new(&mut memory).unwrap();
    let spell = |number: u32| format!("N{number:03X}");
    let define = |number| machine.define(Node::ROOT, &spell(number), &Object::Integer(1));
    let count = (0..4096).map(define).take_while(Result::is_ok).count();
    assert!(count > 100);
    for number in 0..4096 {
        let is_present = usize::try_from(number).unwrap() < count;
        let found = machine.find(Node::ROOT, &spell(number));
        assert_eq!(found.is_ok(), is_present, "{number}");
    }
}

#[test]
fn vanished_scopes_accept_no_names() {
    let mut laboratory = Laboratory::from_source("Name (HAND, 0)");
    let (mut machine, host) = laboratory.boot();
    let table = "External (\\HAND)
        Method (MINE) {
            CopyObject (Arg0, \\HAND)
            Unload (\\HAND)
            Name (TEMP, 1)
        }";
    let table = seal(*b"SSDT", 2, &compile(&table.replace("(MINE)", "(MINE, 1)")));
    let definition = machine.load(host, &table).unwrap();
    let outcome = machine.call(host, Node::ROOT, "MINE", &[Object::Definition(definition)]);
    assert_eq!(outcome, Err(Error::StaleHandle));
}

#[test]
fn vanished_scopes_still_see_outer_names() {
    let mut laboratory = Laboratory::from_source("Name (HAND, 0) Device (DEV0) {Name (OUTR, 5)}");
    laboratory.memory = used_memory(1 << 14);
    let (mut machine, host) = laboratory.boot();
    let table = "External (\\HAND) External (\\DEV0.OUTR)
        Device (\\DEV0.DEV1) {
            Name (INNR, 1)
            Method (GONE, 1) {
                CopyObject (Arg0, \\HAND)
                Local1 = INNR
                Unload (\\HAND)
                Local2 = 100
                While (Local2--) {Local0 = Buffer (1000) {}}
                Local1 += OUTR
                Local1 += INNR
            }
        }";
    let table = seal(*b"SSDT", 2, &compile(table));
    let definition = machine.load(host, &table).unwrap();
    let scope = machine.find(Node::ROOT, "\\DEV0.DEV1").unwrap();
    let outcome = machine.call(host, scope, "GONE", &[Object::Definition(definition)]);
    assert_eq!(outcome, Err(Error::UndefinedName));
    let offset = machine.fault().unwrap().offset;
    assert_eq!(&table[offset..offset + 4], b"INNR");
}

#[test]
fn only_simple_names_are_searched_outwards() {
    let mut laboratory = build();
    let (machine, _) = laboratory.boot();
    let inner = machine.find(Node::ROOT, "\\_SB.DEV0.DEV1").unwrap();
    let outer = machine.find(Node::ROOT, "\\_SB.DEV0").unwrap();
    assert!(machine.find(inner, "ONE").is_ok());
    assert!(machine.find(outer, "DEV1").is_ok());
    assert!(machine.find(inner, "^ONE").is_ok());
    for path in ["^^ONE", "DEV0.ONE", "DEV1.ONE", "^DEV0", "\\TWO"] {
        assert_eq!(
            machine.find(inner, path),
            Err(Error::UndefinedName),
            "{path}"
        );
    }
}

pub(crate) fn colliding(name: &str, count: usize) -> Vec<String> {
    let bucket = |name: &str| {
        let segment = u32::from_le_bytes(*name.as_bytes().first_chunk().unwrap());
        let key = (4_u64 << 32 | u64::from(segment)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        key >> 32 & 0xFFF
    };
    let names =
        ('A'..='Z').flat_map(|first| (0..0x1000).map(move |rest| format!("{first}{rest:03X}")));
    let names = names.filter(|other| bucket(other) == bucket(name));
    names.take(count).collect()
}

#[test]
fn names_that_collide_cost_their_chain() {
    let names = colliding("NAME", 16);
    let table = |names: &[String]| {
        let names: Vec<_> = names
            .iter()
            .map(|name| format!("Name ({name}, 1)"))
            .collect();
        seal(*b"SSDT", 2, &compile(&names.join(" ")))
    };
    let distinct: Vec<_> = (0..16).map(|number| format!("N{number:03}")).collect();
    let load = |names: &[String]| {
        let table = table(names);
        price_of("", |machine, host| {
            let _ = machine.load(host, &table);
        })
    };
    let difference = load(&names) - load(&distinct);
    assert!((60..=120).contains(&difference), "{difference}");
    let unload = |names: &[String]| {
        let tables = [table(&names[..1]), table(&names[1..])];
        price_of_unloading(&tables, 0)
    };
    let difference = unload(&names) - unload(&distinct);
    assert!((10..=16).contains(&difference), "{difference}");
}

fn table_of(count: usize) -> Vec<u8> {
    let names: Vec<_> = (0..count)
        .map(|number| format!("Name (N{number:03X}, 1)"))
        .collect();
    seal(*b"SSDT", 2, &compile(&names.join(" ")))
}

#[test]
fn many_names_cost_little_each() {
    let load = |count: usize| {
        let table = table_of(count);
        price_of("", |machine, host| {
            let _ = machine.load(host, &table);
        })
    };
    let growth = load(2000) - load(200);
    assert!((14_000..23_000).contains(&growth), "{growth}");
    let steps = (1010..1020).map(|count| load(count + 1) - load(count));
    let mut steps: Vec<_> = steps.collect();
    steps.sort_unstable();
    let expansion = steps.pop().unwrap();
    assert_eq!(expansion - steps[0], 1024 + 512 + 1);
    assert!(
        steps.iter().all(|step| (8..=11).contains(step)),
        "{steps:?}"
    );
}

#[test]
fn removing_names_costs_their_number() {
    let price = |count| price_of_unloading(&[table_of(count)], 0);
    let difference = price(500) - price(200);
    assert!((290..=310).contains(&difference), "{difference}");
}

#[test]
fn handles_do_not_pass_to_successors() {
    let mut memory = used_memory(1 << 14);
    let mut machine = Machine::new(&mut memory).unwrap();
    let mut previous = Vec::new();
    for _ in 0..300 {
        let node = machine
            .define(Node::ROOT, "SAME", &Object::Integer(1))
            .unwrap();
        for old in &previous {
            assert_eq!(machine.object(*old), Err(Error::StaleHandle));
        }
        previous.push(node);
        machine.remove(node).unwrap();
        machine.compact();
    }
}

#[test]
fn walks_end_on_foreign_machines_too() {
    let mut laboratories = [
        build(),
        build(),
        Laboratory::from_source("Device (OTHR) {}"),
    ];
    let [first, second, third] = &mut laboratories;
    let ((first, _), (mut second, _), (third, _)) = (first.boot(), second.boot(), third.boot());
    let node = second.find(Node::ROOT, "\\_SB.DEV0.DEV1").unwrap();
    second.remove(node).unwrap();
    for steps in 0..20 {
        let mut walk = Walk::new(first.find(Node::ROOT, "\\_SB").unwrap());
        for _ in 0..steps {
            walk.next(&first);
        }
        for machine in [&second, &third] {
            let mut walk = walk;
            let count = std::iter::from_fn(|| walk.next(machine)).take(1000).count();
            assert!(count < 1000);
        }
    }
}

#[test]
fn walks_end_where_their_root_lies_elsewhere() {
    let mut memories = [used_memory(1 << 14), used_memory(1 << 14)];
    let machines = memories.iter_mut().enumerate().map(|(number, memory)| {
        let mut machine = Machine::new(memory).unwrap();
        let mut define = |scope, name| machine.define(scope, name, &Object::Integer(1)).unwrap();
        let root = define(Node::ROOT, "AAAA");
        let scope = if number == 0 { root } else { Node::ROOT };
        let last = define(scope, "BBBB");
        (machine, root, last)
    });
    let machines: Vec<_> = machines.collect();
    let [(first, root, last), (second, same_root, same_last)] = machines.as_slice() else {
        unreachable!()
    };
    assert_eq!((root, last), (same_root, same_last));
    let mut walk = Walk::new(*root);
    assert_eq!(walk.next(first), Some(*last));
    assert_eq!(walk.next(second), None);
}

#[test]
fn vanished_nodes_cost_their_way_back() {
    let walk = |count: usize, action: &str| {
        let terms = format!("Device (GONE) {{Method (_STA) {{{action} Return (15)}}}}");
        let siblings: Vec<_> = (0..count)
            .map(|number| format!("Name (N{number:03X}, 1)"))
            .collect();
        let first = format!("Name (HAND, 0) {}", siblings.join(" "));
        let second = seal(*b"SSDT", 2, &compile(&format!("External (\\HAND) {terms}")));
        price_of(&first, |machine, host| {
            let limits = machine.limits();
            machine.set_limits(Limits::default());
            let definition = machine.load(host, &second).unwrap();
            let hand = machine.find(Node::ROOT, "HAND").unwrap();
            machine.remove(hand).unwrap();
            machine
                .define(Node::ROOT, "HAND", &Object::Definition(definition))
                .unwrap();
            machine
                .define(Node::ROOT, "LAST", &Object::Integer(1))
                .unwrap();
            machine.set_limits(limits);
            let _ = machine.initialize(host);
        })
    };
    let difference = |action| walk(600, action) - walk(300, action);
    let (vanishing, staying) = (difference("Unload (\\HAND)"), difference("Local0 = \\HAND"));
    assert_eq!(vanishing - staying, 300);
}
