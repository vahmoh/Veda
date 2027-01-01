// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of dependencies: needed devices, the global lock and mutexes shared with the firmware.

use acpi::bytecode::assembly::{Buffer, Package};
use acpi::device::Device;
use acpi::device::configuration::dependency::SharedMutex;
use acpi::machine::object::Object;
use acpi::machine::sequence::Sequence;

use crate::{answers, name, path};

#[test]
fn devices_need_each_other() {
    let path = path("\\DEV1");
    answers! {
        Device,
        (
            name("_DEP", Package((path,))),
            name("_GLK", 0_u8),
            name("_DLM", Package((Package((path, Buffer(&[1]))), Package((path,))))),
        ),
        |other|
        dependencies() => Sequence::new(&[other]),
        needs_global_lock() => false,
        shared_mutexes() => Sequence::new(&[
            SharedMutex {
                mutex: other,
                guarded: Object::Buffer(&[1]),
            },
            SharedMutex {
                mutex: other,
                guarded: Object::Uninitialized,
            },
        ]),
    }
}
