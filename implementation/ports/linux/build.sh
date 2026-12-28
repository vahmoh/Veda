#!/bin/bash
# SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
# SPDX-License-Identifier: GPL-3.0-only

# Builds the Linux kernel of Veda's driver VM from the port in this
# directory. `cargo automation linux` runs it after downloading and
# verifying the sources (see automation/source/linux.rs and
# documentation/DRIVERVM.md).
#
# Environment:
#   VEDA_PORTS   the ports directory
#   VEDA_ARCH    the architecture built for
#                (../architectures/$VEDA_ARCH/settings.sh)
#   VEDA_LINUX   where to build; downloads/ holds the verified archives
#   VEDA_RENDERER      the renderer (implementation/guests/linux/renderer),
#                whose decoder and libdrm Mesa's build compiles
#   VEDA_RENDERER_LIB  its Rust half, which Mesa's build links the program
#                around
#   JOBS         parallel jobs (default: the number of processors)
#
# Results, under $VEDA_LINUX:
#   kernel           the kernel (the architecture's image of it)
#   toolchain/       a cross toolchain for the guest's programs in C and C++
#                    ($GUEST-gcc, -g++ ...), with their sysroot
#   build/mesa/      Mesa built with it for the guest's renderer
#                    (src/gallium/targets/veda/libvrenderer.a)
#   nvidia/          NVIDIA's kernel modules for the GPU VM (NAME.ko), where
#                    the architecture has them (NVIDIA_MODULES), and
#                    `version`, their release
#   gpu-toolchain/   a cross toolchain for Linux programs on glibc
#                    ($GPU_GUEST-gcc, -g++ ...), with their sysroot, where
#                    the architecture has a GPU VM (GPU_GUEST)
#   gpu/             what the GPU VM's image has of it, where the image
#                    has it: glibc's dynamic linker and libraries and
#                    GCC's runtime libraries (lib64/), and glibc's locales
#                    (usr/lib/locale/)
#   licences/        the kernel's, Mesa's, those modules' and glibc's licence
#                    texts, which the image installs in /system/licences
#
# The kernel's build tool objtool needs libelf, which few machines have the
# headers of: zlib and elfutils' libelf are built for it first, static,
# into build/host-deps.

set -euo pipefail

PORTS=${VEDA_PORTS:?}
VEDA_ARCH=${VEDA_ARCH:?}
ROOT=${VEDA_LINUX:?}
RENDERER=${VEDA_RENDERER:?}
RENDERER_LIB=${VEDA_RENDERER_LIB:?}
JOBS=${JOBS:-$(nproc)}

DOWNLOADS=$ROOT/downloads
SRC=$ROOT/src
BUILD=$ROOT/build
STAMPS=$BUILD/stamps
DEPS=$BUILD/host-deps

mkdir -p "$SRC" "$BUILD" "$STAMPS"

# log, port, patches, stage, quiet and unpack.
source "$PORTS/common.sh"
# GUEST and what the ports take from the architecture.
source "$PORTS/architectures/$VEDA_ARCH/settings.sh"

stage_src_zlib() { unpack zlib; }
stage src_zlib +zlib
stage_src_elfutils() { unpack elfutils; }
stage src_elfutils +elfutils
stage_src_linux() { unpack linux; }
stage src_linux +linux

stage_zlib() {
	local b=$BUILD/zlib
	rm -rf "$b" && cp -r "$SRC/zlib" "$b" && cd "$b"
	quiet configure.log ./configure --static --prefix="$DEPS"
	quiet make.log make -j"$JOBS"
	quiet install.log make install
}
stage zlib src_zlib @DEPS

