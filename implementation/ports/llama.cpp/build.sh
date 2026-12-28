#!/bin/bash
# SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
# SPDX-License-Identifier: GPL-3.0-only

# Builds the engines that run models on this computer: llama.cpp's server,
# from its port, which runs language models and the voice, and
# transcribe.cpp's recogniser, from its, which hears. The models service
# starts them and talks to each over its standard input and output (Veda's
# patches; no socket is opened). `cargo automation models` runs it, the
# sources downloaded and verified; see automation/source/models.rs and
# documentation/MODELS.md.
#
# Two kinds of engine come of it:
#
# - Veda's own, for the computer's processors: each a program, static,
#   built twice (for processors with AVX2, and for those with SSE4.2
#   alone; the models service starts the one the processors can run).
# - The GPU VM's, for NVIDIA's cards: a Linux program on the GPU VM's C
#   library, its backends libraries it loads (one for each generation of
#   processors, and CUDA's). It is built when the GPU VM's toolchain is
#   (`cargo automation linux`); its CUDA backend only when NVIDIA's CUDA
#   toolkit is given, which is NVIDIA's own and no part of Veda: whoever
#   builds with it has agreed to NVIDIA's licence for it. What is built
#   with it links NVIDIA's libraries by name and holds none of them.
#
# Environment:
#   VEDA_PORTS          implementation/ports
#   VEDA_ARCH           the architecture built for
#                       (architectures/$VEDA_ARCH/settings.sh)
#   VEDA_MODELS         where to build; its downloads/ holds the verified
#                       archives
#   VEDA_TOOLCHAIN      Veda's toolchain: its cross/ compilers and sysroot
#   VEDA_GPU_TOOLCHAIN  the GPU VM's toolchain (compilers for Linux on
#                       glibc); unset or not there, the GPU VM's engine is
#                       not built
#   VEDA_CUDA           NVIDIA's CUDA toolkit, unpacked (bin/nvcc, include/,
#                       lib/); unset, the GPU VM's engine has no CUDA
#                       backend
#   JOBS                parallel jobs (default: the number of processors)
#
# Results, under $VEDA_MODELS:
#   engine/veda/     Veda's engines, as the image installs them in
#                    /system/models: llama-server and transcribe-stdio
#                    (AVX2), llama-server-plain and transcribe-stdio-plain
#                    (SSE4.2)
#   engine/gpu/      the GPU VM's, as the models service shows it to the
#                    GPU VM, in one directory: llama-server, and beside it
#                    its libraries (libllama, libggml and its backends)
#   licences/        the licence texts of llama.cpp and transcribe.cpp,
#                    and of the libraries their releases carry and the
#                    engines hold
#
# Every stage keeps a fingerprint of what went into it and is skipped while
# that is unchanged, as in build.sh.

set -euo pipefail

PORTS=${VEDA_PORTS:?}
VEDA_ARCH=${VEDA_ARCH:?}
ROOT=${VEDA_MODELS:?}
TOOLCHAIN=${VEDA_TOOLCHAIN:?}
GPU_TOOLCHAIN=${VEDA_GPU_TOOLCHAIN:-}
CUDA=${VEDA_CUDA:-}
JOBS=${JOBS:-$(nproc)}

DOWNLOADS=$ROOT/downloads
SRC=$ROOT/src
BUILD=$ROOT/build
STAMPS=$BUILD/stamps
HOST=$ROOT/host
SYSTEM=$ROOT/system
CROSS=$TOOLCHAIN/cross

mkdir -p "$SRC" "$BUILD" "$STAMPS" "$HOST/bin" "$SYSTEM"
export PATH="$HOST/bin:$CROSS/bin:$PATH"
# The build's own settings, whatever this machine's are.
export LC_ALL=C.UTF-8
unset PKG_CONFIG_PATH PKG_CONFIG_LIBDIR PKG_CONFIG_SYSROOT_DIR CFLAGS CXXFLAGS LDFLAGS CPPFLAGS CUDAFLAGS

# log, port, archive, patches, stage, quiet and unpack.
source "$PORTS/common.sh"
# TARGET and what the ports take from the architecture.
source "$PORTS/architectures/$VEDA_ARCH/settings.sh"
# VEDA_CFLAGS, the compilers, pkgconf (host_pkgconf), CMake's toolchain
# file, cmake_veda and autoconf_veda: how libraries are built for Veda.
source "$PORTS/libraries.sh"

