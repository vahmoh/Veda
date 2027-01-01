<!-- SPDX-FileCopyrightText: © 2026 Vahid Mohammadi -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->

# Veda coding conventions

The rules every crate in the repository follows, from its language and
dependencies to its errors, tests and licence headers.

## Language and dependencies

* **Rust 2024 edition, stable toolchain** (tested with 1.101), on the
  development machine and in the toolchain, which builds the same release
  with Veda's target for the programs on the standard library
  ([Rust on Veda](RUST.md)). No nightly features, no `RUSTC_BOOTSTRAP`.
* **Rust only**, performance-critical code included. Third-party software
  that Veda builds (GCC, binutils, musl and Rust for Veda's target, ...)
  is a *port* in `implementation/ports/`: an upstream release pinned by its
  SHA-256, plus a small, explained patch, never copied into the source
  tree. `validation/c` (C and C++) tests that environment, and
  `validation/rust` the standard library on it. Veda's own code is C
  only inside a C library's world, where Rust would need bindings far
  larger than the code: the driver VM renderer's decoder, compiled in
  Mesa's build, and the browser's bridge to WebKit
  (`implementation/applications/browser/source/engine`), whose platform
  subclasses GObject's types and answers its signals. Each is glue, kept
  small; what it serves is Rust.
* **Proven libraries first.** Where a mature, widely used Rust
  implementation exists (of a protocol, cryptography, a file format, text
  handling, numerical code, an ABI), Veda uses it; its own code is what is
  particular to Veda, and the glue that fits libraries to it.
  [Libraries](DEPENDENCIES.md) lists those in use, and what Veda keeps of
  its own and why.
* **Dependencies** are declared in `[workspace.dependencies]`, each with a
  reason. A new one of a library or of a program on `runtime` must build
  `no_std` (see [Library crates](#library-crates)); a program on the
  standard library may use crates that need `std`. Avoid large dependency
  trees, and a second generation of a crate family already used. Measure
  what a dependency adds: without whole-program LTO, what a crate makes
  reachable (generic code instantiated for every case, features left on)
  is in every program that calls it.
* **A library that is wrong is fixed, not worked around in silence**: it
  becomes a port (its release with an explained patch, which Cargo builds
  in its place, as smoltcp and zune-jpeg are), and the bug is reported
  upstream.
* **`core` and `alloc`** are available everywhere; `std` to the programs
  on the standard library (applications, and services that gain from it),
  the host tools and the driver VM's Linux programs.
* **The standard library, or `runtime` alone.** Applications, and services
  that gain from the standard library's threads, channels, files and
  errors or from crates that need it, are programs on the standard library
  (`Program::std` in `automation/source/components.rs`). What the standard
  library stands on or runs before (`init`, the file system, the network
  stack), what drives hardware (the device manager, drivers, the driver
  VM) and what must answer in time (the window system, the sound mixer)
  stays on `runtime` alone (`Program::native`; see
  [Rust on Veda](RUST.md)).
* **`source/` and `library.rs`.** Every crate keeps its code in `source/`,
  where Cargo would look in `src/`, and a library starts at `library.rs`,
  where Cargo would look for `lib.rs`. So its `Cargo.toml` names the file:
  `path = "source/library.rs"` in `[lib]`, or `path = "source/main.rs"` in
  its `[[bin]]`. Nor is a build script `build.rs` beside `Cargo.toml`, where
  Cargo would look for one: `build` in `[package]` names it. The programs on
  `runtime` alone share the `build` crate's
  (`implementation/libraries/build/source/program.rs`); the kernel's is
  `source/link.rs`, the browser's `source/engine/build.rs`, beside the C it
  compiles.

## Architectures

Veda runs on AMD64 (x86-64) and ARM64 (AArch64). What depends on the
processor architecture or its platform (a PC's devices and firmware, or
those of an Arm server) is kept apart, so that another architecture can be
added without touching code that is not its own.

* **Its own directory.** A crate keeps such code in
  `source/architectures/<architecture>/`
  (`implementation/kernel/source/architectures/arm64`,
  `automation/source/architectures/arm64` and others). Nothing outside
  those directories names an architecture's instructions, registers,
  system call numbers or calling conventions, or its platform's devices (a
  PC's interrupt controllers, timers, keyboard controller and IOMMU);
  drivers of devices on a bus (PCI's, USB's) are each device's, not an
  architecture's.
* **One module, `architecture`.** The rest of the crate reaches that code
  only through `architecture`, whose items every architecture provides
  with the same names and meanings. The kernel's
  (`implementation/kernel/source/architectures/mod.rs`) and `automation`'s
  (`automation/source/architecture.rs`) document their interface in a table.
  Its vocabulary is architecture-neutral: the clock's counter, not the
  TSC; a thread's TLS pointer, not its FS base. Code in
  `source/architectures/<architecture>/` may use the rest of its crate.
* **Chosen by what the code does:**
  * Code that runs on the architecture (the loader, the kernel, the
    runtime, services, tests) takes the module of its compile target:
    `#[cfg(target_arch = "x86_64")] #[path = "architectures/amd64/mod.rs"] mod architecture;`.
  * Knowledge of an architecture's formats that tools need on any machine
    (executables' machine types, the IOMMU's tables, the virtual devices
    of the hypervisor's guests) is a public module named after it
    (`elf::amd64`, `iommu::amd64`, `hv::amd64`), compiled on every host
    for host tests and build tools too; `NATIVE` names the one of the
    architecture compiled for, where a crate needs it.
  * Build scripts (what `build` names in a crate's `[package]`) and tools
    (`build`, `automation`) run on the build machine, but their
    architecture is the one Veda is built for (a build script's `TARGET`,
    `automation`'s `architecture`), never the one they run on.
  * Code that differs by what a crate is built as, not by the target,
    takes a Cargo feature. The POSIX layer and the media decoder's Rust
    half are static libraries of C programs by the feature `layer`.
* **Outside `source/`,** what tools read from places of their own is in each
  place's `architectures/<architecture>/`, where the tool allows it:

| What | Where |
|------|-------|
| Cargo's settings of the targets | `.cargo/architectures/<architecture>/config.toml`, which `.cargo/config.toml` includes |
| The ports' settings | `implementation/ports/architectures/<architecture>/settings.sh` |
| A port's changes for the architecture (a patch applied after the port's own; the driver VM's kernel options) | `implementation/ports/<port>/architectures/<architecture>/` |
| What the C tests expect of the architecture | `validation/c/architectures/<architecture>/` |
| The GUI scripts that hold only on its machine | `validation/ui/architectures/<architecture>/` |
| Its Rust targets (rustup reads them nowhere else) | `rust-toolchain.toml` |

## Targets

`automation/source/architectures/<architecture>` names them for the build.
On AMD64:

| Component | Target | Notes |
|-----------|--------|-------|
| `implementation/bootloader/` (the UEFI loader) | `x86_64-unknown-uefi` | Freestanding, soft-float, PE/COFF (the format UEFI's firmware starts) |
| `implementation/kernel/` | `x86_64-unknown-none` | Freestanding, soft-float, an ELF64 executable linked at its address, which the loader is built with |
| User space on `runtime` alone (`implementation/libraries/`, the system services in `implementation/services/`, `implementation/drivers/`) | `x86_64-unknown-linux-musl`, `#![no_std]` | Hard-float SSE2, position-independent ELF64 executables with nothing of Linux's or musl's, linked by `rust-lld` |
| User space on the standard library (`implementation/applications/`, the services that use it) | `x86_64-unknown-veda` (the `rust` port's) | Static position-independent ELF executables on the C library, linked by `x86_64-veda-gcc`; Veda's libraries in them as they are, `no_std` |
| `implementation/libraries/posix` (in the C library), `implementation/services/media-decoder`'s Rust half | `x86_64-unknown-none` | The System V ABI of C programs; linked into musl's `libc.a` |
| C programs | `x86_64-veda` (GCC) | Static ELF executables on musl |
| The standard library's tests (`validation/rust`) | `x86_64-unknown-veda` | As above, each also at a fixed address |
| The driver VM's programs (`implementation/guests/linux/`) | `x86_64-unknown-linux-musl` | Static, on Linux; built from `implementation/guests/linux/` (its `.cargo/config.toml`) into `target/guest` |
| `automation/`, host tools | The host's (`std`) | |

On ARM64 the same components take these targets. All but the kernel's and
the loader's are hard-float, and programs follow the AAPCS64:

| Component | Target | Notes |
|-----------|--------|-------|
| The UEFI loader | `aarch64-unknown-uefi` | |
| The kernel | `aarch64-unknown-none-softfloat` | |
| User space on `runtime` alone, the POSIX layer, the media decoder's Rust half | `aarch64-unknown-linux-musl`, `#![no_std]` | `aarch64-unknown-none`'s `core` is compiled to run where it is linked, which a shared library cannot hold |
| User space on the standard library, its tests | `aarch64-unknown-veda` (the `rust` port's) | |
| C programs | `aarch64-veda` (GCC) | |
| The driver VM's programs | `aarch64-unknown-linux-musl` | |

## Library crates

* **`no_std`.** Libraries are `#![no_std]` (with `extern crate alloc;` when
  they allocate), to run inside Veda, in programs on `runtime` and on the
  standard library alike, **and** be unit-tested on the host. A part only
  programs on the standard library have is under
  `#[cfg(target_os = "veda")]`, with `extern crate std;`
  (`apps_common::store`). Tests use `#[cfg(test)] extern crate std;`,
  never `cfg_attr(not(test), no_std)`.
* **A program's library.** What a system service or an application
  decides without its objects or its window (`init`'s manifests, the
  compositor's window manager, the VFS's file systems, the Calculator's
  arithmetic, Interceptor's game) is its package's library,
  `source/library.rs` beside the program's `source/main.rs`, unit-tested on
  the host (`cargo test -p <program>`), not a crate of its own in another
  directory: a program's package is its `Cargo.toml` and `source/` (and an
  application's manifest, `<name>.app`). The package depends on `runtime`
  for Veda's targets alone, the user target and Veda's own
  (`[target.'cfg(any(target_os = "veda", target_env = "musl"))'.dependencies]`):
  on the host, `runtime`'s `runtime` feature (the program's entry point,
  allocator and panic handler) would clash with `std`'s in the library's
  tests. What else only the program needs on Veda goes there too, such as
  the compositor's `gl` with its `veda` feature. The program builds for its
  target alone: `cargo automation clippy` checks the library on the host,
  and the program for its target. The library has the package's name, as
  the program uses it (`calculator::Calculator`): a protocol of the same
  name is imported under another (`proto::lock::lock as protocol`), and
  another program depending on the library may rename it (Settings'
  `screensavers`). Where both have part of a module, the library's is the
  directory's `library.rs`, beside the program's `mod.rs` (the device
  manager's `gpio`).
* **The kernel's library.** The kernel's package has one as well
  (`implementation/kernel/source/library.rs`): what the kernel decides that
  takes neither the hardware nor its own state, such as the slabs of its heap,
  rather than a crate that the kernel alone uses. The kernel reaches it by the
  package's name (`kernel::memory::slabs`), and its own modules by `crate`.
  Where both have part of a module, the library's is the directory's
  `library.rs`, beside the kernel's `mod.rs`. On the host the library alone is
  checked and tested: the kernel has a panic handler of its own, as `std`
  has.
* **The loader's library.** The loader's package has one too
  (`implementation/bootloader/source/library.rs`): what the loader decides
  that takes neither the firmware nor the hardware, such as what the
  firmware's memory map says to the kernel (`bootloader::memory`) or Veda's
  place in the order the firmware starts systems in (`bootloader::order`). It
  is used, checked and tested as the kernel's is. What another component
  writes for the loader to read, such as `LOADER.CFG` or the lock of an
  encrypted home, stays in a library they share (`bootorder`, `encryption`),
  so that the tests of the one that writes it read it as the loader does.
* **Floating point.** `sqrt`, `sin`, `floor`, `powf` and the like are
  **not** in `core` on stable: use `libm` (`libm::sinf(x)`) or num-traits'
  `Float`, whose methods are libm's (`use num_traits::Float;` gives
  `x.sqrt()`, `x.sin()`, ... on `f32` and `f64`). Where `std` is linked
  (host tests) its methods win over `Float`'s, so code that must give the
  same results on the host and in Veda calls `libm` (or `Float::sin(x)`).
* **Soft-float.** Check that a library builds for the kernel's soft-float
  target, which has no `std`:
  `cargo build -p <crate> --target x86_64-unknown-none`, or
  `--target aarch64-unknown-none-softfloat`
  (`.cargo/architectures/<architecture>/config.toml` gives the RustCrypto
  and dalek crates their portable code there, as LLVM cannot build their
  SIMD code for it). Building Veda (`cargo automation build`), whose programs on
  `runtime` link without `std`, is the final check. `image`, for user space
  only, does not build soft-float (`fast_image_resize`'s SIMD code), nor
  does `shell-common`, which decodes wallpapers with it.

## Memory order

ARM64's processors reorder what AMD64's do not: another processor or a
device may see a processor's writes in another order, and its reads may
pass each other. What a missing order breaks is rare, and cannot show on
AMD64, so order is written down, not tested for.

* **Publish with `Release`, find with `Acquire`.** An index of a ring, a
  flag, a pointer or a length that says other memory is ready is stored
  with `Release` and loaded with `Acquire`. `Relaxed` is for a value that
  says nothing of other memory: a statistic, or what a lock already orders.
* **Volatile orders nothing.** `read_volatile` and `write_volatile` keep the
  compiler from merging or dropping an access, and no more. Memory shared
  with another processor, process or guest goes through atomics.
* **Devices need their own barrier.** `core::sync::atomic::fence` does not
  reach them on ARM64, and compiles to nothing that they see. `abi::barrier`
  does: `DmaBuffer::publish` (`proto::pci`) before the register that tells
  a device to look, `DmaBuffer::observe` after the flag that says it is
  done, and `abi::barrier::device_complete` before telling a driver that
  write-combining memory holds what it is to show.
* **Code is memory too.** What is written and then run needs the caches
  told, which AMD64's do by themselves: the kernel's `sync_instructions`
  does it for pages it maps, and a program's JIT calls
  `__builtin___clear_cache`.

## Pixels and colours

* Pixels are `u32` in `0xAARRGGBB` order: bytes `B, G, R, A` in memory,
  as in the BGRX framebuffer.
* Decoded images (`image`) use straight (non-premultiplied) alpha.
* Render targets in `gfx` use **premultiplied** alpha.

## Performance

QEMU runs Veda on KVM where the host has it, and otherwise on its TCG
emulator, roughly 5 to 20 times slower than native code. Hot loops (pixel
processing, rasterisation, codecs) avoid per-pixel divisions, allocation
and bounds-check-heavy indexing, prefer integer or fixed-point arithmetic
where it is natural, and process data in cache-friendly order. TCG
emulates SSE integer multiplies and shuffles with slow helper calls, so a
loop LLVM auto-vectorises can run several times slower than its scalar
form: check the generated code of hot loops, and keep them scalar where
needed. Always build the OS with optimisations (`--release`,
`cargo automation`'s default).

## Robustness and errors

* Never panic on malformed input (files, IPC messages, user data): return
  a crate-specific error enum that implements `core::fmt::Display`.
* `unsafe` blocks carry a `// SAFETY:` comment saying why they are sound.
* Public items have doc comments; every module starts with a `//!`
  overview, after its [licence header](#licence-headers).

## Formatting and testing

* `cargo fmt` (`rustfmt.toml`: `max_width = 120`; the ACPI library and its
  tests keep rustfmt's own style, with a `rustfmt.toml` beside each).
* `cargo automation clippy`: Clippy over every crate as Veda builds it,
  warnings as errors (the programs on the standard library with the
  toolchain's Clippy, which knows Veda's target).
* **Tests are in `validation/`**; `implementation/` is logic alone, which
  a test of `automation`'s checks (its own are beside its code). A crate's
  unit tests are at its path in `validation/unit/`, without `source/`:
  those of `implementation/libraries/image/source/exif.rs` are
  `validation/unit/libraries/image/exif/tests.rs`, and those of a
  `library.rs` or a `mod.rs` are its directory's `tests.rs`. Their stand-ins
  and their data are beside them. The ACPI library's are a crate of their
  own instead (`validation/unit/libraries/acpi/library.rs`, which its
  manifest names) and use it as other crates do.
* **A unit test is a module of the code it tests**, so that it reaches what
  is private there. The code names the file of its tests at its end:

  ```rust
  #[cfg(test)]
  #[path = "../../../../validation/unit/libraries/image/exif/tests.rs"]
  mod tests;
  ```

  Beyond such lines, what is for tests stays with the code only where it
  has to be inside what they test (a field they read, a branch they take).
* `cargo test -p <crate>` runs a crate's unit tests;
  `cargo automation test` runs the full suite, with the integration tests
  in QEMU.

## Licence headers

Every file of Veda's own starts with its copyright and its licence, as
SPDX tags in the file's comment syntax:

```rust
// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The module's overview.
```

* **The licence** is Veda's, the GPL version 3 (`LICENSE`), but for the
  code that Mesa's build compiles with Mesa: the driver VM's renderer
  (`implementation/guests/linux/renderer/decoder`,
  `implementation/guests/linux/renderer/drm`) is under the MIT licence, as
  Mesa is.
* **The year** is the one the file was first published in.
* **Only what has to be first** comes before the header: a script's `#!`
  line, an HTML page's `<!doctype html>`, an XML declaration. In C, C++ and
  JavaScript the header opens the file's first comment; Markdown, HTML and
  SVG have it in HTML comments.
* **Files whose format has no comments** go without (images, fonts,
  videos, test vectors, JSON, `documentation/website/CNAME`), as do
  `Cargo.lock`, which Cargo writes, licence texts, and the ports' patches,
  which change other projects' files.
* **A test** of `automation`'s (`automation/source/licence.rs`), run by
  `cargo automation test`, checks every file of the repository, and
  every new one Git does not ignore.