# libelf, and a pkg-config that knows only libelf, as built here: elfutils'
# configure insists on finding one, and the kernel asks it for libelf's
# flags. Of other packages it knows nothing, so that the kernel's build
# takes the machine's own: objtool links libxxhash where the machine has
# its headers (for its live patches). The stage writes it, so that the
# stage's fingerprint covers it.
stage_libelf() {
	local b=$BUILD/elfutils
	mkdir -p "$DEPS/bin"
	cat > "$DEPS/bin/pkg-config" <<-END
	#!/bin/sh
	pkg=
	for a; do case "\$a" in -*) ;; *) pkg=\${pkg:-\$a};; esac; done
	for a; do case "\$a" in
	--version) echo 0.29.2; exit 0;;
	--atleast-pkgconfig-version) exit 0;;
	--cflags) [ "\$pkg" = libelf ] || exit 1; echo "-I$DEPS/include"; exit 0;;
	--libs) [ "\$pkg" = libelf ] || exit 1; echo "-L$DEPS/lib -lelf -lz"; exit 0;;
	esac; done
	exit 1
	END
	chmod +x "$DEPS/bin/pkg-config"
	rm -rf "$b" && mkdir -p "$b" && cd "$b"
	quiet configure.log env PATH="$DEPS/bin:$PATH" "$SRC/elfutils/configure" --prefix="$DEPS" \
		--disable-debuginfod --disable-libdebuginfod --disable-nls --disable-demangler \
		--without-bzlib --without-lzma --without-zstd \
		CPPFLAGS="-I$DEPS/include" LDFLAGS="-L$DEPS/lib"
	quiet make-lib.log make -j"$JOBS" -C lib
	quiet make-libelf.log make -j"$JOBS" -C libelf libelf.a
	cp libelf/libelf.a "$DEPS/lib/"
	cp "$SRC/elfutils/libelf/libelf.h" "$SRC/elfutils/libelf/gelf.h" "$SRC/elfutils/libelf/nlist.h" "$DEPS/include/"
}
stage libelf src_elfutils zlib @DEPS

# --- the guest's C and C++ toolchain -------------------------------------------

# The guest's programs in C and C++ (Mesa, for the renderer) are built by a
# cross toolchain for Linux on musl, from the releases Veda's own is built
# from (implementation/ports/binutils, gcc and musl) as their authors
# released them: Veda's patches add Veda's target, and the guest's (GUEST)
# is upstream's own. Programs link statically, position independent
# (-static-pie, as Rust links them).
TOOLS=$ROOT/toolchain
SYSROOT=$TOOLS/sysroot
export PATH="$TOOLS/bin:$PATH"

for p in binutils gcc musl; do
	eval "stage_src_$p() { unpack $p upstream; }"
	stage "src_$p" "$PORTS/$p/port.toml"
done

stage_binutils() {
	local b=$BUILD/binutils
	rm -rf "$b" && mkdir -p "$b" && cd "$b"
	quiet configure.log "$SRC/binutils/configure" --target=$GUEST --prefix="$TOOLS" --with-sysroot="$SYSROOT" \
		--disable-nls --disable-werror --disable-gdb --disable-gdbserver --disable-sim --disable-readline \
		--disable-libdecnumber --disable-gprofng --disable-plugins --disable-libctf --disable-multilib \
		--enable-deterministic-archives MAKEINFO=true
	quiet make.log make -j"$JOBS" MAKEINFO=true
	quiet install.log make install MAKEINFO=true
}
stage binutils src_binutils @TOOLS @GUEST

# GCC's limits.h wraps the C library's only if it sees it: the headers
# come first.
stage_musl_headers() {
	local b=$BUILD/musl-headers
	rm -rf "$b" && mkdir -p "$b" && cd "$b"
	quiet install.log make -f "$SRC/musl/Makefile" srcdir="$SRC/musl" ARCH="$MUSL_ARCH" prefix=/usr \
		DESTDIR="$SYSROOT" install-headers
}
stage musl_headers src_musl @TOOLS @MUSL_ARCH

GCC_OPTIONS=(
	--disable-nls --disable-multilib --disable-shared
	--enable-threads=posix --enable-tls --enable-initfini-array --enable-default-pie
	--disable-libssp --disable-libquadmath --disable-libgomp --disable-libatomic
	--disable-libsanitizer --disable-libvtv --disable-libitm --disable-lto
	--disable-plugin --disable-libstdcxx-pch --without-isl --without-zstd --disable-bootstrap
	"CFLAGS_FOR_TARGET=-g -O2 -fPIE" "CXXFLAGS_FOR_TARGET=-g -O2 -fPIE"
)