# How the engine is built for Veda, which its builds depend on: the
# toolchain file, CMake's description of the system, and what compiles it
# (the toolchain's ports of the compiler, the binary tools and the C
# library).
CONFIG_FILES=("$CMAKE_TOOLCHAIN" "$CMAKE_MODULES/Platform/Veda.cmake")
COMPILED_BY=(+gcc +binutils +musl)

stage_src_llama() { unpack llama.cpp; }
stage src_llama +llama.cpp

RELEASE=$(port llama.cpp version)

# What every engine is configured with: the server alone, of what the
# release builds (no tests, no examples, no chat application, none of the
# web pages it would serve: nobody browses to an engine that has no
# socket); no TLS and no programs of its own to start, the engine fetching
# nothing and running nothing; nothing taken from this machine (its
# processor's instructions, its ccache); and the release it is, which the
# source's archive does not say.
ENGINE_OPTIONS=(
	-DCMAKE_BUILD_TYPE=Release
	-DLLAMA_BUILD_SERVER=ON -DLLAMA_BUILD_TOOLS=ON -DLLAMA_BUILD_TESTS=OFF -DLLAMA_BUILD_EXAMPLES=OFF
	-DLLAMA_BUILD_APP=OFF -DLLAMA_BUILD_UI=OFF -DLLAMA_USE_PREBUILT_UI=OFF -DLLAMA_CONNECT=OFF
	-DLLAMA_OPENSSL=OFF -DLLAMA_SUBPROCESS=OFF -DLLAMA_LLGUIDANCE=OFF
	-DGGML_NATIVE=OFF -DGGML_CCACHE=OFF -DGGML_LTO=OFF
	-DLLAMA_BUILD_NUMBER="${RELEASE#b}" -DLLAMA_BUILD_COMMIT="$RELEASE"
)

# --- Veda's engine --------------------------------------------------------------

# Static, as Veda's programs are, its backend for the processors built
# in; position-independent, so that the kernel loads it where it chooses
# (-static-pie, with VEDA_CFLAGS's -fPIE), and without what nothing uses.
# Its threads are its own (Veda has no OpenMP library), which is how
# llama.cpp runs wherever it has none.
VEDA_ENGINE_OPTIONS=(
	-DBUILD_SHARED_LIBS=OFF -DGGML_BACKEND_DL=OFF -DGGML_OPENMP=OFF -DGGML_CUDA=OFF
	'-DCMAKE_EXE_LINKER_FLAGS=-static-pie -Wl,--gc-sections'
)

# The instructions each of Veda's engines is compiled for. AVX2 with FMA,
# F16C and BMI2 is what processors have had since 2013 (Intel's Haswell,
# AMD's Excavator); SSE4.2 what the low-power ones still sold without it
# have, and every one since 2008. These options are ggml's, for its own
# files: what the voice computes beside them (its recurrent layers, in
# llama.cpp's own) is told by the compiler's. ggml takes its options for
# x86's processors alone; another architecture's compiler refuses these.
VEDA_FAST=(-DGGML_SSE42=ON -DGGML_AVX=ON -DGGML_AVX2=ON -DGGML_FMA=ON -DGGML_F16C=ON -DGGML_BMI2=ON)
VEDA_FAST_CXXFLAGS=$VEDA_CFLAGS
if [ "$VEDA_ARCH" = amd64 ]; then VEDA_FAST_CXXFLAGS+=" -mavx2 -mfma -mf16c -mbmi2"; fi
VEDA_PLAIN=(-DGGML_SSE42=ON -DGGML_AVX=OFF -DGGML_AVX2=OFF -DGGML_FMA=OFF -DGGML_F16C=OFF -DGGML_BMI2=OFF)

# Engine NAME for Veda, configured with OPTIONS: its server, in
# $BUILD/NAME/bin.
veda_engine() {
	local name=$1 b=$BUILD/$1
	shift
	rm -rf "$b"
	quiet "$b-configure.log" cmake -S "$SRC/llama.cpp" -B "$b" -G Ninja --toolchain "$CMAKE_TOOLCHAIN" \
		"${ENGINE_OPTIONS[@]}" "${VEDA_ENGINE_OPTIONS[@]}" "$@"
	quiet "$b-build.log" ninja -C "$b" -j"$JOBS" llama-server
}

