// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// What a Linux program as others build them finds in the GPU VM
// (documentation/NVIDIA.md): one linked dynamically against glibc and GCC's
// runtime libraries, as NVIDIA's programs, CUDA's and Python are. The GPU
// VM's own toolchain builds it (implementation/ports/linux/build.sh), so
// it asks for the libraries by the names every such program does.
//
// It checks that the C library is the GPU VM's and the release it was
// built against (EXPECT_GLIBC), that the libraries it is linked against
// are the GPU VM's own, that C++ works through them (exceptions, which
// GCC's unwinder carries; threads; streams), OpenMP and the mathematics
// library, that the C library knows the account by name and has the
// locale it is given, with UTF-8, and that NVIDIA's libraries load by the
// names programs ask for, with the libraries they need in turn.
//
// A line for each check, then `PASS: 0 failed` or `FAIL: N failed`; the
// exit status says the same. `verification/ui/gpu.vts` runs it.

#include <atomic>
#include <cmath>
#include <cstdlib>
#include <cstring>
#include <iostream>
#include <sstream>
#include <stdexcept>
#include <string>
#include <thread>
#include <vector>

#include <dlfcn.h>
#include <gnu/libc-version.h>
#include <langinfo.h>
#include <link.h>
#include <locale.h>
#include <pwd.h>
#include <unistd.h>

static int failed = 0;

static void check(bool ok, const std::string& what) {
    std::cout << (ok ? "ok    " : "FAIL  ") << what << std::endl;
    if (!ok) {
        failed++;
    }
}

// Throws from below frames that know nothing of it: the unwinder finds
// its way up through them.
[[gnu::noinline]] static int thrower(int depth) {
    if (depth == 0) {
        throw std::runtime_error("thrown");
    }
    return thrower(depth - 1) + 1;
}

static int note_object(struct dl_phdr_info* info, size_t, void* data) {
    static_cast<std::vector<std::string>*>(data)->emplace_back(info->dlpi_name);
    return 0;
}

int main() {
    const char* version = gnu_get_libc_version();
    check(std::strcmp(version, EXPECT_GLIBC) == 0, std::string("the C library is glibc ") + version);

    // What the dynamic linker loaded for this program, and from where.
    std::vector<std::string> objects;
    dl_iterate_phdr(note_object, &objects);
    for (const char* library : {"libstdc++.so.6", "libgcc_s.so.1", "libgomp.so.1", "libm.so.6", "libc.so.6"}) {
        const std::string path = std::string("/lib64/") + library;
        bool found = false;
        for (const std::string& object : objects) {
            found = found || object == path;
        }
        check(found, path + " is loaded");
    }

    bool caught = false;
    try {
        thrower(8);
    } catch (const std::runtime_error& error) {
        caught = std::strcmp(error.what(), "thrown") == 0;
    }
    check(caught, "an exception is thrown and caught");

    std::atomic<int> sum{0};
    std::vector<std::thread> threads;
    for (int i = 1; i <= 8; i++) {
        threads.emplace_back([&sum, i] { sum += i; });
    }
    for (std::thread& thread : threads) {
        thread.join();
    }
    check(sum == 36, "threads run and are joined");

    long total = 0;
#pragma omp parallel for reduction(+ : total) num_threads(4)
    for (int i = 1; i <= 1000; i++) {
        total += i;
    }
    check(total == 500500, "an OpenMP loop adds up");

    volatile double two = 2.0;
    volatile double ten = 10.0;
    const bool computes =
        std::fabs(std::sqrt(two) * std::sqrt(two) - 2.0) < 1e-12 && std::fabs(std::exp(std::log(ten)) - 10.0) < 1e-9;
    check(computes, "the mathematics library computes");

    std::ostringstream text;
    text << std::hex << 255 << ' ' << 1.5;
    check(text.str() == "ff 1.5", "streams format");

    // Who the program runs as, by name: the GPU VM's account files.
    const struct passwd* who = getpwuid(getuid());
    const char* home = std::getenv("HOME");
    const char* user = std::getenv("USER");
    check(who != nullptr && home != nullptr && std::strcmp(who->pw_dir, home) == 0,
          std::string("the account is known by name: ") + (who != nullptr ? who->pw_name : "(none)"));
    check(who != nullptr && user != nullptr && std::strcmp(who->pw_name, user) == 0, "USER names the account");

    // The locale the environment names is one the C library has, with
    // UTF-8; what was asked for and what came of it are said, for a
    // failure to explain itself.
    const auto variable = [](const char* name) {
        const char* value = std::getenv(name);
        return std::string(name) + "=" + (value != nullptr ? value : "(unset)");
    };
    const char* locale = setlocale(LC_ALL, "");
    const std::string codeset = nl_langinfo(CODESET);
    check(locale != nullptr && codeset == "UTF-8",
          "the locale has UTF-8: " + std::string(locale != nullptr ? locale : "(none)") + ", " + codeset + " (" +
              variable("LANG") + " " + variable("LC_ALL") + " " + variable("LC_CTYPE") + ")");

    // The locale programs and scripts for Linux name themselves.
    check(setlocale(LC_ALL, "en_US.UTF-8") != nullptr && std::strcmp(nl_langinfo(THOUSEP), ",") == 0,
          "en_US.UTF-8 is there");

    // NVIDIA's libraries, by the names programs load them by: the first
    // has a function to call, the second needs the first.
    void* cuda = dlopen("libcuda.so.1", RTLD_NOW);
    check(cuda != nullptr, cuda != nullptr ? "libcuda.so.1 loads" : std::string("libcuda.so.1 loads: ") + dlerror());
    if (cuda != nullptr) {
        auto stand_in = reinterpret_cast<int (*)()>(dlsym(cuda, "veda_stand_in"));
        check(stand_in != nullptr && stand_in() == 0, "a function of it is called");
    }
    void* management = dlopen("libnvidia-ml.so.1", RTLD_NOW);
    check(management != nullptr, management != nullptr
                                     ? "libnvidia-ml.so.1 loads, with the library it needs"
                                     : std::string("libnvidia-ml.so.1 loads: ") + dlerror());

    if (failed == 0) {
        std::cout << "PASS: 0 failed" << std::endl;
    } else {
        std::cout << "FAIL: " << failed << " failed" << std::endl;
    }
    return failed == 0 ? 0 : 1;
}
