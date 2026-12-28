// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `compute::keep`.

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