stage_veda_fast() { veda_engine veda-fast "${VEDA_FAST[@]}" -DCMAKE_CXX_FLAGS="$VEDA_FAST_CXXFLAGS"; }
stage veda_fast src_llama "${CONFIG_FILES[@]}" "${COMPILED_BY[@]}" @ENGINE_OPTIONS @VEDA_ENGINE_OPTIONS @VEDA_FAST \
	@VEDA_FAST_CXXFLAGS @VEDA_CFLAGS @ROOT @TOOLCHAIN @TARGET

stage_veda_plain() { veda_engine veda-plain "${VEDA_PLAIN[@]}"; }
stage veda_plain src_llama "${CONFIG_FILES[@]}" "${COMPILED_BY[@]}" @ENGINE_OPTIONS @VEDA_ENGINE_OPTIONS @VEDA_PLAIN \
	@VEDA_CFLAGS @ROOT @TOOLCHAIN @TARGET

# --- Veda's recogniser ----------------------------------------------------------

stage_src_transcribe() { unpack transcribe.cpp; }
stage src_transcribe +transcribe.cpp

# What the recogniser is configured with: the one program Veda's patch
# adds, of what the release builds (its examples are where the program
# is; no tests, nothing installed), on the library's own threads and the
# processors alone, static as Veda's engine is.
LISTENER_OPTIONS=(
	-DCMAKE_BUILD_TYPE=Release
	-DTRANSCRIBE_BUILD_EXAMPLES=ON -DTRANSCRIBE_BUILD_TESTS=OFF -DTRANSCRIBE_BUILD_TOOLS=OFF
	-DTRANSCRIBE_INSTALL=OFF -DTRANSCRIBE_BUILD_SHARED=OFF -DTRANSCRIBE_USE_OPENMP=OFF
	-DGGML_NATIVE=OFF -DGGML_CCACHE=OFF -DGGML_LTO=OFF
	'-DCMAKE_EXE_LINKER_FLAGS=-static-pie -Wl,--gc-sections'
)

# Recogniser NAME for Veda, configured with OPTIONS: its program, in
# $BUILD/NAME/bin.
veda_listener() {
	local name=$1 b=$BUILD/$1
	shift
	rm -rf "$b"
	quiet "$b-configure.log" cmake -S "$SRC/transcribe.cpp" -B "$b" -G Ninja --toolchain "$CMAKE_TOOLCHAIN" \
		"${LISTENER_OPTIONS[@]}" "$@"
	quiet "$b-build.log" ninja -C "$b" -j"$JOBS" transcribe-stdio
}

stage_listener_fast() { veda_listener listener-fast "${VEDA_FAST[@]}"; }
stage listener_fast src_transcribe "${CONFIG_FILES[@]}" "${COMPILED_BY[@]}" @LISTENER_OPTIONS @VEDA_FAST \
	@VEDA_CFLAGS @ROOT @TOOLCHAIN @TARGET

stage_listener_plain() { veda_listener listener-plain "${VEDA_PLAIN[@]}"; }
stage listener_plain src_transcribe "${CONFIG_FILES[@]}" "${COMPILED_BY[@]}" @LISTENER_OPTIONS @VEDA_PLAIN \
	@VEDA_CFLAGS @ROOT @TOOLCHAIN @TARGET

# Veda's engines as the image installs them, checked: static programs
# (nothing to load, so nothing to find), stripped (the unstripped ones
# stay in the build, for addr2line).
stage_veda_image() {
	local out=$ROOT/engine/veda name program built
	rm -rf "$out" && mkdir -p "$out"
	for name in fast plain; do
		for program in llama-server transcribe-stdio; do
			built=$BUILD/veda-$name/bin/$program
			if [ "$program" = transcribe-stdio ]; then built=$BUILD/listener-$name/bin/$program; fi
			if "$TARGET-readelf" -d "$built" | grep -q '(NEEDED)'; then
				echo "$built needs shared libraries: Veda's engines are static" >&2
				exit 1
			fi
			if ! "$TARGET-readelf" -h "$built" | grep -q 'Type: *DYN'; then
				echo "$built is linked at a fixed address: Veda's engines are position-independent" >&2
				exit 1
			fi
			local as=$program
			if [ "$name" = plain ]; then as=$program-plain; fi
			"$TARGET-strip" --strip-all -o "$out/$as" "$built"
		done
	done
}
stage veda_image veda_fast veda_plain listener_fast listener_plain @TARGET @ROOT

# --- the GPU VM's engine --------------------------------------------------------

GPU_TARGET=x86_64-gpuvm-linux-gnu