stage_gcc() {
	local b=$BUILD/gcc
	rm -rf "$b" && mkdir -p "$b" && cd "$b"
	quiet configure.log "$SRC/gcc/configure" --target=$GUEST --prefix="$TOOLS" --with-sysroot="$SYSROOT" \
		--enable-languages=c,c++ "${GCC_OPTIONS[@]}" MAKEINFO=true
	quiet make-gcc.log make -j"$JOBS" all-gcc MAKEINFO=true
	quiet install-gcc.log make install-gcc MAKEINFO=true
	quiet make-libgcc.log make -j"$JOBS" all-target-libgcc MAKEINFO=true
	quiet install-libgcc.log make install-target-libgcc MAKEINFO=true
}
stage gcc src_gcc binutils musl_headers @GCC_OPTIONS @TOOLS

stage_musl() {
	local b=$BUILD/musl
	rm -rf "$b" && mkdir -p "$b" && cd "$b"
	quiet configure.log env CC=$GUEST-gcc "$SRC/musl/configure" --target=$GUEST --prefix=/usr \
		--disable-shared --enable-static CFLAGS=-fPIE
	quiet make.log make -j"$JOBS"
	quiet install.log make DESTDIR="$SYSROOT" install
}
stage musl src_musl gcc

# Everything off but what the driver VM needs (veda.config, and the
# architecture's: architectures/$VEDA_ARCH/veda.config), all of which must take:
# Kconfig leaves out an option it does not know, or whose dependencies are
# off, without a word.
stage_config() {
	cat "$PORTS/linux/veda.config" "$PORTS/linux/architectures/$VEDA_ARCH/veda.config" > "$BUILD/veda.config"
	quiet "$BUILD/config.log" make -C "$SRC/linux" O="$BUILD/linux" ARCH="$LINUX_ARCH" \
		CROSS_COMPILE="$LINUX_CROSS_COMPILE" KCONFIG_ALLCONFIG="$BUILD/veda.config" allnoconfig
	local line missing=""
	while IFS= read -r line; do
		case $line in
		CONFIG_*=n) if grep -q "^${line%=n}=" "$BUILD/linux/.config"; then missing="$missing $line"; fi ;;
		CONFIG_*=*) if ! grep -qxF "$line" "$BUILD/linux/.config"; then missing="$missing $line"; fi ;;
		esac
	done < "$BUILD/veda.config"
	if [ -n "$missing" ]; then
		echo "veda.config: options that did not take (unknown, or their dependencies off):$missing" >&2
		exit 1
	fi
}
stage config src_linux gcc "$PORTS/linux/veda.config" "$PORTS/linux/architectures/$VEDA_ARCH/veda.config" \
	@LINUX_ARCH @LINUX_CROSS_COMPILE

# Linux's interface for programs (its UAPI headers: linux/types.h, the
# DRM's, ...), from the kernel the guest runs.
stage_linux_headers() {
	quiet "$BUILD/headers.log" make -C "$SRC/linux" O="$BUILD/linux-headers" ARCH="$LINUX_ARCH" \
		INSTALL_HDR_PATH="$SYSROOT/usr" headers_install
}
stage linux_headers src_linux musl_headers @TOOLS @LINUX_ARCH

# The C++ library checks the C library by linking programs with it, so it
# comes once that is complete. Rust's programs ask for an unwinder library
# of their own (libunwind, LLVM's); GCC's unwinder is in libgcc.a, which
# every program links, so an empty library stands for it: a program with
# C++ in it has one unwinder.
stage_libstdcxx() {
	cd "$BUILD/gcc"
	quiet make-libstdcxx.log make -j"$JOBS" all-target-libstdc++-v3 MAKEINFO=true
	quiet install-libstdcxx.log make install-target-libstdc++-v3 MAKEINFO=true
	rm -f "$SYSROOT/usr/lib/libunwind.a"
	$GUEST-ar rc "$SYSROOT/usr/lib/libunwind.a"
}
stage libstdcxx gcc musl

# --- Mesa, for the renderer -------------------------------------------------------

