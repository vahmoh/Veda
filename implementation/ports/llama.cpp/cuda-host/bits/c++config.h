/* SPDX-FileCopyrightText: © 2026 Vahid Mohammadi */
/* SPDX-License-Identifier: GPL-3.0-only */

/* The C++ library's configuration, as NVIDIA's compiler is shown it.

   NVIDIA's compiler reads the C++ library's headers with a front end of
   its own, which knows the language as GCC 15 does. GCC 16's library uses
   two things it does not: explicit object parameters ("deducing this")
   and some of the compiler's built-in traits. The library has other code
   for compilers without them, which this asks for.

   This directory is searched before the library's own for CUDA sources
   alone (implementation/ports/llama.cpp/build.sh), so that every header
   of the library sees the settings as this leaves them; what GCC itself
   compiles never comes here. */
#include_next <bits/c++config.h>
#undef _GLIBCXX_EXPLICIT_THIS_PARAMETER
#undef _GLIBCXX_USE_BUILTIN_TRAIT
#define _GLIBCXX_USE_BUILTIN_TRAIT(BT) 0
