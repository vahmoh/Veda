// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the installer decides and writes, apart from the service that
//! does it (`main.rs`): tested on the host, against disks in memory.

pub mod boot;
pub mod fat;
pub mod home;
pub mod install;
pub mod survey;
