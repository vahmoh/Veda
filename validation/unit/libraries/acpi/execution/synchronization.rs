// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of mutexes, events, delays and serialized methods, alone and between competing tasks.

use core::iter::repeat_n;

use acpi::bytecode::assembly::Term;
use acpi::bytecode::attribute::MethodFlags;
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token::{Argument, Debug, Local};
use acpi::foundation::error::Error;
use acpi::foundation::platform::Platform;
use acpi::machine::namespace::Node;
use acpi::machine::object::Object;
use acpi::machine::state::{Limits, Machine};

use crate::{
    Laboratory, Randomness, compile, evaluate, give, invoke, locate, method, name, path, price,
    run_with, seal, store, trace,
};

const FOREVER: u16 = 0xFFFF;

fn serialized(name: &'static str, level: u8, body: impl Term) -> impl Term {
    let flags = MethodFlags {
        arguments: 1,
        is_serialized: true,
        level,
    };
    Operation::Method.of((name, flags, body))
}

fn acquire(mutex: &'static str, timeout: u16) -> impl Term {
    Operation::Acquire.of((mutex, timeout))
}

fn release(mutex: &'static str) -> impl Term {
    Operation::Release.of((mutex,))
}

#[test]
fn mutexes_count_their_owner() {
    let body = (
        Operation::Mutex.of(("LOCK", 0_u8)),
        store(acquire("LOCK", FOREVER), Local(0)),
        store(acquire("LOCK", 0), Local(1)),
        release("LOCK"),
        release("LOCK"),
        give(Operation::Or.of((Local(0), Local(1)))),
    );
    assert_eq!(evaluate(body), "0x0");
    let body = (Operation::Mutex.of(("LOCK", 0_u8)), release("LOCK"));
    assert_eq!(evaluate(body), "MutexNotOwned");
    let body = (
        Operation::Mutex.of(("LOCK", 0_u8)),
        acquire("LOCK", 0),
        release("LOCK"),
        release("LOCK"),
    );
    assert_eq!(evaluate(body), "MutexNotOwned");
}

#[test]
fn mutexes_enforce_their_levels() {
    let run = |order: &[&'static str], releases: &[&'static str]| {
        let acquisitions: Vec<_> = order.iter().map(|mutex| acquire(mutex, 0)).collect();
        let liberations: Vec<_> = releases.iter().map(|mutex| release(mutex)).collect();
        evaluate((
            Operation::Mutex.of(("LOW0", 1_u8)),
            Operation::Mutex.of(("LOW1", 1_u8)),
            Operation::Mutex.of(("HIGH", 2_u8)),
            acquisitions.as_slice(),
            liberations.as_slice(),
            give(1_u64),
        ))
    };
    assert_eq!(
        run(&["LOW0", "LOW1", "HIGH"], &["HIGH", "LOW1", "LOW0"]),
        "0x1"
    );
    assert_eq!(
        run(&["LOW0", "LOW1", "HIGH"], &["HIGH", "LOW0", "LOW1"]),
        "0x1"
    );
    assert_eq!(run(&["HIGH", "LOW0"], &[]), "MutexOrder");
    assert_eq!(run(&["LOW0", "HIGH"], &["LOW0"]), "MutexOrder");
    assert_eq!(
        run(&["LOW0", "HIGH"], &["HIGH", "LOW0", "LOW0"]),
        "MutexNotOwned"
    );
}

#[test]
fn serialized_methods_raise_the_level() {
    let terms = (
        Operation::Mutex.of(("LOW0", 1_u8)),
        Operation::Mutex.of(("HIGH", 3_u8)),
        serialized(
            "FINE",
            2,
            (acquire("HIGH", 0), release("HIGH"), give(1_u64)),
        ),
        serialized("EVIL", 2, (acquire("LOW0", 0), give(1_u64))),
        method(
            "DEEP",
            0,
            (acquire("HIGH", 0), give(invoke("FINE", (0_u64,)))),
        ),
        method(
            "BACK",
            0,
            (
                invoke("FINE", (0_u64,)),
                acquire("LOW0", 0),
                release("LOW0"),
                give(2_u64),
            ),
        ),
    );
    let mut laboratory = Laboratory::new(terms);
    assert_eq!(laboratory.call("FINE", &[]), "0x1");
    assert_eq!(laboratory.call("EVIL", &[]), "MutexOrder");
    assert_eq!(laboratory.call("DEEP", &[]), "MutexOrder");
    assert_eq!(laboratory.call("BACK", &[]), "0x2");
}

