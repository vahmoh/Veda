// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the compute service decides without I/O, tested on the host
//! (documentation/NVIDIA.md; the service itself is `main.rs`):
//!
//! - [`policy`]: who may fetch and remove the driver, and who may run
//!   programs on the cards.
//! - [`keep`]: which of the files in NVIDIA's installer are kept, and
//!   where: the firmware of the cards this computer has and what programs
//!   compute with, not what draws on a screen.
//! - [`record`]: the record of what is kept, by which the service knows at
//!   its start that the driver is here, whole.
//! - [`sizing`]: how much of the computer the GPU VM is given.
//! - [`options`]: what the kernel command line tells the service, for
//!   testing Veda.
//! - [`download`]: a large file read as it arrives, checked against the
//!   size and SHA-256 it was published with, which goes on from where it
//!   stopped when the connection fails.

pub mod download;
pub mod keep;
pub mod options;
pub mod policy;
pub mod record;
pub mod sizing;
