/* SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * checks — a Linux program, built for Linux by Linux's own toolchains (on
 * musl and on glibc, linked statically and dynamically), that checks what
 * Veda's Linux compatibility gives it: its start (arguments, auxiliary
 * vector, uname), its memory (the heap, mmap and friends, the program
 * break, memory replaced as other threads use it), files (sendfile and
 * copy_file_range among them, and mappings that show what is written into
 * them), links, bits and times of files, /proc and /sys, pipes, threads,
 * their thread-local storage and the rounding mode they start with (their
 * maker's), signals (handlers with their context, masks, the alternate
 * stack, faults turned into signals, registers kept across a handler,
 * SA_RESTART, waits with a mask of their own; on AArch64 the frame's
 * records, its frame record, breakpoints, misaligned accesses, a handler
 * with no restorer of its own and a frame that is refused), robust
 * mutexes, time and the vDSO, sockets, epoll, futexes, starting programs,
 * fork (the copy's memory its own, but what is wiped for it or kept from
 * it, pipes and files shared, a copy that runs another program, one of
 * Veda's among them, which signals for the copy end), and execve in place.
 * It is built for x86-64 and for AArch64.
 *
 * Each check prints "ok - NAME" or "not ok - NAME: REASON", and the last
 * line is "PASS: N failed"; the program exits with the number of failed
 * checks. `systest` runs it inside Veda in a scratch directory.
 * `checks exec` replaces itself with `checks after-exec PID`, which checks
 * that it is the same process. `checks root` checks a Linux root with
 * symbolic links in it, which `systest` makes for it, and `checks
 * network-ends` a listening socket whose network `systest` ends. */

#define _GNU_SOURCE
#include <dirent.h>
#include <elf.h>
#include <errno.h>
#include <fcntl.h>
#include <fenv.h>
#include <poll.h>
#include <pthread.h>
#include <sched.h>
#include <setjmp.h>
#include <signal.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/auxv.h>
#include <sys/epoll.h>
#include <sys/eventfd.h>
#include <sys/mman.h>
#include <sys/select.h>
#include <sys/sendfile.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <sys/utsname.h>
#include <sys/wait.h>
#include <spawn.h>
#include <time.h>
#include <ucontext.h>
#include <unistd.h>
#include <linux/futex.h>
#include <netinet/in.h>

/* What differs between the architectures the checks are built for: Linux's
   name for the processor, the vDSO's names and their version, and an
   instruction that is none. */
#if defined(__aarch64__)
#define MACHINE "aarch64"
#define VDSO(name) "__kernel_" name
#define VDSO_VERSION "LINUX_2.6.39"
#define INVALID_INSTRUCTION "udf #0"
#elif defined(__x86_64__)
#define MACHINE "x86_64"
#define VDSO(name) "__vdso_" name
#define VDSO_VERSION "LINUX_2.6"
#define INVALID_INSTRUCTION "ud2"
#else
#error "the checks are for x86-64 and AArch64"
#endif

extern char **environ;

static int failures;

static void report(const char *name, int ok, const char *fmt, ...)
{
	if (ok) {
		printf("ok - %s\n", name);
		return;
	}
	failures++;
	printf("not ok - %s: ", name);
	va_list ap;
	va_start(ap, fmt);
	vprintf(fmt, ap);
	va_end(ap);
	printf(" (errno %d)\n", errno);
}

#define CHECK(name, cond, ...) report(name, (cond), __VA_ARGS__)

static void check_startup(int argc, char **argv)
{
	CHECK("argc", argc >= 1 && argv[argc] == 0, "argc %d", argc);
	CHECK("environment", getenv("HOME") != 0, "no HOME");
	CHECK("page size", getauxval(AT_PAGESZ) == 4096, "AT_PAGESZ %lu", getauxval(AT_PAGESZ));
	CHECK("random bytes", getauxval(AT_RANDOM) != 0, "no AT_RANDOM");
	const char *exe = (const char *)getauxval(AT_EXECFN);
	CHECK("program path", exe && exe[0], "AT_EXECFN %s", exe ? exe : "(none)");
	struct utsname u;
	int r = uname(&u);
	CHECK("uname", r == 0 && !strcmp(u.sysname, "Linux") && !strcmp(u.machine, MACHINE), "%s %s", u.sysname,
	      u.machine);
#if defined(__aarch64__)
	/* Floating point and SIMD, which every AArch64 processor of Linux's
	   has, as the processor's ID registers say. */
	unsigned long hwcap = getauxval(AT_HWCAP);
	CHECK("hardware capabilities", (hwcap & (HWCAP_FP | HWCAP_ASIMD)) == (HWCAP_FP | HWCAP_ASIMD), "AT_HWCAP %#lx",
	      hwcap);
#endif
	CHECK("ids", getuid() == 1000 && geteuid() == 1000 && getgid() == 1000, "uid %d", getuid());
	CHECK("main thread", getpid() == (pid_t)syscall(SYS_gettid), "pid %d tid %ld", getpid(), syscall(SYS_gettid));
}

/* /proc/self/maps, whole, read without allocating: memory the C library
   mapped for a FILE could be placed where a check looks for none (musl's
   malloc maps memory of its own). */
static char maps_text[256 << 10];

static const char *read_maps(void)
{
	int fd = open("/proc/self/maps", O_RDONLY | O_CLOEXEC);
	size_t got = 0;
	ssize_t n;
	while (fd >= 0 && got < sizeof maps_text - 1 && (n = read(fd, maps_text + got, sizeof maps_text - 1 - got)) > 0)
		got += n;
	if (fd >= 0)
		close(fd);
	maps_text[got] = 0;
	return maps_text;
}

/* Copies the line `text` starts with into `line` (cut short to fit):
   where the next line starts. */
static const char *next_line(const char *text, char *line, size_t size)
{
	size_t n = strcspn(text, "\n"), cut = n < size - 1 ? n : size - 1;
	memcpy(line, text, cut);
	line[cut] = 0;
	return text[n] ? text + n + 1 : text + n;
}

/* Whether /proc/self/maps lists one area that holds the `len` bytes at
   `at`. */
static int listed(const void *at, size_t len)
{
	char line[4096];
	unsigned long start, end, from = (unsigned long)at;
	int found = 0;
	for (const char *text = read_maps(); *text;) {
		text = next_line(text, line, sizeof line);
		found |= sscanf(line, "%lx-%lx", &start, &end) == 2 && start <= from && from + len <= end;
	}
	return found;
}

