// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `init::connections`.

use alloc::vec::Vec;

use super::*;

fn program(koid: u64) -> ClientIdentity {
    ClientIdentity { koid, app: true, ..Default::default() }
}

fn service(koid: u64) -> ClientIdentity {
    ClientIdentity { koid, service: true, ..Default::default() }
}

#[test]
fn a_program_has_so_many_and_all_together_so_many() {
    let bounds = Bounds { few: 2, own: 5, all: 10 };
    assert!(bounds.admit(4, 4) && !bounds.admit(5, 5));
    // The others have what there is: a few it still has.
    assert!(bounds.admit(1, 10) && !bounds.admit(2, 10));
    // Every program the kernel lets `init` start may have its few, and
    // all together the rest, of the handles `init` has.
    for bounds in [CONNECTIONS, WAITING, SERVICES] {
        assert!(bounds.few < bounds.own && bounds.own < bounds.all);
    }
    let most = |b: Bounds| b.few * 1024 + b.all;
    assert!(most(CONNECTIONS) + most(WAITING) + most(SERVICES) < abi::PORT_MAX_REGISTRATIONS / 2);
    // The programs' services listed leave room for the system's.
    assert!(most(SERVICES) * (4 + MAX_NAME) < abi::CHANNEL_MAX_BYTES / 2);
}

#[test]
fn connections_are_taken_in_the_order_they_came() {
    let mut waiting = Waiting::new();
    for (n, name) in [(1, "vfs"), (2, "audio"), (3, "vfs"), (4, "vfs")] {
        waiting.add(name, n, program(n)).unwrap();
    }
    assert_eq!(waiting.services().collect::<Vec<_>>(), ["audio", "vfs"]);
    let next = |waiting: &mut Waiting<u64>, name| waiting.next(name).map(|(n, who)| (n, who.koid));
    assert_eq!(next(&mut waiting, "vfs"), Some((1, 1)));
    // One that comes meanwhile is after those.
    waiting.add("vfs", 5, program(5)).unwrap();
    waiting.retain(|&n| n != 3);
    assert_eq!(next(&mut waiting, "vfs"), Some((4, 4)));
    assert_eq!(next(&mut waiting, "vfs"), Some((5, 5)));
    assert!(!waiting.has("vfs") && waiting.has("audio"));
    assert_eq!(next(&mut waiting, "vfs"), None);
    waiting.retain(|_| false);
    assert_eq!(waiting.services().count(), 0);
}

#[test]
fn one_program_cannot_keep_the_others_from_waiting() {
    let mut waiting = Waiting::new();
    let mut had = 0;
    // Sixteen that connect without end have all the places.
    for koid in 1..=20 {
        had += (0..1000).take_while(|_| waiting.add("slow", (), program(koid)).is_ok()).count();
    }
    assert_eq!(had, WAITING.all + 4 * WAITING.few);
    // Another still has its few, a system service all of its own.
    let taken = |waiting: &mut Waiting<()>, who: &ClientIdentity| {
        (0..1000).take_while(|_| waiting.add("vfs", (), who.clone()).is_ok()).count()
    };
    assert_eq!(taken(&mut waiting, &program(99)), WAITING.few);
    assert_eq!(taken(&mut waiting, &service(100)), WAITING.own);
    // One refused is given back, for another attempt.
    assert_eq!(waiting.add("vfs", (), program(1)).unwrap_err().1.koid, 1);
}