# The guest's renderer (implementation/guests/linux/renderer) carries out
# the OpenGL ES command streams of Veda's applications on Mesa's Gallium
# drivers, over the GPU's Linux driver: softpipe (no GPU), virgl (QEMU's
# virtio-gpu), iris (Intel's GPUs). The stage configures Mesa's build for
# the guest, and for this machine the same decoder as a library
# (vgallium.so) on softpipe, on virgl over virglrenderer's test server, and
# on iris (this machine's Intel GPU, if it has one), which the OpenGL ES
# tests use. `cargo automation` builds them (ninja) when it needs them.
stage_src_mesa() { unpack mesa; }
stage src_mesa +mesa

MESA_OPTIONS=(
	--wrap-mode=nodownload --buildtype=release -Ddefault_library=static -Dvulkan-drivers=
	-Dplatforms= -Dopengl=false -Dgles1=disabled -Dgles2=disabled -Degl=disabled -Dglx=disabled
	-Dgbm=disabled -Dllvm=disabled -Dmesa-clc=auto -Dzlib=disabled -Dzstd=disabled -Dexpat=disabled
	-Dxmlconfig=disabled -Dshader-cache=disabled -Dbuild-tests=false -Dvalgrind=disabled
	-Dlibunwind=disabled -Dgallium-va=disabled -Dmicrosoft-clc=disabled -Dvideo-codecs=
	-Dintel-elk=false
)

stage_mesa() {
	cat > "$BUILD/mesa.cross" <<-EOF
	[binaries]
	c = '$TOOLS/bin/$GUEST-gcc'
	cpp = '$TOOLS/bin/$GUEST-g++'
	ar = '$TOOLS/bin/$GUEST-ar'
	strip = '$TOOLS/bin/$GUEST-strip'
	pkg-config = 'false'
	[host_machine]
	system = 'linux'
	cpu_family = '$MESON_CPU_FAMILY'
	cpu = '$MESON_CPU'
	endian = 'little'
	EOF
	rm -rf "$BUILD/mesa" "$BUILD/mesa-host"
	quiet "$BUILD/mesa-setup.log" meson setup "$BUILD/mesa" "$SRC/mesa" --cross-file "$BUILD/mesa.cross" \
		"${MESA_OPTIONS[@]}" -Dveda-renderer="$RENDERER" -Dveda-renderer-lib="$RENDERER_LIB" \
		-Dgallium-drivers="$MESA_GALLIUM_DRIVERS"
	quiet "$BUILD/mesa-host-setup.log" meson setup "$BUILD/mesa-host" "$SRC/mesa" \
		"${MESA_OPTIONS[@]}" -Dveda-renderer="$RENDERER" -Dgallium-drivers="$MESA_GALLIUM_DRIVERS"
}
stage mesa src_mesa libstdcxx linux_headers @MESA_OPTIONS @MESA_GALLIUM_DRIVERS @RENDERER @RENDERER_LIB \
	@MESON_CPU_FAMILY @MESON_CPU

# --- the GPU VM's C library and GCC's runtime -------------------------------------

# Programs that compute on a card are Linux programs as others built them
# (NVIDIA's own, CUDA's, Python and its packages): linked against glibc and
# GCC's runtime libraries, by the names every Linux distribution has them
# under. The GPU VM has them, built here from their releases. A second
# cross toolchain makes them, for Linux on glibc (GPU_GUEST), from the same
# binutils and GCC as the first and the same Linux's headers, in the order
# a toolchain for glibc is made: binutils, the compiler, glibc's headers
# and start files, libgcc, glibc, then the rest of GCC's libraries. The
# sources are as their authors released them.
GPU_GUEST=${GPU_GUEST:-}
GPU_TOOLS=$ROOT/gpu-toolchain
GPU_SYSROOT=$GPU_TOOLS/sysroot
GPU_ROOT=$ROOT/gpu
# GNU awk, which glibc's build runs and takes no other awk for: built for
# the build, so that the build machine needs none.
GAWK=$BUILD/gawk

stage_src_gawk() { unpack gawk; }
stage_src_glibc() { unpack glibc; }