static void check_memory(void)
{
	/* Small blocks (the program break, for glibc) and large ones (mmap),
	   grown in place or moved (mremap, for glibc). */
	char *small = malloc(100);
	char *large = malloc(8 << 20);
	int ok = small && large;
	if (ok) {
		memset(small, 1, 100);
		memset(large, 2, 8 << 20);
		large = realloc(large, 32 << 20);
		ok = large && large[(8 << 20) - 1] == 2;
		memset(large, 3, 32 << 20);
	}
	CHECK("heap", ok, "malloc and realloc");
	free(small);
	free(large);
	/* The program break, moved by the system call (musl's sbrk moves it
	   no more). */
	char *brk0 = (char *)syscall(SYS_brk, 0);
	char *grown = (char *)syscall(SYS_brk, brk0 + 8192);
	int grew = grown == brk0 + 8192;
	if (grew)
		brk0[8191] = 1;
	CHECK("program break", grew && (char *)syscall(SYS_brk, brk0) == brk0, "at %p, then %p", brk0, grown);

	char *m = mmap(0, 1 << 20, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	CHECK("mmap", m != MAP_FAILED, "anonymous");
	if (m == MAP_FAILED)
		return;
	m[0] = 1;
	m[(1 << 20) - 1] = 2;
	CHECK("mprotect", mprotect(m, 4096, PROT_READ) == 0, "read-only");
	/* A page mapped over one of a reservation, in place. */
	char *fixed = mmap(m + 8192, 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0);
	CHECK("MAP_FIXED", fixed == m + 8192 && fixed[0] == 0, "fixed");
	errno = 0;
	void *taken = mmap(m + 8192, 4096, PROT_READ, MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED_NOREPLACE, -1, 0);
	CHECK("MAP_FIXED_NOREPLACE", taken == MAP_FAILED && errno == EEXIST, "got %p", taken);
	munmap(m, 1 << 20);
	/* One mapping, grown where it is or moved, its bytes with it. */
	char *one = mmap(0, 1 << 20, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	one[(1 << 20) - 1] = 2;
	char *moved = mremap(one, 1 << 20, 4 << 20, MREMAP_MAYMOVE);
	CHECK("mremap", moved != MAP_FAILED && moved[(1 << 20) - 1] == 2, "grown");
	if (moved != MAP_FAILED)
		munmap(moved, 4 << 20);
	CHECK("munmap of nothing", munmap((void *)0x10000000000, 4096) == 0, "Linux allows it");
	errno = 0;
	CHECK("madvise of nothing", madvise((void *)0x10000000000, 4096, MADV_DONTNEED) < 0 && errno == ENOMEM,
	      "Linux refuses it");
	/* Shared memory that grows stays shared, or does not grow. */
	int fd = memfd_create("checks", 0);
	char *shared = MAP_FAILED;
	if (fd >= 0 && ftruncate(fd, 8192) == 0)
		shared = mmap(0, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	int kept = 0;
	if (shared != MAP_FAILED) {
		errno = 0;
		char *bigger = mremap(shared, 4096, 8192, MREMAP_MAYMOVE);
		if (bigger == MAP_FAILED) {
			kept = errno == ENOMEM;
			munmap(shared, 4096);
		} else {
			char c = 0;
			bigger[8191] = 9;
			kept = pread(fd, &c, 1, 8191) == 1 && c == 9;
			munmap(bigger, 8192);
		}
	}
	CHECK("mremap of shared memory", kept, "its pages are not the file's");
	if (fd >= 0)
		close(fd);
	char *here = mmap(0, 8192, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	errno = 0;
	void *onto = here == MAP_FAILED ? here : mremap(here, 8192, 8192, MREMAP_MAYMOVE | MREMAP_FIXED, here + 4096);
	CHECK("mremap onto itself", here != MAP_FAILED && onto == MAP_FAILED && errno == EINVAL, "got %p", onto);
	if (here != MAP_FAILED)
		munmap(here, 8192);
	/* A mapping grown in place, twice, is one mapping, as it was: mremap
	   takes the whole of it, to grow it the second time and then to move
	   it, its bytes with it, and /proc/self/maps lists it whole. It grows
	   into pages freed for it. */
	char *grows = mmap(0, 4 * 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	char *there = mmap(0, 3 * 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	int growths = 0, whole = 0;
	void *went = MAP_FAILED;
	if (grows != MAP_FAILED && there != MAP_FAILED && munmap(grows + 4096, 3 * 4096) == 0) {
		grows[0] = 1;
		growths = mremap(grows, 4096, 2 * 4096, 0) == grows;
		if (growths) {
			grows[4096] = 2;
			growths += mremap(grows, 2 * 4096, 3 * 4096, 0) == grows;
		}
		if (growths == 2) {
			grows[2 * 4096] = 3;
			whole = listed(grows, 3 * 4096);
			went = mremap(grows, 3 * 4096, 3 * 4096, MREMAP_MAYMOVE | MREMAP_FIXED, there);
		}
	}
	CHECK("mremap of a mapping grown in place",
	      growths == 2 && whole && went == there && there[0] == 1 && there[4096] == 2 && there[2 * 4096] == 3,
	      "grown %d times, listed whole %d, moved to %p", growths, whole, went);
	if (grows != MAP_FAILED && went == MAP_FAILED)
		munmap(grows, 4 * 4096);
	if (there != MAP_FAILED)
		munmap(there, 3 * 4096);
	/* mremap to the same length leaves a mapping as it was: whole. */
	char *same = mmap(0, 2 * 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	if (same != MAP_FAILED) {
		void *again = mremap(same, 4096, 4096, 0);
		CHECK("mremap to the same length", again == same && listed(same, 2 * 4096), "got %p, of %p", again, same);
		munmap(same, 2 * 4096);
	}
}

/* A shared mapping of a file is the file: what is written into it, by
   this process or another, cut from it and added to it shows there, in
   pages that were read before and in others. Databases count on it that
   read their files so and write them with pwrite. */
static void check_file_mappings(void)
{
	const size_t len = 1 << 20;
	int fd = open("mapped", O_RDWR | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
	const char *m = MAP_FAILED;
	if (fd >= 0 && ftruncate(fd, len) == 0)
		m = mmap(0, len, PROT_READ, MAP_SHARED, fd, 0);
	CHECK("a shared mapping of a file", m != MAP_FAILED, "fd %d", fd);
	if (m == MAP_FAILED) {
		close(fd);
		return;
	}
	int empty = m[0] == 0;
	int wrote = pwrite(fd, "first", 5, 0) == 5 && pwrite(fd, "last", 4, len - 4) == 4;
	CHECK("a shared mapping shows what is written",
	      empty && wrote && !memcmp(m, "first", 5) && !memcmp(m + len - 4, "last", 4),
	      "it starts with %.5s and ends with %.4s", m, m + len - 4);
	int cut = ftruncate(fd, 2) == 0 && ftruncate(fd, len) == 0;
	CHECK("a shared mapping shows a cut",
	      cut && !memcmp(m, "fi\0\0\0", 5) && m[len - 1] == 0, "it starts with %.5s", m);
	pid_t pid = fork();
	if (pid == 0) {
		int own = open("mapped", O_WRONLY | O_CLOEXEC);
		_exit(!(pwrite(own, "child", 5, 5000) == 5 && !memcmp(m + 5000, "child", 5)));
	}
	int status = -1;
	waitpid(pid, &status, 0);
	CHECK("a shared mapping shows what others write",
	      status == 0 && !memcmp(m + 5000, "child", 5), "status %#x", status);
	/* Another file takes its name, and one that is cut to nothing as it is
	   opened loses its contents here too. */
	int other = open("other", O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
	int renamed = other >= 0 && write(other, "other", 5) == 5 && rename("other", "mapped") == 0;
	CHECK("a shared mapping keeps a file without its name",
	      renamed && !memcmp(m, "fi", 2) && m[4999] == 0 && m[5000] == 'c', "it starts with %.5s", m);
	munmap((void *)m, len);
	m = mmap(0, 5, PROT_READ, MAP_SHARED, other = open("mapped", O_RDONLY | O_CLOEXEC), 0);
	int was = m != MAP_FAILED && !memcmp(m, "other", 5);
	int emptied = open("mapped", O_WRONLY | O_TRUNC | O_CLOEXEC);
	CHECK("a shared mapping shows a file emptied and written",
	      was && write(emptied, "ne", 2) == 2 && !memcmp(m, "ne\0\0\0", 5), "it was the file: %d", was);
	if (m != MAP_FAILED)
		munmap((void *)m, 5);
	close(emptied);
	close(other);
	close(fd);
	unlink("mapped");
}

/* A private mapping of a file that is read at first and reaches past the
   file's last page may be written once mprotect lets it: what the program
   writes stays its own. */
static void check_mapping_past_the_end(void)
{
	const size_t len = 3 * 4096;
	int fd = open("past-the-end", O_RDWR | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
	char *m = MAP_FAILED, back[4] = "";
	if (fd >= 0 && write(fd, "file", 4) == 4)
		m = mmap(0, len, PROT_READ, MAP_PRIVATE, fd, 0);
	CHECK("a private mapping past a file's end", m != MAP_FAILED && !memcmp(m, "file", 5), "fd %d, errno %d", fd,
	      errno);
	if (m != MAP_FAILED) {
		int writable = mprotect(m, len, PROT_READ | PROT_WRITE) == 0;
		CHECK("a private mapping past a file's end is made writable", writable, "errno %d", errno);
		if (writable)
			m[0] = 'm';
		CHECK("what is written into a private mapping is not the file's",
		      pread(fd, back, 4, 0) == 4 && !memcmp(back, "file", 4), "%.4s", back);
		munmap(m, len);
	}
	close(fd);
	unlink("past-the-end");
}

/* Memory that is replaced (MAP_FIXED) while other threads use it and map
   their own, as runtimes do that reserve a range and then map its parts:
   no thread is given memory in the range meanwhile, and none finds nothing
   there, or a file's bytes before they are read. */
enum { REPLACED = 64 * 4096 };
static char *replaced;
static atomic_int replacing;

static void *map_meanwhile(void *arg)
{
	(void)arg;
	long inside = 0;
	while (atomic_load(&replacing)) {
		char *p = mmap(replaced, 4096, PROT_READ, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
		if (p >= replaced && p < replaced + REPLACED)
			inside++;
		else if (p != MAP_FAILED)
			munmap(p, 4096);
	}
	return (void *)inside;
}

static void *read_meanwhile(void *arg)
{
	(void)arg;
	const volatile char *at = replaced;
	long others = 0;
	while (atomic_load(&replacing))
		for (size_t i = 0; i < REPLACED; i += 4096)
			others += at[i] != 'x';
	return (void *)others;
}

/* What went wrong as the memory was replaced, as an exit status: this
   process's memory is not of much use then. */
static int replace_for_a_while(int fd)
{
	const int prot = PROT_READ | PROT_WRITE;
	pthread_t maps, reads;
	void *inside, *others;
	int failed = 0;
	replaced = mmap(0, REPLACED, prot, MAP_PRIVATE, fd, 0);
	if (replaced == MAP_FAILED)
		return 1;
	atomic_store(&replacing, 1);
	if (pthread_create(&maps, 0, map_meanwhile, 0) || pthread_create(&reads, 0, read_meanwhile, 0))
		return 2;
	for (int i = 0; i < 1000; i++) {
		size_t at = i % 56 * 4096;
		failed |= mmap(replaced + at, 8 * 4096, prot, MAP_PRIVATE | MAP_FIXED, fd, at) != replaced + at;
	}
	atomic_store(&replacing, 0);
	pthread_join(maps, &inside);
	pthread_join(reads, &others);
	return failed ? 3 : inside ? 4 : others ? 5 : 0;
}

static void check_replaced_memory(void)
{
	static char text[REPLACED];
	memset(text, 'x', sizeof text);
	int fd = open("replaced", O_RDWR | O_CREAT | O_TRUNC | O_CLOEXEC, 0600), status = -1;
	int ready = fd >= 0 && write(fd, text, sizeof text) == sizeof text;
	pid_t pid = ready ? fork() : -1;
	if (pid == 0)
		_exit(replace_for_a_while(fd));
	if (pid > 0)
		waitpid(pid, &status, 0);
	CHECK("memory is replaced in one step", status == 0,
	      "status %#x (exit 3: refused, 4: another mapping inside, 5: other bytes there; or a fault)", status);
	/* What is refused replaces nothing. */
	char *m = mmap(0, 4 * 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	if (m != MAP_FAILED)
		m[4096] = 7;
	errno = 0;
	void *refused = mmap(m, 4 * 4096, PROT_READ, MAP_PRIVATE | MAP_FIXED, -1, 0);
	int kept = m != MAP_FAILED && refused == MAP_FAILED && errno == EBADF && listed(m, 4 * 4096);
	CHECK("a mapping that is refused replaces nothing", kept && m[4096] == 7, "got %p", refused);
	if (!kept) {
		close(fd);
		return;
	}
	/* A part, and more than there was. */
	char *part = mmap(m + 4096, 2 * 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0);
	m[0] = m[3 * 4096] = 8;
	CHECK("a part of a mapping is replaced", part == m + 4096 && m[4096] == 0, "got %p", part);
	munmap(m + 4096, 2 * 4096);
	char *whole = mmap(m, 4 * 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0);
	CHECK("mappings and what is free between them are replaced",
	      whole == m && m[0] == 0 && m[4096] == 0 && m[3 * 4096] == 0 && listed(m, 4 * 4096), "got %p", whole);
	munmap(m, 4 * 4096);
	close(fd);
	unlink("replaced");
}

/* A file made longer (posix_fallocate) while another thread adds to it keeps
   all that thread wrote. */
static atomic_int growing;

static void *grow(void *arg)
{
	int fd = *(int *)arg;
	struct stat st;
	while (atomic_load(&growing))
		if (fstat(fd, &st) == 0)
			posix_fallocate(fd, 0, st.st_size + 1);
	return 0;
}

static void check_growing(void)
{
	int fds[2] = {open("grown", O_RDWR | O_CREAT | O_TRUNC | O_CLOEXEC, 0600), memfd_create("grown", MFD_CLOEXEC)};
	/* What makes the one on the disk longer has it open by itself, as
	   another process would. */
	int others[2] = {open("grown", O_RDWR | O_CLOEXEC), fds[1]};
	for (int i = 0; i < 2; i++) {
		pthread_t thread;
		int lost = 0;
		atomic_store(&growing, 1);
		if (fds[i] < 0 || others[i] < 0 || pthread_create(&thread, 0, grow, &others[i])) {
			CHECK("a file to grow", 0, "none");
			break;
		}
		for (int j = 1; j <= 5000 && !lost; j++) {
			char byte = 'x', back = 0;
			off_t at = j * 10;
			lost = pwrite(fds[i], &byte, 1, at) != 1 || pread(fds[i], &back, 1, at) != 1 || back != 'x' ? j : 0;
		}
		atomic_store(&growing, 0);
		pthread_join(thread, 0);
		CHECK("a file made longer keeps what others write", !lost, "%s: lost write %d", i ? "in memory" : "on disk",
		      lost);
	}
	int fd = open("grown", O_RDONLY | O_CLOEXEC);
	CHECK("a file opened to read is not made longer", fd >= 0 && posix_fallocate(fd, 0, 1) == EBADF, "it is");
	close(fd);
	close(others[0]);
	close(fds[0]);
	close(fds[1]);
	unlink("grown");
}

/* sendfile and copy_file_range, which cp and servers use: more than one
   chunk's worth, from an offset given and the file's own. */
static void check_copies(void)
{
	static char big[200000], back[200000];
	for (size_t i = 0; i < sizeof big; i++)
		big[i] = (char)(i * 7 + i / 251);
	int from = open("from.bin", O_CREAT | O_RDWR | O_TRUNC, 0644);
	int to = open("to.bin", O_CREAT | O_RDWR | O_TRUNC, 0644);
	int copy = open("copy.bin", O_CREAT | O_RDWR | O_TRUNC, 0644);
	if (from < 0 || to < 0 || copy < 0 || write(from, big, sizeof big) != sizeof big) {
		CHECK("copies", 0, "could not make the files");
		return;
	}
	off_t off = 1000;
	ssize_t sent = sendfile(to, from, &off, sizeof big);
	CHECK("sendfile", sent == sizeof big - 1000 && off == sizeof big && lseek(from, 0, SEEK_CUR) == sizeof big &&
	                      lseek(to, 0, SEEK_CUR) == sent && pread(to, back, sizeof back, 0) == sent &&
	                      !memcmp(back, big + 1000, sizeof big - 1000),
	      "sent %zd, offset %lld", sent, (long long)off);
	off_t in = 0, out = 0;
	ssize_t copied = 0, n;
	while (copied < (ssize_t)sizeof big && (n = copy_file_range(from, &in, copy, &out, sizeof big - copied, 0)) > 0)
		copied += n;
	CHECK("copy_file_range", copied == sizeof big && in == sizeof big && out == sizeof big &&
	                             lseek(copy, 0, SEEK_CUR) == 0 && pread(copy, back, sizeof back, 0) == sizeof big &&
	                             !memcmp(back, big, sizeof big),
	      "copied %zd", copied);
	in = 0, out = 100;
	CHECK("copy_file_range overlapping", copy_file_range(from, &in, from, &out, 1000, 0) < 0 && errno == EINVAL,
	      "not refused");
	close(from);
	close(to);
	close(copy);
	unlink("from.bin");
	unlink("to.bin");
	unlink("copy.bin");
}

static void check_files(void)
{
	int fd = open("file.txt", O_CREAT | O_RDWR | O_TRUNC, 0644);
	CHECK("open", fd >= 0, "create");
	if (fd < 0)
		return;
	CHECK("write", write(fd, "hello, linux\n", 13) == 13, "13 bytes");
	char buf[32] = {0};
	CHECK("pread", pread(fd, buf, sizeof buf, 0) == 13 && !strcmp(buf, "hello, linux\n"), "%s", buf);
	struct stat st;
	CHECK("fstat", fstat(fd, &st) == 0 && st.st_size == 13 && S_ISREG(st.st_mode), "size %ld", (long)st.st_size);
	close(fd);
	CHECK("stat", stat("file.txt", &st) == 0 && st.st_size == 13, "by name");
	CHECK("rename", rename("file.txt", "moved.txt") == 0 && access("moved.txt", R_OK) == 0, "moved");
	CHECK("mkdir", mkdir("dir", 0755) == 0, "dir");
	DIR *d = opendir(".");
	int seen = 0;
	if (d) {
		struct dirent *e;
		while ((e = readdir(d)))
			seen += !strcmp(e->d_name, "moved.txt") || !strcmp(e->d_name, "dir");
		closedir(d);
	}
	CHECK("readdir", seen == 2, "saw %d", seen);
	CHECK("unlink", unlink("moved.txt") == 0 && rmdir("dir") == 0, "removed");
	char cwd[4096];
	CHECK("getcwd", getcwd(cwd, sizeof cwd) && cwd[0] == '/', "%s", cwd);
	CHECK("/dev/null", (fd = open("/dev/null", O_WRONLY)) >= 0 && write(fd, "x", 1) == 1, "write");
	close(fd);
	check_copies();
}

/* Writes `text` to the file `path`: whether it did. */
static int put(const char *path, const char *text)
{
	int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
	int ok = fd >= 0 && write(fd, text, strlen(text)) == (ssize_t)strlen(text);
	if (fd >= 0)
		close(fd);
	return ok;
}

/* Whether the file `path` holds `text`, and nothing else. */
static int holds(const char *path, const char *text)
{
	char got[64];
	int fd = open(path, O_RDONLY);
	ssize_t n = fd >= 0 ? read(fd, got, sizeof got) : -1;
	if (fd >= 0)
		close(fd);
	return n == (ssize_t)strlen(text) && !memcmp(got, text, n);
}

/* Whether the symbolic link `path` holds the path `target`. */
static int link_holds(const char *path, const char *target)
{
	char got[4096];
	ssize_t n = readlink(path, got, sizeof got);
	return n == (ssize_t)strlen(target) && !memcmp(got, target, n);
}

/* Whether the working directory's path is `path`. */
static int working_in(const char *path)
{
	char now[4096];
	return getcwd(now, sizeof now) && !strcmp(now, path);
}

/* The permission bits of what `path` leads to, or -1. */
static int bits_of(const char *path)
{
	struct stat st;
	return stat(path, &st) ? -1 : (int)(st.st_mode & 07777);
}

/* Whether the call that returned `r` failed, with error `e`. */
static int refused(long r, int e)
{
	return r < 0 && errno == e;
}

/* Symbolic links: what the calls say of one and of what it leads to, `..`
   after one, one that leads nowhere and one that leads round; and files of
   more than one name. */
static void check_links(void)
{
	struct stat own, to;
	char cwd[4000], deep[4096];
	if (mkdir("links", 0755) || chdir("links") || !getcwd(cwd, sizeof cwd)) {
		CHECK("links", 0, "no directory for them");
		return;
	}
	int made = put("file", "text") && !mkdir("dir", 0755) && !mkdir("dir/deep", 0755) && put("dir/near", "near") &&
	           !symlink("file", "to-file") && !symlink("dir/deep", "jump") && !symlink("missing", "nowhere") &&
	           !symlink("self", "self");
	CHECK("symlink and readlink", made && link_holds("to-file", "file") && refused(readlink("file", deep, 9), EINVAL),
	      "not made");
	int told = !lstat("to-file", &own) && !stat("to-file", &to);
	CHECK("lstat and stat", told && own.st_mode == (S_IFLNK | 0777) && own.st_size == 4 && S_ISREG(to.st_mode) &&
	                            own.st_ino != to.st_ino,
	      "%d", told);
	CHECK("a file through a link", holds("to-file", "text") && put("to-file", "more") && holds("file", "more"),
	      "another file");
	CHECK("O_NOFOLLOW", refused(open("to-file", O_RDONLY | O_NOFOLLOW), ELOOP) &&
	                        refused(open("jump", O_RDONLY | O_NOFOLLOW), ELOOP),
	      "opened");
	int nowhere = refused(open("nowhere", O_RDONLY), ENOENT) && refused(stat("nowhere", &to), ENOENT) &&
	              refused(open("nowhere", O_WRONLY | O_CREAT | O_EXCL, 0644), EEXIST) && !lstat("nowhere", &own);
	CHECK("a link that leads nowhere", nowhere, "it leads somewhere");
	CHECK("a link that leads round", refused(stat("self", &to), ELOOP) && refused(chdir("self"), ELOOP),
	      "it leads somewhere");
	CHECK(".. after a link", holds("jump/../near", "near") && refused(stat("to-file/..", &to), ENOTDIR) &&
	                             refused(stat("nowhere/..", &to), ENOENT),
	      "it is elsewhere");
	snprintf(deep, sizeof deep, "%s/dir/deep", cwd);
	int there = !chdir("jump") && working_in(deep) && link_holds("/proc/self/cwd", deep) && holds("../near", "near");
	CHECK("chdir through a link", there && !chdir(cwd), "not in %s", deep);
	int seen = 0;
	DIR *d = opendir(".");
	for (struct dirent *e; d && (e = readdir(d));)
		seen += (!strcmp(e->d_name, "to-file") || !strcmp(e->d_name, "nowhere")) && e->d_type == DT_LNK;
	if (d)
		closedir(d);
	CHECK("links in a listing", seen == 2, "saw %d", seen);

	int linked = !link("file", "other") && !stat("file", &own) && !stat("other", &to);
	CHECK("link", linked && own.st_ino == to.st_ino && own.st_nlink == 2 && to.st_nlink == 2, "%d", linked);
	int not = refused(link("file", "other"), EEXIST) && refused(link("file", "nowhere"), EEXIST) &&
	          refused(link("missing", "new"), ENOENT) && refused(link("dir", "new"), EPERM);
	CHECK("link where it cannot be", not, "made");
	int itself = !link("to-file", "to-file-too") && link_holds("to-file-too", "file") &&
	             !linkat(AT_FDCWD, "to-file", AT_FDCWD, "third", AT_SYMLINK_FOLLOW) && !lstat("third", &to) &&
	             S_ISREG(to.st_mode) && to.st_nlink == 3;
	CHECK("a link given another name, or what it leads to", itself, "not so");
	CHECK("a name less", !unlink("file") && holds("other", "more") && !stat("other", &to) && to.st_nlink == 2,
	      "or two");
	CHECK("a link moved, and removed", !rename("jump", "moved") && holds("moved/../near", "near") && !unlink("moved") &&
	                                       holds("dir/near", "near") && refused(rmdir("to-file"), ENOTDIR),
	      "or what it leads to");
	const char *left[] = {"other", "third", "to-file", "to-file-too", "nowhere", "self", "dir/near", "dir/deep", "dir"};
	int removed = 0;
	for (size_t i = 0; i < sizeof left / sizeof *left; i++)
		removed += !remove(left[i]);
	CHECK("links removed", removed == sizeof left / sizeof *left && !chdir("..") && !rmdir("links"), "%d", removed);
}

/* Starts the program `path` with the arguments `mode` and `arg`: its exit
   status, or the error it could not be started with, less than 0. */
static int run(const char *path, const char *mode, const char *arg)
{
	char *args[] = {(char *)path, (char *)mode, (char *)arg, 0};
	pid_t pid;
	int status = 0, r = posix_spawn(&pid, path, 0, 0, args, environ);
	if (r)
		return -r;
	return waitpid(pid, &status, 0) == pid && WIFEXITED(status) ? WEXITSTATUS(status) : -ECHILD;
}

/* Whether time `a` is after `b`. */
static int after(struct timespec a, struct timespec b)
{
	return a.tv_sec > b.tv_sec || (a.tv_sec == b.tv_sec && a.tv_nsec > b.tv_nsec);
}

/* Permission bits (what files are made with, the umask, chmod, what access
   says and what runs), owners, and the times of a file's last changes. */
static void check_bits_and_times(const char *self)
{
	mode_t before = umask(027);
	int fd = open("made", O_RDWR | O_CREAT | O_EXCL, 0666);
	CHECK("a umask", fd >= 0 && bits_of("made") == 0640 && !mkdir("room", 0777) && bits_of("room") == 0750 &&
	                     umask(022) == 027,
	      "%o", bits_of("made"));
	int secret = open("secret", O_WRONLY | O_CREAT | O_EXCL, 0600);
	CHECK("a file of the user's alone", secret >= 0 && bits_of("secret") == 0600, "%o", bits_of("secret"));
	close(secret);
	CHECK("chmod", !chmod("made", 0444) && bits_of("made") == 0444 && !fchmod(fd, 0700) && bits_of("made") == 0700,
	      "%o", bits_of("made"));
	CHECK("chmod through a link", !symlink("made", "soft") && !chmod("soft", 0444) && bits_of("made") == 0444, "%o",
	      bits_of("made"));
	CHECK("access", !access("made", R_OK) && refused(access("made", W_OK), EACCES) &&
	                    refused(access("made", X_OK), EACCES) && !chmod("made", 0700) &&
	                    !access("made", R_OK | W_OK | X_OK),
	      "%o", bits_of("made"));
	struct stat st, now;
	CHECK("owners", !stat("made", &st) && st.st_uid == getuid() && st.st_gid == getgid() &&
	                    !chown("made", getuid(), getgid()) && !lchown("soft", -1, -1) && !fchown(fd, -1, getgid()),
	      "not this user's");

	/* A time set, then changes of its bits alone and of its contents. */
	struct timespec set[2] = {{.tv_sec = 5}, {.tv_sec = 1000000020, .tv_nsec = 123456789}};
	int aged = !utimensat(AT_FDCWD, "soft", set, 0) && !stat("made", &st) && st.st_mtim.tv_sec == 1000000020 &&
	           st.st_mtim.tv_nsec == 123456789;
	usleep(20000);
	int bits = !chmod("made", 0600) && !stat("made", &now) && after(now.st_ctim, st.st_ctim) &&
	           !after(now.st_mtim, st.st_mtim);
	usleep(20000);
	int contents = write(fd, "x", 1) == 1 && !stat("made", &st) && after(st.st_ctim, now.st_ctim) &&
	               after(st.st_mtim, now.st_mtim);
	CHECK("times of changes", aged && bits && contents, "%d %d %d", aged, bits, contents);
	close(fd);

	/* This program, whose bits say whether it runs; and by a link, whose
	   name it runs under, its file the link's end. */
	char block[65536];
	int from = open(self, O_RDONLY), to = open("copied", O_WRONLY | O_CREAT | O_EXCL, 0700);
	ssize_t n;
	while ((n = read(from, block, sizeof block)) > 0 && write(to, block, n) == n)
		;
	close(from);
	close(to);
	int runs = run("./copied", "started", "copied");
	CHECK("a copy of this program", n == 0 && runs == 0, "%d", runs);
	runs = chmod("copied", 0600) ? 0 : run("./copied", "started", "copied");
	CHECK("a program with no bit to run it", runs == -EACCES, "%d", runs);
	runs = chmod("copied", 0700) || symlink("copied", "by-link") ? -1 : run("./by-link", "started", "by-link");
	CHECK("a program by a link", runs == 0, "%d", runs);
	umask(before);
	const char *left[] = {"made", "room", "secret", "soft", "copied", "by-link"};
	int removed = 0;
	for (size_t i = 0; i < sizeof left / sizeof *left; i++)
		removed += !remove(left[i]);
	CHECK("their files removed", removed == sizeof left / sizeof *left, "%d", removed);
}

/* `checks started NAME`: a copy of the checks, `copied`, started by the name
   NAME, its own or a link's, which its process has. */
static int check_started(const char *name)
{
	char exe[4096] = {0}, comm[32] = {0};
	ssize_t n = readlink("/proc/self/exe", exe, sizeof exe - 1);
	const char *last = strrchr(exe, '/');
	int fd = open("/proc/self/comm", O_RDONLY);
	ssize_t got = read(fd, comm, sizeof comm - 1);
	return n > 0 && last && !strcmp(last, "/copied") && got == (ssize_t)strlen(name) + 1 &&
	               !strncmp(comm, name, strlen(name)) ? 0 : 1;
}

/* `checks root`: a Linux root with links in it, as a distribution's have
   (`/lib` is `/usr/lib`), which lead where they do on Linux: in the root.
   `systest` makes it: `/lib`, `/usr/bin/name` and the
   `/etc/alternatives/name` that leads to hold absolute paths, and
   `/usr/share/up` climbs further up than there is. */
static void check_root(void)
{
	struct stat a, b;
	CHECK("a link in the root", link_holds("/lib", "/usr/lib") && !stat("/lib/.", &a) && !stat("/usr/lib", &b) &&
	                                a.st_ino == b.st_ino && a.st_dev == b.st_dev,
	      "it leads elsewhere");
	int absolute = holds("/etc/alternatives/name", "named") && holds("/usr/bin/name", "named");
	CHECK("absolute links, one after another", absolute, "they lead elsewhere");
	int climbed = holds("/usr/share/up", "named") && holds("/../../usr/share/name", "named");
	CHECK("a link that climbs past the root", climbed, "it leads elsewhere");
	int there = !chdir("/lib") && working_in("/usr/lib") && holds("../share/name", "named");
	CHECK("the working directory in the root", there, "elsewhere");
	char *real = realpath("/usr/bin/name", 0);
	CHECK("realpath in the root", real && !strcmp(real, "/usr/share/name"), "%s", real ? real : "none");
	free(real);
	/* What is made there, and changed through links, is the root's too. */
	int changed = !symlink("/usr/share/name", "/usr/share/made") && holds("/usr/share/made", "named") &&
	              !chmod("/usr/share/made", 0600) && bits_of("/usr/share/name") == 0600;
	int made = !symlink("/usr/share/new", "/lib/to-new") && put("/lib/to-new", "new") && holds("/usr/share/new", "new");
	CHECK("a link made in the root", changed && made, "%d, %d", changed, made);
}

/* /proc/self/fd/N: a link to what the descriptor is open on (a file's
   path, a pipe), which opens and is looked at as the descriptor's file,
   as ttyname, fexecve and programs that reopen their descriptors use it. */
static void check_fd_links(void)
{
	int file = open("fd-link.txt", O_CREAT | O_RDWR | O_TRUNC, 0644);
	int p[2];
	if (file < 0 || write(file, "fd", 2) != 2 || pipe(p)) {
		CHECK("/proc/self/fd", 0, "could not make the descriptors");
		return;
	}
	char link[64], target[4096] = {0}, cwd[4096] = {0}, want[8200];
	snprintf(link, sizeof link, "/proc/self/fd/%d", file);
	ssize_t n = readlink(link, target, sizeof target - 1);
	snprintf(want, sizeof want, "%s/fd-link.txt", getcwd(cwd, sizeof cwd) ? cwd : "?");
	CHECK("/proc/self/fd/N of a file", n > 0 && !strcmp(target, want), "%s, not %s", target, want);
	int again = open(link, O_RDONLY);
	char two[3] = {0};
	CHECK("/proc/self/fd/N opened", again >= 0 && pread(again, two, 2, 0) == 2 && !strcmp(two, "fd"), "read %s", two);
	struct stat followed, own, lnk;
	CHECK("/proc/self/fd/N looked at", stat(link, &followed) == 0 && fstat(file, &own) == 0 &&
	                                       followed.st_dev == own.st_dev && followed.st_ino == own.st_ino &&
	                                       lstat(link, &lnk) == 0 && S_ISLNK(lnk.st_mode),
	      "not the same file");
	snprintf(link, sizeof link, "/proc/self/fd/%d", p[0]);
	memset(target, 0, sizeof target);
	CHECK("/proc/self/fd/N of a pipe", readlink(link, target, sizeof target - 1) > 6 && !strncmp(target, "pipe:[", 6),
	      "%s", target);
	CHECK("/proc/self/fd/N of none", readlink("/proc/self/fd/999", target, sizeof target) < 0 && errno == ENOENT,
	      "found");
	if (again >= 0)
		close(again);
	close(file);
	close(p[0]);
	close(p[1]);
	unlink("fd-link.txt");
}

static void check_proc(void)
{
	/* The program's path, whole, which ends as the name it was started by
	   does. */
	char exe[4096] = {0};
	const char *execfn = (const char *)getauxval(AT_EXECFN);
	ssize_t n = readlink("/proc/self/exe", exe, sizeof exe - 1);
	const char *base = execfn ? strrchr(execfn, '/') : 0;
	base = base ? base + 1 : execfn;
	const char *last = strrchr(exe, '/');
	int same = n > 0 && exe[0] == '/' && base && last && !strcmp(last + 1, base);
	CHECK("/proc/self/exe", same, "%s against %s", exe, execfn);
	FILE *f = fopen("/proc/self/maps", "r");
	char line[512];
	int stack = 0;
	while (f && fgets(line, sizeof line, f))
		stack |= strstr(line, "[stack]") != 0;
	if (f)
		fclose(f);
	CHECK("/proc/self/maps", stack, "no [stack]");
	f = fopen("/proc/cpuinfo", "r");
	int processors = 0;
	while (f && fgets(line, sizeof line, f))
		processors += !strncmp(line, "processor", 9);
	if (f)
		fclose(f);
	long online = sysconf(_SC_NPROCESSORS_ONLN);
	CHECK("processors", processors >= 1 && online == processors, "%d in cpuinfo, %ld online", processors, online);
	f = fopen("/proc/self/stat", "r");
	int pid = 0;
	if (f) {
		if (fscanf(f, "%d", &pid) != 1)
			pid = 0;
		fclose(f);
	}
	CHECK("/proc/self/stat", pid == getpid(), "pid %d", pid);
	struct stat st;
	CHECK("/proc is a directory", stat("/proc/self", &st) == 0 && S_ISDIR(st.st_mode), "mode %o", st.st_mode);
	check_fd_links();
}

static void check_pipes(void)
{
	int p[2];
	CHECK("pipe", pipe(p) == 0, "pipe");
	struct pollfd pfd = {p[0], POLLIN, 0};
	CHECK("poll empty", poll(&pfd, 1, 0) == 0, "ready");
	CHECK("pipe write", write(p[1], "abc", 3) == 3, "3 bytes");
	CHECK("poll ready", poll(&pfd, 1, 1000) == 1 && pfd.revents & POLLIN, "revents %x", pfd.revents);
	char buf[4] = {0};
	CHECK("pipe read", read(p[0], buf, 3) == 3 && !strcmp(buf, "abc"), "%s", buf);
	close(p[0]);
	close(p[1]);
}

static __thread int tls_value;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t cond = PTHREAD_COND_INITIALIZER;
static int counter, ready;

static void *worker(void *arg)
{
	tls_value = (int)(intptr_t)arg;
	for (int i = 0; i < 1000; i++) {
		pthread_mutex_lock(&lock);
		counter++;
		pthread_mutex_unlock(&lock);
	}
	pthread_mutex_lock(&lock);
	ready++;
	pthread_cond_signal(&cond);
	pthread_mutex_unlock(&lock);
	return (void *)(intptr_t)(tls_value * 2 + (syscall(SYS_gettid) != getpid() ? 0 : 1000));
}

static void check_threads(void)
{
	enum { N = 8 };
	pthread_t t[N];
	tls_value = 99;
	int made = 0;
	for (int i = 0; i < N; i++)
		made += pthread_create(&t[i], 0, worker, (void *)(intptr_t)(i + 1)) == 0;
	CHECK("pthread_create", made == N, "%d made", made);
	pthread_mutex_lock(&lock);
	while (ready < made)
		pthread_cond_wait(&cond, &lock);
	pthread_mutex_unlock(&lock);
	int joined = 0;
	for (int i = 0; i < made; i++) {
		void *r;
		joined += pthread_join(t[i], &r) == 0 && (intptr_t)r == 2 * (i + 1);
	}
	CHECK("pthread_join", joined == made, "%d joined right", joined);
	CHECK("mutex", counter == made * 1000, "counter %d", counter);
	CHECK("thread-local storage", tls_value == 99, "%d", tls_value);
}

/* The rounding mode, as fegetround says it, read and set (as fesetround
   sets it) in the processor's registers themselves: glibc has those two
   in libm, which the root of the program it links dynamically does not
   have. On x86-64 both control words, which must agree (-1 if not): the
   x87's, which glibc's fegetround reads, and SSE's, which musl's reads. */
#define ROUNDING (FE_TONEAREST | FE_DOWNWARD | FE_UPWARD | FE_TOWARDZERO)

static int rounding(void)
{
#if defined(__aarch64__)
	unsigned long fpcr;
	__asm__ volatile("mrs %0, fpcr" : "=r"(fpcr));
	return (int)(fpcr & ROUNDING);
#else
	unsigned short cw;
	unsigned int mxcsr;
	__asm__ volatile("fnstcw %0\n\tstmxcsr %1" : "=m"(cw), "=m"(mxcsr));
	int x87 = cw & ROUNDING, sse = (int)(mxcsr >> 3) & ROUNDING;
	return x87 == sse ? x87 : -1;
#endif
}

static void set_rounding(int mode)
{
#if defined(__aarch64__)
	unsigned long fpcr;
	__asm__ volatile("mrs %0, fpcr" : "=r"(fpcr));
	fpcr = (fpcr & ~(unsigned long)ROUNDING) | (unsigned long)mode;
	__asm__ volatile("msr fpcr, %0" : : "r"(fpcr));
#else
	unsigned short cw;
	unsigned int mxcsr;
	__asm__ volatile("fnstcw %0\n\tstmxcsr %1" : "=m"(cw), "=m"(mxcsr));
	cw = (unsigned short)((cw & ~ROUNDING) | mode);
	mxcsr = (mxcsr & ~(unsigned int)(ROUNDING << 3)) | (unsigned int)mode << 3;
	__asm__ volatile("fldcw %0\n\tldmxcsr %1" : : "m"(cw), "m"(mxcsr));
#endif
}

static void *rounding_of_thread(void *arg)
{
	(void)arg;
	return (void *)(intptr_t)rounding();
}

/* A thread starts with the floating-point environment of the one that made
   it, as POSIX has it (Linux's clone copies the registers): rounding
   upward here, as its maker's is, which is set back to the nearest after. */
static void check_thread_rounding(void)
{
	set_rounding(FE_UPWARD);
	pthread_t t;
	void *r = (void *)(intptr_t)-1;
	int made = pthread_create(&t, 0, rounding_of_thread, 0) == 0 && pthread_join(t, &r) == 0;
	int mine = rounding();
	set_rounding(FE_TONEAREST);
	CHECK("thread's rounding mode", made && (intptr_t)r == FE_UPWARD && mine == FE_UPWARD,
	      "the thread's %#lx, its maker's %#x, upward %#x", (long)(intptr_t)r, mine, FE_UPWARD);
}

static volatile sig_atomic_t got_signal, got_code;
static void *handler_stack;

static void on_usr1(int s, siginfo_t *info, void *context)
{
	(void)context;
	got_signal = s;
	got_code = info->si_code;
	handler_stack = __builtin_frame_address(0);
}

static sigjmp_buf fault_jump;
static void *fault_addr;
static volatile sig_atomic_t fault_signal, fault_code;

static void on_fault(int s, siginfo_t *info, void *context)
{
	(void)context;
	fault_signal = s;
	fault_code = info->si_code;
	fault_addr = info->si_addr;
	siglongjmp(fault_jump, 1);
}

static void on_alarm(int s)
{
	(void)s;
	/* Clobbers the vector registers, which the interrupted code keeps. */
	volatile double x = 1.5;
	for (int i = 0; i < 100; i++)
		x = x * 1.0001 + 0.5;
}

static void check_signals(void)
{
	struct sigaction sa = {0};
	sa.sa_sigaction = on_usr1;
	sa.sa_flags = SA_SIGINFO;
	sigemptyset(&sa.sa_mask);
	CHECK("sigaction", sigaction(SIGUSR1, &sa, 0) == 0, "SIGUSR1");
	raise(SIGUSR1);
	CHECK("handler", got_signal == SIGUSR1 && got_code == SI_TKILL, "signal %d code %d", got_signal, got_code);

	/* Blocked, pending, then run as it is unblocked. */
	sigset_t set, old;
	sigemptyset(&set);
	sigaddset(&set, SIGUSR1);
	sigprocmask(SIG_BLOCK, &set, &old);
	got_signal = 0;
	kill(getpid(), SIGUSR1);
	sigset_t pending;
	sigpending(&pending);
	CHECK("pending while blocked", got_signal == 0 && sigismember(&pending, SIGUSR1), "ran blocked");
	sigprocmask(SIG_SETMASK, &old, 0);
	CHECK("run once unblocked", got_signal == SIGUSR1, "did not run");

	/* On the alternate stack. */
	static char altstack[64 << 10];
	stack_t ss = {.ss_sp = altstack, .ss_size = sizeof altstack, .ss_flags = 0};
	CHECK("sigaltstack", sigaltstack(&ss, 0) == 0, "set");
	sa.sa_flags = SA_SIGINFO | SA_ONSTACK;
	sigaction(SIGUSR1, &sa, 0);
	raise(SIGUSR1);
	int on = (char *)handler_stack > altstack && (char *)handler_stack < altstack + sizeof altstack;
	CHECK("handler on the alternate stack", on, "at %p", handler_stack);

	/* A bad access, as SIGSEGV with its address, which a handler leaves
	   by siglongjmp. */
	struct sigaction fa = {0};
	fa.sa_sigaction = on_fault;
	fa.sa_flags = SA_SIGINFO | SA_NODEFER;
	sigaction(SIGSEGV, &fa, 0);
	sigaction(SIGILL, &fa, 0);
	volatile int *bad = (int *)0x7000;
	if (!sigsetjmp(fault_jump, 1))
		*bad = 1;
	CHECK("SIGSEGV", fault_signal == SIGSEGV && fault_addr == (void *)bad, "signal %d at %p", fault_signal,
	      fault_addr);
	fault_signal = 0;
	if (!sigsetjmp(fault_jump, 1))
		__asm__ volatile(INVALID_INSTRUCTION);
	CHECK("SIGILL", fault_signal == SIGILL, "signal %d", fault_signal);

	/* A timer's signal interrupts a wait (no SA_RESTART: EINTR), and the
	   vector registers the code had are its own again. */
	struct sigaction aa = {0};
	aa.sa_handler = on_alarm;
	sigaction(SIGALRM, &aa, 0);
	volatile double before = 3.25;
	struct itimerval it = {{0, 0}, {0, 50000}};
	setitimer(ITIMER_REAL, &it, 0);
	int p[2];
	if (pipe(p))
		p[0] = p[1] = -1;
	char c;
	errno = 0;
	ssize_t r = read(p[0], &c, 1);
	double after = before * 2;
	CHECK("EINTR", r == -1 && errno == EINTR, "read returned %zd", r);
	CHECK("vector registers kept", after == 6.5, "%f", after);
	close(p[0]);
	close(p[1]);
}

static int restart_pipe[2];

static void *write_later(void *arg)
{
	(void)arg;
	usleep(150000);
	if (write(restart_pipe[1], "r", 1) != 1)
		return (void *)1;
	return 0;
}

static volatile sig_atomic_t restart_handled;

static void on_restart_alarm(int s)
{
	(void)s;
	restart_handled = 1;
}

/* A blocking call a handler with SA_RESTART interrupts starts again after
   it, and returns what came. */
static void check_restart(void)
{
	if (pipe(restart_pipe)) {
		CHECK("SA_RESTART", 0, "pipe");
		return;
	}
	struct sigaction sa = {0};
	sa.sa_handler = on_restart_alarm;
	sa.sa_flags = SA_RESTART;
	sigaction(SIGALRM, &sa, 0);
	pthread_t writer;
	pthread_create(&writer, 0, write_later, 0);
	struct itimerval it = {{0, 0}, {0, 50000}};
	setitimer(ITIMER_REAL, &it, 0);
	char c = 0;
	ssize_t r = read(restart_pipe[0], &c, 1);
	pthread_join(writer, 0);
	CHECK("SA_RESTART", r == 1 && c == 'r' && restart_handled, "read returned %zd, handled %d", r,
	      (int)restart_handled);
	signal(SIGALRM, SIG_DFL);
	close(restart_pipe[0]);
	close(restart_pipe[1]);
}

/* Two threads that wait with one epoll instance: what one of them is told of
   and leaves ready, the other is told of too. */
struct epoll_waiter {
	int ep, found;
	struct epoll_event event;
};

static void *wait_with_epoll(void *arg)
{
	struct epoll_waiter *w = arg;
	w->found = epoll_wait(w->ep, &w->event, 1, 2000);
	return 0;
}

static void check_epoll_waiters(void)
{
	int fds[2], ep = epoll_create1(EPOLL_CLOEXEC);
	struct epoll_waiter waiters[2] = {{.ep = ep}, {.ep = ep}};
	struct epoll_event ev = {.events = EPOLLIN, .data.u32 = 7};
	pthread_t threads[2];
	if (ep < 0 || pipe2(fds, O_CLOEXEC) || epoll_ctl(ep, EPOLL_CTL_ADD, fds[0], &ev)) {
		CHECK("an epoll to wait with", 0, "none");
		return;
	}
	int started = 0;
	for (int i = 0; i < 2; i++)
		started += !pthread_create(&threads[i], 0, wait_with_epoll, &waiters[i]);
	usleep(100000);
	struct timespec written, woken;
	clock_gettime(CLOCK_MONOTONIC, &written);
	int wrote = write(fds[1], "x", 1) == 1;
	for (int i = 0; i < started; i++)
		pthread_join(threads[i], 0);
	clock_gettime(CLOCK_MONOTONIC, &woken);
	long ms = (woken.tv_sec - written.tv_sec) * 1000 + (woken.tv_nsec - written.tv_nsec) / 1000000;
	int found = waiters[0].found == 1 && waiters[1].found == 1;
	int right = waiters[0].event.data.u32 == 7 && waiters[1].event.data.u32 == 7;
	CHECK("what is ready wakes every wait of an epoll", wrote && found && right && ms < 1000,
	      "%d and %d events after %ld ms", waiters[0].found, waiters[1].found, ms);
	close(ep);
	close(fds[0]);
	close(fds[1]);
}

/* Waits with a mask of their own (ppoll, pselect, epoll_pwait), as programs
   wait for a signal they otherwise block: one that was pending ends the
   wait, its handler running once with that mask, and the program's own mask
   comes back. What is ready comes before the signal, which then waits on. */
static volatile sig_atomic_t let_in;

static void on_let_in(int signal)
{
	(void)signal;
	let_in++;
}

/* Whether SIGUSR2 is blocked, and whether it is pending, as `kept` says. */
static int blocked_and(int kept)
{
	sigset_t mask, pending;
	sigprocmask(SIG_SETMASK, 0, &mask);
	sigpending(&pending);
	return sigismember(&mask, SIGUSR2) && sigismember(&pending, SIGUSR2) == kept;
}

static void check_waits_with_masks(void)
{
	const struct timespec at_once = {0}, long_enough = {.tv_sec = 2};
	struct sigaction sa = {.sa_handler = on_let_in}, old_action;
	sigset_t usr2, none, old;
	int fds[2], ep = epoll_create1(EPOLL_CLOEXEC);
	if (ep < 0 || pipe2(fds, O_CLOEXEC)) {
		CHECK("a pipe and an epoll to wait for", 0, "none");
		return;
	}
	struct pollfd in = {.fd = fds[0], .events = POLLIN};
	struct epoll_event ev = {.events = EPOLLIN};
	epoll_ctl(ep, EPOLL_CTL_ADD, fds[0], &ev);
	sigemptyset(&none);
	sigemptyset(&usr2);
	sigaddset(&usr2, SIGUSR2);
	sigaction(SIGUSR2, &sa, &old_action);
	sigprocmask(SIG_BLOCK, &usr2, &old);

	static const char *const names[] = {"ppoll", "ppoll on a pipe", "ppoll that does not wait",
	                                    "pselect", "epoll_pwait"};
	for (int i = 0; i < 5; i++) {
		fd_set reads;
		FD_ZERO(&reads);
		FD_SET(fds[0], &reads);
		let_in = 0;
		raise(SIGUSR2);
		errno = 0;
		int r = i == 0   ? ppoll(0, 0, &long_enough, &none)
		        : i == 1 ? ppoll(&in, 1, &long_enough, &none)
		        : i == 2 ? ppoll(&in, 1, &at_once, &none)
		        : i == 3 ? pselect(fds[0] + 1, &reads, 0, 0, &long_enough, &none)
		                 : epoll_pwait(ep, &ev, 1, 2000, &none);
		int error = errno, ran = let_in;
		CHECK(names[i], r == -1 && error == EINTR && ran == 1 && blocked_and(0),
		      "a pending signal: %d (errno %d), %d handlers", r, error, ran);
	}

	/* No time to wait: epoll's says so first, unlike poll's. */
	let_in = 0;
	raise(SIGUSR2);
	int r = epoll_pwait(ep, &ev, 1, 0, &none);
	CHECK("epoll_pwait that does not wait", r == 0 && !let_in && blocked_and(1), "%d, %d handlers", r, let_in);
	/* What is ready. */
	int ready = write(fds[1], "x", 1) == 1;
	r = ppoll(&in, 1, &long_enough, &none);
	CHECK("ppoll of what is ready", ready && r == 1 && !let_in && blocked_and(1), "%d, %d handlers", r, let_in);
	r = epoll_pwait(ep, &ev, 1, 2000, &none);
	CHECK("epoll_pwait of what is ready", r == 1 && !let_in && blocked_and(1), "%d, %d handlers", r, let_in);

	sigprocmask(SIG_SETMASK, &old, 0);
	CHECK("the signal is acted on once it is let in", let_in == 1, "%d handlers", let_in);
	sigaction(SIGUSR2, &old_action, 0);
	close(ep);
	close(fds[0]);
	close(fds[1]);
}

#if defined(__aarch64__)
/* The records of a context's __reserved (Linux's struct _aarch64_ctx), and
   the two the checks look for: the vector registers, and a fault's
   syndrome. */
struct record {
	uint32_t magic, size;
};
#define FPSIMD_MAGIC 0x46508001
#define ESR_MAGIC 0x45535201

/* The record of `magic` in the context `uc`, or 0. */
static const struct record *find_record(const ucontext_t *uc, uint32_t magic)
{
	const unsigned char *at = (const void *)uc->uc_mcontext.__reserved;
	const unsigned char *end = at + sizeof uc->uc_mcontext.__reserved;
	while (at + sizeof(struct record) <= end) {
		const struct record *r = (const void *)at;
		if (r->magic == magic)
			return r;
		if (!r->magic || r->size < sizeof *r)
			return 0;
		at += r->size;
	}
	return 0;
}

/* What a handler saw of a fault's frame: its signal, the context's fault
   address, pc and frame pointer and link register, the frame record the
   handler's frame pointer pointed at as it started, its records. */
static struct {
	int signal, code, vector;
	void *addr;
	unsigned long fault_address, pc, fp, lr, record[2], esr;
} seen;
static sigjmp_buf frame_jump;

static void on_fault_frame(int s, siginfo_t *info, void *context)
{
	const ucontext_t *uc = context;
	/* The frame record of this handler, which a function that calls
	   another has: what its frame pointer was as it started. */
	const unsigned long *record = *(unsigned long **)__builtin_frame_address(0);
	seen.signal = s;
	seen.code = info->si_code;
	seen.addr = info->si_addr;
	seen.fault_address = uc->uc_mcontext.fault_address;
	seen.pc = uc->uc_mcontext.pc;
	seen.fp = uc->uc_mcontext.regs[29];
	seen.lr = uc->uc_mcontext.regs[30];
	seen.record[0] = record[0];
	seen.record[1] = record[1];
	const struct record *vector = find_record(uc, FPSIMD_MAGIC), *esr = find_record(uc, ESR_MAGIC);
	seen.vector = vector == (const void *)uc->uc_mcontext.__reserved && vector->size == 528;
	seen.esr = esr && esr->size == 16 ? ((const uint64_t *)esr)[1] : 0;
	siglongjmp(frame_jump, 1);
}

static volatile sig_atomic_t trap_signal, trap_code;
static void *trap_addr;
static unsigned long trap_pc;

/* A breakpoint's handler, which goes on past it, as a debugger does, with
   x0 changed. */
static void on_trap(int s, siginfo_t *info, void *context)
{
	ucontext_t *uc = context;
	trap_signal = s;
	trap_code = info->si_code;
	trap_addr = info->si_addr;
	trap_pc = uc->uc_mcontext.pc;
	uc->uc_mcontext.regs[0] = 42;
	uc->uc_mcontext.pc += 4;
}

/* Linux's struct sigaction on AArch64, as its system call takes it. */
struct kernel_sigaction {
	void (*handler)(int, siginfo_t *, void *);
	unsigned long flags;
	void (*restorer)(void);
	uint64_t mask;
};

static volatile sig_atomic_t returned_by_vdso;

static void on_usr2_vdso(int s, siginfo_t *info, void *context)
{
	(void)info;
	(void)context;
	returned_by_vdso = s;
}

/* AArch64's signal frame, as Linux lays it out: a fault's context (where it
   was, its syndrome, the vector registers), the frame record the handler's
   frame pointer points at, which unwinders follow; a breakpoint's SIGTRAP,
   whose handler sends the code on with a register changed; a misaligned
   exclusive access's SIGBUS; a handler the C library gave no restorer,
   which returns through the vDSO's (`__kernel_rt_sigreturn`); and a frame
   whose registers user code cannot have, which `rt_sigreturn` refuses. */
static void check_signal_frame(const char *self)
{
	struct sigaction sa = {0}, old;
	sa.sa_sigaction = on_fault_frame;
	sa.sa_flags = SA_SIGINFO | SA_NODEFER;
	sigaction(SIGSEGV, &sa, &old);
	static unsigned long store_at;
	if (!sigsetjmp(frame_jump, 1))
		__asm__ volatile("adr x9, 1f\n\tstr x9, %0\n\tmov x9, #0x7000\n1:\tstr wzr, [x9]"
				 : "=m"(store_at)
				 :
				 : "x9", "memory");
	sigaction(SIGSEGV, &old, 0);
	CHECK("fault's context", seen.signal == SIGSEGV && seen.code == SEGV_MAPERR && seen.addr == (void *)0x7000 &&
	      seen.fault_address == 0x7000 && seen.pc == store_at,
	      "signal %d code %d at %p, fault address %#lx, pc %#lx (the store at %#lx)", seen.signal, seen.code,
	      seen.addr, seen.fault_address, seen.pc, store_at);
	/* A data abort of user code, a write, a translation fault. */
	unsigned long esr = seen.esr;
	CHECK("fault's syndrome", (esr >> 26 & 0x3f) == 0x24 && esr & 1 << 6 && (esr & 0x3c) == 0x04, "%#lx", esr);
	CHECK("vector registers' record", seen.vector, "not the first record, of 528 bytes");
	CHECK("frame record", seen.record[0] == seen.fp && seen.record[1] == seen.lr, "%#lx %#lx, not %#lx %#lx",
	      seen.record[0], seen.record[1], seen.fp, seen.lr);

	sa.sa_sigaction = on_trap;
	sa.sa_flags = SA_SIGINFO;
	sigaction(SIGTRAP, &sa, &old);
	static unsigned long brk_at;
	unsigned long changed;
	__asm__ volatile("adr x9, 1f\n\tstr x9, %1\n\tmov x0, #0\n1:\tbrk #0x3e8\n\tmov %0, x0"
			 : "=r"(changed), "=m"(brk_at)
			 :
			 : "x0", "x9", "memory");
	sigaction(SIGTRAP, &old, 0);
	CHECK("SIGTRAP of brk", trap_signal == SIGTRAP && trap_code == TRAP_BRKPT && trap_addr == (void *)brk_at &&
	      trap_pc == brk_at && changed == 42,
	      "signal %d code %d at %p, pc %#lx (brk at %#lx), x0 %lu", trap_signal, trap_code, trap_addr, trap_pc, brk_at,
	      changed);

	/* An exclusive access must be aligned (one across 16 bytes, even with
	   FEAT_LSE2). Not every processor checks: QEMU's may not. */
	sa.sa_sigaction = on_fault;
	sa.sa_flags = SA_SIGINFO | SA_NODEFER;
	sigaction(SIGBUS, &sa, &old);
	static _Alignas(16) uint64_t words[4];
	char *misaligned = (char *)words + 12;
	fault_signal = 0;
	if (!sigsetjmp(fault_jump, 1)) {
		uint64_t v;
		__asm__ volatile("ldxr %0, [%1]\n\tclrex" : "=r"(v) : "r"(misaligned) : "memory");
	}
	sigaction(SIGBUS, &old, 0);
	if (!fault_signal)
		printf("# a misaligned exclusive access did not fault: this processor does not check them\n");
	CHECK("SIGBUS of a misaligned access",
	      !fault_signal || (fault_signal == SIGBUS && fault_code == BUS_ADRALN && fault_addr == misaligned),
	      "signal %d code %d at %p", fault_signal, fault_code, fault_addr);

	/* No SA_RESTORER: the handler returns to the vDSO's restorer. */
	struct kernel_sigaction k = {on_usr2_vdso, SA_SIGINFO, 0, 0}, was;
	long r = syscall(SYS_rt_sigaction, SIGUSR2, &k, &was, 8);
	raise(SIGUSR2);
	CHECK("a handler with no restorer of its own", r == 0 && returned_by_vdso == SIGUSR2, "returned %ld, ran %d", r,
	      (int)returned_by_vdso);
	syscall(SYS_rt_sigaction, SIGUSR2, &was, 0, 8);

	/* A frame changed to have the processor's interrupts masked: refused,
	   and SIGSEGV ends the process. */
	char *args[] = {(char *)self, "bad-frame", 0};
	pid_t pid = 0;
	int status = -1;
	r = posix_spawn(&pid, self, 0, 0, args, environ);
	pid_t waited = r == 0 ? waitpid(pid, &status, 0) : -1;
	CHECK("a frame that is refused", waited == pid && WIFSIGNALED(status) && WTERMSIG(status) == SIGSEGV,
	      "status %#x", status);
}

/* What `checks bad-frame` has for SIGUSR1: a handler that changes its
   frame's pstate to one no user code has. */
static void on_usr1_bad_frame(int s, siginfo_t *info, void *context)
{
	(void)s;
	(void)info;
	((ucontext_t *)context)->uc_mcontext.pstate |= 0x80;
}
#endif

static pthread_mutex_t robust;

static void *die_holding(void *arg)
{
	(void)arg;
	pthread_mutex_lock(&robust);
	return 0;
}

/* A robust mutex whose owner ended holding it is the next locker's, who
   hears so (EOWNERDEAD): the robust list, which the thread's end walks. */
static void check_robust_mutex(void)
{
	pthread_mutexattr_t attr;
	pthread_mutexattr_init(&attr);
	pthread_mutexattr_setrobust(&attr, PTHREAD_MUTEX_ROBUST);
	pthread_mutex_init(&robust, &attr);
	pthread_t t;
	pthread_create(&t, 0, die_holding, 0);
	pthread_join(t, 0);
	int r = pthread_mutex_lock(&robust);
	CHECK("robust mutex", r == EOWNERDEAD, "lock returned %d", r);
	if (r == EOWNERDEAD) {
		pthread_mutex_consistent(&robust);
		pthread_mutex_unlock(&robust);
	}
}

static void check_time(void)
{
	struct timespec a, b;
	clock_gettime(CLOCK_MONOTONIC, &a);
	struct timespec ten = {0, 10000000};
	nanosleep(&ten, 0);
	clock_gettime(CLOCK_MONOTONIC, &b);
	long ns = (b.tv_sec - a.tv_sec) * 1000000000L + (b.tv_nsec - a.tv_nsec);
	CHECK("nanosleep", ns >= 10000000 && ns < 2000000000L, "%ld ns", ns);
	struct timeval tv;
	CHECK("gettimeofday", gettimeofday(&tv, 0) == 0 && tv.tv_sec > 1700000000, "%ld", (long)tv.tv_sec);
	CHECK("time", time(0) > 1700000000, "time");
}

/* The area of /proc/self/maps named `name` (as "[vdso]"): where it is, and
   its permissions ("r-xp"). 0 if there is none. */
static int maps_area(const char *name, unsigned long *start, unsigned long *end, char perms[5])
{
	char line[4096], path[4096];
	for (const char *text = read_maps(); *text;) {
		text = next_line(text, line, sizeof line);
		if (sscanf(line, "%lx-%lx %4s %*s %*s %*s %4095s", start, end, perms, path) == 4 && !strcmp(path, name))
			return 1;
	}
	return 0;
}

/* ELF's hash of a name, of DT_HASH, and GNU's, of DT_GNU_HASH. */
static unsigned long elf_hash(const char *name)
{
	unsigned long h = 0;
	for (; *name; name++) {
		h = (h << 4) + (unsigned char)*name;
		unsigned long high = h & 0xf0000000;
		h ^= high >> 24;
		h &= ~high;
	}
	return h;
}

static uint32_t gnu_hash(const char *name)
{
	uint32_t h = 5381;
	for (; *name; name++)
		h = h * 33 + (unsigned char)*name;
	return h;
}

/* The vDSO's tables, as its dynamic section says where they are. */
struct vdso {
	uintptr_t base;
	const char *strings;
	const Elf64_Sym *symbols;
	const Elf64_Word *hash, *gnu_hash;
	const Elf64_Half *versym;
	const Elf64_Verdef *verdef;
};

/* Finds the vDSO's tables, from its image where AT_SYSINFO_EHDR says,
   through its program headers, as the C libraries and Go do. */
static int vdso_tables(struct vdso *v)
{
	const unsigned char *image = (const void *)getauxval(AT_SYSINFO_EHDR);
	memset(v, 0, sizeof *v);
	if (!image || memcmp(image, ELFMAG, SELFMAG))
		return 0;
	const Elf64_Ehdr *eh = (const void *)image;
	const Elf64_Dyn *dyn = 0;
	int loaded = 0;
	for (int i = 0; i < eh->e_phnum; i++) {
		const Elf64_Phdr *ph = (const void *)(image + eh->e_phoff + i * eh->e_phentsize);
		if (ph->p_type == PT_LOAD && !loaded) {
			v->base = (uintptr_t)image + ph->p_offset - ph->p_vaddr;
			loaded = 1;
		} else if (ph->p_type == PT_DYNAMIC) {
			dyn = (const void *)(image + ph->p_offset);
		}
	}
	for (; loaded && dyn && dyn->d_tag != DT_NULL; dyn++) {
		const void *p = (const void *)(v->base + dyn->d_un.d_ptr);
		switch (dyn->d_tag) {
		case DT_STRTAB: v->strings = p; break;
		case DT_SYMTAB: v->symbols = p; break;
		case DT_HASH: v->hash = p; break;
		case DT_GNU_HASH: v->gnu_hash = p; break;
		case DT_VERSYM: v->versym = p; break;
		case DT_VERDEF: v->verdef = p; break;
		}
	}
	/* DT_GNU_HASH where Linux has one: on x86-64, not on AArch64 (its vDSO
	   is linked with DT_HASH alone). */
#if defined(__x86_64__)
	if (!v->gnu_hash)
		return 0;
#endif
	return v->strings && v->symbols && v->hash && v->versym && v->verdef;
}

/* Whether symbol `i` is function `name`, of version `version`. */
static int vdso_is(const struct vdso *v, Elf64_Word i, const char *name, const char *version)
{
	const Elf64_Sym *s = &v->symbols[i];
	if (ELF64_ST_TYPE(s->st_info) != STT_FUNC || s->st_shndx == SHN_UNDEF || strcmp(v->strings + s->st_name, name))
		return 0;
	for (const Elf64_Verdef *d = v->verdef;; d = (const void *)((const char *)d + d->vd_next)) {
		if (!(d->vd_flags & VER_FLG_BASE) && d->vd_ndx == (v->versym[i] & 0x7fff)) {
			const Elf64_Verdaux *aux = (const void *)((const char *)d + d->vd_aux);
			return !strcmp(v->strings + aux->vda_name, version);
		}
		if (!d->vd_next)
			return 0;
	}
}

/* Function `name` of the vDSO's version (LINUX_2.6 on x86-64, LINUX_2.6.39
   on AArch64): through DT_HASH, as musl and Go look, or through DT_GNU_HASH
   and its Bloom filter, as glibc does where there is one. */
static void *vdso_function(const struct vdso *v, const char *name, int gnu)
{
	if (!gnu) {
		Elf64_Word buckets = v->hash[0];
		const Elf64_Word *chain = v->hash + 2 + buckets;
		for (Elf64_Word i = v->hash[2 + elf_hash(name) % buckets]; i; i = chain[i])
			if (vdso_is(v, i, name, VDSO_VERSION))
				return (void *)(v->base + v->symbols[i].st_value);
		return 0;
	}
	const Elf64_Word *g = v->gnu_hash;
	Elf64_Word buckets = g[0], first = g[1], words = g[2], shift = g[3];
	const uint64_t *bloom = (const void *)(g + 4);
	const Elf64_Word *bucket = (const void *)(bloom + words), *chain = bucket + buckets;
	uint32_t h = gnu_hash(name);
	uint64_t word = bloom[(h / 64) % words];
	if (!((word >> (h % 64)) & (word >> ((h >> shift) % 64)) & 1))
		return 0;
	for (Elf64_Word i = bucket[h % buckets]; i; i++) {
		if ((chain[i - first] | 1) == (h | 1) && vdso_is(v, i, name, VDSO_VERSION))
			return (void *)(v->base + v->symbols[i].st_value);
		if (chain[i - first] & 1)
			break;
	}
	return 0;
}

typedef int (*clock_gettime_t)(clockid_t, struct timespec *);
typedef int (*gettimeofday_t)(struct timeval *, struct timezone *);
typedef time_t (*time_fn_t)(time_t *);
typedef int (*getcpu_t)(unsigned *, unsigned *, void *);

static long long nanoseconds(const struct timespec *t)
{
	return t->tv_sec * 1000000000LL + t->tv_nsec;
}

/* The vDSO's clock_gettime, and the latest time a thread has read of its
   monotonic clock, which no thread reads earlier after seeing it. */
static clock_gettime_t vdso_clock_gettime;
static _Atomic long long latest_read;
static atomic_int went_back;

static void *read_monotonic(void *arg)
{
	(void)arg;
	for (int i = 0; i < 200000; i++) {
		long long seen = atomic_load(&latest_read);
		struct timespec t;
		vdso_clock_gettime(CLOCK_MONOTONIC, &t);
		long long now = nanoseconds(&t);
		if (now < seen)
			atomic_fetch_add(&went_back, 1);
		while (now > seen && !atomic_compare_exchange_weak(&latest_read, &seen, now))
			;
	}
	return 0;
}

/* Whether the vDSO's clock `clk` agrees with the system call's: what the
   call says is between two readings of the vDSO's, every time. */
static int clock_agrees(clock_gettime_t vdso, clockid_t clk, char *why, size_t size)
{
	for (int n = 0; n < 1000; n++) {
		struct timespec a, s, b;
		int ra = vdso(clk, &a);
		long rs = syscall(SYS_clock_gettime, clk, &s);
		int rb = vdso(clk, &b);
		if (ra || rs || rb || nanoseconds(&a) > nanoseconds(&s) || nanoseconds(&s) > nanoseconds(&b)) {
			snprintf(why, size, "clock %d: %d %lld, %ld %lld, %d %lld", (int)clk, ra, nanoseconds(&a), rs,
				 nanoseconds(&s), rb, nanoseconds(&b));
			return 0;
		}
	}
	return 1;
}

/* The vDSO, which the C libraries read the time from: its image where the
   auxiliary vector says, which /proc/self/maps lists with its data page;
   its functions, found by name and version through either hash table, as
   glibc, musl and Go find them; their clocks the system call's, those
   they cannot read too (by the call); a monotonic clock that no thread
   reads going back; a data page that cannot be made writable; and a
   child's, which fork copies. */
static void check_vdso(void)
{
	unsigned long ehdr = getauxval(AT_SYSINFO_EHDR), start = 0, end = 0, data = 0, data_end = 0;
	char perms[5] = "", data_perms[5] = "";
	CHECK("vdso in the auxiliary vector", ehdr != 0, "no AT_SYSINFO_EHDR");
	int listed = maps_area("[vdso]", &start, &end, perms) && maps_area("[vvar]", &data, &data_end, data_perms);
	CHECK("vdso listed", listed && start == ehdr && !strcmp(perms, "r-xp") && !strcmp(data_perms, "r--p"),
	      "[vdso] %lx-%lx %s at %lx, [vvar] %lx-%lx %s", start, end, perms, ehdr, data, data_end, data_perms);
	struct vdso v;
	if (!ehdr || !vdso_tables(&v)) {
		CHECK("vdso tables", 0, "no symbols, hash tables or versions");
		return;
	}
	/* Linux's functions on the architecture: x86-64's time and getcpu too,
	   and AArch64's return from a signal handler. */
	const char *names[] = {VDSO("clock_gettime"), VDSO("gettimeofday"), VDSO("clock_getres"),
#if defined(__x86_64__)
			       VDSO("time"), VDSO("getcpu")
#else
			       VDSO("rt_sigreturn")
#endif
	};
	enum { FUNCTIONS = sizeof names / sizeof *names };
	void *found[FUNCTIONS];
	int all = 1;
	for (int i = 0; i < FUNCTIONS; i++) {
		found[i] = vdso_function(&v, names[i], 0);
		void *by_gnu = v.gnu_hash ? vdso_function(&v, names[i], 1) : found[i];
		if (!found[i] || by_gnu != found[i]) {
			CHECK("vdso functions", 0, "%s by DT_HASH %p, by DT_GNU_HASH %p", names[i], found[i], by_gnu);
			all = 0;
		}
	}
	if (!all)
		return;
	CHECK("vdso functions",
	      vdso_function(&v, "__vdso_nothing", 0) == 0 && (!v.gnu_hash || vdso_function(&v, "__vdso_nothing", 1) == 0),
	      "found what is not there");
	clock_gettime_t clock_gettime_vdso = (clock_gettime_t)found[0];
	gettimeofday_t gettimeofday_vdso = (gettimeofday_t)found[1];
	clock_gettime_t clock_getres_vdso = (clock_gettime_t)found[2];

	/* Each clock it reads agrees with the system call; so do the C
	   library's, through it or not. */
	clockid_t clocks[] = {CLOCK_REALTIME,	     CLOCK_MONOTONIC,	     CLOCK_MONOTONIC_RAW,
			      CLOCK_REALTIME_COARSE, CLOCK_MONOTONIC_COARSE, CLOCK_BOOTTIME};
	char why[256] = "";
	int agree = 1, resolutions = 1;
	for (size_t i = 0; i < sizeof clocks / sizeof *clocks; i++) {
		agree = agree && clock_agrees(clock_gettime_vdso, clocks[i], why, sizeof why) &&
			clock_agrees(clock_gettime, clocks[i], why, sizeof why);
		struct timespec r = {-1, -1}, s = {-2, -2};
		resolutions &= clock_getres_vdso(clocks[i], &r) == 0 && syscall(SYS_clock_getres, clocks[i], &s) == 0 &&
			       r.tv_sec == s.tv_sec && r.tv_nsec == s.tv_nsec;
	}
	CHECK("vdso clocks", agree, "%s", why);
	CHECK("vdso clock_getres", resolutions && clock_getres_vdso(CLOCK_MONOTONIC, 0) == 0, "not the system call's");
	struct timeval a, s, b;
	int ra = gettimeofday_vdso(&a, 0);
	long rs = syscall(SYS_gettimeofday, &s, 0);
	int rb = gettimeofday_vdso(&b, 0);
	long long ua = a.tv_sec * 1000000LL + a.tv_usec, us = s.tv_sec * 1000000LL + s.tv_usec,
		  ub = b.tv_sec * 1000000LL + b.tv_usec;
	CHECK("vdso gettimeofday", !ra && !rs && !rb && ua <= us && us <= ub && b.tv_usec < 1000000, "%lld %lld %lld",
	      ua, us, ub);
	struct timezone zone;
	CHECK("vdso gettimeofday's zone", gettimeofday_vdso(&a, &zone) == 0 && gettimeofday_vdso(0, 0) == 0, "failed");
#if defined(__x86_64__)
	time_fn_t time_vdso = (time_fn_t)found[3];
	getcpu_t getcpu_vdso = (getcpu_t)found[4];
	time_t t = 0, ta = time_vdso(&t), ts = syscall(SYS_time, 0), tb = time_vdso(0);
	CHECK("vdso time", ta == t && ta <= ts && ts <= tb && ta > 1700000000, "%ld %ld %ld", (long)ta, (long)ts, (long)tb);
	unsigned cpu = ~0u, node = ~0u;
	long processors = sysconf(_SC_NPROCESSORS_CONF);
	CHECK("vdso getcpu", getcpu_vdso(&cpu, &node, 0) == 0 && cpu < (unsigned long)processors && node != ~0u,
	      "cpu %u node %u of %ld", cpu, node, processors);
#endif
	/* What it does not read, the system call does: the CPU time, and a
	   clock that is none (the call's error, as the kernel returns it). */
	struct timespec spent;
	CHECK("vdso clock of CPU time", clock_gettime_vdso(CLOCK_PROCESS_CPUTIME_ID, &spent) == 0 && spent.tv_nsec < 1000000000,
	      "failed");
	CHECK("vdso clock that is none", clock_gettime_vdso(12345, &spent) == -EINVAL && clock_getres_vdso(-1, 0) == -EINVAL,
	      "not EINVAL");
	/* What a reading costs, by the vDSO and by the system call. */
	struct timespec begin, done;
	clock_gettime_vdso(CLOCK_MONOTONIC, &begin);
	for (int i = 0; i < 100000; i++)
		clock_gettime_vdso(CLOCK_MONOTONIC, &spent);
	clock_gettime_vdso(CLOCK_MONOTONIC, &done);
	long long by_vdso = (nanoseconds(&done) - nanoseconds(&begin)) / 100000;
	clock_gettime_vdso(CLOCK_MONOTONIC, &begin);
	for (int i = 0; i < 10000; i++)
		syscall(SYS_clock_gettime, CLOCK_MONOTONIC, &spent);
	clock_gettime_vdso(CLOCK_MONOTONIC, &done);
	printf("# a reading of the clock: %lld ns by the vDSO, %lld ns by the system call\n", by_vdso,
	       (nanoseconds(&done) - nanoseconds(&begin)) / 10000);

	/* No thread reads its monotonic clock going back, after another's. */
	vdso_clock_gettime = clock_gettime_vdso;
	pthread_t readers[4];
	int started = 0;
	for (int i = 0; i < 4; i++)
		started += pthread_create(&readers[i], 0, read_monotonic, 0) == 0;
	for (int i = 0; i < started; i++)
		pthread_join(readers[i], 0);
	CHECK("vdso clock monotonic across threads", started == 4 && atomic_load(&went_back) == 0, "%d of 4 threads, %d back",
	      started, atomic_load(&went_back));

	/* Its data, which the program reads, cannot be made writable. */
	errno = 0;
	int r = listed ? mprotect((void *)data, data_end - data, PROT_READ | PROT_WRITE) : -1;
	CHECK("vdso data read-only", r == -1 && errno == EACCES, "mprotect returned %d", r);

	/* A child has it too, where it was. */
	fflush(stdout);
	pid_t pid = fork();
	if (pid == 0) {
		char child_why[256];
		_exit(getauxval(AT_SYSINFO_EHDR) == ehdr && clock_agrees(clock_gettime_vdso, CLOCK_MONOTONIC, child_why,
									sizeof child_why) ? 0 : 1);
	}
	int status = -1;
	pid_t waited = pid > 0 ? waitpid(pid, &status, 0) : -1;
	CHECK("vdso in a child", waited == pid && WIFEXITED(status) && WEXITSTATUS(status) == 0, "status %#x", status);
}

/* After execve in place: the new program's own vDSO, where the auxiliary
   vector says, whose clock is the system call's. */
static void check_vdso_after_exec(void)
{
	unsigned long ehdr = getauxval(AT_SYSINFO_EHDR), start = 0, end = 0;
	char perms[5] = "", why[256] = "";
	struct vdso v;
	void *f = 0;
	if (ehdr && maps_area("[vdso]", &start, &end, perms) && start == ehdr && vdso_tables(&v))
		f = vdso_function(&v, VDSO("clock_gettime"), 0);
	CHECK("execve maps the vdso again", f && clock_agrees((clock_gettime_t)f, CLOCK_REALTIME, why, sizeof why),
	      "AT_SYSINFO_EHDR %lx, [vdso] at %lx %s", ehdr, start, why);
}

static void check_sockets(void)
{
	int sv[2];
	CHECK("socketpair", socketpair(AF_UNIX, SOCK_STREAM, 0, sv) == 0, "unix stream");
	char buf[8] = {0};
	CHECK("send and recv", send(sv[0], "ping", 4, 0) == 4 && recv(sv[1], buf, sizeof buf, 0) == 4, "%s", buf);
	int ep = epoll_create1(EPOLL_CLOEXEC);
	struct epoll_event ev = {.events = EPOLLIN, .data.fd = sv[1]}, out;
	CHECK("epoll", ep >= 0 && epoll_ctl(ep, EPOLL_CTL_ADD, sv[1], &ev) == 0, "create and add");
	CHECK("epoll empty", epoll_wait(ep, &out, 1, 0) == 0, "ready");
	send(sv[0], "x", 1, 0);
	CHECK("epoll ready", epoll_wait(ep, &out, 1, 1000) == 1 && out.data.fd == sv[1], "not ready");
	int e = eventfd(0, EFD_CLOEXEC);
	uint64_t v = 5;
	CHECK("eventfd", e >= 0 && write(e, &v, 8) == 8 && read(e, &v, 8) == 8 && v == 5, "%lu", (unsigned long)v);
	close(e);
	close(ep);
	close(sv[0]);
	close(sv[1]);
}

/* A socket that is shut (shutdown) ends the calls that wait for it, in other
   threads and in other processes that have it: what reads finds the end, what
   accepts or sends fails. */
enum waits { RECEIVES, ACCEPTS, SENDS, POLLS, WATCHES };

struct waiter {
	int fd, error;
	enum waits how;
	long result, ms;
};

static void *wait_for_socket(void *arg)
{
	static const char much[65536];
	struct waiter *w = arg;
	struct pollfd pfd = {.fd = w->fd, .events = POLLIN};
	struct epoll_event event = {.events = EPOLLIN | EPOLLET};
	struct timespec from, to;
	int ep = -1;
	char byte;
	clock_gettime(CLOCK_MONOTONIC, &from);
	switch (w->how) {
	case RECEIVES:
		w->result = recv(w->fd, &byte, 1, 0);
		break;
	case ACCEPTS:
		w->result = accept(w->fd, 0, 0);
		break;
	case SENDS:
		do
			w->result = send(w->fd, much, sizeof much, MSG_NOSIGNAL);
		while (w->result > 0);
		break;
	case POLLS:
		w->result = poll(&pfd, 1, 2000);
		break;
	case WATCHES:
		ep = epoll_create1(EPOLL_CLOEXEC);
		w->result = epoll_ctl(ep, EPOLL_CTL_ADD, w->fd, &event) ? -1 : epoll_wait(ep, &event, 1, 2000);
		break;
	}
	w->error = w->result < 0 ? errno : 0;
	clock_gettime(CLOCK_MONOTONIC, &to);
	w->ms = (to.tv_sec - from.tv_sec) * 1000 + (to.tv_nsec - from.tv_nsec) / 1000000;
	if (ep >= 0)
		close(ep);
	return 0;
}

/* A socket on this machine: listening, bound without a peer, connected to
   `other`, or not used yet, with `other` bound. */
enum made { LISTENING, ALONE, CONNECTED, UNUSED };

static int make_socket(int family, int type, enum made made, int *other)
{
	struct sockaddr_in at = {.sin_family = family, .sin_addr.s_addr = htonl(INADDR_LOOPBACK)};
	struct sockaddr *name = (struct sockaddr *)&at;
	/* A Unix socket's name is one the system chooses. */
	socklen_t len = family == AF_UNIX ? sizeof at.sin_family : sizeof at;
	int pair[2], fd;
	if (family == AF_UNIX && made == CONNECTED) {
		if (socketpair(family, type, 0, pair))
			return -1;
		*other = pair[1];
		return pair[0];
	}
	if (made == UNUSED) {
		*other = make_socket(family, type, ALONE, 0);
		return socket(family, type, 0);
	}
	fd = socket(family, type, 0);
	if (fd < 0 || bind(fd, name, len) || (type == SOCK_STREAM && listen(fd, 1)))
		return -1;
	if (made != CONNECTED)
		return fd;
	*other = socket(family, type, 0);
	if (*other < 0 || getsockname(fd, name, &len) || connect(*other, name, len))
		return -1;
	if (type == SOCK_STREAM) {
		int accepted = accept(fd, 0, 0);
		close(fd);
		return accepted;
	}
	return getsockname(*other, name, &len) || connect(fd, name, len) ? -1 : fd;
}

static void check_shut_sockets(void)
{
	static const struct {
		const char *name;
		int family, type;
		enum made made;
		enum waits how;
		/* How it is shut and what that says; what the wait then gives. */
		int shut, refused;
		long result;
		int error;
	} cases[] = {
		{"a TCP connection read", AF_INET, SOCK_STREAM, CONNECTED, RECEIVES, SHUT_RD, 0, 0, 0},
		{"a TCP connection written", AF_INET, SOCK_STREAM, CONNECTED, SENDS, SHUT_WR, 0, -1, EPIPE},
		{"a TCP connection polled", AF_INET, SOCK_STREAM, CONNECTED, POLLS, SHUT_RDWR, 0, 1, 0},
		{"a TCP listener", AF_INET, SOCK_STREAM, LISTENING, ACCEPTS, SHUT_RDWR, 0, -1, EINVAL},
		{"a TCP listener watched", AF_INET, SOCK_STREAM, LISTENING, WATCHES, SHUT_RD, 0, 1, 0},
		{"a UDP socket", AF_INET, SOCK_DGRAM, ALONE, RECEIVES, SHUT_RDWR, ENOTCONN, 0, 0},
		{"a UDP socket with a peer", AF_INET, SOCK_DGRAM, CONNECTED, RECEIVES, SHUT_RD, 0, 0, 0},
		{"a UDP socket watched", AF_INET, SOCK_DGRAM, CONNECTED, WATCHES, SHUT_RD, 0, 1, 0},
		{"a Unix stream read", AF_UNIX, SOCK_STREAM, CONNECTED, RECEIVES, SHUT_RD, 0, 0, 0},
		{"a Unix stream written", AF_UNIX, SOCK_STREAM, CONNECTED, SENDS, SHUT_WR, 0, -1, EPIPE},
		{"a Unix stream watched", AF_UNIX, SOCK_STREAM, CONNECTED, WATCHES, SHUT_RDWR, 0, 1, 0},
		{"a Unix listener", AF_UNIX, SOCK_STREAM, LISTENING, ACCEPTS, SHUT_RD, 0, -1, EINVAL},
		{"a Unix listener polled", AF_UNIX, SOCK_STREAM, LISTENING, POLLS, SHUT_RDWR, 0, 1, 0},
		{"a Unix datagram socket", AF_UNIX, SOCK_DGRAM, ALONE, RECEIVES, SHUT_RD, 0, 0, 0},
		{"a Unix datagram socket not used yet", AF_UNIX, SOCK_DGRAM, UNUSED, RECEIVES, SHUT_RD, 0, 0, 0},
		{"a Unix datagram pair polled", AF_UNIX, SOCK_DGRAM, CONNECTED, POLLS, SHUT_RD, 0, 1, 0},
		{"a Unix packet pair", AF_UNIX, SOCK_SEQPACKET, CONNECTED, RECEIVES, SHUT_RD, 0, 0, 0},
	};
	for (size_t i = 0; i < sizeof cases / sizeof *cases; i++) {
		struct timeval limit = {.tv_sec = 2};
		int other = -1, fd = make_socket(cases[i].family, cases[i].type, cases[i].made, &other), status = -1;
		struct waiter thread_waits = {.fd = fd, .how = cases[i].how}, child_waits = thread_waits;
		pthread_t thread;
		setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &limit, sizeof limit);
		setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &limit, sizeof limit);
		pid_t pid = fd < 0 ? -1 : fork();
		if (pid == 0) {
			wait_for_socket(&child_waits);
			if (child_waits.ms > 1000)
				_exit(2);
			if (child_waits.result != cases[i].result)
				_exit(3);
			_exit(child_waits.error != cases[i].error ? 4 : 0);
		}
		if (pid < 0 || pthread_create(&thread, 0, wait_for_socket, &thread_waits)) {
			CHECK("a socket to shut", 0, "%s", cases[i].name);
			continue;
		}
		usleep(50000);
		int refused = shutdown(fd, cases[i].shut) ? errno : 0;
		pthread_join(thread, 0);
		waitpid(pid, &status, 0);
		CHECK("a socket that is shut", refused == cases[i].refused, "%s: errno %d", cases[i].name, refused);
		CHECK("a socket that is shut ends a thread's wait",
		      thread_waits.ms < 1000 && thread_waits.result == cases[i].result &&
			      thread_waits.error == cases[i].error,
		      "%s: %ld (errno %d) after %ld ms", cases[i].name, thread_waits.result, thread_waits.error,
		      thread_waits.ms);
		/* One not used yet is each process's own, on Veda. */
		CHECK("a socket that is shut ends another process's wait", status == 0 || cases[i].made == UNUSED,
		      "%s: status %#x (exit 2: late, 3: its result, 4: its errno)", cases[i].name, status);
		close(fd);
		if (other >= 0)
			close(other);
	}
	/* What came before is still read, and the other way goes on. */
	int sv[2];
	char buf[4];
	if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv))
		return;
	send(sv[1], "ab", 2, 0);
	CHECK("a socket that reads no more reads what came before",
	      shutdown(sv[0], SHUT_RD) == 0 && recv(sv[0], buf, sizeof buf, 0) == 2 &&
		      recv(sv[0], buf, sizeof buf, 0) == 0,
	      "it does not");
	CHECK("a write to a socket that reads no more",
	      send(sv[1], "c", 1, MSG_NOSIGNAL) == -1 && errno == EPIPE && send(sv[0], "d", 1, 0) == 1 &&
		      recv(sv[1], buf, sizeof buf, 0) == 1,
	      "not refused, or the other way too");
	close(sv[0]);
	close(sv[1]);
}

/* Calls on a socket that was shut, by this process or by another that has it:
   those that read find the end, and those that send fail, with nothing to send
   too. A receive of datagrams that does not wait is told of none instead (or
   one that takes them until there are none would never end). */
static void check_calls_on_shut_sockets(void)
{
	static const struct {
		const char *name;
		int family, type;
		enum made made;
		/* What a receive that does not wait gives, but for the end. */
		int error;
	} cases[] = {
		{"a TCP connection", AF_INET, SOCK_STREAM, CONNECTED, 0},
		{"a UDP socket", AF_INET, SOCK_DGRAM, ALONE, EAGAIN},
		{"a UDP socket with a peer", AF_INET, SOCK_DGRAM, CONNECTED, EAGAIN},
		{"a UDP socket not used yet", AF_INET, SOCK_DGRAM, UNUSED, EAGAIN},
		{"a Unix stream", AF_UNIX, SOCK_STREAM, CONNECTED, 0},
		{"a Unix datagram socket", AF_UNIX, SOCK_DGRAM, ALONE, EAGAIN},
		{"a Unix datagram pair", AF_UNIX, SOCK_DGRAM, CONNECTED, EAGAIN},
		{"a Unix datagram socket not used yet", AF_UNIX, SOCK_DGRAM, UNUSED, EAGAIN},
		{"a Unix packet pair", AF_UNIX, SOCK_SEQPACKET, CONNECTED, 0},
	};
	for (size_t i = 0; i < 2 * (sizeof cases / sizeof *cases); i++) {
		const int made = cases[i / 2].made, by_another = i % 2;
		/* One not used yet is each process's own, on Veda. */
		if (made == UNUSED && by_another)
			continue;
		struct timeval limit = {.tv_sec = 2};
		struct sockaddr_storage at;
		socklen_t len = sizeof at;
		int other = -1, fd = make_socket(cases[i / 2].family, cases[i / 2].type, made, &other);
		const char *name = cases[i / 2].name, *by = by_another ? "another process" : "this one";
		char byte;
		setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &limit, sizeof limit);
		/* Its peer, or a datagram socket's name (its own, if it has one). */
		if (made == CONNECTED)
			len = 0;
		else if (getsockname(made == UNUSED ? other : fd, (struct sockaddr *)&at, &len))
			len = 0;
		if (cases[i / 2].type == SOCK_STREAM)
			CHECK("nothing sent", send(fd, "", 0, MSG_NOSIGNAL) == 0, "%s: errno %d", name, errno);
		pid_t pid = by_another ? fork() : 0;
		if (pid == 0) {
			shutdown(fd, SHUT_RDWR);
			if (by_another)
				_exit(0);
		} else if (pid > 0) {
			waitpid(pid, 0, 0);
		}
		ssize_t n = recv(fd, &byte, 1, MSG_DONTWAIT);
		int error = n < 0 ? errno : 0;
		CHECK("a receive that does not wait, on a socket that was shut",
		      n == (cases[i / 2].error ? -1 : 0) && error == cases[i / 2].error, "%s, by %s: %zd, errno %d", name, by,
		      n, error);
		n = recv(fd, &byte, 1, 0);
		CHECK("a receive on a socket that was shut", n == 0, "%s, by %s: %zd, errno %d", name, by, n, errno);
		for (size_t size = 0; size <= 1; size++) {
			errno = 0;
			n = sendto(fd, "x", size, MSG_NOSIGNAL, len ? (struct sockaddr *)&at : 0, len);
			CHECK("a send on a socket that was shut", n == -1 && errno == EPIPE,
			      "%s, by %s: %zd of %zu, errno %d", name, by, n, size, errno);
		}
		close(fd);
		if (other >= 0)
			close(other);
	}
}

/* `checks network-ends`: a socket that listens as Veda's network service
   ends, which `systest` sees to once this says that it listens, and which
   starts again. The accept that waits fails, and so does each after it: none
   waits for connections that cannot come. The socket can listen again, and
   nothing is left of what it was. */
static void network_ends(void)
{
	int fd = make_socket(AF_INET, SOCK_STREAM, LISTENING, 0), peer = socket(AF_INET, SOCK_STREAM, 0);
	CHECK("a socket that listens", fd >= 0 && peer >= 0, "errno %d", errno);
	printf("listening\n");
	int got = accept(fd, 0, 0);
	CHECK("the network ends as an accept waits", got == -1 && errno != EINTR, "%d, errno %d", got, errno);
	for (int flags = 0; flags <= O_NONBLOCK; flags += O_NONBLOCK) {
		fcntl(fd, F_SETFL, flags);
		got = accept(fd, 0, 0);
		CHECK("an accept once the network has ended", got == -1 && errno == EINVAL, "%d, errno %d", got, errno);
	}
	struct sockaddr_in at = {0};
	socklen_t len = sizeof at;
	struct pollfd pfd = {.fd = fd, .events = POLLIN};
	int listens = -1;
	for (int i = 0; i < 200 && (listens = listen(fd, 1)); i++)
		usleep(50000);
	getsockname(fd, (struct sockaddr *)&at, &len);
	at.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
	int connected = connect(peer, (struct sockaddr *)&at, len);
	CHECK("the network is back", listens == 0 && connected == 0, "listen %d, connect %d", listens, connected);
	int ready = poll(&pfd, 1, 2000);
	CHECK("a socket that listens again", ready == 1 && pfd.revents == POLLIN && accept(fd, 0, 0) >= 0,
	      "poll says %d, revents %#x", ready, pfd.revents);
}

static void check_futex(void)
{
	atomic_int word = 0;
	struct timespec t = {0, 1000000};
	long r = syscall(SYS_futex, &word, FUTEX_WAIT_PRIVATE, 0, &t, 0, 0);
	CHECK("futex timeout", r == -1 && errno == ETIMEDOUT, "returned %ld", r);
	r = syscall(SYS_futex, &word, FUTEX_WAIT_PRIVATE, 1, &t, 0, 0);
	CHECK("futex value", r == -1 && errno == EAGAIN, "returned %ld", r);
	CHECK("futex wake", syscall(SYS_futex, &word, FUTEX_WAKE_PRIVATE, 1, 0, 0, 0) == 0, "woke");
}

static volatile sig_atomic_t chld_pid, chld_status, chld_code;

static void on_chld(int s, siginfo_t *info, void *context)
{
	(void)s;
	(void)context;
	chld_pid = info->si_pid;
	chld_status = info->si_status;
	chld_code = info->si_code;
}

/* Programs started: by posix_spawn (the C library's vfork and execve), with
   a file action, the child's output on a pipe; one that is not there; and
   by vfork itself, the child ending with _exit. */
static void check_processes(const char *self)
{
	int p[2];
	if (pipe(p)) {
		CHECK("pipe for a child", 0, "pipe");
		return;
	}
	/* The child's end sends SIGCHLD, saying who and how. */
	struct sigaction ca = {0};
	ca.sa_sigaction = on_chld;
	ca.sa_flags = SA_SIGINFO | SA_RESTART;
	sigaction(SIGCHLD, &ca, 0);
	posix_spawn_file_actions_t fa;
	posix_spawn_file_actions_init(&fa);
	posix_spawn_file_actions_adddup2(&fa, p[1], 1);
	posix_spawn_file_actions_addclose(&fa, p[0]);
	char *args[] = {(char *)self, "child", "7", 0};
	pid_t pid = 0;
	int r = posix_spawn(&pid, self, &fa, 0, args, environ);
	posix_spawn_file_actions_destroy(&fa);
	close(p[1]);
	char out[128] = {0};
	size_t got = 0;
	ssize_t n;
	while (got < sizeof out - 1 && (n = read(p[0], out + got, sizeof out - 1 - got)) > 0)
		got += n;
	close(p[0]);
	int status = -1;
	pid_t waited = r == 0 ? waitpid(pid, &status, 0) : -1;
	char expected[64];
	snprintf(expected, sizeof expected, "child of %d\n", getpid());
	CHECK("posix_spawn", r == 0 && waited == pid && pid != getpid(), "returned %d, waited %d for %d", r, waited, pid);
	CHECK("child's exit status", WIFEXITED(status) && WEXITSTATUS(status) == 7, "status %#x", status);
	CHECK("child's output", !strcmp(out, expected), "%s", out);
	for (int i = 0; i < 200 && chld_pid != pid; i++)
		usleep(5000);
	CHECK("SIGCHLD", chld_pid == pid && chld_code == CLD_EXITED && chld_status == 7, "pid %d code %d status %d",
	      (int)chld_pid, (int)chld_code, (int)chld_status);
	signal(SIGCHLD, SIG_DFL);
	args[0] = "/nonexistent/program";
	r = posix_spawn(&pid, args[0], 0, 0, args, environ);
	if (r == 0) {
		/* Some C libraries report it only as the child's exit status. */
		waitpid(pid, &status, 0);
		r = WIFEXITED(status) && WEXITSTATUS(status) == 127 ? ENOENT : -1;
	}
	CHECK("posix_spawn of nothing", r == ENOENT, "returned %d", r);
	pid = vfork();
	if (pid == 0)
		_exit(getppid() > 0 ? 3 : 4);
	status = -1;
	waited = pid > 0 ? waitpid(pid, &status, 0) : -1;
	CHECK("vfork", pid > 0 && waited == pid && WIFEXITED(status) && WEXITSTATUS(status) == 3, "pid %d status %#x",
	      pid, status);
	/* A fault whose handler has no stack to run on ends the process by
	   SIGSEGV, as Linux has it (rather than trying for ever). */
	char *bad[] = {(char *)self, "bad-stack", 0};
	r = posix_spawn(&pid, self, 0, 0, bad, environ);
	status = -1;
	waited = r == 0 ? waitpid(pid, &status, 0) : -1;
	CHECK("a handler with no stack", waited == pid && WIFSIGNALED(status) && WTERMSIG(status) == SIGSEGV,
	      "status %#x", status);
}

/* Reads `len` bytes from `fd`, as many reads as it takes: how many came. */
static size_t read_all(int fd, void *buf, size_t len)
{
	size_t got = 0;
	ssize_t n;
	while (got < len && (n = read(fd, (char *)buf + got, len - got)) > 0)
		got += n;
	return got;
}

static int forked_global = 1;
static volatile sig_atomic_t forked_handled;

static void on_usr2(int s)
{
	(void)s;
	forked_handled = 1;
}

/* A thread that allocates and frees for as long as `churning` says, so that
   fork copies a process whose heap another thread is changing. */
static atomic_int churning;

static void *churn(void *arg)
{
	(void)arg;
	while (atomic_load(&churning)) {
		void *p = malloc(1 + (rand() % 70000));
		free(p);
	}
	return 0;
}

static void *nothing(void *arg)
{
	return arg;
}

/* fork: a copy of this process, its memory its own (the heap, private and
   global memory: what either writes after the fork, the other does not
   see), but for shared memory, which its mremap leaves shared, and memory
   madvise wipes for it or keeps from it; its descriptors the same open
   files, pipes among them (its end of one closing as it ends) and files,
   whose offset it shares; its signal handlers this process's. A copy that
   runs another program (fork and exec), whose output and exit status come
   back; one made while another thread allocates, whose heap and threads
   work; and one made by clone with SIGCHLD, as C libraries make it. */
static void check_fork(const char *self)
{
	fflush(stdout);
	int *heap = malloc(4 * sizeof(int));
	char *private = mmap(0, 1 << 16, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	int *shared = mmap(0, 4096, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0);
	int to_parent[2], to_child[2];
	if (!heap || private == MAP_FAILED || shared == MAP_FAILED || pipe(to_parent) || pipe(to_child)) {
		CHECK("fork", 0, "no memory or pipes to fork with");
		return;
	}
	heap[0] = 11;
	private[0] = 12;
	private[(1 << 16) - 1] = 15;
	shared[0] = 13;
	forked_global = 14;
	pid_t me = getpid();
	pid_t pid = fork();
	if (pid == 0) {
		close(to_parent[0]);
		close(to_child[1]);
		int saw[7] = {getppid() == me, getpid() != me && getpid() > 0, heap[0], private[0], shared[0],
			      forked_global, private[(1 << 16) - 1]};
		/* Its writes are its own, but for the shared memory's. */
		heap[0] = 21;
		private[0] = 22;
		shared[0] = 23;
		forked_global = 24;
		char go;
		if (write(to_parent[1], saw, sizeof saw) != sizeof saw || read(to_child[0], &go, 1) != 1)
			_exit(1);
		/* What the parent wrote since is the parent's. */
		int after[4] = {heap[0], private[0], shared[0], forked_global};
		_exit(write(to_parent[1], after, sizeof after) == sizeof after ? 5 : 1);
	}
	close(to_parent[1]);
	close(to_child[0]);
	int saw[7] = {0};
	size_t got = pid > 0 ? read_all(to_parent[0], saw, sizeof saw) : 0;
	CHECK("fork", got == sizeof saw && saw[0] && saw[1], "pid %d, %zu bytes, parent %d, own id %d", pid, got,
	      saw[0], saw[1]);
	CHECK("the copy has the memory as it was", saw[2] == 11 && saw[3] == 12 && saw[4] == 13 && saw[5] == 14 &&
	      saw[6] == 15, "%d %d %d %d %d", saw[2], saw[3], saw[4], saw[5], saw[6]);
	CHECK("the copy's writes are its own", heap[0] == 11 && private[0] == 12 && forked_global == 14, "%d %d %d",
	      heap[0], private[0], forked_global);
	CHECK("shared memory is shared", shared[0] == 23, "%d", shared[0]);
	heap[0] = 31;
	private[0] = 32;
	shared[0] = 33;
	forked_global = 34;
	int after[4] = {0};
	got = write(to_child[1], "g", 1) == 1 ? read_all(to_parent[0], after, sizeof after) : 0;
	CHECK("the parent's writes are its own", got == sizeof after && after[0] == 21 && after[1] == 22 &&
	      after[2] == 33 && after[3] == 24, "%d %d %d %d", after[0], after[1], after[2], after[3]);
	int status = -1;
	pid_t waited = pid > 0 ? waitpid(pid, &status, 0) : -1;
	CHECK("waitpid for a copy", waited == pid && WIFEXITED(status) && WEXITSTATUS(status) == 5, "status %#x", status);
	char end;
	CHECK("the copy's end of a pipe goes with it", read(to_parent[0], &end, 1) == 0, "the pipe did not end");
	close(to_parent[0]);
	close(to_child[1]);
	munmap(private, 1 << 16);
	munmap(shared, 4096);
	free(heap);

	/* A file's offset is shared: what the copy wrote, this process writes
	   after. */
	char path[] = "fork-offset-XXXXXX";
	int fd = mkstemp(path);
	pid = fd >= 0 ? fork() : -1;
	if (pid == 0)
		_exit(write(fd, "abc", 3) == 3 ? 0 : 1);
	status = -1;
	waited = pid > 0 ? waitpid(pid, &status, 0) : -1;
	char text[8] = {0};
	int wrote = waited == pid && write(fd, "def", 3) == 3 && pread(fd, text, 6, 0) == 6;
	CHECK("a file's offset is shared with the copy", wrote && WIFEXITED(status) && WEXITSTATUS(status) == 0 &&
	      !strcmp(text, "abcdef"), "status %#x, '%s'", status, text);
	if (fd >= 0) {
		close(fd);
		unlink(path);
	}

	/* Memory wiped for the copy (MADV_WIPEONFORK, which random number
	   generators count on to reseed there): the copy has zeros there,
	   never the parent's bytes, but where the advice was taken back
	   (MADV_KEEPONFORK). Only private anonymous memory is wiped. */
	char *wiped = mmap(0, 2 * 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	if (wiped != MAP_FAILED) {
		wiped[0] = 42;
		wiped[4096] = 43;
		int advised = !madvise(wiped, 2 * 4096, MADV_WIPEONFORK) && !madvise(wiped + 4096, 4096, MADV_KEEPONFORK);
		pid = fork();
		if (pid == 0)
			_exit(wiped[0] == 42 ? 1 : wiped[0] != 0 ? 2 : wiped[4096] != 43 ? 3 : 0);
		status = -1;
		waited = pid > 0 ? waitpid(pid, &status, 0) : -1;
		int code = waited == pid && WIFEXITED(status) ? WEXITSTATUS(status) : -1;
		CHECK("memory wiped for the copy", advised && code == 0 && wiped[0] == 42 && wiped[4096] == 43,
		      "advised %d, the copy's code %d, this one's bytes %d %d", advised, code, wiped[0], wiped[4096]);
		munmap(wiped, 2 * 4096);
	}
	int *common = mmap(0, 4096, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0);
	if (common != MAP_FAILED) {
		int r = madvise(common, 4096, MADV_WIPEONFORK);
		CHECK("shared memory is not wiped for the copy", r < 0 && errno == EINVAL, "madvise %d", r);
		munmap(common, 4096);
	}

	/* Memory kept from the copy (MADV_DONTFORK): the copy has nothing
	   mapped there, which its /proc/self/maps does not list, but where the
	   advice was taken back (MADV_DOFORK). */
	char *kept = mmap(0, 2 * 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	if (kept != MAP_FAILED) {
		kept[0] = 44;
		kept[4096] = 45;
		int advised = !madvise(kept, 2 * 4096, MADV_DONTFORK) && !madvise(kept + 4096, 4096, MADV_DOFORK);
		int listed_here = listed(kept, 1);
		pid = fork();
		if (pid == 0) {
			int unmapped = mprotect(kept, 4096, PROT_READ) < 0 && errno == ENOMEM;
			_exit(!unmapped ? 1 : listed(kept, 1) ? 2 : kept[4096] != 45 ? 3 : 0);
		}
		status = -1;
		waited = pid > 0 ? waitpid(pid, &status, 0) : -1;
		int code = waited == pid && WIFEXITED(status) ? WEXITSTATUS(status) : -1;
		CHECK("memory kept from the copy", advised && listed_here && code == 0 && kept[0] == 44,
		      "advised %d, listed %d, the copy's code %d, this one's byte %d", advised, listed_here, code, kept[0]);
		munmap(kept, 2 * 4096);
	}

	/* Shared memory the copy grows stays shared. Where it cannot grow in
	   place (private memory follows it), mremap moves it, and this process
	   sees what the copy writes there; or mremap fails (ENOMEM) and leaves
	   it where it was, shared. Only its first page is written: Linux's
	   shared memory keeps the size it was mapped with (SIGBUS past it). */
	char *room = mmap(0, 2 * 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	char *both = MAP_FAILED;
	if (room != MAP_FAILED)
		both = mmap(room, 4096, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS | MAP_FIXED, -1, 0);
	if (both != MAP_FAILED) {
		both[0] = 46;
		pid = fork();
		if (pid == 0) {
			errno = 0;
			char *moved = mremap(both, 4096, 2 * 4096, MREMAP_MAYMOVE);
			int refused = moved == MAP_FAILED && errno == ENOMEM;
			if (refused)
				both[0] = 47;
			else if (moved != MAP_FAILED)
				moved[0] = 47;
			_exit(refused ? 3 : moved == MAP_FAILED ? 1 : moved == both ? 2 : 0);
		}
		status = -1;
		waited = pid > 0 ? waitpid(pid, &status, 0) : -1;
		int code = waited == pid && WIFEXITED(status) ? WEXITSTATUS(status) : -1;
		CHECK("shared memory the copy grows stays shared", (code == 0 || code == 3) && both[0] == 47,
		      "the copy's code %d, this one's byte %d", code, both[0]);
	}
	if (room != MAP_FAILED)
		munmap(room, 2 * 4096);

	/* Handlers are the copy's too. */
	signal(SIGUSR2, on_usr2);
	forked_handled = 0;
	pid = fork();
	if (pid == 0) {
		raise(SIGUSR2);
		_exit(forked_handled ? 8 : 9);
	}
	status = -1;
	waited = pid > 0 ? waitpid(pid, &status, 0) : -1;
	CHECK("the copy has the handlers", waited == pid && WIFEXITED(status) && WEXITSTATUS(status) == 8,
	      "status %#x", status);
	signal(SIGUSR2, SIG_DFL);

	/* fork and exec: the copy runs another program, its output on a pipe. */
	int out[2];
	if (pipe(out)) {
		CHECK("fork and exec", 0, "pipe");
		return;
	}
	pid = fork();
	if (pid == 0) {
		dup2(out[1], 1);
		close(out[0]);
		close(out[1]);
		char *args[] = {(char *)self, "child", "9", 0};
		execv(self, args);
		_exit(127);
	}
	close(out[1]);
	char said[64] = {0};
	read_all(out[0], said, sizeof said - 1);
	close(out[0]);
	status = -1;
	waited = pid > 0 ? waitpid(pid, &status, 0) : -1;
	char expected[64];
	snprintf(expected, sizeof expected, "child of %d\n", getpid());
	CHECK("fork and exec", waited == pid && WIFEXITED(status) && WEXITSTATUS(status) == 9 &&
	      !strcmp(said, expected), "status %#x, said '%s'", status, said);

	/* Copies made while another thread changes the heap: theirs is whole,
	   and they make threads of their own. */
	pthread_t churner;
	atomic_store(&churning, 1);
	int churns = !pthread_create(&churner, 0, churn, 0);
	int copies = 0;
	for (int i = 0; churns && i < 20; i++) {
		fflush(stdout);
		pid = fork();
		if (pid == 0) {
			void *p = malloc(100000);
			pthread_t t;
			int ok = p && !pthread_create(&t, 0, nothing, p) && !pthread_join(t, 0);
			free(p);
			_exit(ok ? 0 : 1);
		}
		status = -1;
		if (pid > 0 && waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 0)
			copies++;
	}
	atomic_store(&churning, 0);
	if (churns)
		pthread_join(churner, 0);
	CHECK("fork while another thread allocates", churns && copies == 20, "%d of 20 copies worked", copies);

	/* clone with SIGCHLD alone: fork, as the C libraries make it. */
	pid = syscall(SYS_clone, SIGCHLD, 0, 0, 0, 0);
	if (pid == 0)
		_exit(6);
	status = -1;
	waited = pid > 0 ? waitpid(pid, &status, 0) : -1;
	CHECK("clone with SIGCHLD", waited == pid && WIFEXITED(status) && WEXITSTATUS(status) == 6, "pid %d status %#x",
	      pid, status);
}

/* `checks quiet`: says whose child it is on its standard output, closes
   it, and waits for its standard input to end, ten seconds at most. */
static int quiet(void)
{
	printf("quiet %d\n", getppid());
	fclose(stdout);
	struct pollfd in = {.fd = 0};
	poll(&in, 1, 10000);
	return 0;
}

/* Waits five seconds at most for child `pid` to end: whether it did. */
static int ends(pid_t pid, int *status)
{
	for (int i = 0; i < 1000; i++) {
		pid_t waited = waitpid(pid, status, WNOHANG);
		if (waited)
			return waited == pid;
		usleep(5000);
	}
	return 0;
}

/* `program`, which is quiet, takes a child's place (execve): the child is
   the program from then on, also where that runs in a process of its own,
   as one of Veda's does. What the program closes is closed, the child ends
   as the program does, and signals for the child, its interval timer's
   among them, are the program's, of which nothing is left then. */
static void check_replaced_by(const char *name, char *const program[])
{
	static const int signals[] = {SIGTERM, SIGKILL, SIGALRM};
	signal(SIGPIPE, SIG_IGN);
	for (int i = 0; i < 3; i++) {
		int in[2], out[2], status = 0;
		if (pipe2(in, O_CLOEXEC) || pipe2(out, O_CLOEXEC))
			break;
		pid_t pid = fork();
		if (pid == 0) {
			/* Once the program has said what it does. */
			struct itimerval soon = {.it_value = {.tv_sec = 1, .tv_usec = 500000}};
			dup2(in[0], 0);
			dup2(out[1], 1);
			if (signals[i] == SIGALRM)
				setitimer(ITIMER_REAL, &soon, 0);
			execv(program[0], program);
			_exit(127);
		}
		close(in[0]);
		close(out[1]);
		/* All it says, and its output's end, while it runs. */
		char said[64] = {0}, expected[64];
		struct pollfd says = {.fd = out[0], .events = POLLIN};
		size_t got = 0;
		ssize_t n = -1;
		while (got < sizeof said - 1 && poll(&says, 1, 2000) == 1 &&
		       (n = read(out[0], said + got, sizeof said - 1 - got)) > 0)
			got += n;
		snprintf(expected, sizeof expected, "quiet %d\n", getpid());
		int told = !strcmp(said, expected) || !strcmp(said, "quiet\n");
		int runs = waitpid(pid, &status, WNOHANG) == 0;
		CHECK(name, told && n == 0 && runs, "signal %d: it said '%s'%s, status %#x", signals[i], said,
		      n ? ", its output still open" : "", runs ? 0 : status);
		if (signals[i] != SIGALRM)
			kill(pid, signals[i]);
		int ended = ends(pid, &status);
		CHECK(name, ended && WIFSIGNALED(status) && WTERMSIG(status) == signals[i], "signal %d: %s, status %#x",
		      signals[i], ended ? "it ended" : "it runs on", status);
		if (!ended) {
			kill(pid, SIGKILL);
			waitpid(pid, &status, 0);
		}
		int gone = 0;
		for (int j = 0; !gone && j < 400; j++) {
			gone = write(in[1], "x", 1) == -1 && errno == EPIPE;
			if (!gone)
				usleep(5000);
		}
		CHECK(name, gone, "signal %d: the program runs still", signals[i]);
		close(in[1]);
		close(out[0]);
	}
	signal(SIGPIPE, SIG_DFL);
}

/* What `checks bad-stack` has for SIGSEGV: a handler that cannot run, its
   stack pointer being nowhere. */
static void on_segv_with_no_stack(int s)
{
	(void)s;
}

int main(int argc, char **argv)
{
	setvbuf(stdout, 0, _IOLBF, 0);
	if (argc >= 3 && !strcmp(argv[1], "child")) {
		printf("child of %d\n", getppid());
		return atoi(argv[2]);
	}
	if (argc >= 3 && !strcmp(argv[1], "after-exec")) {
		CHECK("execve keeps the process", getpid() == atoi(argv[2]), "pid %d, was %s", getpid(), argv[2]);
		check_vdso_after_exec();
		printf("PASS: %d failed\n", failures);
		return failures;
	}
	if (argc >= 3 && !strcmp(argv[1], "started"))
		return check_started(argv[2]);
	if (argc >= 2 && !strcmp(argv[1], "quiet"))
		return quiet();
	if (argc >= 2 && !strcmp(argv[1], "network-ends")) {
		network_ends();
		printf("PASS: %d failed\n", failures);
		return failures;
	}
	if (argc >= 2 && !strcmp(argv[1], "root")) {
		check_root();
		printf("PASS: %d failed\n", failures);
		return failures;
	}
	if (argc >= 2 && !strcmp(argv[1], "bad-stack")) {
		signal(SIGSEGV, on_segv_with_no_stack);
#if defined(__aarch64__)
		__asm__ volatile("mov x9, #16\n\tmov sp, x9\n\tldr x0, [x9, #-16]" ::: "x0", "x9", "memory");
#else
		__asm__ volatile("mov $16, %%rsp\n\tmovq 0, %%rax" ::: "memory");
#endif
		__builtin_unreachable();
	}
#if defined(__aarch64__)
	if (argc >= 2 && !strcmp(argv[1], "bad-frame")) {
		struct sigaction sa = {0};
		sa.sa_sigaction = on_usr1_bad_frame;
		sa.sa_flags = SA_SIGINFO;
		sigaction(SIGUSR1, &sa, 0);
		raise(SIGUSR1);
		return 0;
	}
#endif
	if (argc >= 2 && !strcmp(argv[1], "exec")) {
		char pid[16];
		snprintf(pid, sizeof pid, "%d", getpid());
		char *args[] = {argv[0], "after-exec", pid, 0};
		execv((const char *)getauxval(AT_EXECFN), args);
		printf("not ok - execve: errno %d\n", errno);
		return 1;
	}
	check_startup(argc, argv);
	check_memory();
	check_file_mappings();
	check_mapping_past_the_end();
	check_replaced_memory();
	check_growing();
	check_files();
	check_links();
	check_bits_and_times((const char *)getauxval(AT_EXECFN));
	check_proc();
	check_pipes();
	check_threads();
	check_thread_rounding();
	check_signals();
	check_restart();
	check_waits_with_masks();
	check_epoll_waiters();
#if defined(__aarch64__)
	check_signal_frame((const char *)getauxval(AT_EXECFN));
#endif
	check_robust_mutex();
	check_time();
	check_vdso();
	check_sockets();
	check_shut_sockets();
	check_calls_on_shut_sockets();
	check_futex();
	check_processes((const char *)getauxval(AT_EXECFN));
	check_fork((const char *)getauxval(AT_EXECFN));
	char *linux_program[] = {(char *)getauxval(AT_EXECFN), "quiet", 0};
	check_replaced_by("a program replaced by one of Linux's", linux_program);
	char *c_program[] = {"/system/tests/c/posix", "child", "quiet", 0};
	if (access(c_program[0], X_OK) == 0)
		check_replaced_by("a program replaced by one of C's on Veda", c_program);
	char *veda_program[] = {"/system/bin/systest", "quiet", 0};
	if (access(veda_program[0], X_OK) == 0)
		check_replaced_by("a program replaced by one of Veda's", veda_program);
	printf("PASS: %d failed\n", failures);
	return failures;
}
