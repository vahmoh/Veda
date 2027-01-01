// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The global lock: the word of memory through which system and firmware exclude each other.

use core::sync::atomic::{AtomicU32, Ordering};

use crate::foundation::error::{Error, Result};

const IS_PENDING: u32 = 1;
const IS_OWNED: u32 = 2;

#[derive(Clone, Copy, Debug)]
pub struct GlobalLock<'memory> {
    word: &'memory AtomicU32,
}

impl<'memory> GlobalLock<'memory> {
    #[must_use]
    pub const fn new(word: &'memory AtomicU32) -> Self {
        Self { word }
    }

    pub fn acquire(self) -> Result<()> {
        let previous = self.change(|word| {
            let pending = if word & IS_OWNED == 0 { 0 } else { IS_PENDING };
            (word & !IS_PENDING) | IS_OWNED | pending
        });
        if previous & IS_OWNED == 0 {
            Ok(())
        } else {
            Err(Error::Pending)
        }
    }

    #[must_use = "the firmware waits for a signal if it wanted the lock meanwhile"]
    pub fn release(self) -> bool {
        let previous = self.change(|word| word & !(IS_PENDING | IS_OWNED));
        previous & IS_PENDING != 0
    }

    fn change(self, change: impl Fn(u32) -> u32) -> u32 {
        self.word
            .update(Ordering::AcqRel, Ordering::Acquire, change)
    }
}
