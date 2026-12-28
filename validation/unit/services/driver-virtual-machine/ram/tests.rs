// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `driver_virtual_machine::ram`.

use alloc::vec;
use alloc::vec::Vec;

use super::*;

const GIB: u64 = 1 << 30;

#[test]
fn a_small_guest_has_one_part() {
    let ram = Ram::new(256 << 20, 3 * GIB, 4 * GIB..64 * GIB).unwrap();
    assert_eq!((ram.size(), ram.low_end()), (256 << 20, 256 << 20));
    assert!(ram.high().is_empty());
    assert_eq!(ram.parts().collect::<Vec<_>>(), vec![Part { address: 0, offset: 0, len: 256 << 20 }]);
    assert_eq!(ram.offset(0x1000, 0x2000), Some(0x1000));
    assert_eq!(ram.offset((256 << 20) - 1, 1), Some((256 << 20) - 1));
    assert_eq!(ram.offset((256 << 20) - 1, 2), None);
    assert_eq!(ram.offset(4 * GIB, 1), None);
    // Up to where the machine's devices are, it is still one.
    assert!(Ram::new(3 * GIB, 3 * GIB, 4 * GIB..64 * GIB).unwrap().high().is_empty());
}

#[test]
fn what_does_not_fit_below_goes_above_4_gib() {
    let ram = Ram::new(8 * GIB, 3 * GIB, 4 * GIB..64 * GIB).unwrap();
    assert_eq!((ram.size(), ram.low_end(), ram.high()), (8 * GIB, 3 * GIB, 4 * GIB..9 * GIB));
    assert_eq!(
        ram.parts().collect::<Vec<_>>(),
        vec![Part { address: 0, offset: 0, len: 3 * GIB }, Part { address: 4 * GIB, offset: 3 * GIB, len: 5 * GIB }]
    );
    // The second part's bytes follow the first's in the VMO.
    assert_eq!(ram.offset(4 * GIB, 8), Some(3 * GIB));
    assert_eq!(ram.offset(9 * GIB - 8, 8), Some(8 * GIB - 8));
    assert_eq!(ram.offset(9 * GIB - 8, 9), None);
    // Nothing is RAM between the parts, and nothing spans them.
    assert_eq!(ram.offset(3 * GIB, 1), None);
    assert_eq!(ram.offset(3 * GIB - 4, 8), None);
    assert_eq!(ram.offset(u64::MAX - 4, 8), None);
}

#[test]
fn a_guest_has_no_more_than_the_machine_has_room_for() {
    assert_eq!(Ram::new(63 * GIB, 3 * GIB, 4 * GIB..64 * GIB).map(|r| r.high()), Some(4 * GIB..64 * GIB));
    assert_eq!(Ram::new(63 * GIB + 4096, 3 * GIB, 4 * GIB..64 * GIB), None);
    // A machine without room above has what fits below.
    assert!(Ram::new(3 * GIB, 3 * GIB, 0..0).is_some());
    assert_eq!(Ram::new(3 * GIB + 4096, 3 * GIB, 0..0), None);
    assert_eq!(Ram::new(0, 3 * GIB, 4 * GIB..64 * GIB), None);
    assert_eq!(Ram::new(4097, 3 * GIB, 4 * GIB..64 * GIB), None);
}
