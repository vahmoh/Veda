// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Dependencies: the devices that must work first and the lock a device shares with the firmware.

use crate::machine::object::Object;
use crate::machine::query::{Device, interface};
use crate::machine::sequence::Sequence;
use crate::machine::shape::{Named, package};

package! {
    pub struct SharedMutex<'data> {
        mutex: Named<'data>,
        guarded: Object<'data> = Object::Uninitialized,
    }
}

interface! {
    Device {
        dependencies<'machine>() -> Sequence<'machine, Named<'machine>> = b"_DEP",
        needs_global_lock() -> bool = b"_GLK",
        shared_mutexes<'machine>() -> Sequence<'machine, SharedMutex<'machine>> = b"_DLM",
    }
}
