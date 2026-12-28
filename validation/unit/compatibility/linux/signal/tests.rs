// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `linux_compatibility::signal`.

use super::*;

#[test]
fn alternate_stacks_say_where_handlers_run() {
    let off = AltStack::default();
    assert_eq!(off.top_for(0x7000, true), None);
    assert_eq!(off.reported(0x7000), (0, sig::SS_DISABLE, 0));
    let s = AltStack { sp: 0x1_0000, size: 0x4000, flags: 0 };
    assert!(s.on(0x1_2000) && s.on(0x1_4000) && !s.on(0x1_0000) && !s.on(0x7000));
    // A handler that asks for it runs at its top, unless the thread is
    // on it already; one that does not, where the thread is.
    assert_eq!(s.top_for(0x7000, true), Some(0x1_4000));
    assert_eq!(s.top_for(0x1_2000, true), None);
    assert_eq!(s.top_for(0x7000, false), None);
    // A frame must not run off it.
    assert!(s.fits(0x1_3000, 0x7000, true));
    assert!(!s.fits(0x0_f000, 0x7000, true));
    assert!(s.fits(0x0_f000, 0x7000, false));
    assert_eq!(s.reported(0x1_2000).1, sig::SS_ONSTACK);
    let disarm = AltStack { flags: sig::SS_AUTODISARM, ..s };
    assert_eq!(disarm.reported(0x7000).1, sig::SS_AUTODISARM);
}