stage_gawk() {
	local b=$BUILD/gawk-build
	rm -rf "$b" "$GAWK" && mkdir -p "$b" && cd "$b"
	quiet configure.log "$SRC/gawk/configure" --prefix="$GAWK" --disable-nls --disable-extensions \
		--disable-lint --disable-mpfr --disable-pma --without-readline MAKEINFO=true
	quiet make.log make -j"$JOBS" MAKEINFO=true
	quiet install.log make install MAKEINFO=true
}

# The toolchain's first part, which starts it from nothing: what an earlier
# one left there would stand in for what a later stage has yet to make.
stage_gpu_binutils() {
	local b=$BUILD/gpu-binutils
	rm -rf "$b" "$GPU_TOOLS" && mkdir -p "$b" && cd "$b"
	quiet configure.log "$SRC/binutils/configure" --target=$GPU_GUEST --prefix="$GPU_TOOLS" \
		--with-sysroot="$GPU_SYSROOT" \
		--disable-nls --disable-werror --disable-gdb --disable-gdbserver --disable-sim --disable-readline \
		--disable-libdecnumber --disable-gprofng --disable-plugins --disable-libctf --disable-multilib \
		--enable-deterministic-archives MAKEINFO=true
	quiet make.log make -j"$JOBS" MAKEINFO=true
	quiet install.log make install MAKEINFO=true
}

# Linux's interface for programs, from the kernel the GPU VM runs. GCC's
# limits.h wraps the C library's only if it sees one as it is built, and
# glibc's headers need the compiler first: an empty limits.h holds the
# place of glibc's, which replaces it.
stage_gpu_linux_headers() {
	rm -rf "$GPU_SYSROOT"
	quiet "$BUILD/gpu-headers.log" make -C "$SRC/linux" O="$BUILD/gpu-linux-headers" ARCH="$LINUX_ARCH" \
		INSTALL_HDR_PATH="$GPU_SYSROOT/usr" headers_install
	: > "$GPU_SYSROOT/usr/include/limits.h"
}

# The compiler makes shared libraries of GCC's runtime (libgcc_s,
# libstdc++, and the OpenMP and atomic libraries programs built for Linux
# ask for), which the GPU VM's image has: they name their sources from the
# build's directory, never where that is on this machine (assertions' file
# names).
GPU_GCC_OPTIONS=(
	--disable-nls --disable-multilib --enable-shared
	--enable-threads=posix --enable-tls --enable-initfini-array --enable-default-pie
	--enable-__cxa_atexit --enable-gnu-unique-object --enable-linker-build-id
	--disable-libssp --disable-libquadmath --disable-libsanitizer --disable-libvtv --disable-libitm
	--disable-lto --disable-plugin --disable-libcc1 --disable-libstdcxx-pch --without-isl --without-zstd
	--disable-bootstrap
	"CFLAGS_FOR_TARGET=-g -O2 -ffile-prefix-map=$ROOT=." "CXXFLAGS_FOR_TARGET=-g -O2 -ffile-prefix-map=$ROOT=."
)

stage_gpu_gcc() {
	local b=$BUILD/gpu-gcc
	rm -rf "$b" && mkdir -p "$b" && cd "$b"
	quiet configure.log "$SRC/gcc/configure" --target=$GPU_GUEST --prefix="$GPU_TOOLS" \
		--with-sysroot="$GPU_SYSROOT" --with-glibc-version="$(port glibc version)" \
		--enable-languages=c,c++ "${GPU_GCC_OPTIONS[@]}" MAKEINFO=true
	quiet make-gcc.log make -j"$JOBS" all-gcc MAKEINFO=true
	quiet install-gcc.log make install-gcc MAKEINFO=true
}

# glibc as distributions build it: hardened (its own code checked for
# overflowing its stack, programs' symbols bound as they start), for the
# kernels the GPU VM may run and none older, without the daemons and tools
# a distribution has around it.
GLIBC_OPTIONS=(
	--prefix=/usr --disable-werror --disable-nscd --disable-timezone-tools --disable-profile
	--enable-stack-protector=strong --enable-bind-now --enable-kernel=5.15 --without-selinux
)

# Runs glibc's build tool with GNU awk first on the path.
glibc_make() {
	env PATH="$GAWK/bin:$PATH" make "$@"
}

