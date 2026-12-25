// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The key to the person's files, if they are encrypted: the loader opened
//! it with the password that was typed as the computer started, and it came
//! here through the kernel and init, each of which kept nothing of it.

use abi::map_flags::{READ, WRITE};
use abi::startup::role;
use encryption::{KEY, Key};
use runtime::Vmo;
use runtime::vm::Mapping;

/// The key, the first time this is called; `None` if the files are not
/// encrypted, or the password was not typed. The memory that it came in is
/// wiped.
pub fn take() -> Option<Key> {
    let vmo = Vmo::from_handle(runtime::env::take_handle(role::HOME_KEY)?);
    // Read where it is: the kernel would copy it through memory of its own.
    let page = Mapping::new(vmo, abi::PAGE_SIZE, READ | WRITE).ok()?;
    // SAFETY: this handle was the only one to the memory.
    let bytes = unsafe { page.as_mut_slice() };
    bytes.first_chunk_mut::<KEY>().map(Key::take)
}
