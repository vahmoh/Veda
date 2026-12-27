#!/usr/bin/env python3
# SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
# SPDX-License-Identifier: GPL-3.0-only

"""SBC frames for the tests of `bluetooth`'s codec, made by BlueZ's libsbc.

    python3 -I make.py            (in verification/unit/libraries/bluetooth/testdata/sbc)
    python3 -I make.py --check DIR

The first writes NAME.sbc for each configuration below: libsbc's encoding
of the reference signal, which the tests decode with the specification's
decoder and compare with the signal. The second decodes the frames Veda's
encoder wrote into DIR (`SBC_OUT=DIR cargo test -p bluetooth --
--ignored writes_frames_for_libsbc`) with libsbc, and says how close each
comes to the signal: what a sink with BlueZ's decoder would hear.

It needs libsbc (Debian's and Ubuntu's libsbc1), through ctypes.
"""

import ctypes
import math
import os
import struct
import sys

# name: (frequency, mode, blocks, subbands, allocation, bitpool), as the
# tests' VECTORS name them; libsbc's codes: frequencies 16, 32, 44.1 and 48
# kHz are 0 to 3; modes mono, dual channel, stereo and joint stereo 0 to 3;
# loudness 0, SNR 1.
CONFIGS = {
    "48-joint-16x8-loudness-51": (3, 3, 16, 8, 0, 51),
    "44-joint-16x8-loudness-53": (2, 3, 16, 8, 0, 53),
    "48-stereo-16x8-snr-35": (3, 2, 16, 8, 1, 35),
    "44-dual-16x8-loudness-32": (2, 1, 16, 8, 0, 32),
    "32-mono-16x8-loudness-31": (1, 0, 16, 8, 0, 31),
    "16-mono-8x4-snr-20": (0, 0, 8, 4, 1, 20),
    "48-joint-12x4-loudness-30": (3, 3, 12, 4, 0, 30),
    "44-stereo-4x4-snr-16": (2, 2, 4, 4, 1, 16),
    "32-joint-8x8-snr-40": (1, 3, 8, 8, 1, 40),
    "48-dual-4x8-loudness-20": (3, 1, 4, 8, 0, 20),
}
RATES = [16000, 32000, 44100, 48000]
# Samples of each channel: whole frames of every shape.
SAMPLES = 3840


def signal(rate, channels):
    """The reference signal, as the tests' `reference_signal` makes it: two
    tones and a little noise, interleaved 16-bit samples."""
    out = []
    seed = 0x5EDA
    for i in range(SAMPLES):
        for ch in range(channels):
            seed = (seed * 1103515245 + 12345) & 0x7FFFFFFF
            noise = ((seed >> 16) & 0x1FF) - 256
            low = 440.0 * (1 + ch * 0.5)
            high = rate / 6.3
            v = 9000.0 * math.sin(2 * math.pi * low * i / rate)
            v += 4000.0 * math.sin(2 * math.pi * high * i / rate + ch)
            out.append(int(v + noise))
    return out


class Sbc(ctypes.Structure):
    _fields_ = [
        ("flags", ctypes.c_ulong),
        ("frequency", ctypes.c_uint8),
        ("blocks", ctypes.c_uint8),
        ("subbands", ctypes.c_uint8),
        ("mode", ctypes.c_uint8),
        ("allocation", ctypes.c_uint8),
        ("bitpool", ctypes.c_uint8),
        ("endian", ctypes.c_uint8),
        ("priv", ctypes.c_void_p),
        ("priv_alloc_base", ctypes.c_void_p),
    ]


def library():
    lib = ctypes.CDLL("libsbc.so.1")
    p = ctypes.POINTER(Sbc)
    lib.sbc_init.argtypes = [p, ctypes.c_ulong]
    lib.sbc_encode.argtypes = [p, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_void_p, ctypes.c_size_t,
                               ctypes.POINTER(ctypes.c_ssize_t)]
    lib.sbc_encode.restype = ctypes.c_ssize_t
    lib.sbc_decode.argtypes = [p, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_void_p, ctypes.c_size_t,
                               ctypes.POINTER(ctypes.c_size_t)]
    lib.sbc_decode.restype = ctypes.c_ssize_t
    lib.sbc_get_codesize.argtypes = [p]
    lib.sbc_get_codesize.restype = ctypes.c_size_t
    lib.sbc_finish.argtypes = [p]
    return lib


def encode(lib, config):
    frequency, mode, blocks, subbands, allocation, bitpool = config
    sbc = Sbc()
    lib.sbc_init(ctypes.byref(sbc), 0)
    sbc.frequency, sbc.mode, sbc.allocation, sbc.bitpool = frequency, mode, allocation, bitpool
    sbc.blocks = {4: 0, 8: 1, 12: 2, 16: 3}[blocks]
    sbc.subbands = {4: 0, 8: 1}[subbands]
    sbc.endian = 0
    channels = 1 if mode == 0 else 2
    pcm = struct.pack("<%dh" % (SAMPLES * channels), *signal(RATES[frequency], channels))
    codesize = lib.sbc_get_codesize(ctypes.byref(sbc))
    frames = b""
    out = ctypes.create_string_buffer(512)
    written = ctypes.c_ssize_t()
    for start in range(0, len(pcm), codesize):
        chunk = pcm[start:start + codesize]
        used = lib.sbc_encode(ctypes.byref(sbc), chunk, len(chunk), out, len(out), ctypes.byref(written))
        if used != codesize:
            raise SystemExit("libsbc did not encode a whole frame")
        frames += out.raw[:written.value]
    lib.sbc_finish(ctypes.byref(sbc))
    return frames


def decode(lib, frames):
    sbc = Sbc()
    lib.sbc_init(ctypes.byref(sbc), 0)
    out = ctypes.create_string_buffer(4096)
    written = ctypes.c_size_t()
    pcm = b""
    pos = 0
    while pos < len(frames):
        used = lib.sbc_decode(ctypes.byref(sbc), frames[pos:], len(frames) - pos, out, len(out),
                              ctypes.byref(written))
        if used <= 0:
            raise SystemExit("libsbc could not decode the frame at byte %d" % pos)
        pcm += out.raw[:written.value]
        pos += used
    lib.sbc_finish(ctypes.byref(sbc))
    return struct.unpack("<%dh" % (len(pcm) // 2), pcm)


def snr(original, decoded, channels, delay):
    """How close `decoded` is to `original` (dB), past the codec's delay."""
    signal_power = noise = 0.0
    for n in range(1024, len(original) // channels - delay):
        for ch in range(channels):
            o = original[n * channels + ch]
            d = decoded[(n + delay) * channels + ch]
            signal_power += o * o
            noise += (o - d) ** 2
    return 10 * math.log10(signal_power / max(noise, 1e-9))


def main():
    lib = library()
    if len(sys.argv) == 3 and sys.argv[1] == "--check":
        worst = None
        for name, config in CONFIGS.items():
            frames = open(os.path.join(sys.argv[2], name + ".sbc"), "rb").read()
            channels = 1 if config[1] == 0 else 2
            original = signal(RATES[config[0]], channels)
            decoded = decode(lib, frames)
            ratio = snr(original, decoded, channels, 10 * config[3] - config[3] + 1)
            print("%-28s %5.1f dB" % (name, ratio))
            worst = ratio if worst is None else min(worst, ratio)
        print("worst: %.1f dB" % worst)
        return
    for name, config in CONFIGS.items():
        open(name + ".sbc", "wb").write(encode(lib, config))


main()