#[test]
fn serialized_methods_may_recurse() {
    let terms = serialized(
        "RECU",
        0,
        (
            Operation::If.of((Operation::LogicalNot.of((Argument(0),)), give(0_u64))),
            give(Operation::Add.of((
                invoke("RECU", (Operation::Subtract.of((Argument(0), 1_u64)),)),
                Argument(0),
            ))),
        ),
    );
    assert_eq!(
        Laboratory::new(terms).call("RECU", &[10_u64.into()]),
        format!("{:#X}", 55)
    );
}

#[test]
fn competing_tasks_take_turns() {
    let critical = |text: &'static str| {
        (
            acquire("LOCK", FOREVER),
            store(text, Debug),
            Operation::Sleep.of((10_u64,)),
            store(text, Debug),
            release("LOCK"),
        )
    };
    let terms = (
        Operation::Mutex.of(("LOCK", 0_u8)),
        method("ONE", 0, critical("one")),
        method("TWO", 0, critical("two")),
        serialized(
            "SERI",
            0,
            (
                store(Argument(0), Debug),
                Operation::Sleep.of((10_u64,)),
                store(Argument(0), Debug),
            ),
        ),
    );
    let mut laboratory = Laboratory::new(terms);
    let (mut machine, host) = laboratory.boot();
    let spawn = |machine: &mut Machine<'_>, name: &str, arguments: &[_]| {
        let node = machine.find(Node::ROOT, name).unwrap();
        machine.spawn(node, arguments).unwrap()
    };
    let tasks = [
        spawn(&mut machine, "ONE", &[]),
        spawn(&mut machine, "TWO", &[]),
        spawn(&mut machine, "SERI", &[1_u64.into()]),
        spawn(&mut machine, "SERI", &[2_u64.into()]),
    ];
    while let Some(until) = machine.run(host) {
        assert_ne!(until, u64::MAX);
        host.clock = host.clock.max(until);
    }
    for task in tasks {
        assert!(machine.outcome(task).unwrap().is_some());
        machine.dismiss(host, task).unwrap();
        assert_eq!(machine.outcome(task).unwrap_err(), Error::StaleHandle);
    }
    let order = |entries: [&str; 2]| {
        let positions = entries.map(|entry| {
            host.journal
                .iter()
                .filter(move |line| *line == entry)
                .count()
        });
        assert_eq!(positions, [2, 2]);
        let first = host
            .journal
            .iter()
            .filter(|line| entries.contains(&line.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(first[0], first[1]);
        assert_eq!(first[2], first[3]);
    };
    order(["debug \"one\"", "debug \"two\""]);
    order(["debug 0x1", "debug 0x2"]);
}

#[test]
fn acquisitions_time_out() {
    let terms = (
        Operation::Mutex.of(("LOCK", 0_u8)),
        method(
            "HOLD",
            0,
            (
                acquire("LOCK", FOREVER),
                Operation::Sleep.of((1000_u64,)),
                release("LOCK"),
            ),
        ),
        method("WANT", 0, give(acquire("LOCK", 50))),
    );
    let mut laboratory = Laboratory::new(terms);
    let (mut machine, host) = laboratory.boot();
    let holder = machine
        .spawn(machine.find(Node::ROOT, "HOLD").unwrap(), &[])
        .unwrap();
    machine.run(host);
    let start = host.clock;
    let outcome = machine
        .call(host, Node::ROOT, "WANT", &[])
        .unwrap()
        .integer();
    assert_eq!(outcome, Ok(u64::MAX));
    let elapsed = host.clock - start;
    assert!((500_000..600_000).contains(&elapsed), "{elapsed}");
    assert!(machine.complete(host, holder).is_ok());
}

#[test]
fn events_count_their_signals() {
    let body = (
        Operation::Event.of(("EVNT",)),
        Operation::Signal.of(("EVNT",)),
        Operation::Signal.of(("EVNT",)),
        store(Operation::Wait.of(("EVNT", 0_u64)), Local(0)),
        store(Operation::Wait.of(("EVNT", 0_u64)), Local(1)),
        store(Operation::Wait.of(("EVNT", 0_u64)), Local(2)),
        Operation::Signal.of(("EVNT",)),
        Operation::Reset.of(("EVNT",)),
        store(Operation::Wait.of(("EVNT", 5_u64)), Local(3)),
        give(Operation::Or.of((
            Operation::Or.of((Local(0), Local(1))),
            Operation::Not.of((Operation::And.of((Local(2), Local(3))),)),
        ))),
    );
    assert_eq!(evaluate(body), "0x0");
}

#[test]
fn events_wake_other_tasks() {
    let terms = (
        Operation::Event.of(("EVNT",)),
        method(
            "WAIT",
            0,
            give(Operation::Wait.of(("EVNT", u64::from(FOREVER)))),
        ),
        method("SEND", 0, Operation::Signal.of(("EVNT",))),
    );
    let mut laboratory = Laboratory::new(terms);
    let (mut machine, host) = laboratory.boot();
    let waiter = machine
        .spawn(machine.find(Node::ROOT, "WAIT").unwrap(), &[])
        .unwrap();
    assert_eq!(machine.run(host), Some(u64::MAX));
    machine.call(host, Node::ROOT, "SEND", &[]).unwrap();
    assert_eq!(machine.outcome(waiter).unwrap().unwrap().integer(), Ok(0));
}

#[test]
fn hopeless_waits_are_detected() {
    let terms = (
        Operation::Event.of(("EVNT",)),
        method("MAIN", 0, Operation::Wait.of(("EVNT", u64::from(FOREVER)))),
    );
    assert_eq!(Laboratory::new(terms).call("MAIN", &[]), "Deadlock");
}

#[test]
fn only_the_longest_waits_never_end() {
    let terms = (
        Operation::Event.of(("EVNT",)),
        method("MAIN", 1, Operation::Wait.of(("EVNT", Argument(0)))),
    );
    let mut laboratory = Laboratory::new(terms);
    let (mut machine, host) = laboratory.boot();
    machine.set_limits(Limits {
        time: u64::MAX,
        ..machine.limits()
    });
    host.is_frozen = true;
    host.clock = 1_000;
    let main = machine.find(Node::ROOT, "MAIN").unwrap();
    for (timeout, wake) in [
        (0xFFFE, 655_341_000),
        (0xFFFF, u64::MAX),
        (0x1_0000, u64::MAX),
        (u64::MAX, u64::MAX),
    ] {
        let task = machine.spawn(main, &[Object::Integer(timeout)]).unwrap();
        assert_eq!(machine.run(host), Some(wake), "{timeout}");
        assert_eq!(machine.outcome(task), Ok(None), "{timeout}");
        machine.dismiss(host, task).unwrap();
    }
}

#[test]
fn delays_take_their_time() {
    let mut laboratory = Laboratory::new((
        method("REST", 0, Operation::Sleep.of((20_u64,))),
        method("SPIN", 0, Operation::Stall.of((100_u64,))),
        method("LONG", 0, Operation::Stall.of((300_u64,))),
        method("EVER", 0, Operation::Sleep.of((u64::MAX,))),
    ));
    let (mut machine, host) = laboratory.boot();
    let mut measure = |name: &str| {
        let start = host.clock;
        let outcome = machine.call(host, Node::ROOT, name, &[]).map(drop);
        (outcome, host.clock - start)
    };
    let (outcome, elapsed) = measure("REST");
    assert!(
        outcome.is_ok() && (200_000..200_100).contains(&elapsed),
        "{elapsed}"
    );
    let (outcome, elapsed) = measure("SPIN");
    assert!(
        outcome.is_ok() && (1000..1100).contains(&elapsed),
        "{elapsed}"
    );
    let (outcome, elapsed) = measure("LONG");
    assert!(
        outcome.is_ok() && (3000..3100).contains(&elapsed),
        "{elapsed}"
    );
    let (outcome, elapsed) = measure("EVER");
    assert_eq!(outcome, Err(Error::TimeExhausted));
    assert!((600_000_000..600_000_100).contains(&elapsed), "{elapsed}");
}

#[test]
fn abandoned_mutexes_are_released() {
    let terms = (
        Operation::Mutex.of(("LOCK", 0_u8)),
        method("KEEP", 0, acquire("LOCK", 0)),
        method(
            "FAIL",
            0,
            (acquire("LOCK", 0), Operation::Divide.of((1_u64, 0_u64))),
        ),
        method("TEST", 0, give(acquire("LOCK", 0))),
    );
    let mut laboratory = Laboratory::new(terms);
    let (mut machine, host) = laboratory.boot();
    for name in ["KEEP", "FAIL", "KEEP"] {
        let _ = machine.call(host, Node::ROOT, name, &[]);
        assert_eq!(
            machine
                .call(host, Node::ROOT, "TEST", &[])
                .unwrap()
                .integer(),
            Ok(0)
        );
    }
}

#[test]
fn the_global_lock_involves_the_host() {
    let body = (
        store(Operation::Acquire.of((path("\\_GL"), 20_u16)), Local(0)),
        Operation::Release.of((path("\\_GL"),)),
        give(Local(0)),
    );
    let mut laboratory = Laboratory::new(method("MAIN", 0, body));
    laboratory.host.is_recording = true;
    assert_eq!(laboratory.call("MAIN", &[]), "0x0");
    assert_eq!(laboratory.host.journal[1..], ["lock", "unlock"]);
    laboratory.host.is_locked_by_firmware = true;
    assert_eq!(laboratory.call("MAIN", &[]), "MutexNotOwned");
}

#[test]
fn colliding_temporary_names_wait_for_each_other() {
    let terms = method(
        "MAIN",
        1,
        (
            name("TEMP", 1_u64),
            Operation::Sleep.of((10_u64,)),
            store(Argument(0), "TEMP"),
            give(path("TEMP")),
        ),
    );
    let mut laboratory = Laboratory::new(terms);
    let (mut machine, host) = laboratory.boot();
    let node = machine.find(Node::ROOT, "MAIN").unwrap();
    let tasks = [5_u64, 6, 7].map(|value| machine.spawn(node, &[value.into()]).unwrap());
    while let Some(until) = machine.run(host) {
        host.clock = host.clock.max(until);
    }
    let results = tasks.map(|task| machine.outcome(task).unwrap().unwrap().integer().unwrap());
    assert_eq!(results, [5, 6, 7]);
}

#[test]
fn overwritten_objects_still_serve_those_who_use_them() {
    let terms = "
        Mutex (MUTX, 0)
        Event (EVNT)
        Event (GATE)
        Method (HOLD) {Acquire (MUTX, 0xFFFF) Wait (GATE, 0xFFFF) Return (1)}
        Method (WANT) {Return (Acquire (MUTX, 0xFFFF))}
        Method (IDLE) {Return (Wait (EVNT, 1000))}
        Method (DROP) {CopyObject (5, MUTX) CopyObject (6, EVNT)}
        Method (OPEN) {Signal (GATE)}";
    let mut laboratory = Laboratory::from_source(terms);
    let (mut machine, host) = laboratory.boot();
    let tasks = ["HOLD", "WANT", "IDLE"].map(|name| {
        let task = machine.spawn(locate(&machine, name), &[]).unwrap();
        machine.run(host);
        task
    });
    let outcomes = |machine: &Machine<'_>| {
        tasks.map(|task| {
            let outcome = machine.outcome(task).unwrap();
            outcome.map(|object| object.integer().unwrap())
        })
    };
    machine.call(host, Node::ROOT, "DROP", &[]).unwrap();
    machine.compact();
    assert_eq!(outcomes(&machine), [None; 3]);
    machine.call(host, Node::ROOT, "OPEN", &[]).unwrap();
    machine.run(host);
    assert_eq!(outcomes(&machine), [Some(1), Some(0), None]);
    host.clock += 1000 * 10_000;
    assert_eq!(machine.run(host), None);
    assert_eq!(outcomes(&machine), [Some(1), Some(0), Some(u64::MAX)]);
}