# glibc's headers, and what a shared libgcc is linked against before there
# is a C library: the start files, and a libc.so with nothing in it, which
# glibc's own replaces. GCC looks for the start files by way of usr/lib
# (usr/lib/../lib64), which has to be there for it to find them. This GCC
# links every program with libatomic where it uses it, a library that is
# built on the C library and so after it: glibc is linked without.
stage_glibc_headers() {
	local b=$BUILD/glibc lib=$GPU_SYSROOT/usr/lib64
	rm -rf "$b" && mkdir -p "$b" && cd "$b"
	quiet configure.log env PATH="$GAWK/bin:$PATH" "$SRC/glibc/configure" --host=$GPU_GUEST \
		--build="$("$SRC/glibc/scripts/config.guess")" --with-headers="$GPU_SYSROOT/usr/include" \
		CC="$GPU_GUEST-gcc -fno-link-libatomic" CXX="$GPU_GUEST-g++ -fno-link-libatomic" \
		"${GLIBC_OPTIONS[@]}"
	quiet headers.log glibc_make install-bootstrap-headers=yes DESTDIR="$GPU_SYSROOT" install-headers
	quiet csu.log glibc_make -j"$JOBS" csu/subdir_lib
	mkdir -p "$lib" "$GPU_SYSROOT/usr/lib"
	cp csu/crt1.o csu/crti.o csu/crtn.o "$lib/"
	$GPU_GUEST-gcc -nostdlib -nostartfiles -shared -x c /dev/null -o "$lib/libc.so"
	touch "$GPU_SYSROOT/usr/include/gnu/stubs.h"
}

stage_gpu_libgcc() {
	cd "$BUILD/gpu-gcc"
	quiet make-libgcc.log make -j"$JOBS" all-target-libgcc MAKEINFO=true
	quiet install-libgcc.log make install-target-libgcc MAKEINFO=true
}

stage_glibc() {
	cd "$BUILD/glibc"
	quiet make.log glibc_make -j"$JOBS"
	quiet install.log glibc_make DESTDIR="$GPU_SYSROOT" install
}

# The rest of GCC: its C++ library and the others, which check the C
# library by linking programs with it.
stage_gpu_gcc_libraries() {
	cd "$BUILD/gpu-gcc"
	quiet make-all.log make -j"$JOBS" all MAKEINFO=true
	quiet install-all.log make install MAKEINFO=true
}

# What the GPU VM's image has of them, as the image has it. In /lib64,
# where glibc's dynamic linker is and looks: the dynamic linker, the C
# library and its companions, and GCC's runtime libraries, each under the
# name programs ask for and without what only a debugger reads.
GPU_LIBRARIES=(
	"${GPU_LOADER:-}" libc.so.6 libm.so.6 libmvec.so.1 libdl.so.2 libpthread.so.0 librt.so.1 libutil.so.1
	libresolv.so.2 libanl.so.1 libgcc_s.so.1 libstdc++.so.6 libgomp.so.1 libatomic.so.1
)
# In /usr/lib/locale, where glibc looks for them: the locales, with UTF-8.
# glibc has none but C's own (ASCII) without its files. C is the one
# programs get (C.UTF-8); en_US is the one programs and scripts for Linux
# name themselves.
GPU_LOCALES=(C en_US)

