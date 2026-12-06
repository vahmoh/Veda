// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Which of the files in NVIDIA's installer are kept, and where.
//!
//! The installer holds NVIDIA's whole driver for Linux: what draws on a
//! screen (OpenGL, Vulkan, X and Wayland), video, ray tracing, the kernel
//! modules' own source, documentation: 1.2 GiB of release 620.73.04. The
//! GPU VM computes, and what is kept is kept in memory (the service's
//! `store` says why), so the service keeps only:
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
mod tests {
    use super::*;

    const BOTH: [Firmware; 2] = Firmware::ALL;

    #[test]
    fn what_computes_is_kept_and_what_draws_is_not() {
        for (path, place_) in [
            ("libcuda.so.620.73.04", Some("lib/libcuda.so.620.73.04")),
            ("libcudadebugger.so.620.73.04", Some("lib/libcudadebugger.so.620.73.04")),
            ("libnvidia-ml.so.620.73.04", Some("lib/libnvidia-ml.so.620.73.04")),
            ("libnvidia-nvvm.so.620.73.04", Some("lib/libnvidia-nvvm.so.620.73.04")),
            ("libnvidia-nvvm70.so.4", Some("lib/libnvidia-nvvm70.so.4")),
            ("libnvidia-ptxjitcompiler.so.620.73.04", Some("lib/libnvidia-ptxjitcompiler.so.620.73.04")),
            ("libnvidia-tileiras.so.620.73.04", Some("lib/libnvidia-tileiras.so.620.73.04")),
            ("libnvidia-gpucomp.so.620.73.04", Some("lib/libnvidia-gpucomp.so.620.73.04")),
            ("libnvidia-opencl.so.620.73.04", Some("lib/libnvidia-opencl.so.620.73.04")),
            ("libOpenCL.so.1.0.0", Some("lib/libOpenCL.so.1.0.0")),
            ("libnvcuvid.so.620.73.04", Some("lib/libnvcuvid.so.620.73.04")),
            ("nvidia-smi", Some("bin/nvidia-smi")),
            ("nvidia-cuda-mps-server", Some("bin/nvidia-cuda-mps-server")),
            ("nvidia-debugdump", Some("bin/nvidia-debugdump")),
            ("LICENSE", Some("LICENSE")),
            ("nvidia.icd", Some("nvidia.icd")),
            ("firmware/gsp_ga10x.bin", Some("firmware/gsp_ga10x.bin")),
            ("firmware/ucodes_tu10x.bin", Some("firmware/ucodes_tu10x.bin")),
            ("firmware/gsp_log_ga10x.bin", Some("firmware/gsp_log_ga10x.bin")),
            // What draws, the installer's own programs, the kernel
            // modules' source, and what only looks like what is kept.
            ("libnvidia-glcore.so.620.73.04", None),
            ("libGLX_nvidia.so.620.73.04", None),
            ("libnvidia-rtcore.so.620.73.04", None),
            ("libnvoptix.so.620.73.04", None),
            ("nvoptix.bin", None),
            ("libnvidia-pkcs11.so.620.73.04", None),
            ("libnvidia-cfg.so.620.73.04", None),
            ("nvidia_drv.so", None),
            ("nvidia-installer", None),
            ("nvidia-settings", None),
            ("nvidia-modprobe", None),
            ("nvidia-persistenced", None),
            ("nvidia-smi.1.gz", None),
            ("kernel-open/nvidia/nv.c", None),
            ("kernel/nvidia/nv-kernel.o_binary", None),
            ("32/libcuda.so.620.73.04", None),
            ("html/libcuda.so.1", None),
            ("firmware/extra/gsp_ga10x.bin", None),
            ("firmware/README", None),
            ("libcuda.sox", None),
            ("libcuda", None),
            ("libcudax.so.1", None),
            ("LICENSE.txt", None),
            (".manifest", None),
        ] {
            assert_eq!(place(path, &BOTH).as_deref(), place_, "{path}");
        }
    }

    #[test]
    fn only_the_firmware_of_the_cards_here_is_kept() {
        let ampere = [Firmware::Ga10x];
        assert!(place("firmware/gsp_ga10x.bin", &ampere).is_some());
        assert!(place("firmware/ucodes_ga10x.bin", &ampere).is_some());
        assert!(place("firmware/gsp_tu10x.bin", &ampere).is_none());
        assert!(place("firmware/gsp_ga10x.bin", &[]).is_none());
        // The libraries do not depend on the cards.
        assert!(place("libcuda.so.620.73.04", &[]).is_some());
    }

    #[test]
    fn a_store_without_what_the_driver_needs_is_not_whole() {
        let whole = [
            "firmware/gsp_ga10x.bin",
            "firmware/ucodes_ga10x.bin",
            "lib/libcuda.so.620.73.04",
            "lib/libnvidia-ml.so.620.73.04",
            "LICENSE",
        ];
        let ampere = [Firmware::Ga10x];
        assert_eq!(missing(whole, &ampere), None);
        // A card of the other family needs its own firmware.
        assert_eq!(missing(whole, &BOTH).as_deref(), Some("the firmware gsp_tu10x.bin"));
        for (without, what) in [
            ("firmware/ucodes_ga10x.bin", "the firmware ucodes_ga10x.bin"),
            ("lib/libcuda.so.620.73.04", "the library libcuda"),
            ("lib/libnvidia-ml.so.620.73.04", "the library libnvidia-ml"),
            ("LICENSE", "NVIDIA's licence"),
        ] {
            let kept = whole.into_iter().filter(|&k| k != without);
            assert_eq!(missing(kept, &ampere).as_deref(), Some(what));
        }
        // The debugger's library is not CUDA's.
        let kept = whole.into_iter().map(|k| if k.contains("libcuda") { "lib/libcudadebugger.so.1" } else { k });
        assert_eq!(missing(kept, &ampere).as_deref(), Some("the library libcuda"));
    }
}