#[test]
fn the_global_lock_outlives_its_name() {
    let terms = "
        OperationRegion (REGI, SystemMemory, 0x100, 8)
        Field (REGI, ByteAcc, Lock, Preserve) {FLDA, 8}";
    let body = "Acquire (\\_GL, 0xFFFF) CopyObject (5, \\_GL) FLDA = 1 Return (\\_GL)";
    let (outcome, journal) = trace(terms, body);
    assert_eq!(outcome, "0x5");
    let access = "write Memory { address: 256 } Byte = 0x1";
    assert_eq!(journal, ["lock", access, "unlock"]);
    let mut laboratory = Laboratory::from_source(terms);
    laboratory.host.is_recording = true;
    let (mut machine, host) = laboratory.boot();
    machine.remove(locate(&machine, "\\_GL_")).unwrap();
    machine.compact();
    host.journal.clear();
    let field = locate(&machine, "FLDA");
    let content = [7; 16];
    let neighbors = [0, 1, 2, 3, 4, 5, 6, 7].map(|index| {
        let content = Object::Buffer(&content);
        machine
            .define(Node::ROOT, &format!("DAT{index}"), &content)
            .unwrap()
    });
    machine.write(host, field, &Object::from(1)).unwrap();
    assert_eq!(host.journal, ["lock", access, "unlock"]);
    for neighbor in neighbors {
        assert_eq!(machine.object(neighbor), Ok(Object::Buffer(&content)));
    }
}