# The locales are written by the localedef glibc's build made, run with
# the dynamic linker and C library it made: it is the one that writes them
# as that C library reads them. They are the GPU VM's programs, which the
# build machine runs where it is of the GPU VM's architecture; character
# maps and locales are read from glibc's source, as they are, and nothing
# from the machine.
stage_gpu_userland() {
	local out=$GPU_ROOT/lib64 locales=$GPU_ROOT/usr/lib/locale lib from locale
	local localedef=(
		env -i I18NPATH="$SRC/glibc/localedata" LC_ALL=C "$GPU_SYSROOT/lib64/$GPU_LOADER"
		--library-path "$GPU_SYSROOT/lib64" "$GPU_SYSROOT/usr/bin/localedef"
	)
	rm -rf "$GPU_ROOT" && mkdir -p "$out" "$locales"
	for lib in "${GPU_LIBRARIES[@]}"; do
		from=$GPU_SYSROOT/lib64/$lib
		if [ ! -e "$from" ]; then from=$GPU_TOOLS/$GPU_GUEST/lib64/$lib; fi
		if [ ! -e "$from" ]; then
			echo "$lib is in neither glibc's nor GCC's libraries" >&2
			exit 1
		fi
		$GPU_GUEST-strip --strip-unneeded -o "$out/$lib" "$from"
	done
	if ! "${localedef[@]}" --version > /dev/null 2>&1; then
		echo "this machine does not run the GPU VM's programs ($GPU_GUEST): its locales cannot be made here" >&2
		exit 1
	fi
	for locale in "${GPU_LOCALES[@]}"; do
		quiet "$BUILD/gpu-locale-$locale.log" "${localedef[@]}" --no-archive -i "$locale" -f UTF-8 \
			"$locales/$locale.utf8"
	done
}

if [ -n "$GPU_GUEST" ]; then
	export PATH="$GPU_TOOLS/bin:$PATH"
	stage src_gawk +gawk
	stage gawk src_gawk @GAWK
	stage src_glibc +glibc
	stage gpu_binutils src_binutils @GPU_TOOLS @GPU_GUEST
	stage gpu_linux_headers src_linux gpu_binutils @GPU_TOOLS @LINUX_ARCH
	stage gpu_gcc src_gcc gpu_binutils gpu_linux_headers +glibc @GPU_GCC_OPTIONS @GPU_TOOLS @GPU_GUEST
	stage glibc_headers src_glibc gawk gpu_gcc @GLIBC_OPTIONS @GPU_GUEST @GAWK
	stage gpu_libgcc gpu_gcc glibc_headers
	stage glibc glibc_headers gpu_libgcc
	stage gpu_gcc_libraries gpu_gcc glibc
	stage gpu_userland glibc gpu_gcc_libraries @GPU_LIBRARIES @GPU_LOCALES @GPU_ROOT @GPU_GUEST
fi

# --- the licences ----------------------------------------------------------------

# The licence texts of what the driver VM has of the ports, as their
# releases have them, under licences/PORT/ (the image's
# /system/licences/PORT): the kernel's (its COPYING, and the licences its
# files name, in LICENSES), and Mesa's (in the renderer). Its programs' C
# library and GCC's runtime are the toolchain's releases, whose texts the
# toolchain's build gathers, as it does for GCC's runtime libraries in the
# GPU VM; zlib, elfutils, binutils and gawk are only built for the build. A
# port added to the guest without its texts here fails the build.
LICENCES=$ROOT/licences
LICENCE_FILES=(linux:COPYING linux:LICENSES mesa:docs/license.rst mesa:licenses)
LICENCE_PORTS=(linux mesa)
LICENCE_SOURCES=(src_linux src_mesa)
# NVIDIA's kernel modules, where the architecture has them: their source is
# under the MIT licence, and a module made of it under that or the GPL
# version 2 (COPYING says both).
NVIDIA_MODULES=${NVIDIA_MODULES:-}
if [ -n "$NVIDIA_MODULES" ]; then
	stage_src_nvidia_modules() { unpack nvidia-modules; }
	stage src_nvidia_modules +nvidia-modules
	LICENCE_FILES+=(nvidia-modules:COPYING)
	LICENCE_PORTS+=(nvidia-modules)
	LICENCE_SOURCES+=(src_nvidia_modules)
fi
# The GPU VM's C library: the LGPL, the GPLs its release has beside it
# (which the LGPL refers to), and the terms of the code of others in it
# (LICENSES).
if [ -n "$GPU_GUEST" ]; then
	LICENCE_FILES+=(glibc:COPYING.LESSERv2 glibc:COPYINGv2 glibc:COPYINGv3 glibc:LICENSES)
	LICENCE_PORTS+=(glibc)
	LICENCE_SOURCES+=(src_glibc)
fi

