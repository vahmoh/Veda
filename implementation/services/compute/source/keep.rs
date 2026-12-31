// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Which of the files in NVIDIA's installer are kept, and where.
//!
//! The installer holds NVIDIA's whole driver for Linux: what draws on a
//! screen (OpenGL, Vulkan, X and Wayland), video, ray tracing, the kernel
//! modules' own source, documentation: 1.2 GiB of release 620.73.04. The
//! GPU VM computes, and what is kept takes room on the home disk, or memory
//! where there is none (the service's `store`), so the service keeps only:
//!
//! - **firmware** (`firmware/`), for the families of cards this computer
//!   has: the driver starts no card without it;
//! - **libraries** programs compute through, by their names
//!   ([`LIBRARIES`]): CUDA's driver library and what it compiles with,
//!   NVIDIA's management library, OpenCL, and the video codecs CUDA
//!   programs use. CUDA's library loads its compilers and some others by
//!   name when a program asks for what they do; which of the installer's
//!   it names, and why each is kept or not, `cargo automation nvidia`
//!   says of an installer (documentation/NVIDIA.md, Testing);
//! - **programs** ([`PROGRAMS`]): `nvidia-smi` and CUDA's multi-process
//!   service;
//! - NVIDIA's licence, as it came with the files, and the line that tells
//!   OpenCL programs where NVIDIA's OpenCL is.
//!
//! Of release 620.73.04 that is 668 MiB with today's cards.
//!
//! Everything is kept under the name NVIDIA gave it, in a directory for
//! its kind. The names programs load a library by (`libcuda.so.1` for
//! `libcuda.so.620.73.04`) are in the libraries themselves, and the GPU
//! VM makes them from there.

use nvidia::chip::Firmware;

/// The libraries kept, by their names up to `.so`.
pub const LIBRARIES: [&str; 13] = [
    // CUDA's driver library, and its debugger's.
    "libcuda",
    "libcudadebugger",
    // What CUDA compiles programs for the card with: from NVVM's
    // intermediate code, from PTX, and from the tiles' (CUDA Tile), each
    // loaded by CUDA's library when a program brings such code.
    "libnvidia-nvvm",
    "libnvidia-nvvm70",
    "libnvidia-ptxjitcompiler",
    "libnvidia-tileiras",
    "libnvidia-gpucomp",
    // The management library (`nvidia-smi`, and every program that asks
    // what cards there are).
    "libnvidia-ml",
    // OpenCL: NVIDIA's, and the loader programs link with.
    "libnvidia-opencl",
    "libOpenCL",
    // Video decoding and encoding on the card, and optical flow.
    "libnvcuvid",
    "libnvidia-encode",
    "libnvidia-opticalflow",
];

/// The programs kept.
pub const PROGRAMS: [&str; 4] = ["nvidia-smi", "nvidia-debugdump", "nvidia-cuda-mps-control", "nvidia-cuda-mps-server"];

/// The directories of the store.
pub const FIRMWARE: &str = "firmware";
pub const LIBRARY: &str = "lib";
pub const PROGRAM: &str = "bin";
/// NVIDIA's licence, as the installer has it.
pub const LICENCE: &str = "LICENSE";
/// The file that names NVIDIA's OpenCL library for OpenCL's loader.
pub const OPENCL: &str = "nvidia.icd";

/// The store's record of what it holds ([`crate::record`]), and who agreed
/// to NVIDIA's licence and when: the service's own files, beside
/// NVIDIA's.
pub const RECORD: &str = "record";
pub const AGREEMENT: &str = "agreement";

/// Whether `name` is the library `library` (`libcuda` is `libcuda.so` and
/// `libcuda.so.620.73.04`, not `libcudadebugger.so.1`).
fn is_library(name: &str, library: &str) -> bool {
    name.strip_prefix(library)
        .and_then(|rest| rest.strip_prefix(".so"))
        .is_some_and(|v| v.is_empty() || v.starts_with('.'))
}

/// Whether the firmware file `name` is for cards of `family`
/// (`gsp_ga10x.bin`, `ucodes_ga10x.bin`, `gsp_log_ga10x.bin`).
fn is_firmware_of(name: &str, family: Firmware) -> bool {
    family.files().contains(&name) || family.log() == name
}

/// Where the file the installer has at `path` is kept in the store, for a
/// computer whose cards are of `families`; `None` for a file that is not
/// kept. `path` is as the installer's reader gives it: relative, with no
/// empty, `.` or `..` component.
pub fn place(path: &str, families: &[Firmware]) -> Option<String> {
    if let Some(name) = path.strip_prefix("firmware/") {
        let kept = !name.contains('/') && families.iter().any(|&family| is_firmware_of(name, family));
        return kept.then(|| format!("{FIRMWARE}/{name}"));
    }
    // Everything else that is kept is at the installer's top.
    if path.contains('/') {
        return None;
    }
    if LIBRARIES.iter().any(|library| is_library(path, library)) {
        Some(format!("{LIBRARY}/{path}"))
    } else if PROGRAMS.contains(&path) {
        Some(format!("{PROGRAM}/{path}"))
    } else if path == LICENCE || path == OPENCL {
        Some(path.to_string())
    } else {
        None
    }
}

/// What is missing from `kept` (the places of the files kept) for the
/// driver to start cards of `families` and for a CUDA program to run:
/// in words, or `None` if nothing is. An installer that lacks any of it
/// is not NVIDIA's driver as this release of Veda knows it.
pub fn missing<'a>(kept: impl IntoIterator<Item = &'a str> + Clone, families: &[Firmware]) -> Option<String> {
    let has = |place: &str| kept.clone().into_iter().any(|k| k == place);
    for family in families {
        for file in family.files() {
            if !has(&format!("{FIRMWARE}/{file}")) {
                return Some(format!("the firmware {file}"));
            }
        }
    }
    for library in ["libcuda", "libnvidia-ml"] {
        let found = kept
            .clone()
            .into_iter()
            .filter_map(|k| k.strip_prefix(LIBRARY)?.strip_prefix('/'))
            .any(|name| is_library(name, library));
        if !found {
            return Some(format!("the library {library}"));
        }
    }
    (!has(LICENCE)).then(|| "NVIDIA's licence".to_string())
}

#[cfg(test)]
#[path = "../../../../validation/unit/services/compute/keep/tests.rs"]
mod tests;