#[test]
fn mutexes_of_one_level_are_released_in_any_order() {
    let names = ["LCK0", "LCK1", "LCK2"];
    let orders = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for order in orders {
        let release = order
            .map(|position| format!("Release ({})", names[position]))
            .join(" ");
        let mut laboratory = Laboratory::from_source(&format!(
            "Mutex (LCK0) Mutex (LCK1) Mutex (LCK2)
            Method (TAKE) {{
                Return (Acquire (LCK0, 0) || Acquire (LCK1, 0) || Acquire (LCK2, 0))
            }}
            Method (MAIN) {{
                TAKE ()
                {release}
                Local0 = ObjectType (LCK0)
                Release (LCK0)
            }}"
        ));
        let (mut machine, host) = laboratory.boot();
        let outcome = machine.call(host, Node::ROOT, "MAIN", &[]);
        assert_eq!(outcome, Err(Error::MutexNotOwned));
        let outcome = machine.call(host, Node::ROOT, "TAKE", &[]);
        assert_eq!(outcome.unwrap().integer(), Ok(0));
    }
}

#[test]
fn the_global_lock_nests() {
    let mut laboratory = Laboratory::from_source(
        "OperationRegion (REGI, SystemIO, 0x10, 1)
        Field (REGI, ByteAcc, Lock, Preserve) {FLD0, 8}
        Method (MAIN) {Acquire (\\_GL, 0xFFFF) FLD0 = 1 FLD0 = 2 Release (\\_GL) FLD0 = 3}",
    );
    laboratory.host.is_recording = true;
    laboratory.call("MAIN", &[]);
    let journal = laboratory.host.journal[1..].iter();
    let journal: Vec<_> = journal
        .map(|entry| entry.split(' ').next().unwrap())
        .collect();
    assert_eq!(
        journal,
        [
            "lock", "write", "write", "unlock", "lock", "write", "unlock"
        ]
    );
}

