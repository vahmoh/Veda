// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the Bluetooth service decides without its objects, tested on the
//! host: who may do what ([`rights`]), the devices it knows and their ids
//! ([`devices`]), and when an audio stream's next packet is due
//! ([`media`]).

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod devices;
pub mod media;
pub mod rights;
