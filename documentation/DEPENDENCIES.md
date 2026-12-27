<!-- SPDX-FileCopyrightText: © 2026 Vahid Mohammadi -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->

# Libraries

Veda builds on mature Rust libraries wherever one does what it needs in its
environment, and keeps its own code for what is particular to Veda, the glue,
and what no library does there. This document lists what a library must
fit, the libraries in use, the C and C++ libraries it takes where no Rust
one will do, and what Veda keeps of its own and why; the workspace's
`Cargo.toml` gives each dependency's reason beside it.

## What a library must fit

The rules are in [Coding conventions](CODING.md#language-and-dependencies).
In Veda's terms:

* **`no_std` where there is no `std`.** Veda's libraries and its programs
  on `runtime` alone are `no_std` with `alloc`. Those programs are built
  for `x86_64-unknown-linux-musl` but link nothing of Linux's or musl's, so
  a crate that reaches system calls or the C library through
  `cfg(target_os = "linux")` or `cfg(unix)`, or detects the processor
  through `std`, does not fit them. On the soft-float kernel and loader,
  crates run their portable code. Programs on Rust's standard library, the
  build machine's tools and the driver VM's Linux programs have `std`, on
  Veda's own target without `fork` or multicast
  ([Rust on Veda](RUST.md#limits)).
* **Little in every program.** Linking is static and without whole-program
  LTO, so what a crate makes reachable is in every program that calls it:
  skrifa adds about 600 KB to every GUI program, ttf-parser about 60 KB;
  fast_image_resize's `Resizer::resize` adds 3 MB, where
  `resize_typed::<U8x4>` does the same work without it.
* **One generation of a crate family.** One built on an older generation
  (RustCrypto's 0.10 digests, `linux-raw-sys` 0.9) brings both into the
  build.
* **Fixed, not worked around.** A wrong library becomes a port
  (`implementation/ports/`, as smoltcp and zune-jpeg are), and the fix goes
  upstream.

## In use

| Area | Crates | For |
|------|--------|-----|
| Networking | `smoltcp` (a port), `httparse`, `percent-encoding`, `base64ct` | TCP/IP; HTTP/1.x heads and chunk sizes; URL components; WebSocket keys |
| TLS | `rustls`, `rustls-webpki`, `webpki-roots` | HTTPS and secure WebSockets, with `tls`'s `CryptoProvider` on RustCrypto |
| Cryptography | RustCrypto: `sha1`, `sha2`, `hmac`, `pbkdf2`, `hkdf`, `aes`, `aes-gcm`, `ccm`, `cmac`, `aes-kw`, `chacha20`, `chacha20poly1305`, `blake2`, `p256`, `p384`, `crypto-bigint`, `base16ct`, `argon2` (with `password-hash`, `phc`); `x25519-dalek`, `ed25519-dalek`; `subtle`, `zeroize` | Wi-Fi security, TLS, the kernel's random numbers, Wi-Fi keys typed as hex; the accounts' passwords (Argon2id in the PHC string format); encrypted homes (AES-256 for their blocks, and their key locked by ChaCha20-Poly1305 under Argon2id); packages' SHA-256s and repositories' signatures (Ed25519) |
| Data | `serde`, `serde_json`, `crc32fast`, `ruzstd`, `lzma-rust2` | The agent's protocols, applications' agent actions, saved settings, packages' manifests and repositories' indexes; checksums of the home disk's blocks, GPT headers and PNG chunks; the zstd stream in NVIDIA's driver installer; the LZMA2 blocks of NVIDIA's CUDA archives (its `Lzma2Reader` alone, with no feature that brings another crate) |
| Text | `ttf-parser`, `unicode-segmentation`, `unicode-width`, `vte` | Font files; grapheme boundaries and character widths; terminal escape sequences |
| Numbers | `libm`, `num-traits`, `num-rational`, `num-integer`, `glam`, `rand`, `rand_pcg`, `rand_distr`, `fastnoise-lite` | Float functions; the Calculator's exact fractions; 3D maths; seeded random numbers, the same everywhere; noise |
| Images | `zune-jpeg` (a port), `zune-png`, `zune-bmp`, `zune-inflate`, `qoi`, `fast_image_resize`, `bytemuck`, `jpeg-encoder`, `miniz_oxide` | Decoding and scaling pictures; encoding them (JPEG, and PNG's deflate); packages' and indexes' deflate |
| Linux | `linux-raw-sys`; `rustix`, `libc` | The Linux ABI the POSIX layer gives musl; the driver VM's programs' system calls |
| Under `std` in Veda | `libc`, `getrandom`, `rustix`, `errno`, `tokio`, `mio`, `socket2`, `libloading` (ports that know Veda's target), `tempfile` | The C library, random bytes, system calls, temporary files, tokio (on epoll, eventfd and sockets) and loading libraries at run time, for crates on `std`; `verification/stdcrates` and `verification/plugins` check them |
| Build machine only | `png`, `rav1e`, `md-5`, `fatfs` | Test output, and a second decoder for the PNGs Veda writes; sample videos; in the installer's tests, the FAT file systems other systems leave on a disk, and a second reader of what the installer's own FAT code wrote |

C and C++ come as ports too: GCC, binutils and musl (the toolchain),
FFmpeg and dav1d (video decoding), Mesa (the driver VM's renderer), Linux
(the driver VM's kernel), curl with the libraries libcurl holds, and WPE
WebKit with the libraries it stands on (the browser's engine).

## C and C++ libraries

Veda takes a C or C++ library where no Rust library does the work, and
builds it from its release as a port, with a patch as small as it can be
([the ports' README](../implementation/ports/README.md)). The browser is
the largest case:

* **WPE WebKit** is its engine: a complete web engine, current with the
  standards, made to be embedded and to bring its own platform
  (`ENABLE_WPE_PLATFORM`) rather than expect a display server. Servo, in
  Rust, does not render the web as a browser must yet; Chromium's and
  Gecko's builds and process models stand on Linux's, Windows' or macOS's
  interfaces throughout.
* **What WebKit names** (GLib, libsoup, ICU, HarfBuzz, FreeType,
  fontconfig, libxml2, SQLite and the rest; Skia comes inside WebKit) comes
  with it: each is what WPE WebKit is built and tested with upstream.
* **GStreamer for media, with FFmpeg's decoders.** WebKit's media on
  Linux is GStreamer's, which it is built and tested with; its codecs are
  FFmpeg's (gst-libav), the same ports of FFmpeg and dav1d that Videos'
  decoder uses, rather than a library a codec (libvpx, libopus's decoder,
  a GStreamer plugin in Rust for dav1d), and only the plugins the engine
  uses, none under the GPL.
* **OpenSSL, not rustls, for its TLS.** libsoup's TLS is GIO's, whose
  backends are glib-networking's, on GnuTLS or OpenSSL; rustls has no GIO
  backend, and writing one would put a new layer of Veda's, unaudited,
  between the engine and its TLS. OpenSSL is Apache-2.0 and its long-term
  support release is maintained for five years; GnuTLS would bring Nettle
  and GMP. Veda's own programs keep `tls`, on rustls.
* **Veda's own `egl`**, rather than Mesa's EGL and OpenGL ES: those drive
  GPUs through Linux's DRM and load their drivers as shared libraries,
  where Veda's OpenGL ES is `gl`, in Rust, rendering through virgl or in
  software. `egl` is the C interface WebKit expects over it, checking and
  converting the C calls' arguments for `gl`.

**Python** is CPython, the reference interpreter, whose standard library
and behaviour Python's programs expect (RustPython, in Rust, runs a part
of them); its modules stand on the libraries python.org's builds use
(zlib, bzip2, XZ Utils, Zstandard, mpdecimal, Expat, SQLite, OpenSSL and
libffi, for `ctypes`), each a port ([Python on Veda](PYTHON.md)).

**curl** is the command people transfer data by URL with, on every other
system, and libcurl the library C programs written for them do it with;
Veda's own client (`web`) is its programs' GET, without HTTP/2, uploads,
proxies, cookies or a C interface. Its TLS is **OpenSSL**, the backend
of curl's that does the most: OCSP stapling, pinned public keys and the
TLS context a program may change (`CURLOPT_SSL_CTX_FUNCTION`), which
curl's backend for rustls (through rustls-ffi) has not, as curl's own
documents say; the same port and long-term support release as the web
engine's and Python's, built apart. Its other libraries are those curl
is built with on Linux's distributions: nghttp2, zlib, Brotli, Zstandard,
libpsl and libidn2 ([curl on Veda](CURL.md)).

## Veda's own, and why

### Kernel, loader and system

| Code | Weighed, and why not |
|------|----------------------|
| `heap`, every program's allocator | rlsf 0.2, talc 5: no better proven than `heap`, with its stress test and invariant checks; dlmalloc: takes its memory from the C library on the user target |
| The loader's UEFI bindings | r-efi 7 (std's): declares the firmware's inputs as mutable pointers, so every GUID and string passed would be cast |
| `elf` | object 0.40: would replace only about 400 lines of header decoding |
| XTS, the mode that a home's blocks are encrypted in (`encryption`) | xts-mode: one more crate for some 50 lines over `aes`, which IEEE 1619's examples and OpenSSL check |
| `acpi`, the AML interpreter | acpi 6.1: panics on GPIO and serial-bus resources, which Veda's devices need, and sets no step or depth limits, so firmware could stop the device manager |
| The hypervisor's ACPI tables (`hv`, `acpi::asm`) | acpi_tables 0.2: no GPIO, I2C or SPI descriptors, which the guest's DSDT uses |
| `iommu`, `device_manager::gpio`, `hv`'s devices, `initrd`, `bootinfo`, `abi` | No crate drives VT-d, AMD-Vi or Intel's GPIO pads; linux-loader: needs `std`; cpio, tar: the initrd's files are page-aligned for mapping in place; the rest is Veda's ABI |
| The kernel's heap (`kernel::memory::slabs`), frame allocator, locks and x86 structures | buddy_system_allocator, bitmap-allocator: the frame allocator works before the heap and keeps DMA's address limits; lru, for the order in which discardable pages go: keeps its entries on the heap, whose own need for memory may be what takes them back; slabmalloc 0.11: blocks over 256 bytes come from 2 MiB of contiguous memory, which memory fragmented by use may not have, and empty pages go back only when asked; spin 0.12: the locks detect recursion per processor and serve TLB shootdowns while spinning; x86_64 0.15: no EPT, VT-d or VMX |
| Calendar arithmetic (`runtime::time`, the kernel's own) | time 0.3: two short functions (Howard Hinnant's) do |
| The reader of NVIDIA's CUDA archives (`models::archive`): the xz container around `lzma-rust2`'s LZMA2 blocks, and tar's headers | lzma-rust2's own `XzReader` (its `xz` feature): brings a second `sha2` (0.10, where Veda has 0.11) for block checks this reader passes over, each library being checked against the SHA-256 Veda pins; takes whatever dictionary a block's header names, where this reader refuses more than 128 MiB; and takes filters these archives do not have. tar 0.4: as for the driver installer's reader |
| The reader of NVIDIA's driver installer (`nvidia::installer`): makeself's script and tar's headers | tar 0.4: reads an archive and unpacks it too, its links, owners and times with it, where this reader can only hand out regular files' names and bytes, and brings `filetime` and `libc`; no crate reads makeself's script; zstd 0.13: bindings to the C library, where `ruzstd` decodes in Rust |

### Networking

| Code | Weighed, and why not |
|------|----------------------|
| The HTTP and WebSocket clients (`web`) | reqwless, edge-http: asynchronous; embedded-websocket: on older RustCrypto and `rand_core` generations; hyper, tungstenite: need `std` |
| The DNS resolver (`network::stack`) | smoltcp's DNS socket: no TTLs and fixed limits, so it cannot back a cache (its messages are used); hickory-proto: brings ICU, `url` and `tracing` |
| `tls`'s `CryptoProvider` and RSA verification | rustls-rustcrypto: an alpha on the older RustCrypto generation; rsa 0.10: a release candidate, 0.9 the older generation |
| The IPC codec (`ipc`) | postcard, serde: a message's kernel handles move out of it into a side table, which `Serialize(&self)` cannot do |
| The 802.11 stack (`wlan`) | ieee80211 0.5: no SAE, CCMP or handshakes; the older RustCrypto generation |
| The driver VM's DRM and netlink (`guests/linux/kms`, `guests/linux/netlink`) | drm 0.15: page flips carry their CRTC where Veda's carry a sequence number, and `drm-sys` pins `linux-raw-sys` 0.9; wl-nl80211, netlink-sys: wl-nl80211 is asynchronous (tokio); Veda's make their system calls through `rustix` |

### Bluetooth

| Code | Weighed, and why not |
|------|----------------------|
| The profiles above L2CAP (`bluetooth`: SDP, AVDTP, A2DP) | BlueZ: its daemon needs D-Bus and GLib, and would decide in the driver VM what Veda's service decides (pairing's answers, the keys); bluer, btleplug: bindings to BlueZ, or Bluetooth Low Energy only, on `std` and tokio; trouble (with bt-hci): `no_std`, but Low Energy only. No crate has SDP, AVDTP or A2DP |
| The SBC encoder (`bluetooth::sbc`) | libsbc, BlueZ's: C, and the encoder runs in a Veda service; Veda's, from A2DP's Appendix B, is checked against libsbc's frames (`verification/unit/libraries/bluetooth/testdata/sbc`) and as good as its encoder |
| The driver VM's Bluetooth (`guests/linux/bluetooth`) | bluer: its L2CAP sockets are asynchronous (tokio) and the rest is BlueZ's D-Bus API; nothing names Linux's management interface, whose messages the driver needs are a few dozen |

### Graphics and text

| Code | Weighed, and why not |
|------|----------------------|
| `raster` | tiny-skia 0.12: only RGBA buffers whose stride is their width, and supersampling, not exact coverage; zeno 0.3: a private rasteriser; kurbo 0.13: works in `f64` |
| `gfx` (blending, canvas, shadows, blur), `splash` | None: they are Veda's pixel format and look, whose shadows and splash the compositor's shaders reproduce exactly |
| `font`'s rendering, caches and layout | lru: bounds entries, not bytes; harfrust: shaping comes with fonts beyond the Latin script |
| The Text Editor's buffer, undo, search and highlighting (`editor`) | ropey: needs `std`; crop: young; syntect: no `no_std` build |
| `glsl` | naga 30 (`glsl-in`): its GLSL front end needs `std` and reads only GLSL 4.40 and later, not OpenGL ES's; glsl, glsl-lang: no TGSI or CPU back end either |
| Half-precision floats (`glsl::ops`) | half 2.7: quiets signalling NaNs that Veda's TGSI lowering keeps, so the GPU and the interpreter would disagree; core's `f16` takes over once stable |
| `gl`'s renderer, ETC2/EAC, sRGB and packed floats, virgl encoder | rayon: needs `std`; texture2ddecoder: truncates EAC to 8 bits, which OpenGL ES keeps at 11; fast-srgb8: approximate |
| `egl`, EGL and OpenGL ES's C functions | Mesa's libEGL and libGLESv2: they drive GPUs through Linux's DRM and load drivers as shared libraries; Veda's OpenGL ES is `gl` ([above](#c-and-c-libraries)) |
| `image`'s PNG and BMP writers | png 0.18, image: need `std`; the writers are only headers, chunks and PNG's row filters around `miniz_oxide`'s deflate |

### Packages

| Code | Weighed, and why not |
|------|----------------------|
| The package file (`packages::archive`) | tar 0.4 (Arch's, Alpine's and Debian's packages are tars): carries links, hard links, devices, owners and long-name extensions, each a way to write outside where an archive is unpacked, and needs `std`; Veda's holds files with their SHA-256s, checked whole before anything is unpacked |
| The resolver (`packages::resolve`) | pubgrub 0.3: needs `std`, and has neither conflicts nor provisions, which packages declare, nor a bound on its work, which an index from the network must not be able to exceed; a SAT solver: large, and its failures hard to explain to people |
| Versions' order (`packages::version`) | semver 1: upstream projects' versions are not all semantic (`9.5p1`, `2024.1`); Debian's order, which carries them all, is forty lines |
| Indexes and their signatures (`packages::index`) | tough (TUF): needs `std`, and four roles of keys and metadata where a repository of Veda's has one publisher; the index carries TUF's protections for one role |

### Applications

| Code | Weighed, and why not |
|------|----------------------|
| The Calculator's expressions (`calculator`'s library) | meval, evalexpr, fasteval: they work in floats (evalexpr by default in 64-bit integers and floats), where the Calculator keeps fractions and multiples of π exact |
| Paint's tools, history and effects (`paint`'s library) | imageproc: needs `std` and the `image` crate's buffers, not Veda's premultiplied pixels |

### Audio, media and tools

| Code | Weighed, and why not |
|------|----------------------|
| `audio`: WAV, QOA, resampler, FFT, echo canceller, mixing, synthesiser | hound, symphonia, qoaudio, rubato, rustfft, sonora-aec3: need `std`; dasp: no release since 2020; fundsp: the synthesiser's instruments are what Veda's music sounds like |
| `audio`'s voice activity detector | earshot 1.2: to be evaluated on recorded speech before replacing a tuned detector |
| `videogen`'s FLAC encoder, Matroska muxer and YUV conversion | flacenc: older RustCrypto and `heapless` generations; webm-iterable: no Rust Matroska writer is mature; yuvutils-rs: Veda's YUV is exact on its test colours |
| `automation`'s disk images, QMP client and command line | fatfs: cannot set hidden sectors; hadris-iso: young; gpt: random GUIDs by default, where Veda's images are reproducible; qapi: generated types for eight commands; cpio, lexopt: weighed too |
| `disks` (GUID partition tables, where an installation goes), `installer::fat` (adding Veda's files to an EFI system partition), `bootorder` (the firmware's boot entries) | gpt, gptman: read and write a table, but repair or rewrite what they do not understand, where an installer must refuse it, and neither writes the backup first; fatfs: `std` or a block cache of its own, no check of a file system before it writes to it, and no way to say in words why a partition is refused (it reads what Veda's code wrote, in the tests); uefi: the loader has its own small bindings, and boot entries are parsed without an allocator |
| The asset generators' noise | fastnoise-lite: the generators' own noise is the look of Veda's wallpapers and photos |
| The screensavers' noise and coarse pictures (`screensaver`'s library) | fastnoise-lite: its noise types and settings are chosen at each call, in loops over every pixel of every frame, where Perlin's noise in a few lines, inlined, does; the coarse picture's enlarging and dithering is `gfx`'s scaling with eight more bits and a dither in its last step |
| The compositor's keyboard layout | pc-keyboard 0.9: US only today; it can decode other layouts once a layout setting exists |
