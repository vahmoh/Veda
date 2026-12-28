// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the GPU VM's `compute` program decides that touches neither Linux
//! nor Veda, apart from the program (`main.rs`) so that its unit tests run
//! on the host:
//!
//! * [`cards`]: what NVIDIA's driver says of the cards it has, as it
//!   writes it in `/proc`.
//! * [`links`]: the names NVIDIA's libraries are loaded by, read out of
//!   the libraries themselves.
//! * [`start`]: what a person's program is started with: the places it is
//!   told to look for programs and libraries, and what of a request is
//!   refused before anything is started.

pub mod cards;
pub mod links;
pub mod start;