stage_licences() {
	local entry port file
	rm -rf "$LICENCES"
	for port in "${LICENCE_PORTS[@]}"; do
		if [[ " ${LICENCE_FILES[*]} " != *" $port:"* ]]; then
			echo "$port has no licence texts in LICENCE_FILES" >&2
			exit 1
		fi
	done
	for entry in "${LICENCE_FILES[@]}"; do
		port=${entry%%:*} file=${entry#*:}
		mkdir -p "$LICENCES/$port/$(dirname "$file")"
		cp -r "$SRC/$port/$file" "$LICENCES/$port/$file"
	done
}
stage licences "${LICENCE_SOURCES[@]}" @LICENCE_FILES @LICENCE_PORTS @ROOT

# make knows what changed. Where modules are built against the kernel, its
# build also lists what it exports to them (Module.symvers). A kernel says
# who built it, on which computer, in the first line of its log: Veda, not
# whoever runs this, and where.
LINUX_TARGETS=("$LINUX_IMAGE")
if [ -n "$NVIDIA_MODULES" ]; then
	LINUX_TARGETS+=(modules)
fi
log Building linux
quiet "$BUILD/linux.log" make -C "$SRC/linux" O="$BUILD/linux" ARCH="$LINUX_ARCH" \
	CROSS_COMPILE="$LINUX_CROSS_COMPILE" HOSTPKG_CONFIG="$DEPS/bin/pkg-config" \
	KBUILD_BUILD_USER=veda KBUILD_BUILD_HOST=veda -j"$JOBS" "${LINUX_TARGETS[@]}"
cp "$BUILD/linux/$LINUX_IMAGE_PATH" "$ROOT/kernel"

# --- NVIDIA's kernel modules ---------------------------------------------------

# Built against the kernel just built, as it is configured: Linux loads no
# module built against another. The driver's own code, which knows nothing
# of Linux, makes one object (nv-kernel.o) that the `nvidia` module links;
# Linux's build then makes the modules. They are compiled as the kernel is,
# by the same compiler, and kept without what only a debugger reads. The
# kernel's build keeps where its source is out of its own objects alone:
# the modules are told to name its headers as it does (include/linux/...),
# not where they are on this machine (warnings' file names). The driver's
# own code says who built it as the kernel does; its build writes that line
# (g_nvid_string.c) only when the code is new, so an older one goes first.
stage_nvidia_modules() {
	local src=$SRC/nvidia-modules out=$ROOT/nvidia module
	local tools=(CC="${LINUX_CROSS_COMPILE}gcc" LD="${LINUX_CROSS_COMPILE}ld" AR="${LINUX_CROSS_COMPILE}ar"
		OBJCOPY="${LINUX_CROSS_COMPILE}objcopy" OBJDUMP="${LINUX_CROSS_COMPILE}objdump")
	rm -f "$src"/src/nvidia/_out/*/g_nvid_string.c
	quiet "$BUILD/nvidia-core.log" make -C "$src" -j"$JOBS" TARGET_ARCH="$NVIDIA_ARCH" "${tools[@]}" \
		NV_BUILD_USER=veda NV_BUILD_HOST=veda kernel-open/nvidia/nv-kernel.o_binary
	quiet "$BUILD/nvidia-modules.log" make -C "$src/kernel-open" -j"$JOBS" SYSSRC="$SRC/linux" \
		SYSOUT="$BUILD/linux" ARCH="$LINUX_ARCH" TARGET_ARCH="$NVIDIA_ARCH" "${tools[@]}" \
		KCPPFLAGS="-fmacro-prefix-map=$SRC/linux/=" NV_KERNEL_MODULES="$NVIDIA_MODULES" modules
	rm -rf "$out" && mkdir -p "$out"
	for module in $NVIDIA_MODULES; do
		"${LINUX_CROSS_COMPILE}strip" --strip-debug -o "$out/$module.ko" "$src/kernel-open/$module.ko"
	done
	port nvidia-modules version > "$out/version"
}
if [ -n "$NVIDIA_MODULES" ]; then
	stage nvidia_modules src_nvidia_modules src_linux config "$BUILD/linux/Module.symvers" \
		@NVIDIA_MODULES @NVIDIA_ARCH @LINUX_ARCH @LINUX_CROSS_COMPILE @ROOT
fi
log Finished "Linux $(port linux version) for the driver VM ($ROOT/kernel)"
