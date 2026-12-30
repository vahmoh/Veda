// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `compute::sizing`.

use super::*;

#[test]
fn the_gpu_vm_takes_half_of_what_the_computer_can_spare() {
    // 16 GiB, mostly free: half.
    assert_eq!(memory(16 * GIB, 14 * GIB), Some(8 * 1024));
    // 16 GiB with 6 free: what is free but for Veda's share.
    assert_eq!(memory(16 * GIB, 6 * GIB), Some(5 * 1024));
    // A large computer: no more than the most.
    assert_eq!(memory(256 * GIB, 250 * GIB), Some(32 * 1024));
    // Too little to spare.
    assert_eq!(memory(16 * GIB, 2 * GIB), None);
    assert_eq!(memory(3 * GIB, 3 * GIB), None);
    assert_eq!(memory(0, 0), None);
    // Whole multiples of 2 MiB.
    assert_eq!(memory(16 * GIB, 4 * GIB + 3 * MIB), Some(3 * 1024 + 2));
}

#[test]
fn the_driver_is_fetched_where_there_is_memory_for_it() {
    // Without a home disk, as on a live system. NVIDIA's installer of
    // release 620.73.04, and what is kept of it.
    let installer = 412_406_429;
    assert!(store(installer) >= 696 * MIB && store(installer) < GIB);
    // It takes what is kept, the unpacking and Veda's share: 1.9 GiB.
    let needed = store(installer) + 128 * MIB + GIB;
    assert_eq!(fetch(installer, Room::Memory, 16 * GIB, 14 * GIB), Ok(()));
    assert_eq!(fetch(installer, Room::Memory, 8 * GIB, needed), Ok(()));
    assert_eq!(fetch(installer, Room::Memory, 8 * GIB, needed - 1), Err(Short::Now(needed)));
    assert_eq!(fetch(installer, Room::Memory, 16 * GIB, GIB), Err(Short::Now(needed)));
    // A computer that could never give a GPU VM its least is told so,
    // whatever is free.
    assert_eq!(fetch(installer, Room::Memory, 3 * GIB, 3 * GIB), Err(Short::Ever(4 * GIB)));
    assert_eq!(fetch(installer, Room::Memory, 4 * GIB - 1, 4 * GIB - 1), Err(Short::Ever(4 * GIB)));
    assert_eq!(fetch(installer, Room::Memory, 4 * GIB, 3 * GIB), Ok(()));
    // A test's small file takes little more than Veda's share.
    assert_eq!(fetch(MIB, Room::Memory, 6 * GIB, GIB + 130 * MIB), Ok(()));
    assert_eq!(fetch(u64::MAX, Room::Memory, u64::MAX, u64::MAX), Ok(()));
}

#[test]
fn on_a_home_disk_the_driver_s_files_take_room_there_and_not_in_memory() {
    let installer = 412_406_429;
    let files = store(installer);
    // What unpacking takes and Veda's share.
    let memory = 128 * MIB + GIB;
    assert_eq!(fetch(installer, Room::Disk(500 * GIB), 16 * GIB, 14 * GIB), Ok(()));
    assert_eq!(fetch(installer, Room::Disk(files), 16 * GIB, 14 * GIB), Ok(()));
    // A disk without the room, whatever memory is free.
    assert_eq!(fetch(installer, Room::Disk(files - 1), 16 * GIB, 14 * GIB), Err(Short::Disk(files)));
    assert_eq!(fetch(installer, Room::Disk(0), 16 * GIB, 14 * GIB), Err(Short::Disk(files)));
    // Memory too full to hold the files does not matter where they go to
    // the disk.
    assert_eq!(fetch(installer, Room::Disk(files), 8 * GIB, memory), Ok(()));
    assert_eq!(fetch(installer, Room::Memory, 8 * GIB, memory), Err(Short::Now(files + memory)));
    assert_eq!(fetch(installer, Room::Disk(files), 8 * GIB, memory - 1), Err(Short::Now(memory)));
    // No disk makes a computer that could never give a GPU VM its least
    // one that can.
    assert_eq!(fetch(installer, Room::Disk(500 * GIB), 4 * GIB - 1, 4 * GIB - 1), Err(Short::Ever(4 * GIB)));
}

#[test]
fn the_gpu_vm_takes_half_the_processors() {
    assert_eq!([1, 2, 4, 12, 64].map(processors), [1, 1, 2, 6, 16]);
}
