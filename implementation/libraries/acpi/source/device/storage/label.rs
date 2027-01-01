// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Persistent memory labels: the small storage area that divides a module into namespaces.

use crate::foundation::bits::enumeration;
use crate::machine::query::interface;
use crate::machine::shape::package;

enumeration! {
    pub enum LabelOutcome: u32 {
        Success = 0,
        Failure = 1,
        InvalidArgument = 2,
        Locked = 3,
        HardwareError = 4,
    }
}

package! {
    pub struct LabelStorage {
        outcome: LabelOutcome,
        size: u32,
        largest_transfer: u32,
    }
}

package! {
    pub struct LabelData<'data> {
        outcome: LabelOutcome,
        data: Option<&'data [u8]>,
    }
}

interface! {
    pub struct PersistentModule {
        label_storage() -> LabelStorage = b"_LSI",
        read_labels<'machine>(offset: u32, length: u32) -> LabelData<'machine> = b"_LSR",
        write_labels(offset: u32, length: u32, data: &[u8]) -> LabelOutcome = b"_LSW",
    }
}
