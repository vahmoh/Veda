// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The kernel's build script (`build` in its `Cargo.toml`), which runs on
//! the build machine and is no part of the kernel: link the kernel as an
//! ELF64 executable at a fixed address in the higher half, as its
//! architecture says (`architectures/<architecture>/link.rs`).

#[path = "architectures/amd64/link.rs"]
mod amd64;
#[path = "architectures/arm64/link.rs"]
mod arm64;

fn main() {
    // The crate's paths (`#[path]`'s are this file's): Cargo runs a build
    // script in its crate's directory.
    println!("cargo:rerun-if-changed=source/link.rs");
    println!("cargo:rerun-if-changed=source/architectures/amd64/link.rs");
    println!("cargo:rerun-if-changed=source/architectures/arm64/link.rs");
    let target = std::env::var("TARGET").unwrap_or_default();
    let link_args = match target.as_str() {
        amd64::TARGET => amd64::LINK_ARGS,
        arm64::TARGET => arm64::LINK_ARGS,
        // Building for the host (e.g. `cargo check --workspace`): nothing to do.
        _ => return,
    };
    for arg in link_args {
        println!("cargo:rustc-link-arg-bins={arg}");
    }
}
