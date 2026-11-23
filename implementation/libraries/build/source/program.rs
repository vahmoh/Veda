// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The build script of every Veda program on `runtime` alone, which each
//! one's `Cargo.toml` names (`build` in its `[package]`): the linker's
//! arguments for the target it is built for (`build::user_program`). It is
//! no part of the library beside it: Cargo builds it for each program, with
//! that library as the program's build dependency.

fn main() {
    build::user_program();
}