# Shared libraries, its backends among them, which it loads as the
# computer turns out to be: one of the processors' for the instructions
# they have, and CUDA's where NVIDIA's libraries and a card are there
# (without them it says so and computes on the processors). The program
# and its libraries are one directory's: it looks for its backends beside
# itself, and so does the loader for the rest ($ORIGIN). What a library
# of the engine's needs of the GPU VM's own (OpenMP's) is found in the
# toolchain's while linking.
GPU_ENGINE_OPTIONS=(
	-DBUILD_SHARED_LIBS=ON -DGGML_BACKEND_DL=ON -DGGML_CPU_ALL_VARIANTS=ON -DGGML_OPENMP=ON
	-DCMAKE_BUILD_WITH_INSTALL_RPATH=ON '-DCMAKE_INSTALL_RPATH=$ORIGIN'
)

# CUDA's backend: its kernels compiled by NVIDIA's compiler for every
# generation of card NVIDIA's driver runs, with the GPU VM's C++ compiler
# behind it. NVIDIA's compiler is some releases behind GCC: it is told to
# go on with a compiler it has not heard of, to read C++17 (its own
# default, where GCC's is newer), and is shown the C++ library's
# configuration through a header that leaves out what it cannot read
# (cuda-host/, in this port).
#
# The kernels are compiled once, to NVIDIA's portable code for the oldest
# generation its driver runs here (Turing: 75), which the driver compiles
# for the card it finds when the engine first loads there. The release's
# own choice (that, and finished code for four more generations) makes a
# library six times as large, which every computer would carry in memory
# for the few seconds one with a card saves.
#
# NVIDIA's compiler hands PREFIX_MAP on to the compiler behind it, with one
# for the toolkit's headers, which whoever builds may have anywhere.
CUDA_HOST=$PORTS/llama.cpp/cuda-host
CUDA_ARCHITECTURES=75-virtual
CUDA_OPTIONS=(-DGGML_CUDA=OFF)
CUDA_FILES=()
if [ -n "$CUDA" ]; then
	if [ ! -x "$CUDA/bin/nvcc" ]; then
		echo "no NVIDIA compiler in $CUDA (VEDA_CUDA): bin/nvcc is not there" >&2
		exit 1
	fi
	CUDA_OPTIONS=(
		-DGGML_CUDA=ON -DGGML_CUDA_NCCL=OFF -DCMAKE_CUDA_ARCHITECTURES="$CUDA_ARCHITECTURES"
		-DCMAKE_CUDA_COMPILER="$CUDA/bin/nvcc" -DCUDAToolkit_ROOT="$CUDA"
		-DCMAKE_CUDA_HOST_COMPILER="$GPU_TOOLCHAIN/bin/$GPU_TARGET-g++"
		-DCMAKE_CUDA_FLAGS="-allow-unsupported-compiler -std=c++17 -I$CUDA_HOST -Xcompiler ${PREFIX_MAP// /,},-ffile-prefix-map=$CUDA=cuda"
	)
	CUDA_FILES=("$CUDA_HOST/bits/c++config.h" "$CUDA/bin/nvcc")
fi

stage_gpu_engine() {
	local b=$BUILD/gpu
	rm -rf "$b"
	quiet "$b-configure.log" cmake -S "$SRC/llama.cpp" -B "$b" -G Ninja \
		-DCMAKE_SYSTEM_NAME=Linux -DCMAKE_SYSTEM_PROCESSOR=x86_64 \
		-DCMAKE_C_COMPILER="$GPU_TOOLCHAIN/bin/$GPU_TARGET-gcc" \
		-DCMAKE_CXX_COMPILER="$GPU_TOOLCHAIN/bin/$GPU_TARGET-g++" \
		-DCMAKE_C_FLAGS="$PREFIX_MAP" -DCMAKE_CXX_FLAGS="$PREFIX_MAP" \
		-DCMAKE_EXE_LINKER_FLAGS="-Wl,-rpath-link,$GPU_TOOLCHAIN/$GPU_TARGET/lib64" \
		-DCMAKE_SHARED_LINKER_FLAGS="-Wl,-rpath-link,$GPU_TOOLCHAIN/$GPU_TARGET/lib64" \
		-DCMAKE_FIND_ROOT_PATH_MODE_PROGRAM=NEVER \
		"${ENGINE_OPTIONS[@]}" "${GPU_ENGINE_OPTIONS[@]}" "${CUDA_OPTIONS[@]}"
	quiet "$b-build.log" ninja -C "$b" -j"$JOBS" llama-server
}