#[test]
fn serialized_methods_may_unload_themselves() {
    let table = "Method (MINE, 0, Serialized) {Unload (\\HAND) Return (7)}";
    let table = seal(*b"SSDT", 2, &compile(table));
    let bytes: Vec<_> = table.iter().map(u8::to_string).collect();
    let mut laboratory = Laboratory::from_source(&format!(
        "Name (HAND, 0)
        Name (DATA, Buffer () {{{}}})
        External (MINE, MethodObj)
        Method (MAIN) {{Load (DATA, HAND) Return (MINE ())}}",
        bytes.join(", ")
    ));
    assert_eq!(laboratory.call("MAIN", &[]), "0x7");
}

#[test]
fn locked_fields_wait_for_the_global_lock() {
    let mut laboratory = Laboratory::from_source(
        "Name (LOG, \"\")
        OperationRegion (REGI, SystemIO, 0, 1)
        Field (REGI, ByteAcc, Lock, Preserve) {FLD0, 8}
        Method (HOLD) {
            Acquire (\\_GL, 0xFFFF)
            Local0 = FLD0
            Sleep (10)
            LOG = Concatenate (LOG, \"A\")
            Release (\\_GL)
        }
        Method (READ) {
            Local0 = FLD0
            LOG = Concatenate (LOG, \"B\")
        }",
    );
    let (mut machine, host) = laboratory.boot();
    let tasks = ["HOLD", "READ"].map(|name| {
        let method = machine.find(Node::ROOT, name).unwrap();
        machine.spawn(method, &[]).unwrap()
    });
    let mut naps = 0;
    while let Some(time) = machine.run(host) {
        host.idle(time);
        naps += 1;
    }
    assert_eq!(naps, 1);
    for task in tasks {
        assert!(machine.outcome(task).unwrap().is_some());
    }
    let log = machine.find(Node::ROOT, "LOG").unwrap();
    assert_eq!(machine.object(log), Ok(Object::from("AB")));
}

#[test]
fn waiting_ends_exactly_on_time() {
    for (statement, duration, answer) in [
        ("Sleep (3) Return (5)", 30_000, 5),
        ("Stall (256) Return (6)", 2_560, 6),
        ("Return (Wait (EVNT, 3))", 30_000, u64::MAX),
        ("Return (Acquire (MUTE, 3))", 30_000, u64::MAX),
    ] {
        let mut laboratory = Laboratory::from_source(&format!(
            "Event (EVNT)
            Mutex (MUTE, 0)
            Method (HOLD) {{Acquire (MUTE, 0xFFFF) Sleep (50000)}}
            Method (MAIN) {{{statement}}}"
        ));
        let (mut machine, host) = laboratory.boot();
        host.is_frozen = true;
        host.clock = 1_000;
        let [_, task] = ["HOLD", "MAIN"].map(|name| {
            let node = machine.find(Node::ROOT, name).unwrap();
            machine.spawn(node, &[]).unwrap()
        });
        assert_eq!(machine.run(host), Some(1_000 + duration), "{statement}");
        host.clock += duration - 1;
        assert_eq!(machine.run(host), Some(1_000 + duration), "{statement}");
        assert_eq!(machine.outcome(task), Ok(None), "{statement}");
        host.clock += 1;
        machine.run(host);
        let outcome = machine.outcome(task);
        assert_eq!(outcome, Ok(Some(Object::Integer(answer))), "{statement}");
    }
}

#[test]
fn short_delays_stall_and_long_ones_sleep() {
    assert_eq!(trace("", "Stall (255)").1, ["stall 255"]);
    assert_eq!(trace("", "Stall (256)").1, [""; 0]);
}

#[test]
fn stalls_beyond_the_permitted_length_are_reported() {
    for (duration, count) in [(0, 0), (100, 0), (101, 1), (255, 1), (256, 1), (5_000, 1)] {
        let terms = format!("Method (MAIN) {{Stall ({duration}) Return (3)}}");
        let mut laboratory = Laboratory::from_source(&terms);
        assert_eq!(laboratory.call("MAIN", &[]), "0x3");
        let faults = laboratory.host.faults.iter().map(|fault| fault.error);
        assert!(
            faults.eq(repeat_n(Error::ValueOutOfRange, count)),
            "{duration}"
        );
    }
}

#[test]
fn every_acquisition_needs_its_release() {
    let take = "Acquire (MUTE, 0) ".repeat(3);
    let run = |releases: usize| {
        let give = "Release (MUTE) ".repeat(releases);
        run_with("Mutex (MUTE, 0)", &format!("{take} {give} Return (1)"))
    };
    assert_eq!(run(3), "0x1");
    assert_eq!(run(4), "MutexNotOwned");
    let mut laboratory = Laboratory::from_source(&format!(
        "Mutex (MUTE, 0)
        Method (HOLD) {{{take} Release (MUTE) Release (MUTE) Sleep (10) Release (MUTE) Sleep (10)}}
        Method (TAKE) {{Return (Acquire (MUTE, 0))}}"
    ));
    laboratory.host.is_recording = true;
    let (mut machine, host) = laboratory.boot();
    let node = machine.find(Node::ROOT, "HOLD").unwrap();
    machine.spawn(node, &[]).unwrap();
    let time = machine.run(host).unwrap();
    let outcome = machine.call(host, Node::ROOT, "TAKE", &[]);
    assert_eq!(outcome, Ok(Object::Integer(u64::MAX)));
    host.idle(time);
    machine.run(host);
    let outcome = machine.call(host, Node::ROOT, "TAKE", &[]);
    assert_eq!(outcome, Ok(Object::Integer(0)));
    assert_eq!(host.journal.len(), 1);
}

#[test]
fn the_firmware_may_give_the_lock_back_in_time() {
    let mut laboratory = Laboratory::from_source("Method (MAIN) {Return (Acquire (\\_GL, 100))}");
    let (mut machine, host) = laboratory.boot();
    host.is_locked_by_firmware = true;
    let node = machine.find(Node::ROOT, "MAIN").unwrap();
    let task = machine.spawn(node, &[]).unwrap();
    assert_eq!(machine.run(host), Some(host.clock));
    assert_eq!(machine.outcome(task), Ok(None));
    host.is_locked_by_firmware = false;
    assert_eq!(machine.run(host), None);
    assert_eq!(machine.outcome(task), Ok(Some(Object::Integer(0))));
}

#[test]
fn finished_tasks_keep_no_claim() {
    let mut laboratory = Laboratory::from_source(
        "Mutex (MUT1, 0)
        Mutex (MUT2, 0)
        Method (FRST) {
            Acquire (MUT1, 0xFFFF)
            Acquire (MUT2, 0xFFFF)
            Release (MUT1)
            Release (MUT2)
            Sleep (10)
            Return (1)
        }
        Method (SCND) {
            Acquire (MUT1, 0xFFFF)
            Sleep (20)
            Release (MUT1)
            Return (2)
        }",
    );
    let (mut machine, host) = laboratory.boot();
    let tasks = ["FRST", "SCND"].map(|name| {
        let node = machine.find(Node::ROOT, name).unwrap();
        machine.spawn(node, &[]).unwrap()
    });
    while let Some(time) = machine.run(host) {
        host.idle(time);
    }
    let outcomes = tasks.map(|task| machine.outcome(task).unwrap().unwrap().integer());
    assert_eq!(outcomes, [Ok(1), Ok(2)]);
}

#[test]
fn recursion_keeps_other_tasks_out() {
    let mut laboratory = Laboratory::from_source(
        "Name (TEXT, \"\")
        Method (WORK, 2, Serialized) {
            If (Arg1) {WORK (Arg0, Arg1 - 1)}
            Sleep (Arg1 * 5 + 1)
            TEXT = Concatenate (TEXT, Arg0)
        }
        Method (MAIN, 1) {WORK (Arg0, 2)}",
    );
    let (mut machine, host) = laboratory.boot();
    let node = machine.find(Node::ROOT, "MAIN").unwrap();
    for name in ["A", "B", "C"] {
        machine.spawn(node, &[name.into()]).unwrap();
    }
    while let Some(time) = machine.run(host) {
        host.idle(time);
    }
    let text = machine.find(Node::ROOT, "TEXT").unwrap();
    assert_eq!(machine.object(text), Ok(Object::from("AAABBBCCC")));
}

#[test]
fn synchronization_costs_its_effort() {
    let stall = |duration: u32| price(&format!("Method (MAIN) {{Stall ({duration})}}"));
    assert_eq!(stall(100) - stall(50), 50 * 64);
    let release = |position: usize| {
        let names: Vec<_> = (0..200).map(|index| format!("M{index:03}")).collect();
        let mutexes = names
            .iter()
            .map(|name| format!("Mutex ({name}) "))
            .collect::<Vec<_>>()
            .concat();
        let take = names
            .iter()
            .map(|name| format!("Acquire ({name}, 0) "))
            .collect::<Vec<_>>()
            .concat();
        price(&format!(
            "{mutexes} Method (MAIN) {{{take} Release ({})}}",
            names[position]
        ))
    };
    assert!(release(0) > release(199) + 190);
}

const LEVELS: [u8; 7] = [0, 0, 1, 2, 2, 5, 15];
const PRIORITIES: [u8; 5] = [0, 1, 2, 5, 15];

#[derive(Default)]
struct Claims {
    depths: [usize; LEVELS.len()],
}

impl Claims {
    fn level(&self) -> u8 {
        let held = self.depths.iter().zip(LEVELS);
        held.filter(|(depth, _)| **depth > 0)
            .map(|(_, level)| level)
            .max()
            .unwrap_or_default()
    }

    fn acquire(&mut self, mutex: usize, level: u8) -> Result<(), Error> {
        if self.depths[mutex] == 0 && LEVELS[mutex] < level.max(self.level()) {
            return Err(Error::MutexOrder);
        }
        self.depths[mutex] += 1;
        Ok(())
    }

    fn release(&mut self, mutex: usize, level: u8) -> Result<(), Error> {
        match self.depths[mutex] {
            0 => return Err(Error::MutexNotOwned),
            1 if LEVELS[mutex] != level.max(self.level()) => return Err(Error::MutexOrder),
            _ => {}
        }
        self.depths[mutex] -= 1;
        Ok(())
    }

    fn enter(&self, level: u8) -> Result<(), Error> {
        if level < self.level() {
            return Err(Error::MutexOrder);
        }
        Ok(())
    }
}

#[test]
fn claims_follow_a_simple_model() {
    let mut randomness = Randomness::new(16);
    let names: Vec<_> = (0..LEVELS.len())
        .map(|mutex| {
            if mutex == 0 {
                String::from("\\_GL")
            } else {
                format!("MUT{mutex}")
            }
        })
        .collect();
    let mut declarations = vec![String::from(
        "Method (TAKE, 1) {Return (Acquire (Arg0, 0))}",
    )];
    for (name, level) in names.iter().zip(LEVELS).skip(1) {
        declarations.push(format!("Mutex ({name}, {level})"));
    }
    for level in PRIORITIES {
        declarations.push(format!(
            "Method (TAK{level:X}, 1, Serialized, {level}) {{Acquire (Arg0, 0)}}
            Method (GIV{level:X}, 1, Serialized, {level}) {{Release (Arg0)}}"
        ));
    }
    let declarations = declarations.join(" ");
    for _ in 0..300 {
        let mut claims = Claims::default();
        let mut statements = Vec::new();
        let mut expected = Vec::new();
        for _ in 0..40 {
            let mutex = randomness.below(LEVELS.len());
            let level = PRIORITIES[randomness.below(PRIORITIES.len())];
            let name = &names[mutex];
            let outcome = match randomness.below(4) {
                0 => {
                    statements.push(format!("Acquire ({name}, 0)"));
                    claims.acquire(mutex, 0)
                }
                1 => {
                    statements.push(format!("Release ({name})"));
                    claims.release(mutex, 0)
                }
                2 => {
                    statements.push(format!("TAK{level:X} (RefOf ({name}))"));
                    let entrance = claims.enter(level);
                    entrance.and_then(|()| claims.acquire(mutex, level))
                }
                _ => {
                    statements.push(format!("GIV{level:X} (RefOf ({name}))"));
                    let entrance = claims.enter(level);
                    entrance.and_then(|()| claims.release(mutex, level))
                }
            };
            expected.extend(outcome.err());
        }
        let statements = statements.join(" ");
        let mut laboratory = Laboratory::from_source(&format!("{declarations} {statements}"));
        let (mut machine, host) = laboratory.boot();
        let faults: Vec<_> = host.faults.iter().map(|fault| fault.error).collect();
        assert_eq!(faults, expected, "{statements}");
        for name in &names {
            let node = locate(&machine, name);
            let outcome = machine.call(host, Node::ROOT, "TAKE", &[Object::Node(node)]);
            assert_eq!(outcome.unwrap().integer(), Ok(0));
        }
    }
}
