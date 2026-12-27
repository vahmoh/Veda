<!-- SPDX-FileCopyrightText: © 2026 Vahid Mohammadi -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->

# Licensing

Copyright © 2026 Vahid Mohammadi.

Veda is free software: you can redistribute it and/or modify it under the
terms of the GNU General Public License, version 3, as published by the
Free Software Foundation (see [LICENSE](../LICENSE)). It is distributed in
the hope that it will be useful, but WITHOUT ANY WARRANTY; without even
the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR
PURPOSE.

Every file of Veda's own names its copyright holders and its licence in
its first lines, as SPDX tags (see
[Licence headers](CODING.md#licence-headers)).

## Other parts

Other parts keep their own licences:

| Part | Licence | Source |
|------|---------|--------|
| The driver VM's renderer: its C code, which Mesa's build compiles with Mesa | The MIT licence, as Mesa is | `implementation/guests/linux/renderer/decoder` and `implementation/guests/linux/renderer/drm` |
| Fonts (Inter, Lato, JetBrains Mono; Noto's, with the browser) | The SIL Open Font License 1.1 | `implementation/ports/fonts/`; Noto's from the releases `implementation/ports/noto-*` name, unmodified |
| Device firmware that the driver VM's Linux loads into devices (`implementation/ports/linux/firmware.txt` and `implementation/ports/linux/architectures/amd64/firmware.txt`, which name each file's licence); it runs on the devices, not in Veda | From the Linux firmware collection, the terms its `WHENCE` gives each file's maker (who allow its redistribution), in the licence files it names; from Sound Open Firmware's releases (sof-bin: Intel's signed builds of the audio DSP's firmware), the BSD licence and Intel's patent licence in its `LICENCE.Intel`; the regulatory database, wireless-regdb's ISC-style licence | The Linux firmware collection, wireless-regdb and Sound Open Firmware's releases, unmodified |
| The crates Veda changes | smoltcp: the 0BSD licence; zune-jpeg: the MIT, Apache 2.0 or zlib licence, at the choice of whoever uses it | The releases that `implementation/ports/smoltcp` and `implementation/ports/zune-jpeg` name, with the patches beside them |
| The other crates Veda's programs are built with | Each its own: most the MIT or Apache 2.0 licence, at the choice of whoever uses it; others BSD, ISC, zlib, 0BSD or the Unlicense, and webpki-roots' list of certificate authorities the CDLA Permissive 2.0 | Their releases on crates.io, which `Cargo.lock` pins |
| Rust's standard library: all of it in the programs built on it (the applications, the voice agent, tests, the driver VM's programs), its core in the others | The MIT or Apache 2.0 licence, at the choice of whoever uses it; LLVM's unwinder and compiler runtime in it, the Apache 2.0 licence with LLVM's exception | The release that `implementation/ports/rust` names, with the patches beside it; for the programs on its core alone and the driver VM's, Rust's release as published |
| The C toolchain an image may contain | GCC and binutils: the GPL version 3 or later (the GCC runtime library with its Runtime Library Exception, so programs GCC builds keep their own licences); GMP, MPFR and MPC: the LGPL version 3 or later; musl: the MIT licence | The upstream releases that `implementation/ports/*/port.toml` names, with the patches beside them |
| The video decoder an image may contain | FFmpeg: the LGPL version 2.1 or later (built without its GPL and non-free parts, which the build checks); dav1d, and checkasm, which its tests in the image hold: the BSD 2-clause licence | The releases `implementation/ports/ffmpeg`, `implementation/ports/dav1d` and `implementation/ports/checkasm` name, with FFmpeg's patch beside it |
| The web engine an image may contain, linked into the browser: WPE WebKit and the libraries it stands on | WebKit: the LGPL version 2.1 or later and the BSD 2-clause licence (its parts' own, among them Skia's BSD 3-clause, and the PDF viewer's: PDF.js's Apache 2.0, and the OFL and BSD licences of the fonts, character maps and decoders it brings); GLib, glib-networking, libsoup, libgcrypt, libgpg-error, libtasn1, GStreamer and its plugins: the LGPL (2.0 or 2.1, or later), none of GStreamer's plugins under the GPL; FFmpeg: the LGPL version 2.1 or later, built without its GPL and non-free parts as Videos' decoder is (the build checks); OpenSSL: the Apache 2.0 licence; ICU: the Unicode licence; the others permissive, as [the ports' README](../implementation/ports/README.md#the-web-engine) lists. The browser links them statically; as its source is Veda's, under the GPL, whoever has the image can build it again with changed libraries, as the LGPL asks. Their licence texts are in the image, in `/system/licences/web` | The releases `implementation/ports/*/port.toml` name, with the patches beside them |
| Python an image may contain: CPython, its standard library, the libraries built into the interpreter, and the pip that virtual environments get | CPython: the PSF License Agreement, and the terms of the code of others it includes (its `Doc/license.rst`); zlib: the zlib licence; bzip2: its BSD-style licence; XZ Utils' liblzma: the 0BSD licence; Zstandard: the BSD 3-clause licence (or the GPL version 2, at the choice of whoever uses it); mpdecimal: the BSD 2-clause licence; Expat: the MIT licence; SQLite: in the public domain; OpenSSL: the Apache 2.0 licence; pip and the packages it vendors: the MIT licence and others, as its wheel says. Their licence texts are in the image, in `/system/licences/python` | The releases `implementation/ports/*/port.toml` name, with Python's patch beside it |
| curl an image may contain: the program, and libcurl with the libraries it holds | curl: its own MIT-style licence (`curl`); OpenSSL: the Apache 2.0 licence; nghttp2 and libpsl: the MIT licence, and the Public Suffix List libpsl builds in, the Mozilla Public License 2.0; zlib: the zlib licence; Brotli: the MIT licence; Zstandard: the BSD 3-clause licence (or the GPL version 2, at the choice of whoever uses it); libidn2: the LGPL version 3 or later (or the GPL version 2 or later, at the choice of whoever uses it), with the Unicode licence of its data. libcurl, a shared library, holds them; as its source is Veda's build of them, whoever has the image can build it again with a changed libidn2, as the LGPL asks. Their licence texts are in the image, in `/system/licences/curl` | The releases `implementation/ports/*/port.toml` name, with the patches beside them |
| The certificate authorities curl, the web engine and Python trust (`/system/etc/ssl/cert.pem`) | Mozilla's list, under the Mozilla Public License 2.0 | The release `implementation/ports/ca-certificates` names, unmodified |
| The services the C library knows by name (`/system/etc/services`) | IANA's registry of service names and port numbers, which IANA and the IETF dedicate to the public domain (CC0 1.0) | The release `implementation/ports/iana-etc` names, unmodified |
| The C library of the Linux programs that test Linux compatibility (`/system/tests/linux/glibc`): glibc's dynamic linker and C library, as the build machine's Linux has them, where it has them | The LGPL version 2.1 or later | The build machine's distribution's glibc, unmodified, whose source that distribution offers |
| NVIDIA's kernel modules, in the GPU VM's Linux, where an image has them | The MIT licence or the GPL version 2, as NVIDIA publishes their source (each file names its own) | The release `implementation/ports/nvidia-modules` names, unmodified |
| The C library of the Linux programs in the GPU VM, where an image has one (`/lib64` and `/usr/lib/locale` in the GPU VM's own image): glibc's dynamic linker, libraries and locales, and beside them GCC's runtime libraries (`libgcc_s`, `libstdc++`, `libgomp`, `libatomic`) | glibc: the LGPL version 2.1 or later, and for the code of others in it the terms its `LICENSES` gives. GCC's libraries: the GPL version 3 or later with the GCC Runtime Library Exception, as in every C program | The releases `implementation/ports/glibc` and `implementation/ports/gcc` name, unmodified |
| The engines an image may contain that run models: llama.cpp's server (language models and the voice) and transcribe.cpp's recogniser (hearing), each with the libraries its release carries and the engine holds | llama.cpp, transcribe.cpp and their ggml library: the MIT licence; the others (cpp-httplib and nlohmann's JSON for Modern C++ in the one, miniz and Silero's voice detector in the other, among them): each its own. Their licence texts are in the image, in `/system/licences/models`. The language models themselves are no part of an image: each is fetched from where it is published, under the licence its catalogue entry names. Nor are NVIDIA's CUDA libraries, which a person has fetched from NVIDIA under NVIDIA's licence ([Language models](MODELS.md#on-a-graphics-card)) | The releases `implementation/ports/llama.cpp/port.toml` and `implementation/ports/transcribe.cpp/port.toml` name, each with Veda's patch beside it |
| The models of speech an image may contain, as `cargo automation iso` writes it ([Speech](MODELS.md#speech)): Kokoro 82M (the voice), Nemotron Speech Streaming 0.6B (the listener), Smart Turn v3.2 (the end of a turn) | Kokoro: the Apache 2.0 licence; Smart Turn: the BSD 2-clause licence. Nemotron: the NVIDIA Open Model License, **which is not a free-software licence**. It lets anyone use the model, commercially too, and pass it on, with the licence's text and a notice, both of which are in the image. It binds whoever uses the model to NVIDIA's terms for trustworthy AI, and ends for whoever gets round the model's safeguards without putting others in their place, or sues over the model. `cargo automation iso --no-speech` writes an image without the three. Their texts are in the image, in `/system/licences/speech` | The files `implementation/services/models/source/speech.rs` pins by address, size and SHA-256, unmodified |
| The other ports: the driver VM's Linux kernel, Mesa, and the crates ported to Veda's target | Their own licences, which [the ports' README](../implementation/ports/README.md) lists for each (the Linux kernel: the GPL version 2 only; Mesa: the MIT licence, for the parts the renderer uses) | The releases their `port.toml` files name, with the patches beside them |

The rest of NVIDIA's driver (the firmware its cards run, CUDA's driver
library, `nvidia-smi`) is NVIDIA's own software, under NVIDIA's licence.
It is no part of Veda and no image contains it: a computer's
administrator has Veda fetch it from NVIDIA, after agreeing to NVIDIA's
licence themself, and it runs in a virtual machine of its own
([NVIDIA's graphics cards and CUDA](NVIDIA.md#the-driver)).

Some formats the video decoder decodes (H.264, HEVC, AAC) are covered by
patents in some countries; whoever distributes Veda there is responsible
for any licences they need.

## The texts in the image

The system carries the licence texts of every part of it that is not
Veda's own, as each part's release has them, in `/system/licences/<part>`,
and `/system/licences/README` lists the parts: each one's version,
licence, what it is in the system and where its texts are. Settings shows
the list on its About page (`settings about`), and the texts of the part
chosen there, Veda's own licence (`/system/LICENSE.txt`) and the fonts'
(`/system/fonts/OFL.txt`) among them.

| In `/system/licences` | The texts of | Gathered by |
|-----------------------|--------------|-------------|
| `musl`, `gcc`, `binutils`, `gmp`, `mpfr`, `mpc`, `ffmpeg`, `dav1d`, `checkasm`, `rust` | The C library and GCC's runtime libraries, in every C program and every program on Rust's standard library, or their shared objects in `/system/lib`; the C toolchain; the video decoder's libraries, and what dav1d's tests are built with; Rust's standard library, with LLVM's unwinder and the crates it is built from | The `licences` stage of `implementation/ports/build.sh` (`cargo automation toolchain`) |
| `linux`, `mesa`, `nvidia-modules`, `glibc` | The driver VM's kernel (its `COPYING` and the licences its files name) and its renderer; NVIDIA's kernel modules for the GPU VM (their `COPYING`); the GPU VM's C library (its `COPYING.LESSERv2`, the GPLs beside it, and `LICENSES`, the terms of the code of others in it) | The `licences` stage of `implementation/ports/linux/build.sh` (`cargo automation linux`) |
| `firmware` | The firmware: each source's licences and linux-firmware's `WHENCE`, and `README`, which says which file comes from where under which | The firmware lists' `licence` lines, which pin each text as they pin the files |
| `crates` | The crates of every program the image has: each one's in `<crate>-<version>`, and `README`, the list of them with their licences and homes | The image build: what Cargo links into each program for its target (`cargo tree`: its normal dependencies, without procedural macros, which run on the build machine), each crate's texts as its package has them |
| `web` | The web engine and the libraries it stands on | The `licences` stage of `implementation/ports/wpewebkit/build.sh` (`cargo automation web`) |
| `models` | llama.cpp, transcribe.cpp and the libraries their engines hold (`models/llama.cpp`, `models/transcribe.cpp`) | The `licences` stage of `implementation/ports/llama.cpp/build.sh` (`cargo automation models`) |
| `speech` | The models of speech (`speech/kokoro-82m`, `speech/nemotron-speech-streaming`, `speech/smart-turn`), where an image has them: each one's licence, NVIDIA's notice, and where its files come from (`SOURCE`) | The image build (`automation/source/speech.rs`), which pins each text as it pins the models |
| `python` | Python and the libraries built into it (`python/<port>`), and pip and the packages it vendors (`python/python/ensurepip`, from its wheel) | The `licences` stage of `implementation/ports/python/build.sh` (`cargo automation python`) |
| `curl` | curl and the libraries libcurl holds (`curl/<port>`) | The `licences` stage of `implementation/ports/curl/build.sh` (`cargo automation toolchain`) |
| `ca-certificates`, `iana-etc` | Where Mozilla's certificate authorities and IANA's registry come from, under which terms (`SOURCE`) | The image build (`automation/source/certificates.rs`, `automation/source/databases.rs`) |
| `glibc` | glibc's terms, as the build machine's distribution has them (its `copyright`) | The image build (`automation/source/compatibility.rs`), from the build machine |

Beside a port's texts, `SOURCE` says where its source is: the release its
`port.toml` pins (its address and SHA-256) and Veda's patches of it, which
Veda's source has with the scripts and settings that build it. Of the
parts the GNU GPL or LGPL covers (GCC and its libraries, binutils, GMP,
MPFR, MPC, FFmpeg, the driver VM's Linux, curl's libidn2, the web engine's
GLib, libsoup and others), whoever passes the image on offers their source
too, as
those licences ask: those releases and `implementation/ports/` (and, for
the Linux tests' glibc, the build machine's distribution's source of it).

An image build fails where it would leave a part's texts out: a port a
build adds without its texts in the `LICENCE_FILES` of its script, a
firmware file without the licence it comes under, a crate whose package
has no licence file and is not among those whose terms
`automation/source/notices.rs` says where to find (`UNPACKAGED`), or a part
that `notices.rs` does not describe for Settings (`PARTS`).