# The GPU VM's engine as the models service shows it to the GPU VM,
# checked: the program and its libraries, stripped, each library once
# under the name it is asked for by (no symbolic links: Veda's files have
# none), and nothing needed that is not here, the GPU VM's own (its C and
# C++ libraries) or NVIDIA's (CUDA's, which a computer with a card
# fetches from NVIDIA).
stage_gpu_image() {
	local built=$BUILD/gpu/bin out=$ROOT/engine/gpu file name needed
	rm -rf "$out" && mkdir -p "$out"
	"$GPU_TOOLCHAIN/bin/$GPU_TARGET-strip" --strip-all -o "$out/llama-server" "$built/llama-server"
	for file in "$built"/*.so*; do
		if [ -L "$file" ]; then continue; fi
		name=$("$GPU_TOOLCHAIN/bin/$GPU_TARGET-readelf" -d "$file" | sed -n 's/.*(SONAME).*\[\(.*\)\]$/\1/p')
		"$GPU_TOOLCHAIN/bin/$GPU_TARGET-strip" --strip-unneeded -o "$out/${name:-$(basename "$file")}" "$file"
	done
	for file in "$out"/*; do
		for needed in $("$GPU_TOOLCHAIN/bin/$GPU_TARGET-readelf" -d "$file" | sed -n 's/.*(NEEDED).*\[\(.*\)\]$/\1/p'); do
			case "$needed" in
			libc.so.6 | libm.so.6 | libdl.so.2 | libpthread.so.0 | librt.so.1 | ld-linux-x86-64.so.2) ;;
			libstdc++.so.6 | libgcc_s.so.1 | libgomp.so.1 | libatomic.so.1) ;;
			libcudart.so.* | libcublas.so.* | libcublasLt.so.* | libcuda.so.1) ;;
			*)
				if [ ! -f "$out/$needed" ]; then
					echo "$file needs $needed, which is neither the engine's, the GPU VM's nor CUDA's" >&2
					exit 1
				fi
				;;
			esac
		done
	done
}

if [ -n "$GPU_TOOLCHAIN" ] && [ -x "$GPU_TOOLCHAIN/bin/$GPU_TARGET-g++" ]; then
	stage gpu_engine src_llama "${CUDA_FILES[@]}" "$GPU_TOOLCHAIN/bin/$GPU_TARGET-g++" @ENGINE_OPTIONS \
		@GPU_ENGINE_OPTIONS @CUDA_OPTIONS @PREFIX_MAP @ROOT @GPU_TOOLCHAIN
	stage gpu_image gpu_engine @ROOT @GPU_TOOLCHAIN
else
	log Skipping "the GPU VM's engine: its toolchain is not built (\`cargo automation linux\`)"
	rm -rf "$ROOT/engine/gpu" "$STAMPS/gpu_engine" "$STAMPS/gpu_image"
fi

# --- licences -------------------------------------------------------------------

# The licence texts of llama.cpp and of what its release carries and the
# engine holds: ggml (llama.cpp's own, under its licence), cpp-httplib,
# nlohmann's JSON, and the others under vendor/ and licenses/. And those
# of transcribe.cpp and of what its release carries and the recogniser
# holds: ggml, miniz, and Silero's voice detector.
stage_licences() {
	local out=$ROOT/licences/llama.cpp file
	rm -rf "$ROOT/licences" && mkdir -p "$out"
	cp "$SRC/llama.cpp/LICENSE" "$out/LICENSE"
	for file in "$SRC/llama.cpp"/licenses/*; do
		cp "$file" "$out/$(basename "$file")"
	done
	if [ ! -s "$out/LICENSE" ]; then
		echo "llama.cpp's release has no LICENSE" >&2
		exit 1
	fi
	out=$ROOT/licences/transcribe.cpp
	mkdir -p "$out"
	cp "$SRC/transcribe.cpp/LICENSE" "$out/LICENSE"
	cp "$SRC/transcribe.cpp/ggml/LICENSE" "$out/LICENSE-ggml"
	cp "$SRC/transcribe.cpp/src/third_party/miniz/LICENSE" "$out/LICENSE-miniz"
	cp "$SRC/transcribe.cpp/src/third_party/silero_vad/LICENSE" "$out/LICENSE-silero-vad"
	for file in "$out"/*; do
		if [ ! -s "$file" ]; then
			echo "transcribe.cpp's release has no $(basename "$file")" >&2
			exit 1
		fi
	done
}
stage licences src_llama src_transcribe @ROOT

log Finished "the engines ($ROOT/engine)"
