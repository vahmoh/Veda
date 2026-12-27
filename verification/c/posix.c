/* SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * posix — checks of Veda's POSIX layer through the C library.
 *
 * Each check prints "ok - NAME" or "not ok - NAME: REASON"; the program
 * exits with the number of failed checks (0: all passed). `systest` runs it
 * inside Veda in a scratch directory, with its standard output on a pipe.
 *
 * `posix child MODE [ARGUMENT]` is the program run by the spawning checks
 * (`posix child sandbox`, sandboxed, checks its own, as `posix child locks
 * WHAT` checks the locks its parent holds); `posix host ADDRESS
 * TCP-PORT UDP-PORT` runs the checks with the host machine's servers too
 * (see check_network). */

#define _GNU_SOURCE
#include <arpa/inet.h>
#include <dirent.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <ftw.h>
#include <grp.h>
#include <limits.h>
#include <netdb.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <pthread.h>
#include <pwd.h>
#include <sched.h>
#include <semaphore.h>
#include <setjmp.h>
#include <signal.h>
#include <spawn.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/auxv.h>
#include <sys/epoll.h>
#include <sys/eventfd.h>
#include <sys/file.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/timerfd.h>
#include <sys/uio.h>
#include <sys/un.h>
#include <sys/utsname.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>
#include <veda/ipc.h>
#include <veda/memory.h>
#include <veda/sandbox.h>
#include <veda/thread.h>

/* The architecture's expectations
 * (verification/c/architectures/<architecture>/). */
#include "machine.h"

extern char **environ;

static int failures;
static char program[4096];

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
	printf(" (errno %d: %s)\n", errno, strerror(errno));
}

/* The condition first: the message may show what it computed. */
#define CHECK(name, cond, ...)                  \
	do {                                    \
		int ok_ = (cond);               \
		report(name, ok_, __VA_ARGS__); \
	} while (0)

/* The order of two ints, for qsort and bsearch. */
static int compare_ints(const void *a, const void *b)
{
	int x = *(const int *)a, y = *(const int *)b;
	return (x > y) - (x < y);
}

static void check_stdio_and_strings(void)
{
	char buf[128];
	int n = snprintf(buf, sizeof buf, "%d %s %.3f %x %c", -42, "veda", 3.14159, 255, 'Z');
	CHECK("snprintf", n == 19 && !strcmp(buf, "-42 veda 3.142 ff Z"), "got '%s' (%d)", buf, n);
	double d = strtod("2.5e3", 0);
	CHECK("strtod", d == 2500.0, "got %f", d);
	long l = strtol("-0x7f", 0, 16);
	CHECK("strtol", l == -127, "got %ld", l);
	int v[] = { 5, 3, 9, 1, 7, -2, 9 };
	qsort(v, 7, sizeof v[0], compare_ints);
	int key = 7;
	const int *found = bsearch(&key, v, 7, sizeof v[0], compare_ints);
	CHECK("qsort and bsearch",
	      v[0] == -2 && v[1] == 1 && v[2] == 3 && v[3] == 5 && v[4] == 7 && v[5] == 9 && v[6] == 9 && found == &v[4],
	      "sorted to %d %d %d %d %d %d %d, 7 at %p", v[0], v[1], v[2], v[3], v[4], v[5], v[6], (const void *)found);
	struct utsname u;
	CHECK("uname", uname(&u) == 0 && !strcmp(u.sysname, "Veda") && !strcmp(u.machine, VEDA_MACHINE),
	      "sysname '%s' machine '%s'", u.sysname, u.machine);
}

static void check_heap(void)
{
	void *small[1000];
	for (int i = 0; i < 1000; i++) {
		small[i] = malloc(16 + i);
		memset(small[i], i, 16 + i);
	}
	int ok = 1;
	for (int i = 0; i < 1000; i++) {
		if (((unsigned char *)small[i])[15 + i] != (unsigned char)i)
			ok = 0;
		free(small[i]);
	}
	CHECK("malloc small blocks", ok, "contents changed");
	char *big = malloc(64 << 20);
	CHECK("malloc 64 MiB", big != 0, "malloc failed");
	if (big) {
		big[0] = 1;
		big[(64 << 20) - 1] = 2;
		char *more = realloc(big, 96 << 20);
		CHECK("realloc", more && more[0] == 1 && more[(64 << 20) - 1] == 2, "contents lost");
		free(more ? more : big);
	}
	int *z = calloc(1000, sizeof(int));
	int zero = 1;
	for (int i = 0; z && i < 1000; i++)
		if (z[i])
			zero = 0;
	CHECK("calloc", z && zero, "not zero");
	free(z);
}

extern void _start(void);

/* What the loader put on the stack beside the arguments and environment. */
static void check_startup(void)
{
	const char *execfn = (const char *)getauxval(AT_EXECFN);
	const char *platform = (const char *)getauxval(AT_PLATFORM);
	CHECK("auxiliary vector", getauxval(AT_PAGESZ) == VEDA_PAGE_SIZE && sysconf(_SC_PAGESIZE) == VEDA_PAGE_SIZE &&
	      getauxval(AT_PHDR) && getauxval(AT_PHNUM) && getauxval(AT_RANDOM) && !getauxval(AT_SECURE) &&
	      execfn && *execfn == '/' && platform && !strcmp(platform, VEDA_MACHINE), "missing or wrong entries");
	/* Where the program was loaded: right for this program's own code. */
	CHECK("entry point", getauxval(AT_ENTRY) == (unsigned long)_start, "AT_ENTRY %#lx, _start %p",
	      getauxval(AT_ENTRY), (void *)_start);
	/* dladdr names the program for its own code, by the path it was started
	   from, with where its ELF header is; nothing else is in it. */
	Dl_info info = { 0 };
	int named = dladdr((void *)check_startup, &info) && info.dli_fname && execfn &&
		    !strcmp(info.dli_fname, execfn) && info.dli_fbase && !memcmp(info.dli_fbase, "\177ELF", 4);
	int stack;
	CHECK("dladdr", named && !dladdr(&stack, &info), "named %s", info.dli_fname ? info.dli_fname : "nothing");
}

static void check_mmap(void)
{
	const size_t page = VEDA_PAGE_SIZE;
	size_t len = 3 * page;
	unsigned char *p = mmap(0, len, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	CHECK("mmap anonymous", p != MAP_FAILED && p[0] == 0 && p[len - 1] == 0, "map failed or not zero");
	if (p == MAP_FAILED)
		return;
	memset(p, 0xab, len);
	CHECK("mprotect part of a mapping", mprotect(p + page, page, PROT_READ) == 0, "mprotect failed");
	CHECK("munmap part of a mapping", munmap(p + 2 * page, page) == 0 && p[0] == 0xab, "munmap failed");
	CHECK("munmap", munmap(p, 2 * page) == 0, "munmap failed");
	void *none = mmap(0, 1 << 20, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	CHECK("mmap reservation", none != MAP_FAILED && mprotect(none, page, PROT_READ | PROT_WRITE) == 0,
	      "reserve then commit failed");
	if (none != MAP_FAILED) {
		char *r = none;
		r[100] = 7;
		/* Giving pages back, as allocators do: they read as zeros. */
		CHECK("madvise MADV_DONTNEED", madvise(r, page, MADV_DONTNEED) == 0 && r[100] == 0, "not dropped");
		CHECK("decommit a reservation",
		      mprotect(r, page, PROT_NONE) == 0 && madvise(r, 1 << 20, MADV_DONTNEED) == 0,
		      "madvise failed");
		munmap(none, 1 << 20);
	}
	/* Shared memory has nowhere to take its contents back from. */
	char *shared = mmap(0, page, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0);
	CHECK("mmap shared", shared != MAP_FAILED, "map failed");
	if (shared != MAP_FAILED) {
		shared[0] = 5;
		errno = 0;
		CHECK("MADV_DONTNEED keeps shared memory",
		      madvise(shared, page, MADV_DONTNEED) == -1 && errno == EINVAL && shared[0] == 5,
		      "contents dropped");
		munmap(shared, page);
	}
}

/* The system image's files map as its own pages where a mapping does not
 * write them: the bytes a read gives, zeros past the end of the last page,
 * and never writable. A mapping that writes is a copy of its own. */
static void check_system_files(void)
{
	const size_t page = VEDA_PAGE_SIZE;
	char text[256];
	int fd = open("/system/etc/version", O_RDONLY | O_CLOEXEC);
	ssize_t n = fd >= 0 ? read(fd, text, sizeof text) : -1;
	CHECK("a file of the system image", fd >= 0 && n > 0 && n < (ssize_t)sizeof text, "open %d, read %zd", fd, n);
	if (fd < 0 || n <= 0)
		return;
	unsigned char *p = mmap(0, page, PROT_READ, MAP_PRIVATE, fd, 0);
	CHECK("mmap a file of the system image", p != MAP_FAILED, "mmap: %s", strerror(errno));
	if (p != MAP_FAILED) {
		int zeros = 1;
		for (size_t i = n; i < page; i++)
			zeros &= p[i] == 0;
		CHECK("its pages are the file's", !memcmp(p, text, n) && zeros, "contents differ");
		errno = 0;
		CHECK("its pages are never writable", mprotect(p, page, PROT_READ | PROT_WRITE) == -1 && errno == EACCES,
		      "mprotect: %s", strerror(errno));
		munmap(p, page);
	}
	unsigned char *w = mmap(0, page, PROT_READ | PROT_WRITE, MAP_PRIVATE, fd, 0);
	char again[256];
	int copy = w != MAP_FAILED && !memcmp(w, text, n);
	if (w != MAP_FAILED) {
		w[0] ^= 1;
		munmap(w, page);
	}
	CHECK("a mapping that writes is a copy", copy && pread(fd, again, n, 0) == n && !memcmp(again, text, n),
	      "contents differ");
	close(fd);
}

/* A shared mapping of a file is the file: what is written into it, cut from
 * it and added to it shows there, in pages that were read before and in
 * others, and it keeps the file whatever its name leads to. */
static void check_file_mappings(void)
{
	const size_t len = 256 * VEDA_PAGE_SIZE;
	int fd = open("mapped", O_RDWR | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
	const char *m = MAP_FAILED;
	if (fd >= 0 && ftruncate(fd, len) == 0)
		m = mmap(0, len, PROT_READ, MAP_SHARED, fd, 0);
	CHECK("a shared mapping of a file", m != MAP_FAILED, "fd %d: %s", fd, strerror(errno));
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
	errno = 0;
	CHECK("a shared mapping of a file is never writable",
	      mprotect((void *)m, len, PROT_READ | PROT_WRITE) == -1 && errno == EACCES, "%s", strerror(errno));
	int other = open("other", O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
	int renamed = other >= 0 && write(other, "other", 5) == 5 && rename("other", "mapped") == 0;
	CHECK("a shared mapping keeps a file without its name",
	      renamed && pwrite(fd, "still", 5, 5000) == 5 && !memcmp(m, "fi", 3) && !memcmp(m + 5000, "still", 5),
	      "it starts with %.5s", m);
	munmap((void *)m, len);
	if (other >= 0)
		close(other);
	close(fd);
	unlink("mapped");
}

/* A private mapping of a file that is read at first and reaches past the
 * file's last page may be written once mprotect lets it: what the program
 * writes stays its own. */
static void check_mapping_past_the_end(void)
{
	const size_t len = 3 * VEDA_PAGE_SIZE;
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
 * their own, as runtimes do that reserve a range and then map its parts:
 * no thread is given memory in the range meanwhile, and none finds nothing
 * there, or a file's bytes before they are read. */
enum { REPLACED = 64 * VEDA_PAGE_SIZE };
static char *replaced;
static atomic_int replacing;

static void *map_meanwhile(void *arg)
{
	(void)arg;
	long inside = 0;
	while (atomic_load(&replacing)) {
		char *p = mmap(replaced, VEDA_PAGE_SIZE, PROT_READ, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
		if (p >= replaced && p < replaced + REPLACED)
			inside++;
		else if (p != MAP_FAILED)
			munmap(p, VEDA_PAGE_SIZE);
	}
	return (void *)inside;
}

static void *read_meanwhile(void *arg)
{
	(void)arg;
	const volatile char *at = replaced;
	long others = 0;
	while (atomic_load(&replacing))
		for (size_t i = 0; i < REPLACED; i += VEDA_PAGE_SIZE)
			others += at[i] != 'x';
	return (void *)others;
}

/* What went wrong as the memory was replaced, as an exit status: this
 * process's memory is not of much use then. */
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
		size_t at = i % 56 * VEDA_PAGE_SIZE;
		failed |= mmap(replaced + at, 8 * VEDA_PAGE_SIZE, prot, MAP_PRIVATE | MAP_FIXED, fd, at) != replaced + at;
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
	char *m = mmap(0, 4 * VEDA_PAGE_SIZE, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	if (m != MAP_FAILED)
		m[VEDA_PAGE_SIZE] = 7;
	errno = 0;
	void *refused = mmap(m, 4 * VEDA_PAGE_SIZE, PROT_READ, MAP_PRIVATE | MAP_FIXED, -1, 0);
	CHECK("a mapping that is refused replaces nothing",
	      m != MAP_FAILED && refused == MAP_FAILED && errno == EBADF && m[VEDA_PAGE_SIZE] == 7, "got %p", refused);
	/* A part, and more than there was. */
	char *part = mmap(m + VEDA_PAGE_SIZE, 2 * VEDA_PAGE_SIZE, PROT_READ | PROT_WRITE,
			  MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0);
	m[0] = m[3 * VEDA_PAGE_SIZE] = 8;
	CHECK("a part of a mapping is replaced", part == m + VEDA_PAGE_SIZE && m[VEDA_PAGE_SIZE] == 0, "got %p", part);
	munmap(m + VEDA_PAGE_SIZE, 2 * VEDA_PAGE_SIZE);
	char *whole = mmap(m, 4 * VEDA_PAGE_SIZE, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0);
	CHECK("mappings and what is free between them are replaced",
	      whole == m && m[0] == 0 && m[VEDA_PAGE_SIZE] == 0 && m[3 * VEDA_PAGE_SIZE] == 0, "got %p", whole);
	munmap(m, 4 * VEDA_PAGE_SIZE);
	close(fd);
	unlink("replaced");
}

/* The C library's databases, in /system/etc: the services of the
 * Internet's protocols, by name and by port, and the one user, as whom
 * programs run, with the home the system gives it. */
static void check_databases(void)
{
	struct servent *http = getservbyname("http", "tcp");
	CHECK("a service by name", http && ntohs(http->s_port) == 80 && !strcmp(http->s_proto, "tcp"), "%s",
	      http ? http->s_name : "none");
	struct servent *dns = getservbyport(htons(53), "udp");
	CHECK("a service by port", dns && !strcmp(dns->s_name, "domain"), "%s", dns ? dns->s_name : "none");
	struct addrinfo hints = { .ai_family = AF_INET, .ai_socktype = SOCK_STREAM }, *res = 0;
	int gai = getaddrinfo("127.0.0.1", "https", &hints, &res);
	CHECK("getaddrinfo of a service",
	      gai == 0 && res && ntohs(((struct sockaddr_in *)res->ai_addr)->sin_port) == 443, "%s", gai_strerror(gai));
	if (res)
		freeaddrinfo(res);
	struct passwd *pw = getpwuid(getuid());
	CHECK("the user",
	      pw && !strcmp(pw->pw_name, "user") && pw->pw_gid == getgid() && !strcmp(pw->pw_dir, "/home/user") &&
		      getpwnam("user") && getpwnam("user")->pw_uid == getuid(),
	      "%s", pw ? pw->pw_name : "none");
	struct group *gr = getgrgid(getgid());
	CHECK("its group", gr && !strcmp(gr->gr_name, "user"), "%s", gr ? gr->gr_name : "none");
}

/* A memory file: memory with a descriptor, as WebKit's processes share
 * their buffers: its mappings are the memory, ftruncate sizes it, seals
 * fix its size, and a read-only descriptor of it cannot write it; its
 * memory as a handle for a Veda service (<veda/memory.h>), as the browser
 * gives the window system a page's frames, with the descriptor's rights. */
static void check_memfd(void)
{
	const size_t page = VEDA_PAGE_SIZE, len = 4 * VEDA_PAGE_SIZE;
	int fd = memfd_create("check", MFD_CLOEXEC | MFD_ALLOW_SEALING);
	CHECK("memfd_create", fd >= 0, "%s", strerror(errno));
	if (fd < 0)
		return;
	struct stat st;
	CHECK("ftruncate a memory file", ftruncate(fd, len) == 0 && fstat(fd, &st) == 0 && st.st_size == (off_t)len,
	      "size %lld", (long long)st.st_size);
	char *a = mmap(0, len, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	char *b = mmap(0, len, PROT_READ, MAP_SHARED, fd, 0);
	CHECK("map a memory file twice", a != MAP_FAILED && b != MAP_FAILED, "mmap: %s", strerror(errno));
	char back[8] = { 0 };
	if (a != MAP_FAILED && b != MAP_FAILED) {
		strcpy(a + page, "shared");
		CHECK("its mappings are its memory",
		      !strcmp(b + page, "shared") && pread(fd, back, 6, page) == 6 && !strcmp(back, "shared"),
		      "read \"%s\"", back);
	}
	errno = 0;
	CHECK("seals fix its size",
	      fcntl(fd, F_ADD_SEALS, F_SEAL_GROW | F_SEAL_SHRINK) == 0 &&
		      (fcntl(fd, F_GET_SEALS) & (F_SEAL_GROW | F_SEAL_SHRINK)) == (F_SEAL_GROW | F_SEAL_SHRINK) &&
		      ftruncate(fd, 2 * len) == -1 && errno == EPERM,
	      "%s", strerror(errno));
	/* As /proc/self/fd/N on Linux. */
	char path[32];
	snprintf(path, sizeof path, "/dev/fd/%d", fd);
	int ro = open(path, O_RDONLY | O_CLOEXEC);
	CHECK("a read-only descriptor of a memory file", ro >= 0, "open %s: %s", path, strerror(errno));
	if (ro >= 0) {
		errno = 0;
		void *w = mmap(0, len, PROT_READ | PROT_WRITE, MAP_SHARED, ro, 0);
		CHECK("it cannot map the memory to write", w == MAP_FAILED && errno == EACCES, "mmap: %s", strerror(errno));
		char *r = mmap(0, len, PROT_READ, MAP_SHARED, ro, 0);
		CHECK("it maps the memory to read", r != MAP_FAILED && a != MAP_FAILED && !strcmp(r + page, "shared"),
		      "contents differ");
		if (r != MAP_FAILED)
			munmap(r, len);
		veda_handle_t vmo = VEDA_INVALID_HANDLE;
		void *v = 0;
		int got = veda_memory_file(ro, &vmo);
		int refused = got == 0 ? veda_vmo_map(vmo, 0, len, VEDA_MAP_READ | VEDA_MAP_WRITE, &v) : 0;
		CHECK("its memory's handle cannot be mapped to write", got == 0 && refused == -VEDA_EACCESS_DENIED,
		      "veda_memory_file %d, veda_vmo_map %d", got, refused);
		if (vmo != VEDA_INVALID_HANDLE)
			veda_close(vmo);
		close(ro);
	}
	veda_handle_t vmo = VEDA_INVALID_HANDLE;
	void *v = 0;
	int got = veda_memory_file(fd, &vmo);
	int mapped = got == 0 ? veda_vmo_map(vmo, 0, len, VEDA_MAP_READ, &v) : -1;
	CHECK("a memory file's memory, as a handle", got == 0 && mapped == 0 && !strcmp((char *)v + page, "shared"),
	      "veda_memory_file %d, veda_vmo_map %d", got, mapped);
	if (mapped == 0)
		veda_vmo_unmap(v, len);
	if (vmo != VEDA_INVALID_HANDLE)
		veda_close(vmo);
	int other = eventfd(0, EFD_CLOEXEC);
	CHECK("only a memory file's", veda_memory_file(other, &vmo) == EINVAL && veda_memory_file(-1, &vmo) == EBADF,
	      "another descriptor's memory");
	close(other);
	if (a != MAP_FAILED)
		munmap(a, len);
	if (b != MAP_FAILED)
		munmap(b, len);
	close(fd);
}

static atomic_long spins;
static atomic_int spinner;
static atomic_int stop_spinning;

static void *spin(void *arg)
{
	(void)arg;
	atomic_store(&spinner, gettid());
	while (!atomic_load(&stop_spinning))
		atomic_fetch_add(&spins, 1);
	return 0;
}

static atomic_int looker;
static atomic_int stop_looking;
static atomic_int looked;

/* Has the layer look this thread up among the process's, and go through
 * them all, over and over. */
static void *look_threads_up(void *arg)
{
	struct timespec used;
	int same = getpriority(PRIO_PROCESS, 0);
	atomic_store(&looker, gettid());
	while (!atomic_load(&stop_looking)) {
		clock_gettime(CLOCK_THREAD_CPUTIME_ID, &used);
		setpriority(PRIO_PROCESS, 0, same);
		atomic_fetch_add(&looked, 1);
	}
	return arg;
}

/* A thread may be stopped wherever it is in the layer, and the one that
 * stopped it still reads its registers and lets it go on: it never waits
 * for something the stopped thread holds (this check would not end). */
static void check_suspension_in_the_layer(void)
{
	pthread_t t;
	if (pthread_create(&t, 0, look_threads_up, 0)) {
		CHECK("a thread to stop in the layer", 0, "pthread_create failed");
		return;
	}
	while (!atomic_load(&looker))
		sched_yield();
	pid_t tid = atomic_load(&looker);
	mcontext_t mc;
	int stopped = 0, read = 0, resumed = 0;
	for (int i = 0; i < 1000; i++) {
		/* Stopped again only once it has gone on. */
		int before = atomic_load(&looked);
		while (atomic_load(&looked) == before)
			sched_yield();
		stopped += veda_thread_suspend(tid) == 0;
		read += veda_thread_registers(tid, &mc) == 0;
		resumed += veda_thread_resume(tid) == 0;
	}
	atomic_store(&stop_looking, 1);
	pthread_join(t, 0);
	CHECK("a thread is stopped wherever it is", stopped == 1000 && read == 1000 && resumed == 1000,
	      "stopped %d times, read %d times, resumed %d times", stopped, read, resumed);
}

/* Stopping another thread and reading its registers, as JavaScriptCore's
 * garbage collector does (<veda/thread.h>), and where the main thread's
 * stack is (pthread_getattr_np); the memory the process holds
 * (<veda/memory.h>). */
static void check_thread_suspension(void)
{
	pthread_t t;
	if (pthread_create(&t, 0, spin, 0)) {
		CHECK("a thread to stop", 0, "pthread_create failed");
		return;
	}
	while (!atomic_load(&spinner))
		sched_yield();
	pid_t tid = atomic_load(&spinner);
	pthread_attr_t attr;
	void *stack = 0;
	size_t size = 0;
	if (!pthread_getattr_np(t, &attr)) {
		pthread_attr_getstack(&attr, &stack, &size);
		pthread_attr_destroy(&attr);
	}
	int r = veda_thread_suspend(tid);
	long before = atomic_load(&spins);
	usleep(20000);
	long after = atomic_load(&spins);
	CHECK("a suspended thread stays put", r == 0 && before == after, "suspend %d, %ld then %ld spins", r, before, after);
	mcontext_t mc;
	r = veda_thread_registers(tid, &mc);
	unsigned long sp = VEDA_STACK_POINTER(mc);
	CHECK("its registers", r == 0 && VEDA_PROGRAM_COUNTER(mc) && sp >= (unsigned long)stack &&
	      sp < (unsigned long)stack + size, "returned %d, sp %#lx, stack %p+%zu", r, sp, stack, size);
	r = veda_thread_resume(tid);
	usleep(20000);
	CHECK("a resumed thread goes on", r == 0 && atomic_load(&spins) != after, "resume %d", r);
	CHECK("only a suspended thread is resumed", veda_thread_resume(tid) == EINVAL, "resumed twice");
	CHECK("a thread does not suspend itself", veda_thread_suspend(gettid()) == EINVAL, "suspended itself");
	atomic_store(&stop_spinning, 1);
	pthread_join(t, 0);
	CHECK("an ended thread is not suspended", veda_thread_suspend(tid) == ESRCH, "suspended");
	check_suspension_in_the_layer();

	/* The main thread's stack, as the loader made it. */
	int local = 0;
	stack = 0;
	size = 0;
	r = pthread_getattr_np(pthread_self(), &attr);
	if (!r) {
		pthread_attr_getstack(&attr, &stack, &size);
		pthread_attr_destroy(&attr);
	}
	CHECK("the main thread's stack",
	      !r && (char *)&local >= (char *)stack && (char *)&local < (char *)stack + size && size >= 8 << 20,
	      "%p+%zu, a local at %p", stack, size, (void *)&local);

	size_t held = veda_process_memory();
	const size_t more = 8 << 20;
	char *touched = malloc(more);
	/* Through a volatile pointer: memory written and freed unread is no
	 * memory at all to the compiler, which may make neither. */
	if (touched)
		for (size_t i = 0; i < more; i += VEDA_PAGE_SIZE)
			((volatile char *)touched)[i] = 1;
	size_t now = veda_process_memory();
	CHECK("the memory the process holds", held > 0 && touched && now >= held + more / 2, "%zu, then %zu", held, now);
	free(touched);
}

static void check_files(void)
{
	FILE *f = fopen("notes.txt", "w");
	CHECK("fopen for writing", f != 0, "fopen failed");
	if (!f)
		return;
	for (int i = 0; i < 1000; i++)
		fprintf(f, "line %d\n", i);
	CHECK("fclose", fclose(f) == 0, "fclose failed");

	struct stat st;
	CHECK("stat", stat("notes.txt", &st) == 0 && S_ISREG(st.st_mode) && st.st_size == 8890,
	      "size %lld", (long long)st.st_size);
	struct statx stx;
	CHECK("statx",
	      statx(AT_FDCWD, "notes.txt", 0, STATX_BASIC_STATS, &stx) == 0 && (stx.stx_mask & STATX_SIZE) &&
		      stx.stx_size == 8890 && S_ISREG(stx.stx_mode) && stx.stx_ino == st.st_ino,
	      "%s", strerror(errno));
	/* File times are UTC, whatever the system's time zone: a file just
	   written was modified now, and a time set is the time read back. */
	time_t written = st.st_mtime, now = time(0);
	struct timespec set[2] = { { .tv_nsec = UTIME_OMIT }, { .tv_sec = 1000000000, .tv_nsec = 500 } };
	int times = utimensat(AT_FDCWD, "notes.txt", set, 0) == 0 && stat("notes.txt", &st) == 0 &&
		    st.st_mtim.tv_sec == 1000000000 && st.st_mtim.tv_nsec == 500;
	CHECK("file times", written >= now - 60 && written <= now + 60 && times, "written at %lld, now %lld, set %lld",
	      (long long)written, (long long)now, (long long)st.st_mtime);
	f = fopen("notes.txt", "r");
	char line[64];
	int lines = 0, last = -1;
	while (f && fgets(line, sizeof line, f)) {
		lines++;
		sscanf(line, "line %d", &last);
	}
	CHECK("fgets", lines == 1000 && last == 999, "%d lines, last %d", lines, last);
	CHECK("fseek and ftell", f && fseek(f, 7, SEEK_SET) == 0 && ftell(f) == 7 && fgetc(f) == 'l',
	      "position wrong");
	if (f)
		fclose(f);

	int fd = open("raw.bin", O_RDWR | O_CREAT | O_TRUNC, 0644);
	CHECK("open", fd >= 0, "open failed");
	char block[100000];
	for (size_t i = 0; i < sizeof block; i++)
		block[i] = (char)(i * 7);
	CHECK("write large", write(fd, block, sizeof block) == (ssize_t)sizeof block, "short write");
	CHECK("lseek end", lseek(fd, 0, SEEK_END) == (off_t)sizeof block, "wrong size");
	char back[100000];
	CHECK("pread", pread(fd, back, sizeof back, 0) == (ssize_t)sizeof back && !memcmp(back, block, sizeof back),
	      "contents differ");
	CHECK("ftruncate", ftruncate(fd, 10) == 0 && fstat(fd, &st) == 0 && st.st_size == 10, "size %lld",
	      (long long)st.st_size);
	int fd2 = dup(fd);
	lseek(fd, 3, SEEK_SET);
	CHECK("dup shares the offset", lseek(fd2, 0, SEEK_CUR) == 3, "offset %lld", (long long)lseek(fd2, 0, SEEK_CUR));
	close(fd2);

	int ex = open("raw.bin", O_WRONLY | O_CREAT | O_EXCL, 0644);
	CHECK("O_EXCL", ex < 0 && errno == EEXIST, "opened an existing file");
	int ap = open("raw.bin", O_WRONLY | O_APPEND);
	write(ap, "tail", 4);
	close(ap);
	CHECK("O_APPEND", fstat(fd, &st) == 0 && st.st_size == 14, "size %lld", (long long)st.st_size);

	/* A file removed while open stays readable. */
	CHECK("unlink while open", unlink("raw.bin") == 0 && access("raw.bin", F_OK) != 0, "still there");
	char head[4] = { 0 };
	CHECK("read after unlink", pread(fd, head, 3, 0) == 3 && head[1] == block[1], "unreadable");
	close(fd);

	CHECK("missing file", open("no-such-file", O_RDONLY) < 0 && errno == ENOENT, "wrong error");

	f = fopen("a.txt", "w");
	fputs("A", f);
	fclose(f);
	f = fopen("b.txt", "w");
	fputs("B", f);
	fclose(f);
	CHECK("rename over a file", rename("a.txt", "b.txt") == 0, "rename failed");
	f = fopen("b.txt", "r");
	CHECK("renamed contents", f && fgetc(f) == 'A' && access("a.txt", F_OK) != 0, "old contents");
	if (f)
		fclose(f);

	struct stat prog;
	CHECK("programs are executable", stat(program, &prog) == 0 && (prog.st_mode & S_IXUSR) &&
	      access(program, X_OK) == 0, "mode %o", prog.st_mode);
	CHECK("text is not executable", access("b.txt", X_OK) != 0, "b.txt executable");
	CHECK("inodes differ", stat("b.txt", &st) == 0 && st.st_ino != prog.st_ino, "same inode");

	fd = open("/dev/null", O_RDWR);
	CHECK("/dev/null", fd >= 0 && write(fd, "x", 1) == 1 && read(fd, line, 1) == 0, "not a null device");
	close(fd);
	fd = open("/dev/urandom", O_RDONLY);
	unsigned char r[32] = { 0 };
	int nonzero = 0;
	if (fd >= 0 && read(fd, r, sizeof r) == sizeof r)
		for (int i = 0; i < 32; i++)
			nonzero |= r[i];
	CHECK("/dev/urandom", nonzero, "no random bytes");
	close(fd);
}

static void check_directories(void)
{
	char cwd[4096];
	CHECK("mkdir", mkdir("sub", 0755) == 0 && mkdir("sub/deeper", 0755) == 0, "mkdir failed");
	CHECK("mkdir existing", mkdir("sub", 0755) != 0 && errno == EEXIST, "made it twice");
	FILE *f = fopen("sub/one", "w");
	fclose(f);
	/* `..` leaves a directory that is there: neither a missing name nor a
	   file is one. */
	struct stat st;
	int climbed = stat("sub/deeper/..", &st) == 0 && S_ISDIR(st.st_mode) && stat("sub/missing/..", &st) < 0 &&
		      errno == ENOENT && stat("sub/one/..", &st) < 0 && errno == ENOTDIR;
	CHECK("paths with ..", climbed, "%s", strerror(errno));
	DIR *d = opendir("sub");
	int seen = 0, dot = 0;
	struct dirent *e;
	while (d && (e = readdir(d))) {
		if (!strcmp(e->d_name, "one") && e->d_type == DT_REG)
			seen |= 1;
		if (!strcmp(e->d_name, "deeper") && e->d_type == DT_DIR)
			seen |= 2;
		if (!strcmp(e->d_name, ".") || !strcmp(e->d_name, ".."))
			dot++;
	}
	if (d)
		closedir(d);
	CHECK("readdir", seen == 3 && dot == 2, "seen %d, dots %d", seen, dot);
	char *before = getcwd(cwd, sizeof cwd);
	CHECK("chdir", before && chdir("sub/deeper") == 0, "chdir failed");
	char now[4096];
	CHECK("getcwd", getcwd(now, sizeof now) && strlen(now) > strlen(cwd) &&
	      !strcmp(now + strlen(now) - 10, "sub/deeper"), "now '%s'", now);
	CHECK("relative ..", access("../one", F_OK) == 0 && chdir("../..") == 0, "can't go back");
	CHECK("rmdir non-empty", rmdir("sub") != 0 && errno == ENOTEMPTY, "removed");
	CHECK("rmdir", unlink("sub/one") == 0 && rmdir("sub/deeper") == 0 && rmdir("sub") == 0, "rmdir failed");
}

static void check_pipes(void)
{
	int p[2];
	CHECK("pipe", pipe(p) == 0, "pipe failed");
	const char msg[] = "through the pipe";
	CHECK("pipe write", write(p[1], msg, sizeof msg) == sizeof msg, "short write");
	char buf[64];
	CHECK("pipe read", read(p[0], buf, sizeof buf) == sizeof msg && !strcmp(buf, msg), "got '%s'", buf);
	close(p[1]);
	CHECK("pipe end of file", read(p[0], buf, sizeof buf) == 0, "no EOF");
	close(p[0]);

	CHECK("pipe2 nonblocking", pipe2(p, O_NONBLOCK | O_CLOEXEC) == 0 && read(p[0], buf, 1) < 0 && errno == EAGAIN,
	      "read did not fail with EAGAIN");
	CHECK("close-on-exec", fcntl(p[0], F_GETFD) == FD_CLOEXEC, "flag missing");
	/* A pipe's size, which does not change: as much as asked for, unless
	   more. */
	int size = fcntl(p[1], F_GETPIPE_SZ);
	CHECK("a pipe's size",
	      size == 256 * 1024 && fcntl(p[1], F_SETPIPE_SZ, 4096) == size &&
		      fcntl(p[1], F_SETPIPE_SZ, 1 << 20) < 0 && errno == EPERM,
	      "size %d", size);
	/* Its owner, to whom SIGIO would go, is kept. */
	struct f_owner_ex owner = { F_OWNER_PID, getpid() }, got = { 0 };
	int owned = fcntl(p[0], F_SETOWN_EX, &owner) == 0 && fcntl(p[0], F_GETOWN_EX, &got) == 0 &&
		    got.type == F_OWNER_PID && got.pid == getpid() && fcntl(p[0], F_GETOWN) == getpid() &&
		    fcntl(p[0], F_SETOWN, -7) == 0 && fcntl(p[0], F_GETOWN) == -7 && fcntl(p[0], F_GETOWN_EX, &got) == 0 &&
		    got.type == F_OWNER_PGRP && got.pid == 7;
	CHECK("a descriptor's owner", owned, "owner %d of type %d", got.pid, got.type);
	signal(SIGPIPE, SIG_IGN);
	close(p[0]);
	CHECK("EPIPE", write(p[1], "x", 1) < 0 && errno == EPIPE, "write to a closed pipe worked");
	close(p[1]);
	signal(SIGPIPE, SIG_DFL);
}

static __thread int tls_value = 5;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t cond = PTHREAD_COND_INITIALIZER;
static int counter, ready;
static atomic_int atomic_counter;

static void *worker(void *arg)
{
	tls_value += (int)(intptr_t)arg;
	for (int i = 0; i < 10000; i++) {
		pthread_mutex_lock(&lock);
		counter++;
		pthread_mutex_unlock(&lock);
		atomic_fetch_add(&atomic_counter, 1);
	}
	pthread_mutex_lock(&lock);
	ready++;
	pthread_cond_signal(&cond);
	pthread_mutex_unlock(&lock);
	return (void *)(intptr_t)tls_value;
}

static void check_threads(void)
{
	pthread_t t[8];
	int started = 1;
	for (int i = 0; i < 8; i++)
		if (pthread_create(&t[i], 0, worker, (void *)(intptr_t)(i + 1)))
			started = 0;
	CHECK("pthread_create", started, "creation failed");
	pthread_mutex_lock(&lock);
	while (ready < 8)
		pthread_cond_wait(&cond, &lock);
	pthread_mutex_unlock(&lock);
	int tls_ok = 1;
	for (int i = 0; i < 8; i++) {
		void *r;
		pthread_join(t[i], &r);
		if ((intptr_t)r != 5 + i + 1)
			tls_ok = 0;
	}
	CHECK("mutexes", counter == 80000, "counter %d", counter);
	CHECK("atomics", atomic_counter == 80000, "counter %d", atomic_counter);
	CHECK("thread-local storage", tls_ok && tls_value == 5, "values mixed up");
	pthread_t d;
	CHECK("detached thread", pthread_create(&d, 0, worker, 0) == 0 && pthread_detach(d) == 0, "failed");
	struct timespec ts = { 0, 50 * 1000 * 1000 };
	nanosleep(&ts, 0);
}

static long ns_between(struct timespec a, struct timespec b)
{
	return (b.tv_sec - a.tv_sec) * 1000000000L + (b.tv_nsec - a.tv_nsec);
}

/* Spins for 50 ms of its own CPU time, by its clock (`pthread_getcpuclockid`). */
static void *spin_cpu(void *arg)
{
	clockid_t c;
	struct timespec a, b = { 0 };
	if (pthread_getcpuclockid(pthread_self(), &c) || clock_gettime(c, &a))
		return 0;
	do
		clock_gettime(c, &b);
	while (ns_between(a, b) < 50000000L);
	*(long *)arg = ns_between(a, b);
	return 0;
}

static void check_time(void)
{
	struct timespec a, b;
	clock_gettime(CLOCK_MONOTONIC, &a);
	struct timespec ts = { 0, 20 * 1000 * 1000 };
	nanosleep(&ts, 0);
	clock_gettime(CLOCK_MONOTONIC, &b);
	long ms = (b.tv_sec - a.tv_sec) * 1000 + (b.tv_nsec - a.tv_nsec) / 1000000;
	CHECK("nanosleep", ms >= 19 && ms < 2000, "slept %ld ms", ms);
	time_t now = time(0);
	CHECK("time", now > 1700000000, "time %lld", (long long)now);
	struct timeval tv;
	CHECK("gettimeofday", gettimeofday(&tv, 0) == 0 && tv.tv_sec >= now - 2, "behind time()");
	/* Without TZ, local time is the system's: its offset from UTC, named
	   as the tz database names a zone of that offset alone ("+02"). */
	char *tz = getenv("TZ");
	unsetenv("TZ");
	tzset();
	struct tm local, utc;
	localtime_r(&now, &local);
	gmtime_r(&now, &utc);
	long apart = (long)(mktime(&local) - timegm(&utc));
	int named = local.tm_gmtoff == 0 ? !strcmp(tzname[0], "UTC") : tzname[0][0] == '+' || tzname[0][0] == '-';
	CHECK("the system's time zone", named && local.tm_gmtoff == -timezone && local.tm_gmtoff % 60 == 0 && !apart,
	      "%s, %ld s east, %ld s apart", tzname[0], local.tm_gmtoff, apart);
	/* TZ names another. */
	setenv("TZ", "<-03>3", 1);
	tzset();
	localtime_r(&now, &local);
	CHECK("TZ's time zone", local.tm_gmtoff == -3 * 3600 && !strcmp(tzname[0], "-03"), "%s, %ld s east", tzname[0],
	      local.tm_gmtoff);
	if (tz)
		setenv("TZ", tz, 1);
	else
		unsetenv("TZ");
	tzset();
	/* A thread's CPU time is its own: the thread waiting for another that
	   spins has not spun. */
	pthread_t t;
	long spun = 0;
	struct timespec mine0, mine1, all0, all1;
	clock_gettime(CLOCK_THREAD_CPUTIME_ID, &mine0);
	clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &all0);
	int joined = pthread_create(&t, 0, spin_cpu, &spun) == 0 && pthread_join(t, 0) == 0;
	clock_gettime(CLOCK_THREAD_CPUTIME_ID, &mine1);
	clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &all1);
	CHECK("threads' CPU time", joined && spun >= 50000000L && ns_between(mine0, mine1) < 25000000L &&
	      ns_between(all0, all1) >= 50000000L, "the thread spun %ld ns, this one %ld, the process %ld", spun,
	      ns_between(mine0, mine1), ns_between(all0, all1));
}

static volatile sig_atomic_t got_signal;
static jmp_buf jump;

static void on_signal(int s)
{
	got_signal = s;
}

/* Sleeps for a minute, unless a signal handler runs first: what is left of
   the sleep, or -1 if it was not interrupted. */
static void *sleep_until_signalled(void *arg)
{
	struct timespec minute = { .tv_sec = 60 }, left = { 0 };
	int r = nanosleep(&minute, &left);
	*(long *)arg = r < 0 && errno == EINTR ? left.tv_sec : -1;
	return 0;
}

/* Sends the process SIGUSR2, which every thread blocks, a moment later. */
static void *send_process_signal(void *arg)
{
	(void)arg;
	usleep(50000);
	kill(getpid(), SIGUSR2);
	return 0;
}

static void check_signals(void)
{
	signal(SIGUSR1, on_signal);
	raise(SIGUSR1);
	CHECK("raise", got_signal == SIGUSR1, "handler not run");
	sigset_t set, old;
	sigemptyset(&set);
	sigaddset(&set, SIGUSR2);
	signal(SIGUSR2, on_signal);
	got_signal = 0;
	sigprocmask(SIG_BLOCK, &set, &old);
	raise(SIGUSR2);
	int blocked = got_signal == 0;
	sigprocmask(SIG_SETMASK, &old, 0);
	CHECK("blocked signals wait", blocked && got_signal == SIGUSR2, "delivered at the wrong time");
	/* A handler that runs for a sleeping thread ends its sleep. */
	pthread_t sleeper;
	long left = -1;
	int woken = pthread_create(&sleeper, 0, sleep_until_signalled, &left) == 0;
	usleep(50000);
	woken = woken && pthread_kill(sleeper, SIGUSR1) == 0 && pthread_join(sleeper, 0) == 0;
	CHECK("a signal ends a sleep", woken && left > 50 && left <= 60, "%ld s left", left);
	/* A signal sent to the process while every thread blocks it is pending
	   for the process, for the thread that waits for it. */
	sigprocmask(SIG_BLOCK, &set, 0);
	pthread_t sender;
	int taken = 0;
	if (pthread_create(&sender, 0, send_process_signal, 0) == 0) {
		struct timespec ten = { .tv_sec = 10 };
		taken = sigtimedwait(&set, 0, &ten) == SIGUSR2;
		pthread_join(sender, 0);
	}
	sigprocmask(SIG_SETMASK, &old, 0);
	CHECK("a signal pending for the process", taken, "%s", strerror(errno));
	volatile int jumped = 0;
	if (setjmp(jump) == 0)
		longjmp(jump, 1);
	else
		jumped = 1;
	CHECK("setjmp/longjmp", jumped, "no jump");
}

/* What the handlers of the asynchronous signals' checks saw. */
static volatile sig_atomic_t async_signal, async_code, async_pid, alarms, give_up;

static void on_async_signal(int s, siginfo_t *si, void *context)
{
	(void)context;
	async_signal = s;
	async_code = si->si_code;
	async_pid = si->si_pid;
}

static void on_alarm(int s)
{
	(void)s;
	alarms++;
}

/* Gives a loop that waits for a signal, and makes no call meanwhile, up
   after ten seconds. */
static void *give_up_later(void *arg)
{
	(void)arg;
	sleep(10);
	give_up = 1;
	return 0;
}

/* Writes a byte to the pipe ARG a moment later. */
static void *write_byte_later(void *arg)
{
	usleep(300000);
	if (write(*(int *)arg, "x", 1) != 1)
		return (void *)1;
	return 0;
}

/* Starts `posix child MODE` with its standard output on a pipe, whose
   reading end goes to READ; returns its id, or -1. */
static pid_t start_child(const char *mode, int *read_end)
{
	int p[2];
	if (pipe(p))
		return -1;
	posix_spawn_file_actions_t fa;
	posix_spawn_file_actions_init(&fa);
	posix_spawn_file_actions_adddup2(&fa, p[1], 1);
	posix_spawn_file_actions_addclose(&fa, p[0]);
	char *argv[] = { "posix", "child", (char *)mode, 0 };
	char *envp[] = { 0 };
	pid_t pid;
	int r = posix_spawn(&pid, program, &fa, 0, argv, envp);
	posix_spawn_file_actions_destroy(&fa);
	close(p[1]);
	if (r) {
		close(p[0]);
		return -1;
	}
	*read_end = p[0];
	return pid;
}

/* Arms ITIMER_REAL for MS milliseconds from now, then every second: should
   the machine stand still just then, so that the first alarm comes before
   the call it is to end, the next one ends it. */
static int alarm_in_ms(long ms)
{
	struct itimerval t = { .it_interval = { .tv_sec = 1 }, .it_value = { .tv_usec = ms * 1000 } };
	return setitimer(ITIMER_REAL, &t, 0);
}

/* Signals that come whatever a thread is doing, as on Linux: another
   process's (a child's kill of its parent runs the parent's handler, while
   it waits or while it runs its own code, which nothing interrupts
   otherwise; a handler of the child's runs on its parent's kill), and the
   timers' (alarm, setitimer), which end a blocking call with EINTR unless
   the handler has SA_RESTART: then the call goes on. */
static void check_asynchronous_signals(void)
{
	struct sigaction sa = { .sa_sigaction = on_async_signal, .sa_flags = SA_SIGINFO | SA_RESTART };
	sigemptyset(&sa.sa_mask);
	sigaction(SIGUSR1, &sa, 0);
	int out = -1, status = 0;
	char buf[64] = { 0 };
	async_signal = async_code = async_pid = 0;
	pid_t pid = start_child("kill-parent", &out);
	int waited = pid > 0 && waitpid(pid, &status, 0) == pid;
	if (out >= 0)
		close(out);
	CHECK("a child's kill runs its parent's handler", waited && async_signal == SIGUSR1 && async_pid == pid &&
	      async_code == SI_USER, "signal %d from %d (code %d), the child %d", (int)async_signal, (int)async_pid,
	      (int)async_code, (int)pid);
	/* While this thread runs its own code, making no call: the handler
	   runs there and then. */
	async_signal = 0;
	give_up = 0;
	pthread_t watchdog;
	int watching = pthread_create(&watchdog, 0, give_up_later, 0) == 0;
	pid = start_child("kill-parent-later", &out);
	while (pid > 0 && watching && !async_signal && !give_up)
		;
	int interrupted = async_signal == SIGUSR1 && !give_up;
	if (pid > 0)
		waitpid(pid, &status, 0);
	if (out >= 0)
		close(out);
	CHECK("a signal interrupts code that makes no call", interrupted, "signal %d, gave up %d", (int)async_signal,
	      (int)give_up);
	/* The watchdog's sleep ends with its cancellation, which a signal
	   brings it. */
	if (watching) {
		pthread_cancel(watchdog);
		pthread_join(watchdog, 0);
	}
	/* A child's handler runs on its parent's kill. */
	pid = start_child("handle", &out);
	ssize_t n = pid > 0 ? read(out, buf, sizeof buf - 1) : -1;
	int ready = n > 0 && !strncmp(buf, "ready", 5);
	int sent = ready && kill(pid, SIGUSR1) == 0;
	memset(buf, 0, sizeof buf);
	n = sent ? read(out, buf, sizeof buf - 1) : -1;
	waited = pid > 0 && waitpid(pid, &status, 0) == pid;
	if (out >= 0)
		close(out);
	CHECK("a parent's kill runs its child's handler", sent && n > 0 && !strncmp(buf, "handled", 7) && waited &&
	      WIFEXITED(status) && WEXITSTATUS(status) == 3, "ready %d, said '%s', status %#x", ready, buf, status);
	/* A child started with SIGTERM blocked and SIGINT ignored has them so
	   from its start, before its own code runs: signals sent it at once
	   wait for it, or do nothing. */
	sigset_t term, before;
	sigemptyset(&term);
	sigaddset(&term, SIGTERM);
	sigprocmask(SIG_BLOCK, &term, &before);
	struct sigaction ignore = { .sa_handler = SIG_IGN }, old_int;
	sigemptyset(&ignore.sa_mask);
	sigaction(SIGINT, &ignore, &old_int);
	pid = start_child("inherited", &out);
	int signalled = pid > 0 && kill(pid, SIGINT) == 0 && kill(pid, SIGTERM) == 0;
	sigaction(SIGINT, &old_int, 0);
	sigprocmask(SIG_SETMASK, &before, 0);
	waited = pid > 0 && waitpid(pid, &status, 0) == pid;
	if (out >= 0)
		close(out);
	CHECK("a child has the signals it inherits blocked or ignored from its start", signalled && waited &&
	      WIFEXITED(status) && WEXITSTATUS(status) == 4, "status %#x", status);

	/* alarm: SIGALRM a second later, which ends sigsuspend: blocked until
	   then, it cannot come before the wait, which nothing else ends. */
	signal(SIGALRM, on_alarm);
	alarms = 0;
	sigset_t alrm;
	sigemptyset(&alrm);
	sigaddset(&alrm, SIGALRM);
	sigprocmask(SIG_BLOCK, &alrm, &before);
	struct timespec t0, t1;
	clock_gettime(CLOCK_MONOTONIC, &t0);
	unsigned left = alarm(1);
	int suspended = sigsuspend(&before) == -1 && errno == EINTR;
	clock_gettime(CLOCK_MONOTONIC, &t1);
	sigprocmask(SIG_SETMASK, &before, 0);
	long ms = ns_between(t0, t1) / 1000000;
	CHECK("alarm", left == 0 && suspended && alarms == 1 && ms >= 900 && ms < 5000, "alarms %d, %ld ms",
	      (int)alarms, ms);
	CHECK("alarm says what is left", alarm(100) == 0 && alarm(0) >= 99, "it did not");
	/* setitimer: SIGALRM interrupts code that makes no call, periodically,
	   and pause ends with the next. */
	alarms = 0;
	give_up = 0;
	watching = pthread_create(&watchdog, 0, give_up_later, 0) == 0;
	struct itimerval every = { .it_interval = { .tv_usec = 20000 }, .it_value = { .tv_usec = 20000 } };
	int armed = setitimer(ITIMER_REAL, &every, 0) == 0;
	while (armed && watching && alarms < 3 && !give_up)
		;
	int paused = alarms >= 3 && pause() == -1 && errno == EINTR;
	struct itimerval off = { 0 }, was;
	setitimer(ITIMER_REAL, &off, &was);
	CHECK("setitimer", armed && alarms >= 3 && !give_up && was.it_interval.tv_usec == 20000,
	      "alarms %d, gave up %d", (int)alarms, (int)give_up);
	CHECK("a signal ends pause", paused, "alarms %d", (int)alarms);
	if (watching) {
		pthread_cancel(watchdog);
		pthread_join(watchdog, 0);
	}

	/* A read of a pipe nothing comes on ends with EINTR as a handler
	   without SA_RESTART runs... */
	struct sigaction stop = { .sa_handler = on_alarm }, restart = { .sa_handler = on_alarm, .sa_flags = SA_RESTART };
	sigemptyset(&stop.sa_mask);
	sigemptyset(&restart.sa_mask);
	sigaction(SIGALRM, &stop, 0);
	int p[2];
	if (pipe(p) == 0) {
		alarms = 0;
		alarm_in_ms(100);
		n = read(p[0], buf, 1);
		CHECK("a signal ends a pipe's read", n == -1 && errno == EINTR && alarms >= 1, "read %zd (%s), alarms %d",
		      n, strerror(errno), (int)alarms);
		/* ... and goes on after one with SA_RESTART, until what comes. */
		sigaction(SIGALRM, &restart, 0);
		alarms = 0;
		pthread_t writer;
		int writing = pthread_create(&writer, 0, write_byte_later, &p[1]) == 0;
		alarm_in_ms(50);
		n = writing ? read(p[0], buf, 1) : -1;
		if (writing)
			pthread_join(writer, 0);
		CHECK("SA_RESTART carries a pipe's read on", n == 1 && buf[0] == 'x' && alarms >= 1,
		      "read %zd (%s), alarms %d", n, strerror(errno), (int)alarms);
		close(p[0]);
		close(p[1]);
	}
	/* A send that waits for room on a full socket ends with EINTR. */
	sigaction(SIGALRM, &stop, 0);
	int sv[2];
	if (socketpair(AF_UNIX, SOCK_STREAM, 0, sv) == 0) {
		static char chunk[4096];
		while (send(sv[0], chunk, sizeof chunk, MSG_DONTWAIT) > 0)
			;
		alarms = 0;
		alarm_in_ms(100);
		n = send(sv[0], chunk, sizeof chunk, 0);
		CHECK("a signal ends a socket's send", n == -1 && errno == EINTR && alarms >= 1,
		      "send %zd (%s), alarms %d", n, strerror(errno), (int)alarms);
		close(sv[0]);
		close(sv[1]);
	}
	alarm(0);
	signal(SIGALRM, SIG_DFL);
	signal(SIGUSR1, SIG_DFL);
}

/* Reads the pipe ARG, where nothing comes: what a thread that is cancelled
   while it waits does. */
static void *read_forever(void *arg)
{
	char c;
	ssize_t n = read(*(int *)arg, &c, 1);
	return (void *)(intptr_t)n;
}

static atomic_int timer_notified;
static volatile sig_atomic_t timer_value;

static void on_timer_thread(union sigval v)
{
	timer_value = v.sival_int;
	atomic_fetch_add(&timer_notified, 1);
}

static void on_timer_signal(int s, siginfo_t *si, void *context)
{
	(void)s;
	(void)context;
	if (si->si_code == SI_TIMER)
		timer_value = si->si_value.sival_int;
	alarms++;
}

/* What the C library builds on signals: cancelling a thread that waits in
   a cancellation point (a read), which its handler sends to the point's
   exit; POSIX timers, which signal the process, or run a function in a
   thread of the C library's, which waits for their signals; and
   sigsuspend, which waits with a mask of its own, the thread's back once
   the handler has run. */
static void check_signals_in_the_c_library(void)
{
	int p[2];
	if (pipe(p) == 0) {
		pthread_t reader;
		void *result = 0;
		int started = pthread_create(&reader, 0, read_forever, &p[0]) == 0;
		usleep(100000);
		int cancelled = started && pthread_cancel(reader) == 0 && pthread_join(reader, &result) == 0;
		CHECK("cancelling a thread in a read", cancelled && result == PTHREAD_CANCELED, "joined %d, result %p",
		      cancelled, result);
		close(p[0]);
		close(p[1]);
	}
	struct sigevent thread_event = { .sigev_notify = SIGEV_THREAD, .sigev_notify_function = on_timer_thread,
					 .sigev_value = { .sival_int = 42 } };
	timer_t t;
	timer_value = 0;
	atomic_store(&timer_notified, 0);
	if (timer_create(CLOCK_MONOTONIC, &thread_event, &t) == 0) {
		struct itimerspec soon = { .it_value = { .tv_nsec = 50000000 } };
		timer_settime(t, 0, &soon, 0);
		for (int i = 0; i < 200 && !atomic_load(&timer_notified); i++)
			usleep(10000);
		CHECK("a timer that runs a function in a thread", atomic_load(&timer_notified) == 1 && timer_value == 42,
		      "notified %d, value %d", atomic_load(&timer_notified), (int)timer_value);
		timer_delete(t);
	} else {
		CHECK("a timer that runs a function in a thread", 0, "timer_create: %s", strerror(errno));
	}
	struct sigaction sa = { .sa_sigaction = on_timer_signal, .sa_flags = SA_SIGINFO };
	sigemptyset(&sa.sa_mask);
	sigaction(SIGUSR2, &sa, 0);
	struct sigevent signal_event = { .sigev_notify = SIGEV_SIGNAL, .sigev_signo = SIGUSR2,
					 .sigev_value = { .sival_int = 7 } };
	alarms = 0;
	timer_value = 0;
	if (timer_create(CLOCK_REALTIME, &signal_event, &t) == 0) {
		struct itimerspec every = { .it_interval = { .tv_nsec = 10000000 }, .it_value = { .tv_nsec = 10000000 } };
		timer_settime(t, 0, &every, 0);
		for (int i = 0; i < 300 && alarms < 3; i++)
			usleep(10000);
		struct itimerspec left;
		int armed = timer_gettime(t, &left) == 0 && left.it_interval.tv_nsec == 10000000;
		timer_delete(t);
		CHECK("a timer that signals the process", alarms >= 3 && timer_value == 7 && armed, "signals %d, value %d",
		      (int)alarms, (int)timer_value);
	} else {
		CHECK("a timer that signals the process", 0, "timer_create: %s", strerror(errno));
	}
	/* sigsuspend: SIGUSR2 waits blocked; the mask sigsuspend gives lets the
	   handler run, and the thread's comes back after. */
	sigset_t usr2, old, none, now;
	sigemptyset(&usr2);
	sigaddset(&usr2, SIGUSR2);
	sigemptyset(&none);
	sigprocmask(SIG_BLOCK, &usr2, &old);
	alarms = 0;
	raise(SIGUSR2);
	int waited = alarms == 0 && sigsuspend(&none) == -1 && errno == EINTR;
	sigprocmask(SIG_SETMASK, 0, &now);
	CHECK("sigsuspend", waited && alarms == 1 && sigismember(&now, SIGUSR2), "alarms %d", (int)alarms);
	sigprocmask(SIG_SETMASK, &old, 0);
	signal(SIGUSR2, SIG_DFL);
}

/* Two threads that wait with one epoll instance: what one of them is told of
 * and leaves ready, the other is told of too. */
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
	struct epoll_waiter waiters[2] = { { .ep = ep }, { .ep = ep } };
	struct epoll_event ev = { .events = EPOLLIN, .data.u32 = 7 };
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

/* A file made longer (posix_fallocate) while another thread adds to it keeps
 * all that thread wrote. */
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
	int fds[2] = { open("grown", O_RDWR | O_CREAT | O_TRUNC | O_CLOEXEC, 0600), memfd_create("grown", MFD_CLOEXEC) };
	/* What makes the one on the disk longer has it open by itself, as
	 * another process would. */
	int others[2] = { open("grown", O_RDWR | O_CLOEXEC), fds[1] };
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

/* A socket that is shut (shutdown) ends the calls that wait for it, in other
 * threads and in other processes that have it: what reads finds the end, what
 * accepts or sends fails. */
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
	struct pollfd pfd = { .fd = w->fd, .events = POLLIN };
	struct epoll_event event = { .events = EPOLLIN | EPOLLET };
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
 * `other`, or not used yet, with `other` bound. */
enum made { LISTENING, ALONE, CONNECTED, UNUSED };

static int make_socket(int family, int type, enum made made, int *other)
{
	struct sockaddr_in at = { .sin_family = family, .sin_addr.s_addr = htonl(INADDR_LOOPBACK) };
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
		{ "a TCP connection read", AF_INET, SOCK_STREAM, CONNECTED, RECEIVES, SHUT_RD, 0, 0, 0 },
		{ "a TCP connection written", AF_INET, SOCK_STREAM, CONNECTED, SENDS, SHUT_WR, 0, -1, EPIPE },
		{ "a TCP connection polled", AF_INET, SOCK_STREAM, CONNECTED, POLLS, SHUT_RDWR, 0, 1, 0 },
		{ "a TCP listener", AF_INET, SOCK_STREAM, LISTENING, ACCEPTS, SHUT_RDWR, 0, -1, EINVAL },
		{ "a TCP listener watched", AF_INET, SOCK_STREAM, LISTENING, WATCHES, SHUT_RD, 0, 1, 0 },
		{ "a UDP socket", AF_INET, SOCK_DGRAM, ALONE, RECEIVES, SHUT_RDWR, ENOTCONN, 0, 0 },
		{ "a UDP socket with a peer", AF_INET, SOCK_DGRAM, CONNECTED, RECEIVES, SHUT_RD, 0, 0, 0 },
		{ "a UDP socket watched", AF_INET, SOCK_DGRAM, CONNECTED, WATCHES, SHUT_RD, 0, 1, 0 },
		{ "a Unix stream read", AF_UNIX, SOCK_STREAM, CONNECTED, RECEIVES, SHUT_RD, 0, 0, 0 },
		{ "a Unix stream written", AF_UNIX, SOCK_STREAM, CONNECTED, SENDS, SHUT_WR, 0, -1, EPIPE },
		{ "a Unix stream watched", AF_UNIX, SOCK_STREAM, CONNECTED, WATCHES, SHUT_RDWR, 0, 1, 0 },
		{ "a Unix listener", AF_UNIX, SOCK_STREAM, LISTENING, ACCEPTS, SHUT_RD, 0, -1, EINVAL },
		{ "a Unix listener polled", AF_UNIX, SOCK_STREAM, LISTENING, POLLS, SHUT_RDWR, 0, 1, 0 },
		{ "a Unix datagram socket", AF_UNIX, SOCK_DGRAM, ALONE, RECEIVES, SHUT_RD, 0, 0, 0 },
		{ "a Unix datagram socket not used yet", AF_UNIX, SOCK_DGRAM, UNUSED, RECEIVES, SHUT_RD, 0, 0, 0 },
		{ "a Unix datagram pair polled", AF_UNIX, SOCK_DGRAM, CONNECTED, POLLS, SHUT_RD, 0, 1, 0 },
		{ "a Unix packet pair", AF_UNIX, SOCK_SEQPACKET, CONNECTED, RECEIVES, SHUT_RD, 0, 0, 0 },
	};
	for (size_t i = 0; i < sizeof cases / sizeof *cases; i++) {
		struct timeval limit = { .tv_sec = 2 };
		int other = -1, fd = make_socket(cases[i].family, cases[i].type, cases[i].made, &other), status = -1;
		struct waiter thread_waits = { .fd = fd, .how = cases[i].how }, child_waits = thread_waits;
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
 * those that read find the end, and those that send fail, with nothing to send
 * too. A receive of datagrams that does not wait is told of none instead (or
 * one that takes them until there are none would never end). */
static void check_calls_on_shut_sockets(void)
{
	static const struct {
		const char *name;
		int family, type;
		enum made made;
		/* What a receive that does not wait gives, but for the end. */
		int error;
	} cases[] = {
		{ "a TCP connection", AF_INET, SOCK_STREAM, CONNECTED, 0 },
		{ "a UDP socket", AF_INET, SOCK_DGRAM, ALONE, EAGAIN },
		{ "a UDP socket with a peer", AF_INET, SOCK_DGRAM, CONNECTED, EAGAIN },
		{ "a UDP socket not used yet", AF_INET, SOCK_DGRAM, UNUSED, EAGAIN },
		{ "a Unix stream", AF_UNIX, SOCK_STREAM, CONNECTED, 0 },
		{ "a Unix datagram socket", AF_UNIX, SOCK_DGRAM, ALONE, EAGAIN },
		{ "a Unix datagram pair", AF_UNIX, SOCK_DGRAM, CONNECTED, EAGAIN },
		{ "a Unix datagram socket not used yet", AF_UNIX, SOCK_DGRAM, UNUSED, EAGAIN },
		{ "a Unix packet pair", AF_UNIX, SOCK_SEQPACKET, CONNECTED, 0 },
	};
	for (size_t i = 0; i < 2 * (sizeof cases / sizeof *cases); i++) {
		const int made = cases[i / 2].made, by_another = i % 2;
		/* One not used yet is each process's own, on Veda. */
		if (made == UNUSED && by_another)
			continue;
		struct timeval limit = { .tv_sec = 2 };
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

/* Waits with a mask of their own (ppoll, pselect, epoll_pwait), as programs
 * wait for a signal they otherwise block: one that was pending ends the
 * wait, its handler running once with that mask, and the program's own mask
 * comes back. What is ready comes before the signal, which then waits on. */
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
	const struct timespec at_once = { 0 }, long_enough = { .tv_sec = 2 };
	struct sigaction sa = { .sa_handler = on_let_in }, old_action;
	sigset_t usr2, none, old;
	int fds[2], ep = epoll_create1(EPOLL_CLOEXEC);
	if (ep < 0 || pipe2(fds, O_CLOEXEC)) {
		CHECK("a pipe and an epoll to wait for", 0, "none");
		return;
	}
	struct pollfd in = { .fd = fds[0], .events = POLLIN };
	struct epoll_event ev = { .events = EPOLLIN };
	epoll_ctl(ep, EPOLL_CTL_ADD, fds[0], &ev);
	sigemptyset(&none);
	sigemptyset(&usr2);
	sigaddset(&usr2, SIGUSR2);
	sigaction(SIGUSR2, &sa, &old_action);
	sigprocmask(SIG_BLOCK, &usr2, &old);

	static const char *const names[] = { "ppoll", "ppoll on a pipe", "ppoll that does not wait", "pselect",
					     "epoll_pwait" };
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

/* Starts `program child MODE ARG` with its output on a pipe, and `given`
   as its descriptor 3 unless it is -1; returns what it wrote and stores its
   wait status. */
static int spawn_child_given(const char *mode, const char *arg, int given, char *out, size_t cap, int *status)
{
	int p[2];
	if (pipe(p))
		return -1;
	posix_spawn_file_actions_t fa;
	posix_spawn_file_actions_init(&fa);
	posix_spawn_file_actions_adddup2(&fa, p[1], 1);
	posix_spawn_file_actions_addclose(&fa, p[0]);
	if (given >= 0)
		posix_spawn_file_actions_adddup2(&fa, given, 3);
	char *argv[] = { "posix", "child", (char *)mode, (char *)arg, 0 };
	char *envp[] = { "VEDA_TEST=from-parent", 0 };
	pid_t pid;
	int r = posix_spawn(&pid, program, &fa, 0, argv, envp);
	posix_spawn_file_actions_destroy(&fa);
	close(p[1]);
	if (r) {
		close(p[0]);
		errno = r;
		return -1;
	}
	size_t n = 0;
	ssize_t got;
	while (n + 1 < cap && (got = read(p[0], out + n, cap - 1 - n)) > 0)
		n += got;
	out[n] = 0;
	close(p[0]);
	return waitpid(pid, status, 0) == pid ? 0 : -1;
}

/* Starts `program child MODE ARG` with its output on a pipe; returns what it
   wrote and stores its wait status. */
static int spawn_child_with(const char *mode, const char *arg, char *out, size_t cap, int *status)
{
	return spawn_child_given(mode, arg, -1, out, cap, status);
}

/* Runs `posix child MODE` with its standard output in OUT: 0, or -1. */
static int spawn_child(const char *mode, char *out, size_t cap, int *status)
{
	return spawn_child_with(mode, 0, out, cap, status);
}

/* Memory that was given, as a memory file (veda_memory_file_create): what
 * the models service hands an engine for a model that is part of the
 * system's image. It is the memory itself, as long as it is said to be; a
 * descriptor of a handle that only reads never writes it, and goes to a
 * program that is started as any memory file's does. */
static void check_given_memory(void)
{
	const size_t len = 2 * VEDA_PAGE_SIZE, size = VEDA_PAGE_SIZE + 5;
	veda_handle_t vmo = VEDA_INVALID_HANDLE, reads = VEDA_INVALID_HANDLE, event = VEDA_INVALID_HANDLE,
		      deaf = VEDA_INVALID_HANDLE, single = VEDA_INVALID_HANDLE;
	const uint32_t to_read = VEDA_RIGHT_TRANSFER | VEDA_RIGHT_READ | VEDA_RIGHT_MAP | VEDA_RIGHT_GET_INFO;
	void *mapped = 0;
	if (veda_vmo_create(len, &vmo) != 0 || veda_vmo_map(vmo, 0, len, VEDA_MAP_READ | VEDA_MAP_WRITE, &mapped) != 0 ||
	    veda_duplicate(vmo, to_read | VEDA_RIGHT_DUPLICATE | VEDA_RIGHT_WAIT, &reads) != 0 ||
	    veda_duplicate(vmo, to_read | VEDA_RIGHT_DUPLICATE, &deaf) != 0 ||
	    veda_duplicate(vmo, to_read | VEDA_RIGHT_WAIT, &single) != 0) {
		CHECK("memory to make a file of", 0, "a memory object");
		return;
	}
	char *memory = mapped;
	strcpy(memory + VEDA_PAGE_SIZE, "here");
	int fd = -1;
	int made = veda_memory_file_create(vmo, size, &fd);
	struct stat st = { 0 };
	char back[8] = { 0 };
	CHECK("a memory file of memory that was given",
	      made == 0 && fstat(fd, &st) == 0 && st.st_size == (off_t)size && fcntl(fd, F_GETFD) == FD_CLOEXEC &&
		      pread(fd, back, sizeof back, VEDA_PAGE_SIZE) == 5 && !strcmp(back, "here"),
	      "%d: size %lld, read \"%s\"", made, (long long)st.st_size, back);
	CHECK("it is the memory, not a copy",
	      pwrite(fd, "HERE", 4, VEDA_PAGE_SIZE) == 4 && !strcmp(memory + VEDA_PAGE_SIZE, "HERE"),
	      "the memory has \"%s\"", memory + VEDA_PAGE_SIZE);
	int ro = -1;
	made = veda_memory_file_create(reads, size, &ro);
	void *w = MAP_FAILED;
	errno = 0;
	if (made == 0)
		w = mmap(0, len, PROT_READ | PROT_WRITE, MAP_SHARED, ro, 0);
	CHECK("one of a handle that only reads is not written",
	      made == 0 && w == MAP_FAILED && errno == EACCES && pwrite(ro, "x", 1, 0) == -1 && errno == EBADF,
	      "%d: mmap or pwrite: %s", made, strerror(errno));
	/* As an engine reads it: opened anew by the descriptor's name, and
	 * mapped past the file's last byte, to the page's end. */
	char path[32];
	snprintf(path, sizeof path, "/dev/fd/%d", ro);
	int again = open(path, O_RDONLY | O_CLOEXEC);
	char *r = again >= 0 ? mmap(0, len, PROT_READ, MAP_SHARED, again, 0) : MAP_FAILED;
	CHECK("and is opened and mapped as a file is", r != MAP_FAILED && !strcmp(r + VEDA_PAGE_SIZE, "HERE"), "%s: %s",
	      path, strerror(errno));
	/* And by a program that is started with it, as the engine is. */
	char said[64] = { 0 };
	int status = -1, ran = made == 0 ? spawn_child_given("given", 0, ro, said, sizeof said, &status) : -1;
	CHECK("a program that is started reads it", ran == 0 && status == 0 && !strcmp(said, "HERE"),
	      "%d, status %#x: \"%s\"", ran, status, said);
	veda_event_create(&event);
	int none = -1;
	int longer = veda_memory_file_create(vmo, len + 1, &none), other = veda_memory_file_create(event, 1, &none),
	    absent = veda_memory_file_create(VEDA_INVALID_HANDLE, 1, &none), nowhere = veda_memory_file_create(vmo, size, 0);
	CHECK("only of memory, and as much as there is",
	      longer == EINVAL && other == EINVAL && absent == EBADF && nowhere == EFAULT && none == -1,
	      "%d, %d, %d, %d", longer, other, absent, nowhere);
	/* A program would start without a descriptor of a handle that cannot be
	 * waited for; and the descriptor has a duplicate of the one given. */
	int unheard = veda_memory_file_create(deaf, size, &none), alone = veda_memory_file_create(single, size, &none);
	CHECK("and of a handle that can be waited for and duplicated",
	      unheard == EINVAL && alone == EACCES && none == -1, "%d, %d", unheard, alone);
	if (r != MAP_FAILED)
		munmap(r, len);
	close(again);
	close(ro);
	close(fd);
	/* The handles stayed the caller's. */
	CHECK("the handles are still the caller's to close",
	      veda_vmo_unmap(mapped, len) == 0 && veda_close(vmo) == 0 && veda_close(reads) == 0 &&
		      veda_close(deaf) == 0 && veda_close(single) == 0 && veda_close(event) == 0,
	      "veda_close");
}

static void check_processes(void)
{
	char out[4096];
	int status = 0;
	int r = spawn_child("echo", out, sizeof out, &status);
	CHECK("posix_spawn", r == 0, "spawn failed");
	CHECK("child output", !strcmp(out, "child says hello from-parent\n"), "got '%s'", out);
	CHECK("child exit status", WIFEXITED(status) && WEXITSTATUS(status) == 7, "status %#x", status);
	r = spawn_child("abort", out, sizeof out, &status);
	CHECK("child killed by a signal", r == 0 && WIFSIGNALED(status) && WTERMSIG(status) == SIGABRT,
	      "status %#x", status);
	/* A child that waits for its input, ended by its parent's signal: its
	   wait status names that signal. */
	int in[2];
	if (pipe(in) == 0) {
		posix_spawn_file_actions_t fa;
		posix_spawn_file_actions_init(&fa);
		posix_spawn_file_actions_adddup2(&fa, in[0], 0);
		char *argv[] = { "posix", "child", "upper", 0 };
		char *envp[] = { 0 };
		pid_t pid;
		r = posix_spawn(&pid, program, &fa, 0, argv, envp);
		posix_spawn_file_actions_destroy(&fa);
		close(in[0]);
		CHECK("a child to end", r == 0, "posix_spawn returned %d", r);
		if (!r) {
			CHECK("kill", kill(pid, SIGTERM) == 0, "%s", strerror(errno));
			CHECK("child ended by its parent's signal", waitpid(pid, &status, 0) == pid && WIFSIGNALED(status) &&
			      WTERMSIG(status) == SIGTERM, "status %#x", status);
		}
		close(in[1]);
	}
	CHECK("child sees the directory", spawn_child("cwd", out, sizeof out, &status) == 0 &&
	      WEXITSTATUS(status) == 0, "child status %#x: '%s'", status, out);
	FILE *p = popen("missing-program", "r");
	CHECK("popen of a missing shell", p == 0 || pclose(p) != 0, "succeeded");
	CHECK("waitpid without children", waitpid(-1, &status, WNOHANG) < 0 && errno == ECHILD, "no ECHILD");
	char *e = getenv("HOME");
	CHECK("environment", e && *e == '/', "HOME is '%s'", e ? e : "(unset)");
}

/* Reads `len` bytes from `fd`, as many reads as it takes: how many came. */
static size_t read_exactly(int fd, void *buf, size_t len)
{
	size_t got = 0;
	ssize_t n;
	while (got < len && (n = read(fd, (char *)buf + got, len - got)) > 0)
		got += n;
	return got;
}

static int forked_global = 1;
static volatile sig_atomic_t forked_handled;

static void on_forked_usr2(int s)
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

static void *give_back(void *arg)
{
	return arg;
}

/* fork (and vfork, which is fork here): a copy of this process, its memory
   its own (the heap, private and global memory: what either writes after
   the fork, the other does not see), but for shared memory, a memory
   file's even once closed, and memory madvise wipes for it or keeps from
   it; its descriptors the same open files, pipes among them (its end of
   one closing as it ends) and files, whose offset it shares, and copies of
   its own of an eventfd and an epoll instance; its handlers this
   process's, which it may signal. Copies made while another thread
   allocates, whose heap and threads work. */
static void check_fork(void)
{
	fflush(stdout);
	int *heap = malloc(4 * sizeof(int));
	char *private = mmap(0, 1 << 16, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	int *shared = mmap(0, 4096, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0);
	int memfd = memfd_create("fork", MFD_CLOEXEC);
	int *file = memfd >= 0 && ftruncate(memfd, 4096) == 0 ?
			    mmap(0, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, memfd, 0) :
			    MAP_FAILED;
	if (memfd >= 0)
		close(memfd);
	int to_parent[2], to_child[2];
	if (!heap || private == MAP_FAILED || shared == MAP_FAILED || file == MAP_FAILED || pipe(to_parent) ||
	    pipe(to_child)) {
		CHECK("fork", 0, "no memory or pipes to fork with");
		return;
	}
	heap[0] = 11;
	private[0] = 12;
	private[(1 << 16) - 1] = 15;
	shared[0] = 13;
	file[0] = 16;
	forked_global = 14;
	pid_t me = getpid();
	pid_t pid = fork();
	if (pid == 0) {
		close(to_parent[0]);
		close(to_child[1]);
		int saw[8] = { getppid() == me, getpid() != me && getpid() > 0, heap[0], private[0], shared[0],
			       forked_global, private[(1 << 16) - 1], file[0] };
		/* Its writes are its own, but for the shared memory's. */
		heap[0] = 21;
		private[0] = 22;
		shared[0] = 23;
		forked_global = 24;
		file[0] = 26;
		char go;
		if (write(to_parent[1], saw, sizeof saw) != sizeof saw || read(to_child[0], &go, 1) != 1)
			_exit(1);
		/* What the parent wrote since is the parent's. */
		int after[4] = { heap[0], private[0], shared[0], forked_global };
		_exit(write(to_parent[1], after, sizeof after) == sizeof after ? 5 : 1);
	}
	close(to_parent[1]);
	close(to_child[0]);
	int saw[8] = { 0 };
	size_t got = pid > 0 ? read_exactly(to_parent[0], saw, sizeof saw) : 0;
	CHECK("fork", got == sizeof saw && saw[0] && saw[1], "pid %d, %zu bytes, parent %d, own id %d", pid, got,
	      saw[0], saw[1]);
	CHECK("the copy has the memory as it was", saw[2] == 11 && saw[3] == 12 && saw[4] == 13 && saw[5] == 14 &&
	      saw[6] == 15 && saw[7] == 16, "%d %d %d %d %d %d", saw[2], saw[3], saw[4], saw[5], saw[6], saw[7]);
	CHECK("the copy's writes are its own", heap[0] == 11 && private[0] == 12 && forked_global == 14, "%d %d %d",
	      heap[0], private[0], forked_global);
	CHECK("shared memory is the copy's too", shared[0] == 23 && file[0] == 26, "%d %d", shared[0], file[0]);
	heap[0] = 31;
	private[0] = 32;
	shared[0] = 33;
	forked_global = 34;
	int after[4] = { 0 };
	got = write(to_child[1], "g", 1) == 1 ? read_exactly(to_parent[0], after, sizeof after) : 0;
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
	munmap(file, 4096);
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
	char text[8] = { 0 };
	int wrote = waited == pid && write(fd, "def", 3) == 3 && pread(fd, text, 6, 0) == 6;
	CHECK("a file's offset is shared with the copy", wrote && WIFEXITED(status) && WEXITSTATUS(status) == 0 &&
	      !strcmp(text, "abcdef"), "status %#x, '%s'", status, text);
	if (fd >= 0) {
		close(fd);
		unlink(path);
	}

	/* An eventfd and an epoll instance, which are the copy's own: the
	   eventfd's count as it was, an epoll instance that watches what this
	   one does. */
	int ev = eventfd(5, 0);
	int ep = epoll_create1(0);
	int ready[2];
	struct epoll_event watch = { .events = EPOLLIN, .data.u64 = 77 };
	if (ev < 0 || ep < 0 || pipe(ready) || epoll_ctl(ep, EPOLL_CTL_ADD, ready[0], &watch)) {
		CHECK("an eventfd and an epoll instance in the copy", 0, "could not make them");
	} else {
		pid = fork();
		if (pid == 0) {
			uint64_t count = 0;
			struct epoll_event e = { 0 };
			int counted = read(ev, &count, sizeof count) == sizeof count && count == 5;
			int watched = epoll_wait(ep, &e, 1, 10000) == 1 && e.data.u64 == 77;
			_exit(counted && watched ? 0 : counted ? 2 : 3);
		}
		/* What the copy waits for. */
		int sent = write(ready[1], "x", 1) == 1;
		status = -1;
		waited = pid > 0 ? waitpid(pid, &status, 0) : -1;
		uint64_t count = 0;
		int mine = read(ev, &count, sizeof count) == sizeof count && count == 5;
		CHECK("an eventfd and an epoll instance in the copy", sent && waited == pid && WIFEXITED(status) &&
		      WEXITSTATUS(status) == 0 && mine, "status %#x, this one's count %llu", status,
		      (unsigned long long)count);
		close(ready[0]);
		close(ready[1]);
	}
	if (ev >= 0)
		close(ev);
	if (ep >= 0)
		close(ep);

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
	   mapped there, but where the advice was taken back (MADV_DOFORK). */
	char *kept = mmap(0, 2 * 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	if (kept != MAP_FAILED) {
		kept[0] = 44;
		kept[4096] = 45;
		int advised = !madvise(kept, 2 * 4096, MADV_DONTFORK) && !madvise(kept + 4096, 4096, MADV_DOFORK);
		pid = fork();
		if (pid == 0) {
			int unmapped = mprotect(kept, 4096, PROT_READ) < 0 && errno == ENOMEM;
			_exit(!unmapped ? 1 : kept[4096] != 45 ? 2 : 0);
		}
		status = -1;
		waited = pid > 0 ? waitpid(pid, &status, 0) : -1;
		int code = waited == pid && WIFEXITED(status) ? WEXITSTATUS(status) : -1;
		CHECK("memory kept from the copy", advised && code == 0 && kept[0] == 44,
		      "advised %d, the copy's code %d, this one's byte %d", advised, code, kept[0]);
		munmap(kept, 2 * 4096);
	}

	/* Handlers are the copy's too, and it may signal its parent. */
	signal(SIGUSR2, on_forked_usr2);
	forked_handled = 0;
	sigset_t usr1, old;
	sigemptyset(&usr1);
	sigaddset(&usr1, SIGUSR1);
	sigprocmask(SIG_BLOCK, &usr1, &old);
	pid = fork();
	if (pid == 0) {
		raise(SIGUSR2);
		_exit(!forked_handled ? 9 : kill(getppid(), SIGUSR1) == 0 ? 8 : 10);
	}
	struct timespec ten = { 10, 0 };
	int signalled = pid > 0 && sigtimedwait(&usr1, 0, &ten) == SIGUSR1;
	status = -1;
	waited = pid > 0 ? waitpid(pid, &status, 0) : -1;
	sigprocmask(SIG_SETMASK, &old, 0);
	signal(SIGUSR2, SIG_DFL);
	CHECK("the copy has the handlers, and signals its parent", signalled && waited == pid && WIFEXITED(status) &&
	      WEXITSTATUS(status) == 8, "signalled %d, status %#x", signalled, status);

	/* vfork: a copy too, which may only _exit. */
	pid = vfork();
	if (pid == 0)
		_exit(getppid() == me ? 3 : 4);
	status = -1;
	waited = pid > 0 ? waitpid(pid, &status, 0) : -1;
	CHECK("vfork", waited == pid && WIFEXITED(status) && WEXITSTATUS(status) == 3, "pid %d status %#x", pid,
	      status);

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
			int ok = p && !pthread_create(&t, 0, give_back, p) && !pthread_join(t, 0);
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
}

/* The VFS counts what a program's children hold as the program's own: a
   file a child has of its parent's is a copy of the parent's connection
   to it, among the connections the program may have, of which copies
   never take the last quarter. A parent's children hold more copies of
   its files than a program had connections in all before (255), and once
   they hold all the copies they may, fork fails (EMFILE) rather than
   open: the parent opens a hundred files more. */
static void check_children_holding_files(void)
{
	enum { FILES = 16, MOST = 100, MORE = 100 };
	char paths[FILES][24];
	int fds[FILES], opened = 0, release[2] = { -1, -1 };
	for (; opened < FILES; opened++) {
		snprintf(paths[opened], sizeof paths[opened], "held-%d-XXXXXX", opened);
		if ((fds[opened] = mkstemp(paths[opened])) < 0)
			break;
	}
	if (opened < FILES || pipe(release)) {
		CHECK("a parent whose children hold its files opens files", 0, "%d of %d files open", opened, FILES);
	} else {
		fflush(stdout);
		pid_t children[MOST];
		int made = 0, refused = 0;
		while (made < MOST) {
			pid_t pid = fork();
			if (pid == 0) {
				/* It holds the files until the parent closes the pipe. */
				char c;
				close(release[1]);
				_exit(read(release[0], &c, 1) == 0 ? 0 : 1);
			}
			if (pid < 0) {
				refused = errno;
				break;
			}
			children[made++] = pid;
		}
		if (made < MOST)
			printf("# fork failed once %d children held %d copies of their parent's files\n", made,
			       made * FILES);
		int others[MORE], more = 0;
		while (more < MORE && (others[more] = open(paths[0], O_RDONLY)) >= 0)
			more++;
		CHECK("a parent whose children hold its files opens files", made * FILES > 255 && more == MORE,
		      "%d children holding %d copies, %d of %d files opened then", made, made * FILES, more, MORE);
		CHECK("copies of files stop fork, not open", made == MOST || refused == EMFILE,
		      "fork failed after %d children (errno %d)", made, refused);
		for (int i = 0; i < more; i++)
			close(others[i]);
		close(release[1]);
		int ended = 0;
		for (int i = 0; i < made; i++) {
			int status = -1;
			ended += waitpid(children[i], &status, 0) == children[i] && WIFEXITED(status) &&
				 WEXITSTATUS(status) == 0;
		}
		CHECK("children holding their parent's files end", ended == made, "%d of %d", ended, made);
		close(release[0]);
	}
	for (int i = 0; i < opened; i++) {
		close(fds[i]);
		unlink(paths[i]);
	}
}

/* Memory classes (<veda/memory.h>): what the system ends first when
 * memory runs out. A process moves only towards the most expendable, as
 * a child of its moves itself; a child that ended by itself was not ended
 * for memory, which its parent asks before waiting for it; and this
 * process, an application's as systest is, moves on, and not back. Last:
 * what it starts after stays expendable. */
static void check_memory_classes(void)
{
	CHECK("an unknown memory class", veda_process_set_memory_class(7) == EINVAL, "accepted");
	CHECK("not back to the system's class", veda_process_set_memory_class(VEDA_MEMORY_SYSTEM) == EACCES,
	      "accepted");
	CHECK("an application's class, as its own", veda_process_set_memory_class(VEDA_MEMORY_APPLICATION) == 0,
	      "refused");
	char *argv[] = { "posix", "child", "expendable", 0 };
	char *envp[] = { 0 };
	pid_t pid;
	int r = posix_spawn(&pid, program, 0, 0, argv, envp);
	CHECK("a child to move", r == 0, "posix_spawn returned %d", r);
	if (r)
		return;
	siginfo_t info = { 0 };
	r = waitid(P_PID, pid, &info, WEXITED | WNOWAIT);
	int ended = -1;
	int asked = veda_child_ended_for_memory(pid, &ended);
	CHECK("a child that moved itself, and ended by itself", !r && info.si_code == CLD_EXITED && !info.si_status &&
	      !asked && !ended, "waitid %d (code %d, status %d), asked %d, ended %d", r, info.si_code, info.si_status,
	      asked, ended);
	int status;
	waitpid(pid, &status, 0);
	CHECK("a child waited for is no child to ask of", veda_child_ended_for_memory(pid, &ended) == ECHILD,
	      "it is");
	CHECK("to the expendable class", veda_process_set_memory_class(VEDA_MEMORY_EXPENDABLE) == 0, "refused");
	CHECK("and not back", veda_process_set_memory_class(VEDA_MEMORY_APPLICATION) == EACCES, "accepted");
}

/* Veda's own interfaces (<veda/ipc.h>): the program's startup handles,
 * and objects of its own. */
static void check_veda_interfaces(void)
{
	veda_handle_t h = VEDA_INVALID_HANDLE;
	/* systest starts it with descriptors and the registry only. */
	int r = veda_startup_handle(VEDA_ROLE_USER, &h);
	CHECK("no startup handle of an application's role", r == -VEDA_ENOT_FOUND, "returned %d (handle %u)", r, h);
	r = veda_startup_handle(16, &h);
	CHECK("the layer's startup handles stay its own", r == -VEDA_EINVALID_ARGS, "returned %d", r);
	veda_handle_t event;
	r = veda_event_create(&event);
	CHECK("event", r == 0, "returned %d", r);
	if (r == 0) {
		struct veda_wait_item item = { .handle = event, .signals = VEDA_SIGNALED };
		r = veda_wait(&item, 1, 0);
		CHECK("an event not signalled yet", r == 0, "wait returned %d", r);
		veda_object_signal(event, 0, VEDA_SIGNALED);
		r = veda_wait(&item, 1, 0);
		CHECK("a signalled event", r == 1 && (item.observed & VEDA_SIGNALED), "wait returned %d, observed %#x", r,
		      item.observed);
		veda_close(event);
	}
}

/* An IPv4 socket address. */
static struct sockaddr_in ipv4(in_addr_t addr, int port)
{
	return (struct sockaddr_in){ .sin_family = AF_INET, .sin_port = htons(port), .sin_addr.s_addr = addr };
}

/* TCP and UDP on the loopback interface, names, and, when systest names
 * them, the host machine's servers: a web server that answers GET /hello
 * with "hello from the host", and a UDP echo. */
static void check_network(const char *host, int tcp_port, int udp_port)
{
	int one = 1;
	char buf[256] = { 0 };
	struct sockaddr_in addr = ipv4(htonl(INADDR_LOOPBACK), 0);
	socklen_t len = sizeof addr;
	int server = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
	CHECK("socket", server >= 0 && setsockopt(server, SOL_SOCKET, SO_REUSEADDR, &one, sizeof one) == 0,
	      "socket %d", server);
	CHECK("bind and listen",
	      bind(server, (struct sockaddr *)&addr, sizeof addr) == 0 && listen(server, 4) == 0 &&
		      getsockname(server, (struct sockaddr *)&addr, &len) == 0 && addr.sin_port != 0,
	      "port %d", ntohs(addr.sin_port));
	/* A connection made without waiting: in progress, then writable. */
	int client = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0);
	int r = connect(client, (struct sockaddr *)&addr, sizeof addr);
	CHECK("connect without waiting", r == 0 || errno == EINPROGRESS, "connect returned %d", r);
	struct pollfd pfd = { .fd = client, .events = POLLOUT };
	int err = -1;
	socklen_t errlen = sizeof err;
	CHECK("poll for the connection",
	      poll(&pfd, 1, 5000) == 1 && (pfd.revents & POLLOUT) &&
		      getsockopt(client, SOL_SOCKET, SO_ERROR, &err, &errlen) == 0 && err == 0,
	      "revents %#x, error %d", pfd.revents, err);
	struct sockaddr_in peer, mine;
	socklen_t peerlen = sizeof peer, minelen = sizeof mine;
	int conn = accept4(server, (struct sockaddr *)&peer, &peerlen, SOCK_CLOEXEC);
	CHECK("accept", conn >= 0 && getsockname(client, (struct sockaddr *)&mine, &minelen) == 0 &&
	      peer.sin_port == mine.sin_port && peer.sin_addr.s_addr == htonl(INADDR_LOOPBACK),
	      "connection %d from port %d", conn, ntohs(peer.sin_port));
	CHECK("TCP_NODELAY", setsockopt(conn, IPPROTO_TCP, TCP_NODELAY, &one, sizeof one) == 0, "refused");
	/* Both ways, through poll and the message calls. */
	const char hello[] = "hello, network";
	CHECK("send", send(client, hello, sizeof hello, MSG_NOSIGNAL) == sizeof hello, "short send");
	pfd = (struct pollfd){ .fd = conn, .events = POLLIN };
	int pending = 0;
	CHECK("poll for data", poll(&pfd, 1, 5000) == 1 && (pfd.revents & POLLIN) &&
	      ioctl(conn, FIONREAD, &pending) == 0 && pending == sizeof hello, "revents %#x, %d bytes",
	      pfd.revents, pending);
	CHECK("recv", recv(conn, buf, sizeof buf, 0) == sizeof hello && !strcmp(buf, hello), "got '%s'", buf);
	struct iovec iov[2] = { { "back", 4 }, { " again", 6 } };
	struct msghdr mh = { .msg_iov = iov, .msg_iovlen = 2 };
	CHECK("sendmsg", sendmsg(conn, &mh, 0) == 10, "short sendmsg");
	pfd = (struct pollfd){ .fd = client, .events = POLLIN };
	memset(buf, 0, sizeof buf);
	CHECK("read", poll(&pfd, 1, 5000) == 1 && read(client, buf, sizeof buf) == 10 && !strcmp(buf, "back again"),
	      "got '%s'", buf);
	CHECK("nothing more without waiting", recv(client, buf, sizeof buf, MSG_DONTWAIT) < 0 && errno == EAGAIN,
	      "a read did not fail");
	/* The end of the stream. */
	CHECK("shutdown", shutdown(client, SHUT_WR) == 0, "failed");
	CHECK("end of stream", recv(conn, buf, sizeof buf, 0) == 0, "no end");
	close(conn);
	close(client);
	/* A port nobody listens on refuses. */
	close(server);
	int refused = socket(AF_INET, SOCK_STREAM, 0);
	CHECK("connection refused", connect(refused, (struct sockaddr *)&addr, sizeof addr) < 0 && errno == ECONNREFUSED,
	      "connected");
	close(refused);

	/* Datagrams. */
	int u1 = socket(AF_INET, SOCK_DGRAM, 0), u2 = socket(AF_INET, SOCK_DGRAM | SOCK_CLOEXEC, 0);
	struct sockaddr_in a1 = ipv4(htonl(INADDR_LOOPBACK), 0), a2 = a1, from;
	socklen_t l1 = sizeof a1, l2 = sizeof a2, fromlen = sizeof from;
	CHECK("bind datagram sockets",
	      bind(u1, (struct sockaddr *)&a1, sizeof a1) == 0 && bind(u2, (struct sockaddr *)&a2, sizeof a2) == 0 &&
		      getsockname(u1, (struct sockaddr *)&a1, &l1) == 0 && getsockname(u2, (struct sockaddr *)&a2, &l2) == 0,
	      "ports %d %d", ntohs(a1.sin_port), ntohs(a2.sin_port));
	CHECK("sendto", sendto(u1, "datagram", 8, 0, (struct sockaddr *)&a2, sizeof a2) == 8, "short sendto");
	memset(buf, 0, sizeof buf);
	r = recvfrom(u2, buf, sizeof buf, 0, (struct sockaddr *)&from, &fromlen);
	CHECK("recvfrom", r == 8 && !strcmp(buf, "datagram") && from.sin_port == a1.sin_port &&
	      fromlen == sizeof from, "got %d bytes '%s' from port %d", r, buf, ntohs(from.sin_port));
	/* A datagram cut short says so. */
	CHECK("sendto", sendto(u2, "a longer datagram", 17, 0, (struct sockaddr *)&a1, sizeof a1) == 17, "short");
	char small[4];
	struct iovec piece = { small, sizeof small };
	struct msghdr m2 = { .msg_name = &from, .msg_namelen = sizeof from, .msg_iov = &piece, .msg_iovlen = 1 };
	r = recvmsg(u1, &m2, 0);
	CHECK("recvmsg of a longer datagram", r == 4 && (m2.msg_flags & MSG_TRUNC) && !memcmp(small, "a lo", 4) &&
	      from.sin_port == a2.sin_port, "got %d, flags %#x", r, m2.msg_flags);
	close(u1);
	close(u2);

	/* Names. */
	struct addrinfo hints = { .ai_socktype = SOCK_STREAM }, *res = 0;
	int gai = getaddrinfo("localhost", "80", &hints, &res);
	struct sockaddr_in *first = res ? (struct sockaddr_in *)res->ai_addr : 0;
	CHECK("getaddrinfo", gai == 0 && first && res->ai_family == AF_INET &&
	      first->sin_addr.s_addr == htonl(INADDR_LOOPBACK) && ntohs(first->sin_port) == 80, "%s", gai_strerror(gai));
	if (res)
		freeaddrinfo(res);
	res = 0;
	gai = getaddrinfo("no such host", 0, &hints, &res);
	CHECK("getaddrinfo of no name", gai == EAI_NONAME, "%s", gai_strerror(gai));
	if (res)
		freeaddrinfo(res);
	char name[64];
	struct sockaddr_in lo = ipv4(htonl(INADDR_LOOPBACK), 0);
	CHECK("getnameinfo", getnameinfo((struct sockaddr *)&lo, sizeof lo, name, sizeof name, 0, 0, NI_NUMERICHOST) == 0 &&
	      !strcmp(name, "127.0.0.1"), "got '%s'", name);

	/* The host machine's servers. */
	if (!host) {
		printf("# the host: no servers were named\n");
		return;
	}
	struct sockaddr_in web = ipv4(inet_addr(host), tcp_port), echo = ipv4(inet_addr(host), udp_port);
	/* The network comes up after the system starts (its card is the
	   driver VM's): until it does, a connection fails at once. */
	int s = -1;
	for (int i = 0; i < 240; i++) {
		s = socket(AF_INET, SOCK_STREAM, 0);
		if (connect(s, (struct sockaddr *)&web, sizeof web) == 0)
			break;
		int down = errno == ENETDOWN || errno == ENETUNREACH || errno == EHOSTUNREACH;
		close(s);
		s = -1;
		if (!down)
			break;
		usleep(250000);
	}
	CHECK("connect to the host", s >= 0, "%s:%d", host, tcp_port);
	if (s < 0)
		return;
	char request[128];
	int n = snprintf(request, sizeof request, "GET /hello HTTP/1.1\r\nHost: %s\r\nConnection: close\r\n\r\n", host);
	CHECK("request to the host", write(s, request, n) == n, "short write");
	char response[1024] = { 0 };
	size_t got = 0;
	ssize_t k;
	while (got + 1 < sizeof response && (k = read(s, response + got, sizeof response - 1 - got)) > 0)
		got += k;
	CHECK("the host's answer", !strncmp(response, "HTTP/1.1 200 OK", 15) && strstr(response, "\r\n\r\nhello from the host\n"),
	      "got '%s'", response);
	close(s);
	int u = socket(AF_INET, SOCK_DGRAM, 0);
	struct timeval tv = { .tv_sec = 2 };
	setsockopt(u, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof tv);
	r = -1;
	/* A datagram may be lost: a few tries. */
	for (int i = 0; i < 5 && r < 0; i++) {
		sendto(u, "echo from C", 11, 0, (struct sockaddr *)&echo, sizeof echo);
		fromlen = sizeof from;
		r = recvfrom(u, buf, sizeof buf, 0, (struct sockaddr *)&from, &fromlen);
	}
	CHECK("the host's echo", r == 11 && !memcmp(buf, "echo from C", 11) && from.sin_addr.s_addr == echo.sin_addr.s_addr &&
	      from.sin_port == echo.sin_port, "got %d bytes", r);
	close(u);
}

/* A TCP socket has its port from `bind` on, as on Linux: `getsockname` says
 * it, no other socket binds it meanwhile, and the socket listens there, or
 * connects from it; closed, a bound socket's port and a listener's are free
 * at once. */
static void check_tcp_binding(void)
{
	struct sockaddr_in at = ipv4(htonl(INADDR_LOOPBACK), 0), got, from = at, peer;
	socklen_t len = sizeof at;
	int bound = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
	CHECK("bind a TCP socket",
	      bind(bound, (struct sockaddr *)&at, sizeof at) == 0 && getsockname(bound, (struct sockaddr *)&at, &len) == 0 &&
		      at.sin_port != 0,
	      "port %d", ntohs(at.sin_port));
	int other = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
	CHECK("binding a port bound", bind(other, (struct sockaddr *)&at, sizeof at) < 0 && errno == EADDRINUSE,
	      "bound");
	CHECK("binding again", bind(bound, (struct sockaddr *)&at, sizeof at) < 0 && errno == EINVAL, "bound");
	len = sizeof got;
	CHECK("listen where bound",
	      listen(bound, 4) == 0 && getsockname(bound, (struct sockaddr *)&got, &len) == 0 && got.sin_port == at.sin_port,
	      "port %d", ntohs(got.sin_port));
	CHECK("binding a port listened on", bind(other, (struct sockaddr *)&at, sizeof at) < 0 && errno == EADDRINUSE,
	      "bound");
	int client = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0), conn = -1;
	socklen_t fromlen = sizeof from, peerlen = sizeof peer;
	int connected = bind(client, (struct sockaddr *)&from, sizeof from) == 0 &&
			getsockname(client, (struct sockaddr *)&from, &fromlen) == 0 &&
			connect(client, (struct sockaddr *)&at, sizeof at) == 0 &&
			(conn = accept4(bound, (struct sockaddr *)&peer, &peerlen, SOCK_CLOEXEC)) >= 0;
	CHECK("connect from where bound", connected && from.sin_port != 0 && peer.sin_port == from.sin_port,
	      "bound to port %d, seen from %d", ntohs(from.sin_port), ntohs(peer.sin_port));
	close(conn);
	close(client);
	close(bound);
	CHECK("a listener's port freed", bind(other, (struct sockaddr *)&at, sizeof at) == 0, "errno %d", errno);
	close(other);
	int again = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
	CHECK("a bound socket's port freed", bind(again, (struct sockaddr *)&at, sizeof at) == 0, "errno %d", errno);
	close(again);
}

/* The nice value is the process's, which the programs it starts inherit,
 * and below 0 only as far as the process may run above normal (an
 * application not at all); the threads run on every processor, and an
 * affinity that leaves some out cannot be had. */
static void check_scheduling(void)
{
	errno = 0;
	int was = getpriority(PRIO_PROCESS, 0);
	CHECK("the nice value at start", was == 0 && errno == 0, "%d (%s)", was, strerror(errno));
	CHECK("nice", nice(5) == 5 && getpriority(PRIO_PROCESS, getpid()) == 5, "%s", strerror(errno));
	int favoured = setpriority(PRIO_PROCESS, 0, -1) == 0;
	int now = getpriority(PRIO_PROCESS, 0);
	CHECK("favoured above normal, or refused", favoured ? now == -1 : errno == EACCES && now == 5, "%d (%s)", now,
	      strerror(errno));
	CHECK("another process's nice value", setpriority(PRIO_PROCESS, 1, 0) < 0 && errno == ESRCH, "%s",
	      strerror(errno));
	setpriority(PRIO_PROCESS, 0, 5);
	char *argv[] = { program, "child", "nice", 0 };
	pid_t pid;
	int status = 0;
	int ran = posix_spawn(&pid, program, 0, 0, argv, environ) == 0 && waitpid(pid, &status, 0) == pid;
	CHECK("a child's nice value is its parent's", ran && WIFEXITED(status) && WEXITSTATUS(status) == 25,
	      "status %#x", status);
	CHECK("back to normal", setpriority(PRIO_PROCESS, 0, 0) == 0 && getpriority(PRIO_PROCESS, 0) == 0, "%s",
	      strerror(errno));

	cpu_set_t all, some;
	long processors = sysconf(_SC_NPROCESSORS_ONLN);
	CHECK("the threads' processors",
	      sched_getaffinity(0, sizeof all, &all) == 0 && CPU_COUNT(&all) == processors, "%d of %ld",
	      CPU_COUNT(&all), processors);
	CHECK("an affinity of every processor", sched_setaffinity(0, sizeof all, &all) == 0, "%s", strerror(errno));
	CPU_ZERO(&some);
	CPU_SET(0, &some);
	int restricted = sched_setaffinity(0, sizeof some, &some);
	CHECK("an affinity that leaves processors out",
	      processors == 1 ? restricted == 0 : restricted < 0 && errno == EOPNOTSUPP, "%s", strerror(errno));
	CPU_ZERO(&some);
	CHECK("an affinity of no processor", sched_setaffinity(0, sizeof some, &some) < 0 && errno == EINVAL, "%s",
	      strerror(errno));
}

/* Sockets bound to addresses apart share a port, as on Linux: an IPv4
 * socket on 0.0.0.0 and an IPV6_V6ONLY one on ::, each taking what comes to
 * its version's addresses; :: alone is IPv4's addresses too. IPV6_V6ONLY is
 * set before bind. */
static void check_shared_ports(void)
{
	int on = 1;
	struct sockaddr_in any4 = ipv4(htonl(INADDR_ANY), 0);
	socklen_t len = sizeof any4;
	int v4 = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
	CHECK("listen on IPv4's addresses",
	      bind(v4, (struct sockaddr *)&any4, sizeof any4) == 0 &&
		      getsockname(v4, (struct sockaddr *)&any4, &len) == 0 && listen(v4, 4) == 0,
	      "%s", strerror(errno));
	struct sockaddr_in6 any6 = { .sin6_family = AF_INET6, .sin6_port = any4.sin_port, .sin6_addr = IN6ADDR_ANY_INIT };
	int both = socket(AF_INET6, SOCK_STREAM | SOCK_CLOEXEC, 0);
	CHECK(":: is IPv4's addresses too", bind(both, (struct sockaddr *)&any6, sizeof any6) < 0 && errno == EADDRINUSE,
	      "%s", strerror(errno));
	int v6 = socket(AF_INET6, SOCK_STREAM | SOCK_CLOEXEC, 0);
	CHECK("listen on IPv6's addresses, on the same port",
	      setsockopt(v6, IPPROTO_IPV6, IPV6_V6ONLY, &on, sizeof on) == 0 &&
		      bind(v6, (struct sockaddr *)&any6, sizeof any6) == 0 && listen(v6, 4) == 0,
	      "%s", strerror(errno));
	CHECK("IPV6_V6ONLY before bind alone",
	      setsockopt(v6, IPPROTO_IPV6, IPV6_V6ONLY, &on, sizeof on) < 0 && errno == EINVAL, "%s", strerror(errno));
	struct sockaddr_in to4 = ipv4(htonl(INADDR_LOOPBACK), ntohs(any4.sin_port));
	struct sockaddr_in6 to6 = { .sin6_family = AF_INET6, .sin6_port = any4.sin_port, .sin6_addr = IN6ADDR_LOOPBACK_INIT };
	int c4 = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0), c6 = socket(AF_INET6, SOCK_STREAM | SOCK_CLOEXEC, 0);
	int a4 = -1, a6 = -1;
	int taken = connect(c4, (struct sockaddr *)&to4, sizeof to4) == 0 &&
		    connect(c6, (struct sockaddr *)&to6, sizeof to6) == 0 &&
		    (a4 = accept4(v4, NULL, NULL, SOCK_CLOEXEC)) >= 0 && (a6 = accept4(v6, NULL, NULL, SOCK_CLOEXEC)) >= 0;
	CHECK("connections to each version's listener", taken, "%s", strerror(errno));
	close(a4);
	close(a6);
	close(c4);
	close(c6);
	close(both);
	close(v6);
	close(v4);

	/* Datagrams alike. */
	char buf[16] = { 0 };
	struct sockaddr_in dgram4 = ipv4(htonl(INADDR_ANY), 0);
	len = sizeof dgram4;
	int u4 = socket(AF_INET, SOCK_DGRAM | SOCK_CLOEXEC, 0), u6 = socket(AF_INET6, SOCK_DGRAM | SOCK_CLOEXEC, 0);
	int sender = socket(AF_INET6, SOCK_DGRAM | SOCK_CLOEXEC, 0);
	struct sockaddr_in6 dgram6 = { .sin6_family = AF_INET6, .sin6_addr = IN6ADDR_ANY_INIT };
	int bound = bind(u4, (struct sockaddr *)&dgram4, sizeof dgram4) == 0 &&
		    getsockname(u4, (struct sockaddr *)&dgram4, &len) == 0 &&
		    setsockopt(u6, IPPROTO_IPV6, IPV6_V6ONLY, &on, sizeof on) == 0 &&
		    (dgram6.sin6_port = dgram4.sin_port, bind(u6, (struct sockaddr *)&dgram6, sizeof dgram6) == 0);
	CHECK("datagram sockets of each version on one port", bound, "%s", strerror(errno));
	/* From a socket of both versions: to 127.0.0.1 through its mapped
	 * address, and to ::1. */
	struct sockaddr_in6 mapped = { .sin6_family = AF_INET6, .sin6_port = dgram4.sin_port };
	inet_pton(AF_INET6, "::ffff:127.0.0.1", &mapped.sin6_addr);
	to6.sin6_port = dgram4.sin_port;
	int sent = sendto(sender, "four", 4, 0, (struct sockaddr *)&mapped, sizeof mapped) == 4 &&
		   sendto(sender, "six", 3, 0, (struct sockaddr *)&to6, sizeof to6) == 3;
	struct timeval second = { .tv_sec = 1 };
	setsockopt(u4, SOL_SOCKET, SO_RCVTIMEO, &second, sizeof second);
	setsockopt(u6, SOL_SOCKET, SO_RCVTIMEO, &second, sizeof second);
	int got4 = recv(u4, buf, sizeof buf, 0) == 4 && !memcmp(buf, "four", 4);
	int got6 = recv(u6, buf, sizeof buf, 0) == 3 && !memcmp(buf, "six", 3);
	CHECK("datagrams to each version's socket", sent && got4 && got6, "sent %d, IPv4 %d, IPv6 %d", sent, got4,
	      got6);
	close(sender);
	close(u6);
	close(u4);
}

/* Writes to an eventfd after a moment, from another thread. */
static void *write_later(void *arg)
{
	usleep(50000);
	uint64_t one = 1;
	if (write(*(int *)arg, &one, 8) != 8)
		return (void *)1;
	return 0;
}

/* Waits up to a second for one event of `ep`: its data, or -1. */
static long long one_event(int ep, uint32_t *events)
{
	struct epoll_event out[4];
	if (epoll_wait(ep, out, 4, 1000) != 1)
		return -1;
	*events = out[0].events;
	return (long long)out[0].data.u64;
}

/* Milliseconds since `t0` (monotonic). */
static long ms_since(const struct timespec *t0)
{
	struct timespec t1;
	clock_gettime(CLOCK_MONOTONIC, &t1);
	return (t1.tv_sec - t0->tv_sec) * 1000 + (t1.tv_nsec - t0->tv_nsec) / 1000000;
}

/* timerfd: disarmed, one-shot, periodic and absolute timers, what
 * timerfd_gettime and timerfd_settime's old value say, poll and epoll
 * waking at an expiration, and a read that waits for one. */
static void check_timerfd(void)
{
	uint64_t n = 0;
	int t = timerfd_create(CLOCK_MONOTONIC, TFD_CLOEXEC | TFD_NONBLOCK);
	CHECK("timerfd_create", t >= 0 && fcntl(t, F_GETFD) == FD_CLOEXEC, "%s", strerror(errno));
	struct itimerspec now = { 0 };
	int disarmed = read(t, &n, 8) < 0 && errno == EAGAIN && timerfd_gettime(t, &now) == 0 &&
		       now.it_value.tv_sec == 0 && now.it_value.tv_nsec == 0;
	CHECK("a disarmed timer", disarmed, "%s", strerror(errno));
	CHECK("a timer is not written to", write(t, &n, 8) < 0 && errno == EINVAL, "%s", strerror(errno));

	/* Once, 30 ms from now. */
	struct itimerspec once = { .it_value = { .tv_nsec = 30000000 } };
	struct timespec t0;
	clock_gettime(CLOCK_MONOTONIC, &t0);
	int armed = timerfd_settime(t, 0, &once, 0) == 0 && timerfd_gettime(t, &now) == 0 && now.it_value.tv_sec == 0 &&
		    now.it_value.tv_nsec > 0 && now.it_value.tv_nsec <= 30000000;
	CHECK("a one-shot timer", armed, "%ld ns left", now.it_value.tv_nsec);
	struct pollfd pfd = { .fd = t, .events = POLLIN };
	int polled = poll(&pfd, 1, 1000) == 1 && (pfd.revents & POLLIN);
	long ms = ms_since(&t0);
	CHECK("poll wakes as it expires", polled && ms >= 25 && ms < 1000, "after %ld ms", ms);
	CHECK("its one expiration", read(t, &n, 8) == 8 && n == 1 && read(t, &n, 8) < 0 && errno == EAGAIN,
	      "read %llu", (unsigned long long)n);

	/* Every 10 ms. */
	struct itimerspec every = { .it_value = { .tv_nsec = 10000000 }, .it_interval = { .tv_nsec = 10000000 } };
	struct itimerspec old = { 0 };
	CHECK("a periodic timer", timerfd_settime(t, 0, &every, &old) == 0 && old.it_value.tv_sec == 0 &&
		  old.it_value.tv_nsec == 0, "old value %ld ns", old.it_value.tv_nsec);
	usleep(55000);
	CHECK("its expirations add up", read(t, &n, 8) == 8 && n >= 4 && n <= 8, "read %llu",
	      (unsigned long long)n);
	CHECK("timerfd_gettime of a periodic timer", timerfd_gettime(t, &now) == 0 && now.it_interval.tv_nsec == 10000000 &&
		  now.it_value.tv_nsec > 0 && now.it_value.tv_nsec <= 10000000, "%ld ns left", now.it_value.tv_nsec);
	struct itimerspec off = { 0 };
	int stopped = timerfd_settime(t, 0, &off, &old) == 0 && old.it_interval.tv_nsec == 10000000 &&
		      timerfd_gettime(t, &now) == 0 && now.it_value.tv_nsec == 0 && now.it_interval.tv_nsec == 0;
	CHECK("disarming it", stopped, "%ld ns left", now.it_value.tv_nsec);
	/* Disarmed, a timer keeps the period it was given, as on Linux. */
	struct itimerspec period = { .it_interval = { .tv_nsec = 5000000 } };
	int kept = timerfd_settime(t, 0, &period, 0) == 0 && timerfd_gettime(t, &now) == 0 && now.it_value.tv_nsec == 0 &&
		   now.it_interval.tv_nsec == 5000000 && read(t, &n, 8) < 0 && errno == EAGAIN;
	CHECK("a disarmed timer's period", kept, "%ld ns", now.it_interval.tv_nsec);

	/* An absolute time already past: expired at once. */
	struct itimerspec past = { .it_value = { .tv_sec = 0, .tv_nsec = 1 } };
	CHECK("an absolute time already past",
	      timerfd_settime(t, TFD_TIMER_ABSTIME, &past, 0) == 0 && read(t, &n, 8) == 8 && n == 1, "read %llu",
	      (unsigned long long)n);

	/* epoll, waking as it expires. */
	int ep = epoll_create1(EPOLL_CLOEXEC);
	struct epoll_event ev = { .events = EPOLLIN, .data.u64 = 13 };
	uint32_t events = 0;
	clock_gettime(CLOCK_MONOTONIC, &t0);
	int woke = ep >= 0 && epoll_ctl(ep, EPOLL_CTL_ADD, t, &ev) == 0 && timerfd_settime(t, 0, &once, 0) == 0 &&
		   one_event(ep, &events) == 13 && (events & EPOLLIN);
	ms = ms_since(&t0);
	CHECK("epoll wakes as it expires", woke && ms >= 25, "after %ld ms", ms);
	close(ep);
	close(t);

	/* A read that waits, on a realtime timer. */
	int w = timerfd_create(CLOCK_REALTIME, 0);
	clock_gettime(CLOCK_MONOTONIC, &t0);
	struct itimerspec soon = { .it_value = { .tv_nsec = 20000000 } };
	int waited = w >= 0 && timerfd_settime(w, 0, &soon, 0) == 0 && read(w, &n, 8) == 8 && n == 1;
	ms = ms_since(&t0);
	CHECK("a read that waits for it", waited && ms >= 15, "read %llu after %ld ms", (unsigned long long)n, ms);
	close(w);
	CHECK("an unknown clock", timerfd_create(CLOCK_PROCESS_CPUTIME_ID, 0) < 0 && errno == EINVAL, "made");
}

/* eventfd and epoll: an eventfd's counts and its semaphore mode, level- and
 * edge-triggered and one-shot registrations of pipes, socket pairs, TCP
 * sockets and eventfds, changing and removing them, a wait woken by
 * another thread, time-outs. */
static void check_epoll(void)
{
	uint64_t v = 0;
	int e = eventfd(3, EFD_CLOEXEC | EFD_NONBLOCK);
	CHECK("eventfd", e >= 0 && read(e, &v, 8) == 8 && v == 3 && read(e, &v, 8) < 0 && errno == EAGAIN,
	      "read %llu", (unsigned long long)v);
	v = 2;
	int added = write(e, &v, 8) == 8 && write(e, &v, 8) == 8 && read(e, &v, 8) == 8 && v == 4;
	CHECK("eventfd adds", added, "read %llu", (unsigned long long)v);
	CHECK("eventfd's short read", read(e, &v, 4) < 0 && errno == EINVAL, "a 4-byte read worked");
	int sem = eventfd(2, EFD_SEMAPHORE | EFD_NONBLOCK);
	int semaphore = read(sem, &v, 8) == 8 && v == 1 && read(sem, &v, 8) == 8 && v == 1 &&
			read(sem, &v, 8) < 0 && errno == EAGAIN;
	CHECK("eventfd as a semaphore", semaphore, "read %llu", (unsigned long long)v);
	close(sem);
	struct pollfd pfd = { .fd = e, .events = POLLIN | POLLOUT };
	CHECK("poll of an eventfd", poll(&pfd, 1, 0) == 1 && pfd.revents == POLLOUT, "revents %#x", pfd.revents);

	int ep = epoll_create1(EPOLL_CLOEXEC);
	int p[2];
	CHECK("epoll_create1", ep >= 0 && pipe2(p, O_NONBLOCK) == 0 && fcntl(ep, F_GETFD) == FD_CLOEXEC, "failed");
	struct epoll_event ev = { .events = EPOLLIN, .data.u64 = 7 }, out[4];
	CHECK("epoll_ctl", epoll_ctl(ep, EPOLL_CTL_ADD, p[0], &ev) == 0, "failed");
	CHECK("adding twice", epoll_ctl(ep, EPOLL_CTL_ADD, p[0], &ev) < 0 && errno == EEXIST, "added again");
	struct timespec t0, t1;
	clock_gettime(CLOCK_MONOTONIC, &t0);
	int n = epoll_wait(ep, out, 4, 50);
	clock_gettime(CLOCK_MONOTONIC, &t1);
	long ms = (t1.tv_sec - t0.tv_sec) * 1000 + (t1.tv_nsec - t0.tv_nsec) / 1000000;
	CHECK("epoll_wait's time-out", n == 0 && ms >= 45 && ms < 2000, "%d events after %ld ms", n, ms);
	char buf[16];
	uint32_t events = 0;
	/* Level-triggered: reported while readable. */
	CHECK("a write", write(p[1], "x", 1) == 1, "failed");
	int level = one_event(ep, &events) == 7 && (events & EPOLLIN) && one_event(ep, &events) == 7;
	CHECK("level-triggered", level, "events %#x", events);
	CHECK("read, not ready", read(p[0], buf, sizeof buf) == 1 && epoll_wait(ep, out, 4, 0) == 0, "still ready");
	/* Edge-triggered: once, until it is ready anew. */
	ev = (struct epoll_event){ .events = EPOLLIN | EPOLLET, .data.u64 = 8 };
	CHECK("EPOLL_CTL_MOD", epoll_ctl(ep, EPOLL_CTL_MOD, p[0], &ev) == 0, "failed");
	CHECK("a write", write(p[1], "ab", 2) == 2, "failed");
	int edge = one_event(ep, &events) == 8 && epoll_wait(ep, out, 4, 0) == 0;
	CHECK("edge-triggered", edge, "events %#x", events);
	CHECK("drained", read(p[0], buf, sizeof buf) == 2 && read(p[0], buf, sizeof buf) < 0 && errno == EAGAIN, "?");
	CHECK("a write", write(p[1], "c", 1) == 1, "failed");
	CHECK("edge-triggered, anew", one_event(ep, &events) == 8, "no event");
	/* The end of a pipe's input. */
	close(p[1]);
	CHECK("hang-up", one_event(ep, &events) == 8 && (events & EPOLLHUP), "events %#x", events);
	int deleted = epoll_ctl(ep, EPOLL_CTL_DEL, p[0], 0) == 0 && epoll_ctl(ep, EPOLL_CTL_DEL, p[0], 0) < 0 &&
		      errno == ENOENT;
	CHECK("EPOLL_CTL_DEL", deleted, "failed");
	close(p[0]);

	/* A level-triggered registration that stays ready (a writable end)
	   does not hide another that becomes so (the reading end of the same
	   pair). */
	int sp[2];
	int both = socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, sp) == 0;
	ev = (struct epoll_event){ .events = EPOLLIN, .data.u64 = 20 };
	both = both && epoll_ctl(ep, EPOLL_CTL_ADD, sp[0], &ev) == 0;
	ev = (struct epoll_event){ .events = EPOLLOUT, .data.u64 = 21 };
	both = both && epoll_ctl(ep, EPOLL_CTL_ADD, sp[1], &ev) == 0 && epoll_wait(ep, out, 4, 0) == 1 &&
	       out[0].data.u64 == 21 && write(sp[1], "x", 1) == 1;
	int seen = 0;
	for (int i = 0; both && i < 50 && seen != 3; i++) {
		int got = epoll_wait(ep, out, 4, 100);
		for (int j = 0; j < got; j++)
			seen |= out[j].data.u64 == 20 ? 1 : out[j].data.u64 == 21 ? 2 : 0;
	}
	CHECK("a pair's two ends", seen == 3, "seen %d", seen);
	epoll_ctl(ep, EPOLL_CTL_DEL, sp[0], 0);
	epoll_ctl(ep, EPOLL_CTL_DEL, sp[1], 0);
	close(sp[0]);
	close(sp[1]);

	/* Each write to an eventfd is an event, read or not: what async
	   runtimes' wakers count on. */
	ev = (struct epoll_event){ .events = EPOLLIN | EPOLLET, .data.u64 = 9 };
	v = 1;
	int edges = epoll_ctl(ep, EPOLL_CTL_ADD, e, &ev) == 0 && epoll_wait(ep, out, 4, 0) == 0 &&
		    write(e, &v, 8) == 8 && one_event(ep, &events) == 9 && epoll_wait(ep, out, 4, 0) == 0 &&
		    write(e, &v, 8) == 8 && one_event(ep, &events) == 9;
	CHECK("an eventfd's writes", edges, "events %#x", events);
	pthread_t writer;
	CHECK("a wait woken by another thread",
	      pthread_create(&writer, 0, write_later, &e) == 0 && one_event(ep, &events) == 9 &&
		      pthread_join(writer, 0) == 0,
	      "no event");
	epoll_ctl(ep, EPOLL_CTL_DEL, e, 0);

	/* One-shot: once, until changed. */
	int s[2];
	ev = (struct epoll_event){ .events = EPOLLIN | EPOLLONESHOT, .data.u64 = 10 };
	int once = socketpair(AF_UNIX, SOCK_STREAM, 0, s) == 0 && epoll_ctl(ep, EPOLL_CTL_ADD, s[0], &ev) == 0 &&
		   write(s[1], "x", 1) == 1 && one_event(ep, &events) == 10 && epoll_wait(ep, out, 4, 0) == 0 &&
		   epoll_ctl(ep, EPOLL_CTL_MOD, s[0], &ev) == 0 && one_event(ep, &events) == 10;
	CHECK("one-shot", once, "events %#x", events);
	close(s[0]);
	close(s[1]);

	/* A TCP connection: the listener readable with it, the client
	   writable once it is made, then readable with what comes. */
	int server = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0);
	struct sockaddr_in addr = ipv4(htonl(INADDR_LOOPBACK), 0);
	socklen_t len = sizeof addr;
	int listening = server >= 0 && bind(server, (struct sockaddr *)&addr, sizeof addr) == 0 &&
			listen(server, 4) == 0 && getsockname(server, (struct sockaddr *)&addr, &len) == 0;
	ev = (struct epoll_event){ .events = EPOLLIN | EPOLLET, .data.u64 = 11 };
	CHECK("a listener", listening && epoll_ctl(ep, EPOLL_CTL_ADD, server, &ev) == 0, "failed");
	int client = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0);
	int r = connect(client, (struct sockaddr *)&addr, sizeof addr);
	ev = (struct epoll_event){ .events = EPOLLIN | EPOLLOUT | EPOLLRDHUP | EPOLLET, .data.u64 = 12 };
	CHECK("connecting", (r == 0 || errno == EINPROGRESS) && epoll_ctl(ep, EPOLL_CTL_ADD, client, &ev) == 0,
	      "failed");
	/* Both events come, in either order. */
	int listener_ready = 0, client_writable = 0;
	for (int i = 0; i < 4 && !(listener_ready && client_writable); i++) {
		n = epoll_wait(ep, out, 4, 1000);
		for (int j = 0; j < n; j++) {
			listener_ready |= out[j].data.u64 == 11 && (out[j].events & EPOLLIN);
			client_writable |= out[j].data.u64 == 12 && (out[j].events & EPOLLOUT);
		}
	}
	CHECK("a connection's events", listener_ready && client_writable, "listener %d, client %d", listener_ready,
	      client_writable);
	int conn = accept4(server, 0, 0, SOCK_NONBLOCK);
	CHECK("accept4", conn >= 0 && accept4(server, 0, 0, SOCK_NONBLOCK) < 0 && errno == EAGAIN, "failed");
	CHECK("send", send(conn, "hello", 5, MSG_NOSIGNAL) == 5, "failed");
	int readable = one_event(ep, &events) == 12 && (events & EPOLLIN) && recv(client, buf, sizeof buf, 0) == 5;
	CHECK("readable with what came", readable, "events %#x", events);
	close(conn);
	/* Edge-triggered events may come that say nothing new (as on Linux):
	   the peer's end is among the next few. */
	int ended = 0;
	for (int i = 0; i < 4 && !ended; i++)
		ended = one_event(ep, &events) == 12 && (events & EPOLLRDHUP);
	CHECK("the peer's end", ended && recv(client, buf, sizeof buf, 0) == 0, "events %#x", events);
	close(client);
	close(server);

	/* What is always ready cannot be added, as on Linux. */
	int file = open("notes.txt", O_RDONLY);
	ev = (struct epoll_event){ .events = EPOLLIN };
	CHECK("files cannot be added", file >= 0 && epoll_ctl(ep, EPOLL_CTL_ADD, file, &ev) < 0 && errno == EPERM,
	      "added");
	close(file);
	close(e);
	close(ep);
}

/* A Unix domain socket's address for `path`, and its length. */
static socklen_t unix_addr(struct sockaddr_un *a, const char *path)
{
	memset(a, 0, sizeof *a);
	a->sun_family = AF_UNIX;
	snprintf(a->sun_path, sizeof a->sun_path, "%s", path);
	return offsetof(struct sockaddr_un, sun_path) + strlen(path) + 1;
}

/* Sends the byte `what` over `s` with the `n` descriptors at `fds`. */
static int send_fds(int s, char what, const int *fds, int n)
{
	struct iovec iov = { &what, 1 };
	union {
		struct cmsghdr h;
		char buf[CMSG_SPACE(sizeof(int) * 4)];
	} u;
	struct msghdr m = { .msg_iov = &iov, .msg_iovlen = 1, .msg_control = u.buf,
			    .msg_controllen = CMSG_SPACE(sizeof(int) * n) };
	struct cmsghdr *c = CMSG_FIRSTHDR(&m);
	c->cmsg_level = SOL_SOCKET;
	c->cmsg_type = SCM_RIGHTS;
	c->cmsg_len = CMSG_LEN(sizeof(int) * n);
	memcpy(CMSG_DATA(c), fds, sizeof(int) * n);
	return sendmsg(s, &m, 0) == 1 ? 0 : -1;
}

/* Receives up to `len` bytes from `s` into `buf`, and the descriptors that
   come with them into `fds`, with room for `room` of them: how many bytes
   came (-1 on failure); `*got` how many descriptors, `*flags` the
   message's flags. */
static ssize_t recv_fds(int s, char *buf, size_t len, int *fds, int room, int *got, int *flags)
{
	struct iovec iov = { buf, len };
	union {
		struct cmsghdr h;
		char buf[CMSG_SPACE(sizeof(int) * 8)];
	} u;
	struct msghdr m = { .msg_iov = &iov, .msg_iovlen = 1, .msg_control = u.buf,
			    .msg_controllen = room ? CMSG_SPACE(sizeof(int) * room) : 0 };
	ssize_t n = recvmsg(s, &m, MSG_CMSG_CLOEXEC);
	*got = 0;
	*flags = m.msg_flags;
	if (n < 0)
		return n;
	for (struct cmsghdr *c = CMSG_FIRSTHDR(&m); c; c = CMSG_NXTHDR(&m, c)) {
		if (c->cmsg_level != SOL_SOCKET || c->cmsg_type != SCM_RIGHTS)
			continue;
		int k = (c->cmsg_len - CMSG_LEN(0)) / sizeof(int);
		memcpy(fds + *got, CMSG_DATA(c), sizeof(int) * k);
		*got += k;
	}
	return n;
}

/* Unix domain sockets: a listener named by a path, which stat shows as a
 * socket; connections to it, peeking, credentials, the end of a stream;
 * datagram sockets with names and without; seqpacket and datagram pairs;
 * descriptors sent over them (SCM_RIGHTS), in this process and to a child,
 * and who sent a message (SCM_CREDENTIALS). */
static void check_unix_sockets(void)
{
	char path[64], dpath[64], buf[256];
	snprintf(path, sizeof path, "/tmp/posix-%d.sock", (int)getpid());
	snprintf(dpath, sizeof dpath, "/tmp/posix-%d.dgram", (int)getpid());
	unlink(path);
	unlink(dpath);
	struct sockaddr_un a, b;
	socklen_t alen = unix_addr(&a, path), len;
	int listener = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
	struct stat st;
	int bound = listener >= 0 && bind(listener, (struct sockaddr *)&a, alen) == 0 && stat(path, &st) == 0;
	CHECK("a socket bound to a path", bound && S_ISSOCK(st.st_mode), "mode %o", bound ? st.st_mode : 0);
	int other = socket(AF_UNIX, SOCK_STREAM, 0);
	CHECK("binding a name taken", bind(other, (struct sockaddr *)&a, alen) < 0 && errno == EADDRINUSE, "bound");
	CHECK("opening a socket", open(path, O_RDONLY) < 0 && errno == ENXIO, "opened");
	DIR *dir = opendir("/tmp");
	int typed = 0;
	for (struct dirent *e; dir && (e = readdir(dir));)
		typed |= !strcmp(e->d_name, path + strlen("/tmp/")) && e->d_type == DT_SOCK;
	if (dir)
		closedir(dir);
	CHECK("a socket in a listing", typed, "no DT_SOCK entry");
	len = sizeof b;
	int named = getsockname(listener, (struct sockaddr *)&b, &len) == 0 && len == alen && !strcmp(b.sun_path, path);
	CHECK("getsockname", named, "length %u, '%s'", len, b.sun_path);
	CHECK("connecting to a socket not listening",
	      connect(other, (struct sockaddr *)&a, alen) < 0 && errno == ECONNREFUSED, "connected");
	close(other);
	struct pollfd pfd = { .fd = listener, .events = POLLIN };
	CHECK("listen", listen(listener, 8) == 0 && poll(&pfd, 1, 0) == 0, "a connection is waiting");
	int ep = epoll_create1(EPOLL_CLOEXEC);
	struct epoll_event ev = { .events = EPOLLIN | EPOLLET, .data.u64 = 21 }, out[2];
	CHECK("a listener in epoll", epoll_ctl(ep, EPOLL_CTL_ADD, listener, &ev) == 0 && epoll_wait(ep, out, 2, 0) == 0,
	      "failed");

	int client = socket(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK, 0);
	CHECK("connect", client >= 0 && connect(client, (struct sockaddr *)&a, alen) == 0, "failed");
	CHECK("a listener with a connection", poll(&pfd, 1, 1000) == 1 && pfd.revents == POLLIN, "revents %#x",
	      pfd.revents);
	int n_ev = epoll_wait(ep, out, 2, 1000);
	CHECK("its edge", n_ev == 1 && out[0].data.u64 == 21 && (out[0].events & EPOLLIN), "%d events", n_ev);
	close(ep);
	len = sizeof b;
	int conn = accept4(listener, (struct sockaddr *)&b, &len, SOCK_CLOEXEC);
	CHECK("accept4", conn >= 0 && len == sizeof(sa_family_t), "length %u", len);
	len = sizeof b;
	CHECK("getpeername", getpeername(client, (struct sockaddr *)&b, &len) == 0 && !strcmp(b.sun_path, path),
	      "'%s'", b.sun_path);
	struct ucred cred;
	socklen_t clen = sizeof cred;
	int credited = getsockopt(conn, SOL_SOCKET, SO_PEERCRED, &cred, &clen) == 0 && clen == sizeof cred &&
		       cred.pid == getpid() && cred.uid == getuid() && cred.gid == getgid();
	CHECK("SO_PEERCRED", credited, "pid %d, uid %u", (int)cred.pid, cred.uid);
	int avail = 0;
	int peeked = write(client, "hello", 5) == 5 && recv(conn, buf, sizeof buf, MSG_PEEK) == 5 &&
		     ioctl(conn, FIONREAD, &avail) == 0 && avail == 5;
	CHECK("MSG_PEEK", peeked && read(conn, buf, sizeof buf) == 5 && !memcmp(buf, "hello", 5), "avail %d", avail);
	pfd = (struct pollfd){ .fd = conn, .events = POLLIN | POLLRDHUP };
	int ended = shutdown(client, SHUT_WR) == 0 && poll(&pfd, 1, 1000) == 1 && (pfd.revents & POLLRDHUP) &&
		    read(conn, buf, sizeof buf) == 0;
	CHECK("the end of a stream", ended, "revents %#x", pfd.revents);
	close(conn);
	CHECK("writing to a closed peer",
	      send(client, "x", 1, MSG_NOSIGNAL) < 0 && errno == EPIPE, "wrote");
	close(client);
	close(listener);
	client = socket(AF_UNIX, SOCK_STREAM, 0);
	CHECK("a closed listener refuses", connect(client, (struct sockaddr *)&a, alen) < 0 && errno == ECONNREFUSED,
	      "connected");
	CHECK("a name removed", unlink(path) == 0 && connect(client, (struct sockaddr *)&a, alen) < 0 &&
	      errno == ENOENT, "connected");
	close(client);

	/* Datagrams, from a socket with a name and one without. */
	int dg = socket(AF_UNIX, SOCK_DGRAM, 0), sender = socket(AF_UNIX, SOCK_DGRAM, 0);
	socklen_t dlen = unix_addr(&b, dpath);
	CHECK("a datagram socket", dg >= 0 && bind(dg, (struct sockaddr *)&b, dlen) == 0, "bind failed");
	CHECK("sendto", sendto(sender, "unnamed", 7, 0, (struct sockaddr *)&b, dlen) == 7, "failed");
	struct sockaddr_un from;
	len = sizeof from;
	ssize_t n = recvfrom(dg, buf, sizeof buf, 0, (struct sockaddr *)&from, &len);
	CHECK("a datagram from nobody", n == 7 && len == 0, "%zd bytes, address of %u", n, len);
	listener = socket(AF_UNIX, SOCK_STREAM, 0);
	bind(listener, (struct sockaddr *)&a, alen);
	listen(listener, 1);
	CHECK("a datagram to a stream socket",
	      sendto(sender, "x", 1, 0, (struct sockaddr *)&a, alen) < 0 && errno == EPROTOTYPE, "sent");
	close(listener);
	unlink(path);
	int named_sender = socket(AF_UNIX, SOCK_DGRAM, 0);
	bind(named_sender, (struct sockaddr *)&a, alen);
	sendto(named_sender, "a long datagram", 15, 0, (struct sockaddr *)&b, dlen);
	avail = 0;
	len = sizeof from;
	int sized = ioctl(dg, FIONREAD, &avail) == 0 && avail == 15;
	n = recvfrom(dg, buf, 4, MSG_TRUNC, (struct sockaddr *)&from, &len);
	CHECK("a datagram cut short", sized && n == 15 && !strcmp(from.sun_path, path), "%zd bytes from '%s', avail %d",
	      n, from.sun_path, avail);
	CHECK("connected datagrams", connect(named_sender, (struct sockaddr *)&b, dlen) == 0 &&
	      send(named_sender, "again", 5, 0) == 5 && recv(dg, buf, sizeof buf, 0) == 5, "failed");
	close(named_sender);
	close(sender);
	close(dg);
	unlink(path);
	unlink(dpath);

	/* Pairs of the other types: messages keep their bounds. */
	int sp[2];
	struct iovec iov = { buf, 3 };
	struct msghdr m = { .msg_iov = &iov, .msg_iovlen = 1 };
	int packets = socketpair(AF_UNIX, SOCK_SEQPACKET, 0, sp) == 0 && write(sp[0], "first", 5) == 5 &&
		      write(sp[0], "second", 6) == 6 && recvmsg(sp[1], &m, 0) == 3 && (m.msg_flags & MSG_TRUNC) &&
		      read(sp[1], buf, sizeof buf) == 6;
	CHECK("seqpacket pairs", packets, "flags %#x", m.msg_flags);
	CHECK("a seqpacket connection's end", shutdown(sp[0], SHUT_WR) == 0 && read(sp[1], buf, sizeof buf) == 0,
	      "no end");
	close(sp[0]);
	close(sp[1]);
	int dgrams = socketpair(AF_UNIX, SOCK_DGRAM | SOCK_NONBLOCK, 0, sp) == 0 && write(sp[0], "a", 1) == 1 &&
		     write(sp[0], "bc", 2) == 2 && read(sp[1], buf, sizeof buf) == 1 && read(sp[1], buf, sizeof buf) == 2 &&
		     read(sp[1], buf, sizeof buf) < 0 && errno == EAGAIN;
	CHECK("datagram pairs", dgrams, "failed");
	close(sp[0]);
	close(sp[1]);

	/* Descriptors: a pipe's end sent over a stream, which the receiver
	   writes into; two sent where there is room for one; two messages'
	   descriptors not in one read. */
	int p[2], fds[8], got = 0, flags = 0;
	int sent = socketpair(AF_UNIX, SOCK_STREAM, 0, sp) == 0 && pipe(p) == 0 && send_fds(sp[0], 'P', &p[1], 1) == 0;
	n = recv_fds(sp[1], buf, sizeof buf, fds, 4, &got, &flags);
	int passed = sent && n == 1 && buf[0] == 'P' && got == 1 && fds[0] != p[1] && fcntl(fds[0], F_GETFD) == FD_CLOEXEC &&
		     write(fds[0], "through", 7) == 7 && read(p[0], buf, sizeof buf) == 7 && !memcmp(buf, "through", 7);
	CHECK("SCM_RIGHTS", passed, "%zd bytes, %d descriptors", n, got);
	if (got > 0)
		close(fds[0]);
	/* Room for one descriptor (CMSG_SPACE rounds it to a 64-bit word)
	   holds two, as on Linux: the third is closed. */
	int three[3] = { p[0], p[1], p[0] };
	n = send_fds(sp[0], 'T', three, 3) == 0 ? recv_fds(sp[1], buf, sizeof buf, fds, 1, &got, &flags) : -1;
	CHECK("descriptors that do not fit", n == 1 && got == 2 && (flags & MSG_CTRUNC), "%d descriptors, flags %#x",
	      got, flags);
	for (int i = 0; i < got; i++)
		close(fds[i]);
	int two = send_fds(sp[0], '1', &p[0], 1) == 0 && send_fds(sp[0], '2', &p[1], 1) == 0;
	n = recv_fds(sp[1], buf, sizeof buf, fds, 4, &got, &flags);
	int first = n == 1 && buf[0] == '1' && got == 1;
	if (got > 0)
		close(fds[0]);
	n = recv_fds(sp[1], buf, sizeof buf, fds, 4, &got, &flags);
	CHECK("a read takes one message's descriptors", two && first && n == 1 && buf[0] == '2' && got == 1,
	      "second read: %zd bytes, %d descriptors", n, got);
	if (got > 0)
		close(fds[0]);
	int one = 1;
	setsockopt(sp[1], SOL_SOCKET, SO_PASSCRED, &one, sizeof one);
	write(sp[0], "c", 1);
	union {
		struct cmsghdr h;
		char buf[CMSG_SPACE(sizeof(struct ucred))];
	} u;
	iov = (struct iovec){ buf, sizeof buf };
	m = (struct msghdr){ .msg_iov = &iov, .msg_iovlen = 1, .msg_control = u.buf, .msg_controllen = sizeof u.buf };
	struct cmsghdr *c = recvmsg(sp[1], &m, 0) == 1 ? CMSG_FIRSTHDR(&m) : 0;
	struct ucred *uc = c && c->cmsg_type == SCM_CREDENTIALS ? (struct ucred *)CMSG_DATA(c) : 0;
	CHECK("SCM_CREDENTIALS", uc && uc->pid == getpid() && uc->uid == getuid(), "%s", c ? "other data" : "none");
	close(sp[0]);
	close(sp[1]);

	/* Over datagrams, and to a child, which writes into the pipe end it
	   receives. */
	int dgram_fds = socketpair(AF_UNIX, SOCK_DGRAM, 0, sp) == 0 && send_fds(sp[0], 'D', &p[1], 1) == 0 &&
			recv_fds(sp[1], buf, sizeof buf, fds, 4, &got, &flags) == 1 && got == 1;
	CHECK("SCM_RIGHTS over datagrams", dgram_fds, "%d descriptors", got);
	if (got > 0)
		close(fds[0]);
	close(sp[0]);
	close(sp[1]);
	socketpair(AF_UNIX, SOCK_STREAM, 0, sp);
	posix_spawn_file_actions_t fa;
	posix_spawn_file_actions_init(&fa);
	posix_spawn_file_actions_adddup2(&fa, sp[1], 3);
	char *argv[] = { "posix", "child", "fds", 0 };
	pid_t pid;
	int r = posix_spawn(&pid, program, &fa, 0, argv, environ);
	posix_spawn_file_actions_destroy(&fa);
	close(sp[1]);
	int status = 0;
	int to_child = r == 0 && send_fds(sp[0], 'C', &p[1], 1) == 0 && read(sp[0], buf, 1) == 1 &&
		       waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 0;
	close(p[1]);
	n = read(p[0], buf, sizeof buf);
	CHECK("SCM_RIGHTS to a child", to_child && n == 14 && !memcmp(buf, "from the child", 14), "status %#x, %zd bytes",
	      status, n);
	close(p[0]);
	close(sp[0]);
}

/* An abstract name's address (Linux's: a NUL, then the name's `n` bytes,
   as many as the length says), and its length. */
static socklen_t abstract_addr(struct sockaddr_un *a, const char *name, size_t n)
{
	memset(a, 0, sizeof *a);
	a->sun_family = AF_UNIX;
	memcpy(a->sun_path + 1, name, n);
	return offsetof(struct sockaddr_un, sun_path) + 1 + n;
}

/* Linux's abstract names: a listener and connections by name, from this
 * process and from a child; the name's length, NULs in names, a name taken
 * while its socket is open and free again once it is closed, apart for
 * each type; names chosen for a socket bound to the family alone, and for
 * one that says who sends (SO_PASSCRED). */
static void check_unix_abstract(void)
{
	char name[64], buf[64];
	int n = snprintf(name, sizeof name, "posix-%d", (int)getpid());
	struct sockaddr_un a, b, from;
	socklen_t alen = abstract_addr(&a, name, n), len = sizeof b;
	int listener = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
	int bound = listener >= 0 && bind(listener, (struct sockaddr *)&a, alen) == 0 && listen(listener, 4) == 0 &&
		    getsockname(listener, (struct sockaddr *)&b, &len) == 0;
	CHECK("an abstract name", bound && len == alen && b.sun_path[0] == 0 && !memcmp(b.sun_path + 1, name, n),
	      "length %u", len);
	int other = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
	CHECK("an abstract name taken", bind(other, (struct sockaddr *)&a, alen) < 0 && errno == EADDRINUSE, "bound");
	int dg = socket(AF_UNIX, SOCK_DGRAM | SOCK_CLOEXEC, 0);
	CHECK("names apart for each type", bind(dg, (struct sockaddr *)&a, alen) == 0, "failed");
	close(dg);
	/* One NUL more is another name. */
	struct sockaddr_un longer;
	char with_nul[64];
	memcpy(with_nul, name, n);
	with_nul[n] = 0;
	socklen_t llen = abstract_addr(&longer, with_nul, n + 1);
	CHECK("a NUL in a name", bind(other, (struct sockaddr *)&longer, llen) == 0, "taken");
	CHECK("no file", access(name, F_OK) < 0, "a file is there");

	int client = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
	len = sizeof b;
	int connected = connect(client, (struct sockaddr *)&a, alen) == 0 &&
			getpeername(client, (struct sockaddr *)&b, &len) == 0 && len == alen && b.sun_path[0] == 0;
	int conn = accept4(listener, 0, 0, SOCK_CLOEXEC);
	int talked = conn >= 0 && write(client, "hi", 2) == 2 && read(conn, buf, sizeof buf) == 2;
	CHECK("connecting to an abstract name", connected && talked, "length %u", len);
	close(conn);
	close(client);
	char *argv[] = { "posix", "child", "abstract", name, 0 };
	pid_t pid;
	int status = 0;
	int spawned = posix_spawn(&pid, program, 0, 0, argv, environ) == 0;
	conn = spawned ? accept4(listener, 0, 0, SOCK_CLOEXEC) : -1;
	ssize_t got = conn >= 0 ? read(conn, buf, sizeof buf) : -1;
	int child_ok = spawned && waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 0;
	CHECK("an abstract name from a child", child_ok && got == 14 && !memcmp(buf, "from the child", 14),
	      "status %#x, %zd bytes", status, got);
	close(conn);
	/* Free again once its socket is closed. */
	close(listener);
	client = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
	CHECK("a closed socket's name refuses",
	      connect(client, (struct sockaddr *)&a, alen) < 0 && errno == ECONNREFUSED, "connected");
	int again = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
	CHECK("and is free again", bind(again, (struct sockaddr *)&a, alen) == 0, "taken");
	close(again);
	close(client);
	close(other);

	/* Names chosen: a NUL and five hex digits, which datagrams say. */
	struct sockaddr_un family = { .sun_family = AF_UNIX };
	int x = socket(AF_UNIX, SOCK_DGRAM | SOCK_CLOEXEC, 0), y = socket(AF_UNIX, SOCK_DGRAM | SOCK_CLOEXEC, 0);
	struct sockaddr_un xa;
	socklen_t xlen = sizeof xa;
	int chosen = bind(x, (struct sockaddr *)&family, sizeof(sa_family_t)) == 0 &&
		     getsockname(x, (struct sockaddr *)&xa, &xlen) == 0 &&
		     xlen == offsetof(struct sockaddr_un, sun_path) + 6 && xa.sun_path[0] == 0;
	for (int i = 1; chosen && i < 6; i++)
		chosen = xa.sun_path[i] && strchr("0123456789abcdef", xa.sun_path[i]);
	CHECK("a name chosen", chosen, "length %u", xlen);
	int y_named = bind(y, (struct sockaddr *)&family, sizeof(sa_family_t)) == 0;
	struct sockaddr_un ya;
	socklen_t ylen = sizeof ya;
	getsockname(y, (struct sockaddr *)&ya, &ylen);
	len = sizeof from;
	int replied = y_named && sendto(x, "ping", 4, 0, (struct sockaddr *)&ya, ylen) == 4 &&
		      recvfrom(y, buf, sizeof buf, 0, (struct sockaddr *)&from, &len) == 4 && len == xlen &&
		      !memcmp(&from, &xa, xlen) && sendto(y, "pong", 4, 0, (struct sockaddr *)&from, len) == 4 &&
		      recv(x, buf, sizeof buf, 0) == 4 && !memcmp(buf, "pong", 4);
	CHECK("a reply to a name chosen", replied, "from length %u", len);
	int one = 1, passer = socket(AF_UNIX, SOCK_DGRAM | SOCK_CLOEXEC, 0);
	len = sizeof from;
	int passing = setsockopt(passer, SOL_SOCKET, SO_PASSCRED, &one, sizeof one) == 0 &&
		      sendto(passer, "who", 3, 0, (struct sockaddr *)&xa, xlen) == 3 &&
		      recvfrom(x, buf, sizeof buf, 0, (struct sockaddr *)&from, &len) == 3;
	CHECK("SO_PASSCRED names its socket", passing && len == xlen && from.sun_path[0] == 0, "from length %u", len);
	close(passer);
	close(x);
	close(y);
}

/* Starts this program as a child in `mode`, with `fd` as its descriptor 3;
   its process id, or -1. */
static pid_t spawn_with(int fd, const char *mode)
{
	posix_spawn_file_actions_t fa;
	posix_spawn_file_actions_init(&fa);
	posix_spawn_file_actions_adddup2(&fa, fd, 3);
	char *argv[] = { "posix", "child", (char *)mode, 0 };
	pid_t pid;
	int r = posix_spawn(&pid, program, &fa, 0, argv, environ);
	posix_spawn_file_actions_destroy(&fa);
	return r == 0 ? pid : -1;
}

/* Starts this program as a child in `mode`, with `fd` as its standard
   input and output (as inetd gives a connection); its process id, or -1. */
static pid_t spawn_stdio(int fd, const char *mode)
{
	posix_spawn_file_actions_t fa;
	posix_spawn_file_actions_init(&fa);
	posix_spawn_file_actions_adddup2(&fa, fd, 0);
	posix_spawn_file_actions_adddup2(&fa, fd, 1);
	char *argv[] = { "posix", "child", (char *)mode, 0 };
	pid_t pid;
	int r = posix_spawn(&pid, program, &fa, 0, argv, environ);
	posix_spawn_file_actions_destroy(&fa);
	return r == 0 ? pid : -1;
}

/* Reads `s` to its end into `buf` (room for `cap - 1` bytes, then a NUL):
   how many bytes. */
static ssize_t read_all(int s, char *buf, size_t cap)
{
	size_t got = 0;
	ssize_t n;
	while (got < cap - 1 && (n = read(s, buf + got, cap - 1 - got)) > 0)
		got += n;
	buf[got] = 0;
	return got;
}

/* Whether child `pid` exited with status 0. */
static int exited_well(pid_t pid)
{
	int status = 0;
	return pid > 0 && waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 0;
}

/* Greets connection `c` with this process's id, and closes it. */
static int greet(int c)
{
	char buf[32];
	int n = snprintf(buf, sizeof buf, "accepted by %d", (int)getpid());
	int ok = c >= 0 && write(c, buf, n) == n;
	close(c);
	return ok;
}

/* Connects `s` to `to` and reads its greeting: the process id that
   accepted it, or -1. */
static long greeted(int s, const struct sockaddr *to, socklen_t len)
{
	char buf[32];
	ssize_t n = s >= 0 && connect(s, to, len) == 0 ? read(s, buf, sizeof buf - 1) : -1;
	close(s);
	if (n <= 12)
		return -1;
	buf[n] = 0;
	return strncmp(buf, "accepted by ", 12) ? -1 : atol(buf + 12);
}

/* Whether `by`, the processes that accepted two connections, are the two
   children `kids`, one each. */
static int one_each(const long *by, const pid_t *kids)
{
	return by[0] > 0 && by[1] > 0 && by[0] != by[1] && (by[0] == kids[0] || by[0] == kids[1]) &&
	       (by[1] == kids[0] || by[1] == kids[1]);
}

/* A TCP connection on the loopback interface: `*client` connected to
   `*server`'s end, which `listener` accepted; whether it was made. */
static int tcp_pair(int listener, const struct sockaddr_in *at, int *client, int *server)
{
	*client = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
	*server = *client >= 0 && connect(*client, (const struct sockaddr *)at, sizeof *at) == 0 ?
			  accept4(listener, 0, 0, SOCK_CLOEXEC) :
			  -1;
	return *server >= 0;
}

/* Connections and datagram sockets shared with other processes: a
 * connection given to a child as its standard input and output (as inetd
 * gives it), this process's copy closed at once; one that a child and this
 * process both write to, in turn; one sent to a child over a socket; and a
 * UDP socket that two children receive from, each datagram going to one of
 * them. */
static void check_shared_connections(void)
{
	struct sockaddr_in at = ipv4(htonl(INADDR_LOOPBACK), 0);
	socklen_t len = sizeof at;
	int listener = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
	int listening = listener >= 0 && bind(listener, (struct sockaddr *)&at, sizeof at) == 0 &&
			listen(listener, 8) == 0 && getsockname(listener, (struct sockaddr *)&at, &len) == 0;
	char buf[128];
	int client = -1, server = -1;

	int made = listening && tcp_pair(listener, &at, &client, &server);
	pid_t kid = made ? spawn_stdio(server, "upper") : -1;
	close(server);
	ssize_t n = kid > 0 && write(client, "hello, child\n", 13) == 13 && shutdown(client, SHUT_WR) == 0 ?
			    read_all(client, buf, sizeof buf) :
			    -1;
	CHECK("a connection as a child's standard input and output",
	      exited_well(kid) && n == 13 && !strcmp(buf, "HELLO, CHILD\n"), "%zd bytes: '%s'", n, n > 0 ? buf : "");
	close(client);

	made = listening && tcp_pair(listener, &at, &client, &server);
	kid = made ? spawn_with(server, "say") : -1;
	int said = exited_well(kid) && write(server, "and the parent\n", 15) == 15;
	close(server);
	n = said ? read_all(client, buf, sizeof buf) : -1;
	CHECK("a connection a child and this process write to", n == 30 && !strcmp(buf, "from the child\nand the parent\n"),
	      "%zd bytes: '%s'", n, n > 0 ? buf : "");
	close(client);

	int sp[2];
	made = listening && tcp_pair(listener, &at, &client, &server) &&
	       socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, sp) == 0;
	kid = made ? spawn_with(sp[1], "upper-sent") : -1;
	int sent = kid > 0 && send_fds(sp[0], 'C', &server, 1) == 0;
	close(server);
	n = sent && write(client, "sent over\n", 10) == 10 && shutdown(client, SHUT_WR) == 0 ?
		    read_all(client, buf, sizeof buf) :
		    -1;
	CHECK("a connection sent to a child", exited_well(kid) && n == 10 && !strcmp(buf, "SENT OVER\n"),
	      "%zd bytes: '%s'", n, n > 0 ? buf : "");
	close(client);
	if (made) {
		close(sp[0]);
		close(sp[1]);
	}
	close(listener);

	/* Two children receive from one UDP socket: a datagram each, which
	   they answer with their process ids. */
	struct sockaddr_in u = ipv4(htonl(INADDR_LOOPBACK), 0), me = u;
	len = sizeof u;
	int shared = socket(AF_INET, SOCK_DGRAM | SOCK_CLOEXEC, 0), asker = socket(AF_INET, SOCK_DGRAM | SOCK_CLOEXEC, 0);
	int bound = shared >= 0 && bind(shared, (struct sockaddr *)&u, sizeof u) == 0 &&
		    getsockname(shared, (struct sockaddr *)&u, &len) == 0 &&
		    bind(asker, (struct sockaddr *)&me, sizeof me) == 0;
	/* A datagram lost fails the check rather than holding it up for
	   ever; the children find the time-out set as it was. */
	struct timeval wait = { 10, 0 };
	setsockopt(asker, SOL_SOCKET, SO_RCVTIMEO, &wait, sizeof wait);
	setsockopt(shared, SOL_SOCKET, SO_RCVTIMEO, &wait, sizeof wait);
	pid_t kids[2] = { bound ? spawn_with(shared, "udp-reply") : -1, bound ? spawn_with(shared, "udp-reply") : -1 };
	close(shared);
	long by[2] = { -1, -1 };
	for (int i = 0; i < 2 && kids[0] > 0 && kids[1] > 0; i++) {
		n = sendto(asker, "who?", 4, 0, (struct sockaddr *)&u, sizeof u) == 4 ? recv(asker, buf, sizeof buf - 1, 0) : -1;
		buf[n > 0 ? n : 0] = 0;
		by[i] = n > 12 && !strncmp(buf, "answered by ", 12) ? atol(buf + 12) : -1;
	}
	int exited = exited_well(kids[0]) & exited_well(kids[1]);
	CHECK("a UDP socket two children receive from", bound && exited && one_each(by, kids),
	      "answered by %ld and %ld; children %d and %d", by[0], by[1], (int)kids[0], (int)kids[1]);
	close(asker);
}

/* Sockets shared with other processes, as pre-forking servers share them:
 * a Unix domain listener and a TCP one (which the children find
 * non-blocking, as it was given), from which the children this process
 * starts accept, each connection going to one of them, and which stay open
 * until the last of them closes; a listener sent over a socket; and the
 * other kinds of Unix domain sockets, which go to a child as well. */
static void check_shared_sockets(void)
{
	char path[64];
	snprintf(path, sizeof path, "/tmp/posix-shared-%d", (int)getpid());
	unlink(path);
	struct sockaddr_un a;
	socklen_t alen = unix_addr(&a, path);
	int listener = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
	int listening = listener >= 0 && bind(listener, (struct sockaddr *)&a, alen) == 0 && listen(listener, 8) == 0;
	pid_t kids[2] = { spawn_with(listener, "accept"), spawn_with(listener, "accept") };
	long by[2];
	for (int i = 0; i < 2; i++)
		by[i] = greeted(socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0), (struct sockaddr *)&a, alen);
	int exited = exited_well(kids[0]) & exited_well(kids[1]);
	CHECK("a Unix domain listener shared with children", listening && exited && one_each(by, kids),
	      "accepted by %ld and %ld; children %d and %d", by[0], by[1], (int)kids[0], (int)kids[1]);
	/* Still this process's once they are gone; closed once it closes it. */
	int c = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
	int conn = c >= 0 && connect(c, (struct sockaddr *)&a, alen) == 0 ? accept4(listener, 0, 0, SOCK_CLOEXEC) : -1;
	CHECK("the listener's own process accepts too", conn >= 0, "errno %d", errno);
	close(conn);
	close(c);
	close(listener);
	c = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
	CHECK("closed once every process closed it", connect(c, (struct sockaddr *)&a, alen) < 0 && errno == ECONNREFUSED,
	      "connected");
	close(c);
	unlink(path);

	/* A TCP listener, non-blocking: the children poll it, and one of them
	   finds each connection taken by the other first. */
	struct sockaddr_in t = ipv4(htonl(INADDR_LOOPBACK), 0);
	socklen_t tlen = sizeof t;
	int tcp = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC | SOCK_NONBLOCK, 0);
	listening = tcp >= 0 && bind(tcp, (struct sockaddr *)&t, sizeof t) == 0 && listen(tcp, 8) == 0 &&
		    getsockname(tcp, (struct sockaddr *)&t, &tlen) == 0;
	kids[0] = spawn_with(tcp, "accept-polling");
	kids[1] = spawn_with(tcp, "accept-polling");
	for (int i = 0; i < 2; i++)
		by[i] = greeted(socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0), (struct sockaddr *)&t, sizeof t);
	exited = exited_well(kids[0]) & exited_well(kids[1]);
	CHECK("a TCP listener shared with children", listening && exited && one_each(by, kids),
	      "accepted by %ld and %ld; children %d and %d", by[0], by[1], (int)kids[0], (int)kids[1]);

	/* Sent over a socket to a child, which accepts from it. */
	int sp[2];
	int paired = socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, sp) == 0;
	pid_t kid = paired ? spawn_with(sp[1], "accept-sent") : -1;
	long got = kid > 0 && send_fds(sp[0], 'L', &tcp, 1) == 0 ?
			   greeted(socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0), (struct sockaddr *)&t, sizeof t) :
			   -1;
	CHECK("a listener sent to a child", exited_well(kid) && got == kid, "accepted by %ld, child %d", got, (int)kid);
	close(sp[0]);
	close(sp[1]);
	close(tcp);

	/* A seqpacket socket pair's end: the child sends back what comes. */
	char buf[64];
	paired = socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0, sp) == 0;
	kid = paired ? spawn_with(sp[1], "echo-packet") : -1;
	ssize_t n = kid > 0 && send(sp[0], "ping", 4, 0) == 4 ? recv(sp[0], buf, sizeof buf, 0) : -1;
	CHECK("a seqpacket socket to a child", exited_well(kid) && n == 4 && !memcmp(buf, "ping", 4), "%zd bytes", n);
	close(sp[0]);
	close(sp[1]);

	/* A datagram socket bound to a path: the child receives, and replies
	   from it. */
	snprintf(path, sizeof path, "/tmp/posix-dgram-%d", (int)getpid());
	unlink(path);
	alen = unix_addr(&a, path);
	int d = socket(AF_UNIX, SOCK_DGRAM | SOCK_CLOEXEC, 0), me = socket(AF_UNIX, SOCK_DGRAM | SOCK_CLOEXEC, 0);
	struct sockaddr_un mine = { .sun_family = AF_UNIX }, from;
	socklen_t len = sizeof from;
	int bound = d >= 0 && bind(d, (struct sockaddr *)&a, alen) == 0 &&
		    bind(me, (struct sockaddr *)&mine, sizeof(sa_family_t)) == 0;
	kid = bound ? spawn_with(d, "reply-datagram") : -1;
	close(d);
	n = kid > 0 && sendto(me, "ping", 4, 0, (struct sockaddr *)&a, alen) == 4 ?
		    recvfrom(me, buf, sizeof buf, 0, (struct sockaddr *)&from, &len) :
		    -1;
	CHECK("a bound datagram socket to a child",
	      exited_well(kid) && n == 4 && !memcmp(buf, "ping", 4) && len == alen && !memcmp(&from, &a, alen),
	      "%zd bytes from length %u", n, len);
	close(me);
	unlink(path);
}

/* The order of two names of NAME_MAX + 1 bytes, for qsort. */
static int compare_names(const void *a, const void *b)
{
	return strcmp(a, b);
}

/* The names a listing of directory DIR shows, in order, joined by spaces,
   into OUT; how many, or -1 if it cannot be listed. */
static int listing(const char *dir, char *out, size_t cap)
{
	DIR *d = opendir(dir);
	if (!d)
		return -1;
	char names[64][256];
	int n = 0;
	struct dirent *e;
	while ((e = readdir(d)) && n < 64) {
		if (strcmp(e->d_name, ".") && strcmp(e->d_name, ".."))
			snprintf(names[n++], sizeof names[0], "%s", e->d_name);
	}
	closedir(d);
	qsort(names, n, sizeof names[0], compare_names);
	out[0] = 0;
	for (int i = 0; i < n; i++)
		snprintf(out + strlen(out), cap - strlen(out), "%s%s", i ? " " : "", names[i]);
	return n;
}

/* Writes TEXT to the file PATH: whether it did. */
static int put(const char *path, const char *text)
{
	int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
	int ok = fd >= 0 && write(fd, text, strlen(text)) == (ssize_t)strlen(text);
	if (fd >= 0)
		close(fd);
	return ok;
}

/* Whether the file PATH holds TEXT, and nothing else. */
static int holds(const char *path, const char *text)
{
	char got[256];
	int fd = open(path, O_RDONLY);
	ssize_t n = fd >= 0 ? read(fd, got, sizeof got) : -1;
	if (fd >= 0)
		close(fd);
	return n == (ssize_t)strlen(text) && !memcmp(got, text, n);
}

/* Whether the symbolic link PATH holds the path TARGET. */
static int link_holds(const char *path, const char *target)
{
	char got[PATH_MAX + 1];
	ssize_t n = readlink(path, got, sizeof got);
	return n == (ssize_t)strlen(target) && !memcmp(got, target, n);
}

/* Whether A and B lead to one file. */
static int same_file(const char *a, const char *b)
{
	struct stat x, y;
	return !stat(a, &x) && !stat(b, &y) && x.st_dev == y.st_dev && x.st_ino == y.st_ino;
}

/* How many names the file PATH leads to has, or -1. */
static int names_of(const char *path)
{
	struct stat st;
	return stat(path, &st) ? -1 : (int)st.st_nlink;
}

/* The permission bits of what PATH leads to, or -1. */
static int bits_of(const char *path)
{
	struct stat st;
	return stat(path, &st) ? -1 : (int)(st.st_mode & 07777);
}

/* Whether the call that returned R failed, with error E. */
static int refused(long r, int e)
{
	return r < 0 && errno == e;
}

/* Whether the path of the working directory ends with END. */
static int working_in(const char *end)
{
	char now[PATH_MAX];
	return getcwd(now, sizeof now) && strlen(now) > strlen(end) && !strcmp(now + strlen(now) - strlen(end), end);
}

static int links_walked;

/* Removes what `nftw` comes to, counting the links. */
static int remove_walked(const char *path, const struct stat *st, int kind, struct FTW *where)
{
	(void)st;
	(void)where;
	links_walked += kind == FTW_SL;
	return remove(path);
}

/* Symbolic links: what they hold, as it was given; which calls tell of a
   link and which of what it leads to; what `..` is after one; and where
   following them ends. All in a directory of their own, `links`, which
   goes again as a program that knows links removes a tree. */
static void check_symbolic_links(void)
{
	char buf[PATH_MAX + 1], dir[PATH_MAX - 16], path[PATH_MAX];
	struct stat st, to;
	if (mkdir("links", 0755) || chdir("links") || !getcwd(dir, sizeof dir)) {
		CHECK("a directory for links", 0, "there is none");
		return;
	}
	CHECK("what links lead to", put("file", "text") && !mkdir("dir", 0755) && put("dir/inside", "inside"),
	      "it cannot be made");
	CHECK("symlink", !symlink("file", "to-file") && !symlink("dir", "to-dir") && !symlink("missing", "nowhere"),
	      "symlink failed");

	/* What a link holds: as much of it as there is room for, with no NUL
	   after it. */
	memset(buf, 'x', sizeof buf);
	ssize_t n = readlink("to-file", buf, sizeof buf);
	CHECK("readlink", n == 4 && !memcmp(buf, "filex", 5), "%zd bytes", n);
	memset(buf, 'x', sizeof buf);
	n = readlink("to-file", buf, 2);
	CHECK("readlink with little room", n == 2 && !memcmp(buf, "fix", 3), "%zd bytes", n);
	int none = refused(readlink("file", buf, 9), EINVAL) && refused(readlink("dir", buf, 9), EINVAL) &&
		   refused(readlink("missing", buf, 9), ENOENT) && refused(readlink("file/x", buf, 9), ENOTDIR);
	CHECK("readlink of what is no link", none, "it read one");
	/* A link holds what it was given, whatever that says. */
	const char *odd = "no//such/./place/../\303\251 x/";
	CHECK("a link's path is kept as it is", !symlink(odd, "odd") && link_holds("odd", odd), "it is another");
	CHECK("a link that holds nothing", refused(symlink("", "empty"), ENOENT), "made");
	for (int i = 0; i < PATH_MAX; i++)
		buf[i] = i % 200 == 199 ? '/' : 'a';
	buf[PATH_MAX] = 0;
	CHECK("a link that holds too much", refused(symlink(buf, "long"), ENAMETOOLONG), "made");
	buf[PATH_MAX - 1] = 0;
	CHECK("a link that holds the longest path", !symlink(buf, "long") && link_holds("long", buf), "it does not");

	/* Of the link, or of what it leads to. */
	int told = !lstat("to-file", &st) && !stat("to-file", &to);
	CHECK("lstat tells of a link", told && st.st_mode == (S_IFLNK | 0777) && st.st_size == 4 && st.st_nlink == 1,
	      "mode %o, size %lld", st.st_mode, (long long)st.st_size);
	CHECK("stat tells of what it leads to", told && S_ISREG(to.st_mode) && to.st_ino != st.st_ino &&
	      same_file("to-file", "file") && same_file("to-dir", "dir"), "mode %o", to.st_mode);
	struct stat at;
	struct statx stx;
	int same = !fstatat(AT_FDCWD, "to-file", &at, AT_SYMLINK_NOFOLLOW) && at.st_ino == st.st_ino &&
		   !fstatat(AT_FDCWD, "to-file", &at, 0) && at.st_ino == to.st_ino &&
		   !statx(AT_FDCWD, "to-file", AT_SYMLINK_NOFOLLOW, STATX_BASIC_STATS, &stx) &&
		   stx.stx_ino == st.st_ino && S_ISLNK(stx.stx_mode);
	CHECK("fstatat and statx tell of either", same, "they do not");
	CHECK("a slash after a link's name", !lstat("to-dir/", &st) && S_ISDIR(st.st_mode) &&
	      refused(lstat("to-file/", &st), ENOTDIR), "mode %o", st.st_mode);
	int nowhere = refused(stat("nowhere", &st), ENOENT) && refused(access("nowhere", F_OK), ENOENT) &&
		      refused(open("nowhere", O_RDONLY), ENOENT) && !lstat("nowhere", &st) && S_ISLNK(st.st_mode) &&
		      !faccessat(AT_FDCWD, "nowhere", F_OK, AT_SYMLINK_NOFOLLOW);
	CHECK("a link that leads nowhere", nowhere, "it leads somewhere");

	/* Files are opened where links lead, the last name's too, unless the
	   program says that one is none. */
	CHECK("a file through a link", holds("to-file", "text") && put("to-file", "other") && holds("file", "other") &&
	      link_holds("to-file", "file"), "not the same file");
	CHECK("truncate through a link", !truncate("to-file", 3) && holds("file", "oth"), "it did not");
	CHECK("a directory through a link", listing("to-dir", buf, sizeof buf) == 1 && !strcmp(buf, "inside") &&
	      holds("to-dir/inside", "inside"), "it lists '%s'", buf);
	int followed = open("to-dir/inside", O_RDONLY | O_NOFOLLOW);
	int not = refused(open("to-file", O_RDONLY | O_NOFOLLOW), ELOOP) &&
		  refused(open("to-dir", O_RDONLY | O_NOFOLLOW), ELOOP) &&
		  refused(open("nowhere", O_WRONLY | O_CREAT | O_NOFOLLOW, 0644), ELOOP) &&
		  refused(open("to-dir", O_RDONLY | O_DIRECTORY | O_NOFOLLOW), ENOTDIR);
	CHECK("O_NOFOLLOW, of the last name alone", not && followed >= 0, "opened one, or none");
	close(followed);
	CHECK("O_EXCL at a link", refused(open("nowhere", O_WRONLY | O_CREAT | O_EXCL, 0644), EEXIST) &&
	      refused(open("to-file", O_WRONLY | O_CREAT | O_EXCL, 0644), EEXIST), "opened one");
	int taken = refused(mkdir("nowhere", 0755), EEXIST) && refused(symlink("file", "nowhere"), EEXIST) &&
		    refused(link("file", "nowhere"), EEXIST);
	CHECK("a link's name is taken", taken && refused(lstat("missing", &st), ENOENT), "it was given again");
	CHECK("a file made where a link leads", put("nowhere", "new") && holds("missing", "new") &&
	      link_holds("nowhere", "missing") && !unlink("missing"), "it was not");

	int seen = 0;
	DIR *d = opendir(".");
	for (struct dirent *e; d && (e = readdir(d));) {
		if (!strcmp(e->d_name, "to-file") && e->d_type == DT_LNK && !lstat("to-file", &st) &&
		    e->d_ino == st.st_ino)
			seen |= 1;
		seen |= !strcmp(e->d_name, "to-dir") && e->d_type == DT_LNK ? 2 : 0;
		seen |= !strcmp(e->d_name, "nowhere") && e->d_type == DT_LNK ? 4 : 0;
	}
	if (d)
		closedir(d);
	CHECK("links in a listing", seen == 7, "seen %d", seen);

	/* `..` after a link leaves the directory the link leads to, in what a
	   link holds too, which starts from where the link is. */
	int made = !mkdir("far", 0755) && !mkdir("far/away", 0755) && put("far/near", "near") &&
		   put("near", "here") && !symlink("far/away", "jump") && !symlink("jump/../near", "round") &&
		   !symlink("../near", "far/away/up");
	CHECK(".. after a link", made && holds("jump/../near", "near") && holds("jump/../../near", "here") &&
	      same_file("jump/..", "far") && same_file("jump/.", "far/away"), "it is elsewhere");
	CHECK(".. in a link", holds("round", "near") && holds("jump/up", "near"), "it is elsewhere");
	CHECK(".. after a link to no directory", refused(stat("to-file/..", &st), ENOTDIR) &&
	      refused(stat("nowhere/..", &st), ENOENT), "it is somewhere");
	snprintf(path, sizeof path, "%s/far", dir);
	CHECK("a link that holds an absolute path", !symlink(path, "absolute") && holds("absolute/near", "near") &&
	      holds("absolute/away/../../near", "here"), "it leads elsewhere");
	snprintf(path, sizeof path, "%s/far/near", dir);
	char *real = realpath("jump/../../round", 0);
	CHECK("realpath", real && !strcmp(real, path) && !realpath("nowhere", 0) && errno == ENOENT, "'%s'",
	      real ? real : "none");
	free(real);

	/* The working directory is where a link led, by its own name. */
	CHECK("chdir through a link", !chdir("jump") && working_in("/links/far/away") && holds("../near", "near") &&
	      !chdir("..") && working_in("/links/far") && !chdir(".."), "%s", getcwd(buf, sizeof buf));
	int fd = open("jump", O_RDONLY | O_DIRECTORY);
	int near = openat(fd, "../near", O_RDONLY);
	n = read(near, buf, sizeof buf);
	CHECK("a directory opened through a link", n == 4 && !memcmp(buf, "near", 4) && !fchdir(fd) &&
	      working_in("/links/far/away") && !chdir("../.."), "read %zd bytes", n);
	close(near);
	n = symlinkat("up", fd, "again") ? -1 : readlinkat(fd, "again", buf, sizeof buf);
	CHECK("links from a directory's descriptor", n == 2 && !memcmp(buf, "up", 2) &&
	      holds("far/away/again", "near") && !unlinkat(fd, "again", 0) &&
	      refused(lstat("far/away/again", &st), ENOENT), "read %zd bytes", n);
	close(fd);

	/* Round and round; and as many links as a path may lead through, and
	   one more. */
	int loops = !symlink("self", "self") && !symlink("ping", "pong") && !symlink("pong", "ping");
	CHECK("links that lead round", loops && refused(stat("self", &st), ELOOP) &&
	      refused(open("ping", O_RDONLY), ELOOP) && refused(chdir("pong/x"), ELOOP) && !lstat("self", &st),
	      "they lead somewhere");
	int chained = 1;
	for (int i = 1; i <= 41; i++) {
		char name[16], next[16];
		snprintf(name, sizeof name, "chain%d", i);
		snprintf(next, sizeof next, i == 1 ? "file" : "chain%d", i - 1);
		chained &= !symlink(next, name);
	}
	CHECK("forty links, and one more", chained && holds("chain40", "oth") && refused(stat("chain41", &st), ELOOP),
	      "too few, or too many");

	/* Moving and removing are about the link, and leave what it leads to. */
	CHECK("a link to a directory is none", refused(rmdir("to-dir"), ENOTDIR) && refused(unlink("to-dir/"), ENOTDIR),
	      "removed");
	CHECK("a link moved", !rename("to-dir", "moved") && link_holds("moved", "dir") &&
	      holds("moved/inside", "inside") && refused(lstat("to-dir", &st), ENOENT), "it was not");
	CHECK("a file moved onto a link", put("fresh", "fresh") && !rename("fresh", "to-file") &&
	      !lstat("to-file", &st) && S_ISREG(st.st_mode) && holds("to-file", "fresh") && holds("file", "oth"),
	      "mode %o", st.st_mode);
	CHECK("a link removed", !unlink("moved") && !unlink("nowhere") && holds("dir/inside", "inside"), "or more");

	/* A tree with links in it is walked, and removed, as it is. */
	int left = chdir("..") || symlink("../file", "links/dir/out") || mkdir("next", 0755) ||
		   !put("next/kept", "kept") || symlink("../next", "links/next");
	int gone = !left && !nftw("links", remove_walked, 8, FTW_DEPTH | FTW_PHYS) &&
		   refused(lstat("links", &st), ENOENT);
	/* odd, long, jump, round, up, absolute, self, ping, pong, the chain, and
	   the two just made. */
	CHECK("a tree with links removed", gone && links_walked == 9 + 41 + 2 && holds("next/kept", "kept"),
	      "%d links", links_walked);
	CHECK("what they led to is left", !unlink("next/kept") && !rmdir("next"), "it is not");
}

/* Files of more than one name (`link`), and how many each has. In a
   directory of their own, `names`. */
static void check_names(void)
{
	struct stat a, b;
	char text[8] = { 0 };
	if (mkdir("names", 0755) || chdir("names")) {
		CHECK("a directory for names", 0, "there is none");
		return;
	}
	int linked = put("one", "1") && !link("one", "two") && !stat("one", &a) && !stat("two", &b);
	CHECK("link", linked && a.st_ino == b.st_ino && a.st_dev == b.st_dev && a.st_nlink == 2 && b.st_nlink == 2,
	      "%d and %d names", names_of("one"), names_of("two"));
	CHECK("one file by either name", put("two", "both") && holds("one", "both"), "they are two");
	int not = refused(link("one", "two"), EEXIST) && refused(link("none", "three"), ENOENT) &&
		  refused(link("one", "none/three"), ENOENT) && refused(link("one", "two/three"), ENOTDIR);
	CHECK("link where it cannot be", not && names_of("one") == 2, "it was made");
	CHECK("a directory has one name", !mkdir("folder", 0755) && refused(link("folder", "three"), EPERM), "or two");
	/* A symbolic link is a file of its own, and is linked itself unless it
	   is to be followed. */
	CHECK("another name for a symbolic link", !symlink("one", "soft") && !link("soft", "soft-too") &&
	      link_holds("soft-too", "one") && !lstat("soft", &a) && a.st_nlink == 2 && names_of("one") == 2,
	      "%d names", (int)a.st_nlink);
	CHECK("AT_SYMLINK_FOLLOW", !linkat(AT_FDCWD, "soft", AT_FDCWD, "three", AT_SYMLINK_FOLLOW) &&
	      !lstat("three", &a) && S_ISREG(a.st_mode) && a.st_nlink == 3 && same_file("one", "three"), "%d names",
	      names_of("one"));
	CHECK("one name moved to another of the file", !rename("one", "two") && names_of("one") == 3 &&
	      same_file("one", "two"), "%d names", names_of("two"));
	CHECK("a name given to another file", put("four", "4") && !rename("four", "three") && holds("three", "4") &&
	      names_of("three") == 1 && names_of("one") == 2 && holds("one", "both"), "%d names", names_of("one"));
	int fd = open("one", O_RDONLY);
	CHECK("a file with a name left", !unlink("one") && holds("two", "both") && !fstat(fd, &a) && a.st_nlink == 1,
	      "%d names", names_of("two"));
	CHECK("a file with none, still open", !unlink("two") && !fstat(fd, &a) && a.st_nlink == 0 &&
	      read(fd, text, sizeof text) == 4 && !memcmp(text, "both", 4), "%d names", (int)a.st_nlink);
	close(fd);
	/* A file is in one file system alone. */
	char far[64];
	snprintf(far, sizeof far, "/dev/shm/posix-names-%d", (int)getpid());
	int apart = refused(link(program, "linked"), EXDEV) && refused(link("three", far), EXDEV) &&
		    refused(rename("three", far), EXDEV);
	CHECK("names in another file system", apart && holds("three", "4"), "one was made");
	CHECK("no symbolic links in the system's", refused(symlink("three", "/system/soft"), EROFS) &&
	      refused(symlink("three", "/dev/soft"), EROFS) && refused(symlink("three", "/dev/shm/soft"), EROFS) &&
	      refused(symlink("three", "/dev/null"), EEXIST), "errno %d", errno);
	if (chdir("..") || nftw("names", remove_walked, 8, FTW_DEPTH | FTW_PHYS))
		CHECK("the names removed", 0, "some are left");
}

/* Starts the program PATH as `posix child umask`, which exits with its
   umask: its exit status, or the error it could not be started with, less
   than 0. */
static int umask_of(const char *path)
{
	char *argv[] = { "posix", "child", "umask", 0 };
	pid_t pid;
	int status = 0, r = posix_spawn(&pid, path, 0, 0, argv, environ);
	if (r)
		return -r;
	return waitpid(pid, &status, 0) == pid && WIFEXITED(status) ? WEXITSTATUS(status) : -ECHILD;
}

/* Permission bits: a file has those it is made with, less the umask, or is
   given (`chmod`), and every program sees them. What `access` says goes by
   them, but nobody is kept from a file: the one user owns them all. */
static void check_permissions(void)
{
	struct stat st;
	mode_t before = umask(027);
	CHECK("umask", before == 022 && umask(027) == 027, "%o before", before);
	int fd = open("made", O_RDWR | O_CREAT | O_EXCL, 0666);
	CHECK("a file's bits, less the umask", fd >= 0 && bits_of("made") == 0640 && !fstat(fd, &st) &&
	      st.st_mode == (S_IFREG | 0640), "%o", bits_of("made"));
	CHECK("a directory's", !mkdir("room", 0777) && bits_of("room") == 0750, "%o", bits_of("room"));
	umask(0);
	int all = open("open-to-all", O_WRONLY | O_CREAT, 0666);
	CHECK("bits with no umask", all >= 0 && bits_of("open-to-all") == 0666 && !mkdir("sticky", 01777) &&
	      bits_of("sticky") == 01777, "%o and %o", bits_of("open-to-all"), bits_of("sticky"));
	close(all);
	umask(022);
	int again = open("made", O_WRONLY | O_CREAT, 0600);
	CHECK("a file that is there keeps its bits", again >= 0 && bits_of("made") == 0640, "%o", bits_of("made"));
	close(again);
	/* What makes a file writes it, whatever its bits say to others. */
	int once = open("once", O_WRONLY | O_CREAT | O_EXCL, 0400);
	CHECK("a file made to be read alone", once >= 0 && write(once, "x", 1) == 1 && bits_of("once") == 0400, "%o",
	      bits_of("once"));
	close(once);
	char file[] = "temporary-XXXXXX", dir[] = "temporary-XXXXXX";
	int temporary = mkstemp(file);
	CHECK("temporary files are the user's alone", temporary >= 0 && bits_of(file) == 0600 && mkdtemp(dir) &&
	      bits_of(dir) == 0700, "%o and %o", bits_of(file), bits_of(dir));
	close(temporary);

	CHECK("chmod", !chmod("made", 0600) && bits_of("made") == 0600 && !chmod("room", 0711) &&
	      bits_of("room") == 0711, "%o and %o", bits_of("made"), bits_of("room"));
	CHECK("fchmod", !fchmod(fd, 07751) && !fstat(fd, &st) && st.st_mode == (S_IFREG | 07751) &&
	      bits_of("made") == 07751, "%o", bits_of("made"));
	/* As programs copy a file's bits: all that `stat` says. */
	CHECK("chmod with a file's type", !stat("once", &st) && !chmod("made", st.st_mode) && bits_of("made") == 0400,
	      "%o", bits_of("made"));
	CHECK("chmod of nothing", refused(chmod("none", 0644), ENOENT) && refused(chmod("made/", 0644), ENOTDIR),
	      "it changed something");
	CHECK("chmod through a link", !symlink("made", "soft") && !chmod("soft", 0640) && bits_of("made") == 0640 &&
	      !lstat("soft", &st) && st.st_mode == (S_IFLNK | 0777), "%o", bits_of("made"));
	CHECK("a link has no bits to change", refused(fchmodat(AT_FDCWD, "soft", 0600, AT_SYMLINK_NOFOLLOW),
	      EOPNOTSUPP) && bits_of("made") == 0640 && !fchmodat(AT_FDCWD, "made", 0604, AT_SYMLINK_NOFOLLOW) &&
	      bits_of("made") == 0604, "%o", bits_of("made"));
	CHECK("bits stay with a file", put("soft", "text") && !link("made", "too") && !rename("made", "moved") &&
	      bits_of("moved") == 0604 && bits_of("too") == 0604, "%o and %o", bits_of("moved"), bits_of("too"));
	close(fd);

	int read_alone = !chmod("moved", 0444) && !access("moved", R_OK) && refused(access("moved", W_OK), EACCES) &&
			 refused(access("moved", R_OK | X_OK), EACCES) &&
			 refused(faccessat(AT_FDCWD, "moved", W_OK, AT_EACCESS), EACCES);
	CHECK("access to a file to read alone", read_alone, "%o", bits_of("moved"));
	CHECK("access by the owner's bits", !chmod("moved", 0077) && refused(access("moved", R_OK), EACCES) &&
	      !access("moved", F_OK) && !chmod("moved", 0700) && !access("moved", R_OK | W_OK | X_OK), "%o",
	      bits_of("moved"));
	CHECK("access to a directory", !access("room", R_OK | W_OK | X_OK), "%o", bits_of("room"));
	/* Unlike on Linux, which keeps a file from its owner too. */
	CHECK("nobody is kept from a file", !chmod("moved", 0) && holds("moved", "text") && put("moved", "more") &&
	      holds("too", "more") && bits_of("too") == 0, "%o", bits_of("moved"));
	CHECK("bits of the system image", stat("/system", &st) == 0 && (st.st_mode & 07777) == 0555 &&
	      bits_of(program) == 0555 && refused(chmod(program, 0755), EROFS), "%o and %o", st.st_mode,
	      bits_of(program));

	/* A child starts with its parent's umask, and has its own. */
	umask(077);
	CHECK("a program's umask", umask_of(program) == 077, "%o", umask_of(program));
	pid_t pid = fork();
	if (pid == 0)
		_exit(umask(0) == 077 && umask(0) == 0 ? 0 : 1);
	int status = -1;
	int waited = pid > 0 && waitpid(pid, &status, 0) == pid;
	CHECK("a copy's umask", waited && status == 0, "status %#x", status);
	pid = vfork();
	if (pid == 0) {
		umask(0);
		_exit(0);
	}
	waited = pid > 0 && waitpid(pid, &status, 0) == pid;
	before = umask(022);
	CHECK("a umask of its own", waited && before == 077, "%o", before);

	const char *left[] = { "open-to-all", "once", file, "soft", "moved", "too", "room", "sticky", dir };
	int removed = 0;
	for (size_t i = 0; i < sizeof left / sizeof *left; i++)
		removed += !remove(left[i]);
	CHECK("their files removed", removed == sizeof left / sizeof *left, "%d of them", removed);
}

/* Copies the file FROM to TO, which is made with the bits MODE: whether it
   did. */
static int copy_as(const char *from, const char *to, mode_t mode)
{
	char block[65536];
	int in = open(from, O_RDONLY), out = open(to, O_WRONLY | O_CREAT | O_EXCL, mode);
	ssize_t n = in < 0 || out < 0 ? -1 : 1;
	while (n > 0) {
		n = read(in, block, sizeof block);
		if (n > 0 && write(out, block, n) != n)
			n = -1;
	}
	if (in >= 0)
		close(in);
	if (out >= 0)
		close(out);
	return n == 0;
}

/* What can be run: a program, or a script, whose bits let its owner. One
   made with the bits most files are made with has not been given any, and
   can be run too, as nobody on Veda has to say what a program is. */
static void check_running(void)
{
	char line[PATH_MAX + 16];
	umask(022);
	CHECK("a copy of a program runs", copy_as(program, "copied", 0666) && bits_of("copied") == 0755 &&
	      !access("copied", X_OK) && umask_of("copied") == 022, "%o, %d", bits_of("copied"), umask_of("copied"));
	CHECK("but not with bits that say otherwise", !chmod("copied", 0644) && bits_of("copied") == 0644 &&
	      refused(access("copied", X_OK), EACCES) && umask_of("copied") == -EACCES, "%o, %d", bits_of("copied"),
	      umask_of("copied"));
	CHECK("nor made with them", copy_as(program, "private", 0600) && bits_of("private") == 0600 &&
	      umask_of("private") == -EACCES && !chmod("private", 0700) && umask_of("private") == 022, "%o, %d",
	      bits_of("private"), umask_of("private"));
	/* By the owner's bits: the one user is every file's. */
	CHECK("nor by others' bits", !chmod("private", 0677) && umask_of("private") == -EACCES, "%d",
	      umask_of("private"));
	/* A script's interpreter is given the name the script was run by: here
	   the mode of `posix child`. */
	snprintf(line, sizeof line, "#!%s child\n", program);
	char *argv[] = { "script", 0 };
	pid_t pid;
	int status = 0;
	int r = put("umask", line) ? posix_spawn(&pid, "umask", 0, 0, argv, environ) : -1;
	int ran = !r && waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 022;
	CHECK("a script runs", ran && bits_of("umask") == 0755, "%d, status %#x", r, status);
	r = chmod("umask", 0644) ? -1 : posix_spawn(&pid, "umask", 0, 0, argv, environ);
	CHECK("but not with bits that say otherwise", r == EACCES, "%d", r);
	CHECK("a text is no program", put("text", "text") && bits_of("text") == 0644 && umask_of("text") == -EACCES &&
	      !chmod("text", 0755) && umask_of("text") == -ENOEXEC, "%o, %d", bits_of("text"), umask_of("text"));
	CHECK("a program through a link", !chmod("copied", 0755) && !symlink("copied", "to-copied") &&
	      !symlink("to-copied", "to-link") && umask_of("to-link") == 022, "%d", umask_of("to-link"));
	CHECK("a link to no program", !unlink("copied") && umask_of("to-link") == -ENOENT, "%d", umask_of("to-link"));
	CHECK("nor is a directory one", umask_of(".") == -EACCES, "%d", umask_of("."));
	const char *left[] = { "private", "umask", "text", "to-copied", "to-link" };
	for (size_t i = 0; i < sizeof left / sizeof *left; i++)
		unlink(left[i]);
}

/* Owners and groups: a file is its maker's, and is told to be whose a
   program says from then on (Linux lets an administrator alone say so),
   which changes nothing else. */
static void check_owners(void)
{
	struct stat st, link;
	int fd = open("mine", O_RDWR | O_CREAT | O_EXCL, 0644);
	int own = fd >= 0 && !fstat(fd, &st) && st.st_uid == getuid() && st.st_gid == getgid() &&
		  !mkdir("ours", 0755) && !stat("ours", &st) && st.st_uid == getuid() && st.st_gid == getgid() &&
		  !symlink("mine", "soft") && !lstat("soft", &st) && st.st_uid == getuid() && st.st_gid == getgid();
	CHECK("a new file is its maker's", own, "owner %u, group %u", st.st_uid, st.st_gid);
	CHECK("chown", !chown("mine", 5, 6) && !stat("mine", &st) && st.st_uid == 5 && st.st_gid == 6, "%u:%u",
	      st.st_uid, st.st_gid);
	CHECK("chown of the one alone", !chown("mine", -1, 7) && !stat("mine", &st) && st.st_uid == 5 &&
	      st.st_gid == 7 && !fchown(fd, 8, -1) && !fstat(fd, &st) && st.st_uid == 8 && st.st_gid == 7, "%u:%u",
	      st.st_uid, st.st_gid);
	CHECK("lchown, of a link", !lchown("soft", 9, 10) && !lstat("soft", &link) && link.st_uid == 9 &&
	      link.st_gid == 10 && !stat("soft", &st) && st.st_uid == 8 && st.st_gid == 7, "%u:%u", st.st_uid,
	      st.st_gid);
	CHECK("chown through a link", !chown("soft", 11, 12) && !stat("mine", &st) && st.st_uid == 11 &&
	      st.st_gid == 12 && !lstat("soft", &link) && link.st_uid == 9, "%u:%u", st.st_uid, st.st_gid);
	CHECK("another's file is still the user's to change", put("mine", "text") && holds("mine", "text") &&
	      !chmod("mine", 0600) && bits_of("mine") == 0600 && !chown("mine", getuid(), getgid()), "it is not");
	CHECK("chown of nothing", refused(chown("none", 5, 6), ENOENT), "it is someone's");
	close(fd);
	CHECK("their files removed", !unlink("mine") && !unlink("soft") && !rmdir("ours"), "some are left");
}

/* Whether time A is after B. */
static int after(struct timespec a, struct timespec b)
{
	return a.tv_sec > b.tv_sec || (a.tv_sec == b.tv_sec && a.tv_nsec > b.tv_nsec);
}

/* Sets the time of the last change of PATH to the first second of a
   minute long ago, waits until a later change has a later time, and
   returns what `stat` says then (`st_mtim` that time, `st_ctim` now). */
static struct stat aged(const char *path)
{
	struct timespec set[2] = { { .tv_nsec = UTIME_OMIT }, { .tv_sec = 1000000020, .tv_nsec = 123456789 } };
	struct stat st = { 0 };
	if (utimensat(AT_FDCWD, path, set, 0) || stat(path, &st))
		CHECK("a time set", 0, "%s", path);
	usleep(20000);
	return st;
}

/* The times of a file: of the last change of its contents, of the last
   change of what is known of it, and when it was made (`statx`); and what
   sets them. */
static void check_times_of_files(void)
{
	struct stat was, is;
	struct statx x, y;
	time_t now = time(0);
	int fd = open("timed", O_RDWR | O_CREAT | O_EXCL, 0644);
	int made = fd >= 0 && !fstat(fd, &is) && !statx(AT_FDCWD, "timed", 0, STATX_BASIC_STATS | STATX_BTIME, &x);
	CHECK("a new file's times", made && is.st_mtim.tv_sec >= now - 60 && is.st_mtim.tv_sec <= now + 60 &&
	      is.st_ctim.tv_sec >= now - 60 && is.st_ctim.tv_sec <= now + 60, "%lld and %lld, now %lld",
	      (long long)is.st_mtim.tv_sec, (long long)is.st_ctim.tv_sec, (long long)now);
	CHECK("when it was made", made && (x.stx_mask & STATX_BTIME) && x.stx_btime.tv_sec >= now - 60 &&
	      x.stx_btime.tv_sec <= now + 60, "%lld", (long long)x.stx_btime.tv_sec);
	was = aged("timed");
	CHECK("a time set is kept to the nanosecond", was.st_mtim.tv_sec == 1000000020 &&
	      was.st_mtim.tv_nsec == 123456789 && after(was.st_ctim, is.st_ctim), "%lld.%09ld",
	      (long long)was.st_mtim.tv_sec, was.st_mtim.tv_nsec);
	/* What is known of a file changes, and its contents do not. */
	int bits = !chmod("timed", 0600) && !stat("timed", &is) && after(is.st_ctim, was.st_ctim) &&
		   !after(is.st_mtim, was.st_mtim);
	was = aged("timed");
	int named = !link("timed", "timed-too") && !stat("timed", &is) && after(is.st_ctim, was.st_ctim) &&
		    !after(is.st_mtim, was.st_mtim);
	CHECK("a change of its bits, and of its names", bits && named, "%d, %d", bits, named);
	was = aged("timed");
	CHECK("a change of its contents", write(fd, "x", 1) == 1 && !stat("timed", &is) &&
	      after(is.st_mtim, was.st_mtim) && after(is.st_ctim, was.st_ctim), "changed at %lld",
	      (long long)is.st_mtim.tv_sec);
	was = aged("timed");
	CHECK("reading changes none", holds("timed", "x") && !stat("timed", &is) && !after(is.st_mtim, was.st_mtim) &&
	      !after(is.st_ctim, was.st_ctim), "changed at %lld", (long long)is.st_mtim.tv_sec);
	CHECK("it was made when it was", !statx(AT_FDCWD, "timed-too", 0, STATX_BTIME, &y) &&
	      (y.stx_mask & STATX_BTIME) && y.stx_btime.tv_sec == x.stx_btime.tv_sec &&
	      y.stx_btime.tv_nsec == x.stx_btime.tv_nsec, "%lld", (long long)y.stx_btime.tv_sec);
	CHECK("futimens, now", !futimens(fd, 0) && !fstat(fd, &is) && after(is.st_mtim, was.st_mtim) &&
	      is.st_mtim.tv_sec >= now - 60, "%lld", (long long)is.st_mtim.tv_sec);
	struct timespec both[2] = { { .tv_nsec = UTIME_NOW }, { .tv_nsec = UTIME_NOW } };
	was = aged("timed");
	CHECK("UTIME_NOW", !utimensat(AT_FDCWD, "timed", both, 0) && !stat("timed", &is) &&
	      after(is.st_mtim, was.st_mtim), "%lld", (long long)is.st_mtim.tv_sec);

	/* Neither of the two: nothing is looked at. */
	struct timespec neither[2] = { { .tv_nsec = UTIME_OMIT }, { .tv_nsec = UTIME_OMIT } };
	struct timespec wrong[2] = { { 0 }, { .tv_nsec = 1000000000 } };
	was = aged("timed");
	CHECK("UTIME_OMIT", !utimensat(AT_FDCWD, "timed", neither, 0) && !utimensat(AT_FDCWD, "none", neither, 0) &&
	      !stat("timed", &is) && !after(is.st_mtim, was.st_mtim) && !after(is.st_ctim, was.st_ctim),
	      "a time changed");
	CHECK("no time", refused(utimensat(AT_FDCWD, "timed", wrong, 0), EINVAL) && !stat("timed", &is) &&
	      !after(is.st_mtim, was.st_mtim) && refused(utimensat(AT_FDCWD, "none", both, 0), ENOENT), "one was set");
	/* Through a link, or not. */
	CHECK("a link's times", !symlink("timed", "soft") && !utimensat(AT_FDCWD, "soft", both, AT_SYMLINK_NOFOLLOW) &&
	      !stat("timed", &is) && !after(is.st_mtim, was.st_mtim) && !utimensat(AT_FDCWD, "soft", both, 0) &&
	      !stat("timed", &is) && after(is.st_mtim, was.st_mtim), "%lld", (long long)is.st_mtim.tv_sec);

	/* A directory changes as its entries do, not as what they hold does. */
	int entered = !mkdir("dated", 0755);
	was = aged("dated");
	entered = entered && put("dated/entry", "") && !stat("dated", &is) && after(is.st_mtim, was.st_mtim);
	was = aged("dated");
	int written = put("dated/entry", "text") && !stat("dated", &is) && !after(is.st_mtim, was.st_mtim);
	int renamed = !rename("dated/entry", "dated/other") && !stat("dated", &is) && after(is.st_mtim, was.st_mtim);
	was = aged("dated");
	int left = !unlink("dated/other") && !stat("dated", &is) && after(is.st_mtim, was.st_mtim);
	CHECK("a directory's time", entered && written && renamed && left, "%d %d %d %d", entered, written, renamed,
	      left);
	close(fd);
	CHECK("their files removed", !unlink("timed") && !unlink("timed-too") && !unlink("soft") && !rmdir("dated"),
	      "some are left");
}

/* A socket's name in the file system: it has bits as a file has, and may be
   reached by a link's, which is no name to bind another to. */
static void check_names_of_sockets(void)
{
	struct sockaddr_un a, soft, broken;
	socklen_t len = unix_addr(&a, "named.sock"), soft_len = unix_addr(&soft, "soft.sock"),
		  broken_len = unix_addr(&broken, "broken.sock");
	umask(027);
	int s = socket(AF_UNIX, SOCK_STREAM, 0), c = socket(AF_UNIX, SOCK_STREAM, 0),
		t = socket(AF_UNIX, SOCK_STREAM, 0);
	int bound = !bind(s, (struct sockaddr *)&a, len) && !listen(s, 2);
	umask(022);
	CHECK("a socket's bits", bound && bits_of("named.sock") == 0750 && !chmod("named.sock", 0700) &&
	      bits_of("named.sock") == 0700, "%o", bits_of("named.sock"));
	CHECK("a socket through a link", !symlink("named.sock", "soft.sock") &&
	      !connect(c, (struct sockaddr *)&soft, soft_len), "not connected");
	CHECK("a link's name is no socket's", refused(bind(t, (struct sockaddr *)&soft, soft_len), EADDRINUSE) &&
	      !symlink("missing", "broken.sock") && refused(bind(t, (struct sockaddr *)&broken, broken_len),
	      EADDRINUSE) && refused(access("missing", F_OK), ENOENT), "bound");
	close(s);
	close(c);
	close(t);
	CHECK("their names removed", !unlink("named.sock") && !unlink("soft.sock") && !unlink("broken.sock"),
	      "some are left");
}

/* Calls the code at CODE, a function that returns an int. */
static int run_code(void *code)
{
	int (*f)(void);
	memcpy(&f, &code, sizeof f);
	/* What was just written is code, as a JIT tells the processor. */
	__builtin___clear_cache((char *)code, (char *)code + 16);
	return f();
}

/* `posix child sandboxed-child`, started by a sandboxed program: what it
   inherits of the sandbox (its registry channel is cloned from the
   confined one). */
static int sandboxed_child(void)
{
	veda_handle_t ch;
	int r = veda_service_connect("display", &ch);
	CHECK("sandbox: its child reaches the service its parent kept", r == 0, "connect returned %d", r);
	if (r == 0)
		veda_close(ch);
	r = veda_service_connect("net", &ch);
	CHECK("sandbox: and no other", r < 0, "connected to the network service");
	errno = 0;
	CHECK("sandbox: nor the file system", access("/system", F_OK) != 0, "it reaches /system");
	return failures;
}

/* `posix child sandbox`: gives up, as the browser's page processes do, all
   of the file system but the system image (to read), the devices (to read;
   /dev/null to write) and a directory of its own (`kept`, in the parent's
   scratch directory, to write); every service but one (the window
   system's); and processes, the kernel log and new executable memory, but
   for a page made executable before, as a JIT's pool is. Then it tries
   each thing it gave up, and what it kept. It names its directory by a
   symbolic link to it: that brings both, the link and where it leads. */
static int sandboxed(void)
{
	char text[1024], dir[1024];
	if (!getcwd(dir, sizeof dir))
		return 99;
	CHECK("sandbox: the user's files are there before", access("/home/user", F_OK) == 0, "no /home/user");
	mkdir("kept", 0755);
	int fd = open("kept/before", O_WRONLY | O_CREAT | O_TRUNC, 0644);
	CHECK("sandbox: a file of its own", fd >= 0 && write(fd, "kept", 4) == 4, "cannot write kept/before");
	close(fd);
	fd = open("outside", O_WRONLY | O_CREAT | O_TRUNC, 0644);
	close(fd);
	const char *links[][2] = { { "kept", "to-kept" }, { "before", "kept/in" }, { "../outside", "kept/out" },
				   { "../made", "kept/make" }, { "/dev/zero", "kept/zero" } };
	for (int i = 0; i < 5; i++) {
		unlink(links[i][1]);
		CHECK("sandbox: a link in it or out of it", !symlink(links[i][0], links[i][1]), "%s: %s", links[i][1],
		      strerror(errno));
	}
	unlink("kept/home");
	unsigned char forty_two[] = VEDA_CODE_RETURNING(42), forty_three[] = VEDA_CODE_RETURNING(43);
	unsigned char *pool = mmap(0, VEDA_PAGE_SIZE, PROT_READ | PROT_WRITE | PROT_EXEC, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	CHECK("sandbox: an executable page, before", pool != MAP_FAILED, "mmap failed");
	if (pool == MAP_FAILED)
		return failures;
	memcpy(pool, forty_two, sizeof forty_two);
	CHECK("sandbox: code in it runs", run_code(pool) == 42, "it returned something else");

	/* The files. */
	struct veda_place places[] = { { "/system", 0 }, { "/dev", 0 }, { "/dev/null", 1 }, { "to-kept", 1 } };
	int r = veda_confine_files(places, 4);
	CHECK("sandbox: confining its files", r == 0, "returned %d", r);
	errno = 0;
	CHECK("sandbox: the user's files are not there", access("/home/user", F_OK) != 0 && errno == ENOENT,
	      "/home/user is there");
	errno = 0;
	CHECK("sandbox: nor anything outside its places", open("outside", O_RDONLY) < 0 && errno == ENOENT,
	      "it opened ./outside");
	errno = 0;
	CHECK("sandbox: nor can it be made", mkdir("/tmp/escape", 0755) != 0 && errno == ENOENT, "made /tmp/escape");
	/* Being given the devices to read reaches no other program's shared
	   memory. */
	errno = 0;
	CHECK("sandbox: nor others' shared memory", access("/dev/shm", F_OK) != 0 && errno == ENOENT,
	      "/dev/shm is there");
	CHECK("sandbox: the root lists the way to its places", listing("/", text, sizeof text) == 3 &&
	      !strcmp(text, "dev system tmp"), "it lists '%s'", text);
	listing(dir, text, sizeof text);
	CHECK("sandbox: its directory lists its place alone", !strcmp(text, "kept to-kept"), "it lists '%s'", text);
	struct stat st;
	CHECK("sandbox: a directory on the way counts what it shows", stat(dir, &st) == 0 && st.st_size == 2,
	      "size %ld", (long)st.st_size);
	fd = open("/system/tests/c/posix", O_RDONLY);
	char magic[4] = { 0 };
	CHECK("sandbox: the system image is read", fd >= 0 && read(fd, magic, 4) == 4 && !memcmp(magic, "\177ELF", 4),
	      "cannot read its program");
	close(fd);
	CHECK("sandbox: what it only reads says so", stat("/dev/zero", &st) == 0 && !(st.st_mode & 0222),
	      "mode %o", st.st_mode);
	errno = 0;
	CHECK("sandbox: nor is it changed", open("/dev/zero", O_WRONLY) < 0 && errno == EACCES, "opened /dev/zero to write");
	fd = open("/dev/null", O_WRONLY);
	CHECK("sandbox: what it may change is changed", fd >= 0 && write(fd, "x", 1) == 1, "cannot write /dev/null");
	close(fd);
	fd = open("kept/before", O_RDONLY);
	CHECK("sandbox: its own files, made before", fd >= 0 && read(fd, magic, 4) == 4 && !memcmp(magic, "kept", 4),
	      "cannot read kept/before");
	close(fd);
	fd = open("kept/after", O_WRONLY | O_CREAT, 0644);
	CHECK("sandbox: and made after", fd >= 0 && write(fd, "x", 1) == 1, "cannot write kept/after");
	/* As a database commits: what it changed is saved as anything is. */
	CHECK("sandbox: and synced", fsync(fd) == 0, "fsync failed: %s", strerror(errno));
	close(fd);
	/* What it may reach is asked of where a link leads, whoever made it. */
	CHECK("sandbox: a link leads to its own files", holds("kept/in", "kept") && holds("to-kept/in", "kept"),
	      "it does not");
	CHECK("sandbox: but not out", refused(open("kept/out", O_RDONLY), ENOENT) &&
	      refused(open("kept/make", O_WRONLY | O_CREAT, 0644), ENOENT) &&
	      refused(chmod("kept/out", 0600), ENOENT) && refused(open("kept/zero", O_WRONLY), EACCES) &&
	      link_holds("kept/out", "../outside"), "it does");
	CHECK("sandbox: nor does one it makes", !symlink("/home/user", "kept/home") &&
	      refused(access("kept/home", F_OK), ENOENT) && refused(open("kept/home/Documents", O_RDONLY), ENOENT) &&
	      refused(link("outside", "kept/stolen"), ENOENT) && refused(link("kept/after", "stolen"), ENOENT),
	      "it does");
	errno = 0;
	CHECK("sandbox: but not moved out", rename("kept/after", "moved") != 0 && errno == ENOENT, "moved it out");
	int u = socket(AF_UNIX, SOCK_STREAM, 0);
	struct sockaddr_un a;
	socklen_t len = abstract_addr(&a, "sandboxed", 9);
	errno = 0;
	CHECK("sandbox: no abstract socket names", bind(u, (struct sockaddr *)&a, len) != 0 && errno == EACCES,
	      "bound one");
	close(u);
	struct veda_place wider[] = { { "/", 0 } }, narrower[] = { { "/system", 0 }, { "/dev/null", 1 }, { "kept", 1 } };
	CHECK("sandbox: no wider again", veda_confine_files(wider, 1) == EACCES, "it widened them");
	CHECK("sandbox: narrower", veda_confine_files(narrower, 3) == 0, "it cannot narrow them");
	errno = 0;
	CHECK("sandbox: and narrower it is", access("/dev/zero", F_OK) != 0 && errno == ENOENT, "/dev/zero is there");

	/* The services. */
	const char *display[] = { "display" }, *more[] = { "display", "net" };
	r = veda_confine_services(display, 1);
	CHECK("sandbox: confining its services", r == 0, "returned %d", r);
	veda_handle_t ch;
	r = veda_service_connect("display", &ch);
	CHECK("sandbox: the service it kept", r == 0, "connect returned %d", r);
	if (r == 0)
		veda_close(ch);
	CHECK("sandbox: not the network's", veda_service_connect("net", &ch) < 0, "connected");
	CHECK("sandbox: nor the file system's, past its places", veda_service_connect("vfs", &ch) < 0, "connected");
	CHECK("sandbox: nor the launcher", veda_service_connect("launcher", &ch) < 0, "connected");
	r = veda_confine_services(more, 2);
	CHECK("sandbox: no more services again", r == 0 && veda_service_connect("net", &ch) < 0, "reaches the network");
	int s = socket(AF_INET, SOCK_STREAM, 0);
	struct sockaddr_in to = ipv4(htonl(INADDR_LOOPBACK), 80);
	errno = 0;
	CHECK("sandbox: no TCP connection", connect(s, (struct sockaddr *)&to, sizeof to) != 0 && errno == EACCES,
	      "connected");
	close(s);
	s = socket(AF_INET, SOCK_DGRAM, 0);
	errno = 0;
	CHECK("sandbox: no UDP", connect(s, (struct sockaddr *)&to, sizeof to) != 0 && errno == EACCES, "connected");
	close(s);
	char out[2048];
	int status = 0;
	r = spawn_child("sandboxed-child", out, sizeof out, &status);
	fputs(out, stdout);
	CHECK("sandbox: its child is confined alike", r == 0 && WIFEXITED(status) && WEXITSTATUS(status) == 0,
	      "status %#x", status);

	/* The kernel. */
	CHECK("sandbox: what the kernel does not know", veda_process_restrict(1u << 20) == EINVAL, "accepted");
	r = veda_process_restrict(VEDA_RESTRICT_LOG | VEDA_RESTRICT_PROCESSES | VEDA_RESTRICT_EXECUTE);
	CHECK("sandbox: giving up processes, the log and new executable memory", r == 0, "returned %d", r);
	pid_t pid;
	char *argv[] = { "posix", "child", "echo", 0 };
	r = posix_spawn(&pid, program, 0, 0, argv, environ);
	CHECK("sandbox: no process", r == EACCES, "posix_spawn returned %d", r);
	errno = 0;
	void *more_code = mmap(0, VEDA_PAGE_SIZE, PROT_READ | PROT_EXEC, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	CHECK("sandbox: no new executable memory", more_code == MAP_FAILED && errno == EACCES, "mapped it");
	void *data = mmap(0, VEDA_PAGE_SIZE, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	errno = 0;
	CHECK("sandbox: nor memory made executable", data != MAP_FAILED &&
	      mprotect(data, VEDA_PAGE_SIZE, PROT_READ | PROT_EXEC) != 0 && errno == EACCES, "made it executable");
	memcpy(pool, forty_three, sizeof forty_three);
	CHECK("sandbox: the page made before takes new code, which runs", run_code(pool) == 43, "it does not");
	return failures;
}

/* A sandbox (<veda/sandbox.h>), as the browser's page processes have
   theirs, in a child that gives up what it does not need and tries it. */
static void check_sandbox(void)
{
	char out[16384];
	int status = 0;
	int r = spawn_child("sandbox", out, sizeof out, &status);
	fputs(out, stdout);
	CHECK("a sandboxed child is refused what it gave up, and keeps the rest",
	      r == 0 && WIFEXITED(status) && WEXITSTATUS(status) == 0, "status %#x", status);
}

/* `posix child borrower LOAN`: confined to the system image and the
   devices, it takes LOAN (hexadecimal), of `lent` in the parent's scratch
   directory, as the browser's network process takes the folder of a page
   the user opens; it tries what the loan lends, and what it does not. */
static int borrower(const char *hex)
{
	unsigned char loan[VEDA_LOAN_SIZE], wrong[VEDA_LOAN_SIZE], mine[VEDA_LOAN_SIZE];
	char dir[1024], text[1024];
	if (!hex || strlen(hex) != 2 * VEDA_LOAN_SIZE || !getcwd(dir, sizeof dir))
		return 99;
	for (int i = 0; i < VEDA_LOAN_SIZE; i++)
		sscanf(hex + 2 * i, "%2hhx", &loan[i]);
	struct veda_place places[] = { { "/system", 0 }, { "/dev", 0 } };
	int r = veda_confine_files(places, 2);
	CHECK("loan: confining its files", r == 0, "returned %d", r);
	errno = 0;
	CHECK("loan: what is lent is not there before", access("lent/page.html", F_OK) != 0 && errno == ENOENT,
	      "it is there");
	memcpy(wrong, loan, sizeof wrong);
	wrong[VEDA_LOAN_SIZE - 1] ^= 1;
	CHECK("loan: another secret takes nothing", veda_borrow_files("lent", wrong) == EACCES, "it took something");
	CHECK("loan: nor does the loan, for another place",
	      veda_borrow_files("beside", loan) == EACCES && veda_borrow_files("lent/inside", loan) == EACCES &&
		      veda_borrow_files(dir, loan) == EACCES, "it took another place");
	CHECK("loan: a sandboxed program lends nothing", veda_lend_files("/system", mine) == EACCES, "it lent");
	r = veda_borrow_files("lent", loan);
	CHECK("loan: taken", r == 0, "returned %d", r);
	int fd = open("lent/page.html", O_RDONLY);
	memset(text, 0, sizeof text);
	CHECK("loan: what was lent is read", fd >= 0 && read(fd, text, sizeof text - 1) == 4 && !strcmp(text, "page"),
	      "read '%s'", text);
	close(fd);
	fd = open("lent/inside/picture", O_RDONLY);
	CHECK("loan: and what is inside it", fd >= 0, "cannot open lent/inside/picture");
	close(fd);
	CHECK("loan: a link leads to what is lent, and no further", holds("lent/in", "picture") &&
	      refused(open("lent/out", O_RDONLY), ENOENT), "it does not, or further");
	errno = 0;
	CHECK("loan: but not changed", open("lent/page.html", O_WRONLY) < 0 && errno == EACCES, "opened it to write");
	errno = 0;
	CHECK("loan: nor added to", open("lent/new", O_WRONLY | O_CREAT, 0644) < 0 && errno == EACCES, "made lent/new");
	errno = 0;
	CHECK("loan: what is beside it is not there", access("beside", F_OK) != 0 && errno == ENOENT, "it is there");
	CHECK("loan: its directory lists it alone", listing(dir, text, sizeof text) == 1 && !strcmp(text, "lent"),
	      "it lists '%s'", text);
	CHECK("loan: taken once", veda_borrow_files("lent", loan) == EACCES, "taken again");
	return failures;
}

/* `posix child borrower-again LOANS`: confined as `borrower` is, it takes
   the first of LOANS (two, hexadecimal), of `lent`, and opens what is
   there; it says so on descriptor 3 and waits on its standard input while
   the parent takes the loan back, as the browser takes back the folder of
   a page no longer open. Then the place is gone, but for the file it has
   open; nor does the second loan, which the parent took back before it was
   taken, take anything. */
static int borrower_again(const char *hex)
{
	unsigned char loan[VEDA_LOAN_SIZE], early[VEDA_LOAN_SIZE];
	char dir[1024], text[1024];
	if (!hex || strlen(hex) != 4 * VEDA_LOAN_SIZE || !getcwd(dir, sizeof dir))
		return 99;
	for (int i = 0; i < VEDA_LOAN_SIZE; i++) {
		sscanf(hex + 2 * i, "%2hhx", &loan[i]);
		sscanf(hex + 2 * (VEDA_LOAN_SIZE + i), "%2hhx", &early[i]);
	}
	struct veda_place places[] = { { "/system", 0 }, { "/dev", 0 } };
	int r = veda_confine_files(places, 2);
	CHECK("taking back: confining its files", r == 0, "returned %d", r);
	CHECK("taking back: a loan taken back before it is taken takes nothing",
	      veda_borrow_files("lent", early) == EACCES, "it took it");
	r = veda_borrow_files("lent", loan);
	CHECK("taking back: the loan taken", r == 0, "returned %d", r);
	int fd = open("lent/page.html", O_RDONLY);
	CHECK("taking back: what was lent is opened", fd >= 0, "cannot open lent/page.html");
	char c = 't';
	if (write(3, &c, 1) != 1 || read(0, &c, 1) != 1)
		return 98;
	errno = 0;
	CHECK("taking back: what was lent is not there", access("lent/page.html", F_OK) != 0 && errno == ENOENT,
	      "it is there");
	errno = 0;
	CHECK("taking back: nor what is inside it", open("lent/inside/picture", O_RDONLY) < 0 && errno == ENOENT,
	      "opened it");
	errno = 0;
	CHECK("taking back: nor the way to it", access(dir, F_OK) != 0 && errno == ENOENT, "it is there");
	memset(text, 0, sizeof text);
	CHECK("taking back: what it has open stays open",
	      fd >= 0 && read(fd, text, sizeof text - 1) == 4 && !strcmp(text, "page"), "read '%s'", text);
	close(fd);
	CHECK("taking back: nor is the loan taken again", veda_borrow_files("lent", loan) == EACCES, "taken again");
	CHECK("taking back: the system image stays", access("/system", F_OK) == 0, "it is gone");
	return failures;
}

/* Loans (<veda/sandbox.h>): a place lent to a sandboxed child, and nothing
   more, as the browser lends its network process the folder of a page the
   user opens. */
static void check_loans(void)
{
	mkdir("lent", 0755);
	mkdir("lent/inside", 0755);
	unlink("lent/in");
	unlink("lent/out");
	unlink("to-home");
	CHECK("loan: files to lend", put("lent/page.html", "page") && put("lent/inside/picture", "picture") &&
	      put("beside", "beside") && !symlink("inside/picture", "lent/in") && !symlink("../beside", "lent/out") &&
	      !symlink("/home/user", "to-home"), "cannot make them");
	unsigned char loan[VEDA_LOAN_SIZE], other[VEDA_LOAN_SIZE];
	CHECK("loan: of nothing", veda_lend_files("not-there", other) == ENOENT, "it lent it");
	CHECK("loan: never of the home folder, nor what holds it",
	      veda_lend_files("/home/user", other) == EACCES && veda_lend_files("/home", other) == EACCES &&
		      veda_lend_files("/", other) == EACCES && veda_lend_files("to-home", other) == EACCES,
	      "it lent one");
	int r = veda_lend_files("lent", loan);
	CHECK("loan: made", r == 0, "returned %d", r);
	r = veda_lend_files("lent", other);
	CHECK("loan: each a secret of its own", r == 0 && memcmp(loan, other, sizeof loan), "the same twice");
	char hex[2 * VEDA_LOAN_SIZE + 1], out[8192];
	for (int i = 0; i < VEDA_LOAN_SIZE; i++)
		snprintf(hex + 2 * i, 3, "%02x", loan[i]);
	int status = 0;
	r = spawn_child_with("borrower", hex, out, sizeof out, &status);
	fputs(out, stdout);
	CHECK("a sandboxed child reads the place it was lent, and nothing more",
	      r == 0 && WIFEXITED(status) && WEXITSTATUS(status) == 0, "status %#x", status);
}

/* Taking a loan back (<veda/sandbox.h>): from a sandboxed child that took
   it and has a file open there (it says so on descriptor 3, and waits on
   its standard input), as the browser takes back the folder of a page no
   longer open; and one not taken yet. */
static void check_taking_back(void)
{
	unsigned char loan[VEDA_LOAN_SIZE], early[VEDA_LOAN_SIZE], never[VEDA_LOAN_SIZE];
	memset(never, 0x5a, sizeof never);
	int r = veda_lend_files("lent", loan);
	CHECK("taking back: a loan made", r == 0, "returned %d", r);
	r = veda_lend_files("lent", early);
	CHECK("taking back: one not taken yet", r == 0 && veda_take_back_files(early) == 0, "returned %d", r);
	CHECK("taking back: nothing, of a loan never made", veda_take_back_files(never) == 0, "it failed");
	char hex[4 * VEDA_LOAN_SIZE + 1], out[8192];
	for (int i = 0; i < VEDA_LOAN_SIZE; i++)
		snprintf(hex + 2 * i, 3, "%02x", loan[i]);
	for (int i = 0; i < VEDA_LOAN_SIZE; i++)
		snprintf(hex + 2 * (VEDA_LOAN_SIZE + i), 3, "%02x", early[i]);
	int said[2], go[2], text[2];
	if (pipe(said) || pipe(go) || pipe(text)) {
		CHECK("taking back: pipes to the child", 0, "%s", strerror(errno));
		return;
	}
	posix_spawn_file_actions_t fa;
	posix_spawn_file_actions_init(&fa);
	posix_spawn_file_actions_addclose(&fa, said[0]);
	posix_spawn_file_actions_addclose(&fa, go[1]);
	posix_spawn_file_actions_addclose(&fa, text[0]);
	posix_spawn_file_actions_adddup2(&fa, text[1], 1);
	posix_spawn_file_actions_adddup2(&fa, said[1], 3);
	posix_spawn_file_actions_adddup2(&fa, go[0], 0);
	char *argv[] = { "posix", "child", "borrower-again", hex, 0 };
	pid_t pid = 0;
	int spawned = posix_spawn(&pid, program, &fa, 0, argv, environ);
	posix_spawn_file_actions_destroy(&fa);
	close(said[1]);
	close(go[0]);
	close(text[1]);
	char c = 0;
	int took = !spawned && read(said[0], &c, 1) == 1 && c == 't';
	CHECK("taking back: the child took the loan", took, "posix_spawn returned %d", spawned);
	r = veda_take_back_files(loan);
	CHECK("taking back: taken back", r == 0, "returned %d", r);
	CHECK("taking back: again, nothing", veda_take_back_files(loan) == 0, "it failed");
	if (took && write(go[1], "g", 1) != 1)
		CHECK("taking back: the child goes on", 0, "%s", strerror(errno));
	close(go[1]);
	close(said[0]);
	if (!spawned) {
		read_all(text[0], out, sizeof out);
		fputs(out, stdout);
	}
	close(text[0]);
	CHECK("a sandboxed child reaches a place taken back no more", !spawned && exited_well(pid),
	      "it did not exit well");
}

/* POSIX shared memory (shm_open): objects of /dev/shm, named for every
   process. A mapping of one is its memory, which a child that opens it by
   its name shares; opened to read, it maps to read alone; a name is given
   once, and an object whose name is gone stays for those that have it. */
static void check_shared_memory(void)
{
	const size_t page = VEDA_PAGE_SIZE, len = 3 * VEDA_PAGE_SIZE;
	const char *name = "/veda-posix-check";
	shm_unlink(name);
	int fd = shm_open(name, O_RDWR | O_CREAT | O_EXCL, 0600);
	CHECK("shm_open", fd >= 0, "%s", strerror(errno));
	if (fd < 0)
		return;
	struct stat st;
	CHECK("a shared memory object takes a size",
	      ftruncate(fd, len + 100) == 0 && fstat(fd, &st) == 0 && st.st_size == (off_t)(len + 100) &&
		      S_ISREG(st.st_mode),
	      "size %lld", (long long)st.st_size);
	char *m = mmap(0, len, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	CHECK("a shared memory object maps to write", m != MAP_FAILED, "mmap: %s", strerror(errno));
	if (m == MAP_FAILED) {
		close(fd);
		shm_unlink(name);
		return;
	}
	strcpy(m + page, "from the parent");
	int again = shm_open(name, O_RDWR, 0);
	char *n = again >= 0 ? mmap(0, len, PROT_READ, MAP_SHARED, again, 0) : MAP_FAILED;
	CHECK("opened by its name again, it is the same memory", n != MAP_FAILED && !strcmp(n + page, "from the parent"),
	      "%s", strerror(errno));
	if (n != MAP_FAILED)
		munmap(n, len);
	if (again >= 0)
		close(again);
	errno = 0;
	CHECK("a shared memory object's name is given once",
	      shm_open(name, O_RDWR | O_CREAT | O_EXCL, 0600) == -1 && errno == EEXIST, "%s", strerror(errno));
	int ro = shm_open(name, O_RDONLY, 0);
	errno = 0;
	void *w = ro >= 0 ? mmap(0, page, PROT_READ | PROT_WRITE, MAP_SHARED, ro, 0) : MAP_FAILED;
	CHECK("opened to read, it does not map to write", ro >= 0 && w == MAP_FAILED && errno == EACCES, "%s",
	      strerror(errno));
	if (ro >= 0)
		close(ro);
	/* A child opens it by its name, finds what this process wrote and
	   writes its answer. */
	char out[256];
	int status = 0;
	int r = spawn_child_with("shm", name, out, sizeof out, &status);
	CHECK("a child shares it by its name",
	      r == 0 && WIFEXITED(status) && WEXITSTATUS(status) == 0 && !strcmp(m + 2 * page, "from the child"),
	      "status %#x: '%s'", status, out);
	/* And one given its descriptor maps it as well. */
	CHECK("a child shares it by its descriptor", exited_well(spawn_with(fd, "shm-fd")) && !strcmp(m, "by descriptor"),
	      "child failed");
	struct stat d;
	CHECK("/dev/shm holds it",
	      stat("/dev/shm", &d) == 0 && S_ISDIR(d.st_mode) && stat("/dev/shm/veda-posix-check", &st) == 0 &&
		      st.st_size == (off_t)(len + 100),
	      "%s", strerror(errno));
	CHECK("shm_unlink", shm_unlink(name) == 0, "%s", strerror(errno));
	errno = 0;
	CHECK("a shared memory object's name goes",
	      shm_open(name, O_RDWR, 0) == -1 && errno == ENOENT && shm_unlink(name) == -1 && errno == ENOENT, "%s",
	      strerror(errno));
	strcpy(m, "still there");
	CHECK("its memory stays for those that have it",
	      pread(fd, out, 11, 0) == 11 && !memcmp(out, "still there", 11), "read '%.11s'", out);
	errno = 0;
	CHECK("shared memory objects are named in one directory",
	      shm_open("/veda/check", O_RDWR | O_CREAT, 0600) == -1 && errno == EINVAL, "%s", strerror(errno));
	munmap(m, len);
	close(fd);
}

/* What a parent and its child keep in a memory file they share: a
   semaphore each way, and a lock. */
struct shared_sync {
	sem_t to_parent, to_child;
	pthread_mutex_t lock;
	int held;
};

/* The realtime clock's time `ms` milliseconds from now, for timed waits. */
static struct timespec in_ms(long ms)
{
	struct timespec t;
	clock_gettime(CLOCK_REALTIME, &t);
	t.tv_sec += ms / 1000;
	t.tv_nsec += ms % 1000 * 1000000;
	if (t.tv_nsec >= 1000000000) {
		t.tv_sec++;
		t.tv_nsec -= 1000000000;
	}
	return t;
}

static void *post_later(void *arg)
{
	usleep(50000);
	sem_post(arg);
	return 0;
}

/* Semaphores: one of this process's threads (sem_init), and those of
   processes, by name (sem_open) and in the memory they share
   (sem_init with pshared), with a lock there too
   (PTHREAD_PROCESS_SHARED): the waits of each end in the other. */
static void check_semaphores(void)
{
	sem_t s;
	int v = -1;
	CHECK("sem_init", sem_init(&s, 0, 1) == 0, "%s", strerror(errno));
	errno = 0;
	CHECK("sem_wait and sem_trywait", sem_wait(&s) == 0 && sem_trywait(&s) == -1 && errno == EAGAIN, "%s",
	      strerror(errno));
	struct timespec t = in_ms(50);
	errno = 0;
	CHECK("sem_timedwait times out", sem_timedwait(&s, &t) == -1 && errno == ETIMEDOUT, "%s", strerror(errno));
	pthread_t th;
	if (pthread_create(&th, 0, post_later, &s) == 0) {
		t = in_ms(10000);
		CHECK("a thread's sem_post ends a wait", sem_timedwait(&s, &t) == 0, "%s", strerror(errno));
		pthread_join(th, 0);
	}
	CHECK("sem_post and sem_getvalue", sem_post(&s) == 0 && sem_post(&s) == 0 && sem_getvalue(&s, &v) == 0 && v == 2,
	      "value %d", v);
	sem_destroy(&s);

	/* Named: two a child opens too. It posts the one, and waits on the
	   other, which this process posts once it waits. */
	const char *ping = "/veda-check-ping", *pong = "/veda-check-pong";
	sem_unlink(ping);
	sem_unlink(pong);
	sem_t *a = sem_open(ping, O_CREAT | O_EXCL, 0600, 0), *b = sem_open(pong, O_CREAT | O_EXCL, 0600, 0);
	CHECK("sem_open", a != SEM_FAILED && b != SEM_FAILED, "%s", strerror(errno));
	if (a == SEM_FAILED || b == SEM_FAILED)
		return;
	errno = 0;
	CHECK("a semaphore's name is given once", sem_open(ping, O_CREAT | O_EXCL, 0600, 0) == SEM_FAILED && errno == EEXIST,
	      "%s", strerror(errno));
	sem_t *again = sem_open(ping, 0);
	CHECK("opened again, a semaphore is where it was", again == a, "%p, not %p", (void *)again, (void *)a);
	if (again != SEM_FAILED)
		sem_close(again);
	CHECK("a semaphore's name is in /dev/shm", access("/dev/shm/veda-check-ping", F_OK) == 0, "%s", strerror(errno));
	char *argv[] = { "posix", "child", "sem", 0 };
	pid_t pid = 0;
	int r = posix_spawn(&pid, program, 0, 0, argv, environ);
	CHECK("a child for semaphores", r == 0, "posix_spawn returned %d", r);
	if (!r) {
		t = in_ms(20000);
		CHECK("another process's sem_post ends a wait", sem_timedwait(b, &t) == 0, "%s", strerror(errno));
		/* The child waits by now. */
		usleep(100000);
		CHECK("sem_post ends another process's wait", sem_post(a) == 0 && exited_well(pid), "the child failed");
	}
	CHECK("sem_close and sem_unlink", sem_close(a) == 0 && sem_close(b) == 0 && sem_unlink(ping) == 0 &&
	      sem_unlink(pong) == 0, "%s", strerror(errno));
	errno = 0;
	CHECK("a semaphore's name goes", sem_open(ping, 0) == SEM_FAILED && errno == ENOENT, "%s", strerror(errno));

	/* In shared memory: a memory file, which a child maps as its
	   descriptor 3. */
	int fd = memfd_create("semaphores", MFD_CLOEXEC);
	struct shared_sync *sh = MAP_FAILED;
	if (fd >= 0 && ftruncate(fd, sizeof *sh) == 0)
		sh = mmap(0, sizeof *sh, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	pthread_mutexattr_t ma;
	pthread_mutexattr_init(&ma);
	pthread_mutexattr_setpshared(&ma, PTHREAD_PROCESS_SHARED);
	CHECK("process-shared semaphores and locks",
	      sh != MAP_FAILED && sem_init(&sh->to_parent, 1, 0) == 0 && sem_init(&sh->to_child, 1, 0) == 0 &&
		      pthread_mutex_init(&sh->lock, &ma) == 0,
	      "%s", strerror(errno));
	pthread_mutexattr_destroy(&ma);
	if (sh == MAP_FAILED) {
		close(fd);
		return;
	}
	pthread_mutex_lock(&sh->lock);
	pid = spawn_with(fd, "sem-shared");
	t = in_ms(20000);
	CHECK("a semaphore in shared memory, posted by another process", pid > 0 && sem_timedwait(&sh->to_parent, &t) == 0,
	      "%s", strerror(errno));
	/* It waits on the other semaphore, then on the lock. */
	usleep(100000);
	sem_post(&sh->to_child);
	usleep(100000);
	sh->held = 1;
	pthread_mutex_unlock(&sh->lock);
	CHECK("a process-shared lock and semaphore, waited for by another process", exited_well(pid), "the child failed");
	sem_destroy(&sh->to_parent);
	sem_destroy(&sh->to_child);
	pthread_mutex_destroy(&sh->lock);
	munmap(sh, sizeof *sh);
	close(fd);
}

/* fcntl(fd, CMD) of a lock of TYPE on LEN bytes from START: 0, or the
   errno it failed with. */
static int lock_bytes(int fd, int cmd, short type, off_t start, off_t len)
{
	struct flock l = { .l_type = type, .l_whence = SEEK_SET, .l_start = start, .l_len = len };
	return fcntl(fd, cmd, &l) == 0 ? 0 : errno;
}

/* What F_GETLK or F_OFD_GETLK (CMD) finds in the way of a lock of TYPE on
   LEN bytes from START (a type of -1 if it failed). */
static struct flock lock_in_the_way(int fd, int cmd, short type, off_t start, off_t len)
{
	struct flock l = { .l_type = type, .l_whence = SEEK_SET, .l_start = start, .l_len = len };
	if (fcntl(fd, cmd, &l) != 0)
		l.l_type = -1;
	return l;
}

/* `posix child locks WHAT`: the locks its parent holds on locks.bin, seen
   from another process, as check_file_locks describes them. */
static int locks_child(const char *what)
{
	int fd = open("locks.bin", O_RDWR);
	if (fd < 0 || !what)
		return 99;
	pid_t parent = getppid();
	if (!strcmp(what, "held")) {
		/* The parent's record lock on bytes 0-9. */
		CHECK("locks: a record lock is in the way of another process's",
		      lock_bytes(fd, F_SETLK, F_WRLCK, 0, 10) == EAGAIN && lock_bytes(fd, F_SETLK, F_RDLCK, 9, 1) == EAGAIN,
		      "it took one");
		struct flock l = lock_in_the_way(fd, F_GETLK, F_RDLCK, 5, 0);
		CHECK("locks: F_GETLK finds it, and its process",
		      l.l_type == F_WRLCK && l.l_whence == SEEK_SET && l.l_start == 0 && l.l_len == 10 && l.l_pid == parent,
		      "type %d, %ld+%ld, process %d (the parent is %d)", l.l_type, (long)l.l_start, (long)l.l_len,
		      (int)l.l_pid, (int)parent);
		CHECK("locks: not in the way of bytes beside it",
		      lock_bytes(fd, F_SETLK, F_WRLCK, 10, 10) == 0 && lock_bytes(fd, F_SETLK, F_UNLCK, 10, 10) == 0, "refused");
		l = lock_in_the_way(fd, F_OFD_GETLK, F_RDLCK, 0, 1);
		CHECK("locks: and in the way of OFD locks", lock_bytes(fd, F_OFD_SETLK, F_RDLCK, 3, 1) == EAGAIN &&
		      l.l_type == F_WRLCK && l.l_pid == parent, "type %d, process %d", l.l_type, (int)l.l_pid);
		CHECK("locks: but not of flock's", flock(fd, LOCK_EX | LOCK_NB) == 0 && flock(fd, LOCK_UN) == 0, "refused");
		errno = 0;
		int tested = lockf(fd, F_TEST, 10) == -1 && errno == EACCES;
		errno = 0;
		CHECK("locks: lockf finds it", tested && lockf(fd, F_TLOCK, 10) == -1 && (errno == EAGAIN || errno == EACCES),
		      "F_TEST %d", tested);
	} else if (!strcmp(what, "free")) {
		struct flock l = lock_in_the_way(fd, F_GETLK, F_WRLCK, 0, 0);
		CHECK("locks: closing any descriptor of the file took the parent's away",
		      l.l_type == F_UNLCK && lock_bytes(fd, F_SETLK, F_WRLCK, 0, 0) == 0, "type %d", l.l_type);
	} else if (!strcmp(what, "flock")) {
		errno = 0;
		CHECK("locks: a flock lock is in the way of another open file's",
		      flock(fd, LOCK_SH | LOCK_NB) == -1 && errno == EWOULDBLOCK, "it took one");
		CHECK("locks: but not of record locks", lock_bytes(fd, F_SETLK, F_WRLCK, 0, 0) == 0, "refused");
	} else if (!strcmp(what, "inherited")) {
		/* Descriptor 3 is the parent's open file, with its exclusive flock
		   lock and its OFD lock on bytes 20-29. */
		CHECK("locks: a descriptor passed on shares its open file's locks",
		      flock(3, LOCK_EX | LOCK_NB) == 0 && lock_bytes(3, F_OFD_SETLK, F_WRLCK, 20, 10) == 0, "refused");
		errno = 0;
		int other = flock(fd, LOCK_EX | LOCK_NB) == -1 && errno == EWOULDBLOCK;
		CHECK("locks: another open file does not", other && lock_bytes(fd, F_OFD_SETLK, F_RDLCK, 25, 1) == EAGAIN,
		      "flock %d", other);
		struct flock l = lock_in_the_way(fd, F_OFD_GETLK, F_RDLCK, 20, 1);
		CHECK("locks: an open file's lock is no process's",
		      l.l_type == F_WRLCK && l.l_start == 20 && l.l_len == 10 && l.l_pid == -1, "type %d, process %d",
		      l.l_type, (int)l.l_pid);
	} else if (!strcmp(what, "exit")) {
		/* Locks it leaves held as it ends. */
		return lock_bytes(fd, F_SETLK, F_WRLCK, 100, 1) == 0 && flock(fd, LOCK_EX | LOCK_NB) == 0 ? 0 : 1;
	} else if (!strcmp(what, "deadlock")) {
		/* The parent holds byte 0: the child takes byte 1, says so on
		   descriptor 3, and waits for byte 0; it is granted once the
		   parent lets it go, or refused if the parent asked for byte 1
		   first, and then lets byte 1 go. */
		if (lock_bytes(fd, F_SETLK, F_WRLCK, 1, 1) != 0 || write(3, "w", 1) != 1)
			return 1;
		int r = lock_bytes(fd, F_SETLKW, F_WRLCK, 0, 1);
		if (r == EDEADLK)
			lock_bytes(fd, F_SETLK, F_UNLCK, 1, 1);
		printf("%s\n", r == 0 ? "granted" : r == EDEADLK ? "deadlock" : strerror(r));
		return 0;
	} else {
		return 99;
	}
	return failures;
}

/* `posix child locks WHAT`, its output shown: whether it passed. */
static int locks_seen(const char *what, int given)
{
	char out[4096];
	int status = 0;
	int r = spawn_child_given("locks", what, given, out, sizeof out, &status);
	fputs(out, stdout);
	return r == 0 && WIFEXITED(status) && WEXITSTATUS(status) == 0;
}

/* F_SETLKW waits while a lock is in the way, and refuses to wait for ever:
   this process holds byte 0 of locks.bin (FD) and a child byte 1; the
   child waits for byte 0, and this process, asking for byte 1, would wait
   for the child, which waits for it (EDEADLK). Which of them asks last is
   refused (the child, if its wait comes later than this one); the other's
   wait then ends with its lock. */
static void check_lock_deadlock(int fd)
{
	int out[2], ready[2];
	if (pipe(out))
		return;
	if (pipe(ready)) {
		close(out[0]);
		close(out[1]);
		return;
	}
	CHECK("locks: byte 0", lock_bytes(fd, F_SETLK, F_WRLCK, 0, 1) == 0, "%s", strerror(errno));
	posix_spawn_file_actions_t fa;
	posix_spawn_file_actions_init(&fa);
	posix_spawn_file_actions_adddup2(&fa, out[1], 1);
	posix_spawn_file_actions_adddup2(&fa, ready[1], 3);
	posix_spawn_file_actions_addclose(&fa, out[0]);
	posix_spawn_file_actions_addclose(&fa, ready[0]);
	char *argv[] = { "posix", "child", "locks", "deadlock", 0 };
	char *envp[] = { 0 };
	pid_t pid;
	int r = posix_spawn(&pid, program, &fa, 0, argv, envp);
	posix_spawn_file_actions_destroy(&fa);
	close(out[1]);
	close(ready[1]);
	char c = 0;
	int waits = !r && read(ready[0], &c, 1) == 1 && c == 'w';
	CHECK("locks: a child holds byte 1, and waits for byte 0", waits, "posix_spawn returned %d", r);
	if (waits) {
		/* Its request reaches the file system first, most likely. */
		struct timespec pause = { 0, 200 * 1000 * 1000 };
		nanosleep(&pause, 0);
		int mine = lock_bytes(fd, F_SETLKW, F_WRLCK, 1, 1);
		if (mine == EDEADLK)
			lock_bytes(fd, F_SETLK, F_UNLCK, 0, 1);
		char text[256];
		read_all(out[0], text, sizeof text);
		int ended = exited_well(pid);
		CHECK("locks: F_SETLKW refuses to wait for ever (EDEADLK), and a wait ends with its lock",
		      ended && ((mine == EDEADLK && !strcmp(text, "granted\n")) || (mine == 0 && !strcmp(text, "deadlock\n"))),
		      "this process: %s; the child: '%s'", mine ? strerror(mine) : "granted", text);
	}
	close(out[0]);
	close(ready[0]);
	lock_bytes(fd, F_SETLK, F_UNLCK, 0, 0);
}

/* Advisory locks, which the VFS arbitrates between processes as Linux
 * does: record locks, a process's (F_SETLK, F_SETLKW, F_GETLK, and lockf,
 * which the C library makes of them), and flock's and OFD locks, an open
 * file's; each seen from another process (`posix child locks WHAT`). */
static void check_file_locks(void)
{
	int fd = open("locks.bin", O_RDWR | O_CREAT | O_TRUNC, 0644);
	CHECK("locks: a file to lock", fd >= 0 && write(fd, "0123456789", 10) == 10, "%s", strerror(errno));
	if (fd < 0)
		return;
	CHECK("locks: a record lock", lock_bytes(fd, F_SETLK, F_WRLCK, 0, 10) == 0, "%s", strerror(errno));
	CHECK("locks: a record lock, seen from another process", locks_seen("held", -1), "the child failed");
	/* A process's locks are never in its own way, whatever descriptor
	   takes them, nor does a test find them; closing any descriptor of the
	   file takes them all away. */
	int fd2 = open("locks.bin", O_RDWR);
	struct flock l = lock_in_the_way(fd2, F_GETLK, F_WRLCK, 0, 0);
	CHECK("locks: a process's locks are not in its own way",
	      fd2 >= 0 && l.l_type == F_UNLCK && lock_bytes(fd2, F_SETLK, F_WRLCK, 5, 10) == 0, "type %d", l.l_type);
	close(fd2);
	CHECK("locks: closing a descriptor takes the process's record locks away", locks_seen("free", -1),
	      "the child failed");
	/* flock's and OFD locks, held by the open file: shared with the
	   processes it is passed to, kept as they end. */
	CHECK("locks: a flock lock", flock(fd, LOCK_EX) == 0, "%s", strerror(errno));
	CHECK("locks: a flock lock, seen from another process", locks_seen("flock", -1), "the child failed");
	CHECK("locks: an OFD lock", lock_bytes(fd, F_OFD_SETLK, F_WRLCK, 20, 10) == 0, "%s", strerror(errno));
	l = lock_in_the_way(fd, F_OFD_GETLK, F_UNLCK, 0, 0);
	CHECK("locks: F_OFD_GETLK of F_UNLCK finds the open file's own",
	      l.l_type == F_WRLCK && l.l_start == 20 && l.l_len == 10 && l.l_pid == -1, "type %d, %ld+%ld", l.l_type,
	      (long)l.l_start, (long)l.l_len);
	CHECK("locks: an OFD lock is in the way of this process's record locks",
	      lock_bytes(fd, F_SETLK, F_RDLCK, 25, 1) == EAGAIN, "it took one");
	CHECK("locks: an open file's locks, passed to another process", locks_seen("inherited", fd), "the child failed");
	fd2 = open("locks.bin", O_RDWR);
	errno = 0;
	int kept = flock(fd2, LOCK_SH | LOCK_NB) == -1 && errno == EWOULDBLOCK;
	CHECK("locks: the open file keeps them as the other process ends",
	      kept && lock_bytes(fd2, F_OFD_SETLK, F_RDLCK, 20, 1) == EAGAIN, "flock %d", kept);
	/* Unlike a process's, an open file's locks stay as another descriptor
	   of the file closes. */
	close(fd2);
	CHECK("locks: and as another descriptor of the file closes",
	      lock_in_the_way(fd, F_GETLK, F_RDLCK, 20, 1).l_type == F_WRLCK, "it is gone");
	CHECK("locks: unlocking", flock(fd, LOCK_UN) == 0 && lock_bytes(fd, F_OFD_SETLK, F_UNLCK, 0, 0) == 0,
	      "%s", strerror(errno));
	/* A process's locks go as it ends, and its open files' as they close:
	   the file system hears of it as their connections close, which may
	   come a moment after the parent's next request. */
	int seen = locks_seen("exit", -1), took = 0;
	for (int i = 0; seen && i < 200 && !took; i++) {
		took = lock_bytes(fd, F_SETLK, F_WRLCK, 100, 1) == 0 && flock(fd, LOCK_EX | LOCK_NB) == 0;
		if (!took) {
			struct timespec pause = { 0, 10 * 1000 * 1000 };
			nanosleep(&pause, 0);
		}
	}
	CHECK("locks: a process's locks go as it ends", seen && took, "the child %s", seen ? "left them" : "failed");
	flock(fd, LOCK_UN);
	lock_bytes(fd, F_SETLK, F_UNLCK, 0, 0);
	check_lock_deadlock(fd);
	close(fd);
	unlink("locks.bin");
}

/* A thread that copies its process: the copy writes to the main thread's
 * stack, where `at` is. What it writes is its own, unless the two share that
 * stack; each then still has this thread's to run on. */
static void *copy_writes(void *at)
{
	atomic_int *value = at;
	pid_t pid = fork();
	if (pid == 0) {
		atomic_store(value, 2);
		_exit(0);
	}
	int status = -1;
	int ended = pid > 0 && waitpid(pid, &status, 0) == pid && status == 0;
	return ended && atomic_load(value) == 1 ? at : 0;
}

static int child(const char *mode, const char *arg)
{
	if (!strcmp(mode, "sandbox"))
		return sandboxed();
	if (!strcmp(mode, "locks"))
		return locks_child(arg);
	if (!strcmp(mode, "expendable")) {
		/* Moves itself to the expendable class, and not back. */
		return veda_process_set_memory_class(VEDA_MEMORY_EXPENDABLE) == 0 &&
		       veda_process_set_memory_class(VEDA_MEMORY_APPLICATION) == EACCES ? 0 : 1;
	}
	if (!strcmp(mode, "borrower"))
		return borrower(arg);
	if (!strcmp(mode, "borrower-again"))
		return borrower_again(arg);
	if (!strcmp(mode, "sandboxed-child"))
		return sandboxed_child();
	if (!strcmp(mode, "accept")) {
		/* Descriptor 3 listens: one connection, greeted. */
		return greet(accept4(3, 0, 0, SOCK_CLOEXEC)) ? 0 : 1;
	}
	if (!strcmp(mode, "accept-polling")) {
		/* Descriptor 3 listens without waiting, as it was given: a
		   connection another process took first is waited for again. */
		if (!(fcntl(3, F_GETFL) & O_NONBLOCK))
			return 1;
		for (;;) {
			struct pollfd p = { .fd = 3, .events = POLLIN };
			if (poll(&p, 1, 20000) != 1)
				return 2;
			int c = accept4(3, 0, 0, SOCK_CLOEXEC);
			if (c >= 0)
				return greet(c) ? 0 : 3;
			if (errno != EAGAIN)
				return 4;
		}
	}
	if (!strcmp(mode, "accept-sent")) {
		/* A listener comes over the stream socket of descriptor 3. */
		char byte;
		int fd = -1, got = 0, flags = 0;
		if (recv_fds(3, &byte, 1, &fd, 1, &got, &flags) != 1 || got != 1)
			return 1;
		/* It came non-blocking: wait for the connection. */
		struct pollfd p = { .fd = fd, .events = POLLIN };
		return poll(&p, 1, 20000) == 1 && greet(accept4(fd, 0, 0, SOCK_CLOEXEC)) ? 0 : 2;
	}
	if (!strcmp(mode, "upper")) {
		/* Its standard input and output are a connection: what comes,
		   in capitals, until it ends. */
		char buf[64];
		ssize_t n;
		while ((n = read(0, buf, sizeof buf)) > 0) {
			for (ssize_t i = 0; i < n; i++)
				buf[i] = buf[i] >= 'a' && buf[i] <= 'z' ? buf[i] - 'a' + 'A' : buf[i];
			if (write(1, buf, n) != n)
				return 1;
		}
		return n == 0 ? 0 : 2;
	}
	if (!strcmp(mode, "umask"))
		return umask(0);
	if (!strcmp(mode, "fork-at-once")) {
		/* Whether a copy made as soon as this program runs has a stack
		   of its own (systest's `fork::test_at_once`). */
		atomic_int value = 1;
		pthread_t t;
		void *own = 0;
		return !pthread_create(&t, 0, copy_writes, &value) && !pthread_join(t, &own) && own ? 0 : 1;
	}
	if (!strcmp(mode, "directory")) {
		/* Where it works, as it says and as `..` leaves it. */
		char here[PATH_MAX], out[PATH_MAX];
		if (!getcwd(here, sizeof here) || chdir("..") || !getcwd(out, sizeof out))
			return 1;
		printf("%s %s\n", here, out);
		return 0;
	}
	if (!strcmp(mode, "nice")) {
		/* Its nice value, from 0 to 39. */
		return getpriority(PRIO_PROCESS, 0) + 20;
	}
	if (!strcmp(mode, "say")) {
		/* Descriptor 3 is a connection: the child's line on it. */
		return write(3, "from the child\n", 15) == 15 ? 0 : 1;
	}
	if (!strcmp(mode, "upper-sent")) {
		/* A connection comes over the stream socket of descriptor 3:
		   what comes on it, in capitals, until it ends. */
		char byte, buf[64];
		int fd = -1, got = 0, flags = 0;
		if (recv_fds(3, &byte, 1, &fd, 1, &got, &flags) != 1 || got != 1)
			return 1;
		ssize_t n;
		while ((n = read(fd, buf, sizeof buf)) > 0) {
			for (ssize_t i = 0; i < n; i++)
				buf[i] = buf[i] >= 'a' && buf[i] <= 'z' ? buf[i] - 'a' + 'A' : buf[i];
			if (write(fd, buf, n) != n)
				return 2;
		}
		return n == 0 ? 0 : 3;
	}
	if (!strcmp(mode, "udp-reply")) {
		/* Descriptor 3 is a UDP socket: one datagram, answered with
		   this process's id. */
		char buf[64];
		struct sockaddr_in from;
		socklen_t len = sizeof from;
		if (recvfrom(3, buf, sizeof buf, 0, (struct sockaddr *)&from, &len) < 0)
			return 1;
		int n = snprintf(buf, sizeof buf, "answered by %d", (int)getpid());
		return sendto(3, buf, n, 0, (struct sockaddr *)&from, len) == n ? 0 : 2;
	}
	if (!strcmp(mode, "echo-packet")) {
		char buf[64];
		ssize_t n = recv(3, buf, sizeof buf, 0);
		return n > 0 && send(3, buf, n, 0) == n ? 0 : 1;
	}
	if (!strcmp(mode, "reply-datagram")) {
		char buf[64];
		struct sockaddr_un from;
		socklen_t len = sizeof from;
		ssize_t n = recvfrom(3, buf, sizeof buf, 0, (struct sockaddr *)&from, &len);
		return n > 0 && sendto(3, buf, n, 0, (struct sockaddr *)&from, len) == n ? 0 : 1;
	}
	if (!strcmp(mode, "abstract") && arg) {
		/* The parent listens on the abstract name `arg`. */
		struct sockaddr_un a;
		socklen_t len = abstract_addr(&a, arg, strlen(arg));
		int s = socket(AF_UNIX, SOCK_STREAM, 0);
		if (s < 0 || connect(s, (struct sockaddr *)&a, len) != 0)
			return 1;
		return write(s, "from the child", 14) == 14 ? 0 : 2;
	}
	if (!strcmp(mode, "fds")) {
		/* Descriptor 3 is a stream socket: a pipe's end comes over it,
		   and the child writes into it, then says so. */
		char byte;
		int fd = -1, got = 0, flags = 0;
		if (recv_fds(3, &byte, 1, &fd, 1, &got, &flags) != 1 || got != 1)
			return 1;
		if (write(fd, "from the child", 14) != 14)
			return 2;
		close(fd);
		return write(3, "!", 1) == 1 ? 0 : 3;
	}
	if (!strcmp(mode, "shm") && arg) {
		/* The parent's shared memory object `arg`: what the parent wrote,
		   and the answer. */
		const size_t page = VEDA_PAGE_SIZE;
		int fd = shm_open(arg, O_RDWR, 0);
		struct stat st;
		if (fd < 0 || fstat(fd, &st) != 0 || st.st_size != (off_t)(3 * page + 100))
			return 1;
		char *m = mmap(0, 3 * page, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
		if (m == MAP_FAILED || strcmp(m + page, "from the parent"))
			return 2;
		strcpy(m + 2 * page, "from the child");
		return 0;
	}
	if (!strcmp(mode, "shm-fd")) {
		/* Descriptor 3 is the parent's shared memory object. */
		char *m = mmap(0, VEDA_PAGE_SIZE, PROT_READ | PROT_WRITE, MAP_SHARED, 3, 0);
		if (m == MAP_FAILED)
			return 1;
		strcpy(m, "by descriptor");
		return 0;
	}
	if (!strcmp(mode, "sem")) {
		/* The parent's named semaphores: it posts the one, and waits on
		   the other. */
		sem_t *ping = sem_open("/veda-check-ping", 0), *pong = sem_open("/veda-check-pong", 0);
		if (ping == SEM_FAILED || pong == SEM_FAILED)
			return 1;
		if (sem_post(pong))
			return 2;
		struct timespec t = in_ms(20000);
		return sem_timedwait(ping, &t) == 0 ? 0 : 3;
	}
	if (!strcmp(mode, "sem-shared")) {
		/* Descriptor 3 is a memory file with the parent's semaphores and
		   lock: it posts the one semaphore, waits on the other, then on
		   the lock, which the parent holds until it says so. */
		struct shared_sync *sh = mmap(0, sizeof *sh, PROT_READ | PROT_WRITE, MAP_SHARED, 3, 0);
		if (sh == MAP_FAILED)
			return 1;
		if (sem_post(&sh->to_parent))
			return 2;
		struct timespec t = in_ms(20000);
		if (sem_timedwait(&sh->to_child, &t))
			return 3;
		if (pthread_mutex_timedlock(&sh->lock, &t))
			return 4;
		int held = sh->held;
		pthread_mutex_unlock(&sh->lock);
		return held ? 0 : 5;
	}
	if (!strcmp(mode, "given")) {
		/* Descriptor 3 is a memory file (check_given_memory): says what
		   its second page holds, read as an engine reads the model it is
		   handed. */
		struct stat st = { 0 };
		int fd = open("/dev/fd/3", O_RDONLY | O_CLOEXEC);
		char *r = fstat(fd, &st) == 0 ? mmap(0, st.st_size, PROT_READ, MAP_SHARED, fd, 0) : MAP_FAILED;
		printf("%s", r != MAP_FAILED ? r + VEDA_PAGE_SIZE : strerror(errno));
		return r != MAP_FAILED && pwrite(3, "x", 1, 0) == -1 && errno == EBADF ? 0 : 1;
	}
	if (!strcmp(mode, "echo")) {
		printf("child says hello %s\n", getenv("VEDA_TEST") ? getenv("VEDA_TEST") : "(no env)");
		return 7;
	}
	if (!strcmp(mode, "quiet")) {
		/* What a Linux program has take its place (verification/linux):
		   says whose child it is, closes its output, and waits for its
		   input to end, ten seconds at most. */
		printf("quiet %d\n", getppid());
		fclose(stdout);
		struct pollfd in = { .fd = 0 };
		poll(&in, 1, 10000);
		return 0;
	}
	if (!strcmp(mode, "abort"))
		abort();
	if (!strcmp(mode, "cwd")) {
		/* The parent's scratch directory, where notes.txt is. */
		return access("notes.txt", R_OK) == 0 ? 0 : 1;
	}
	if (!strcmp(mode, "kill-parent"))
		return kill(getppid(), SIGUSR1) == 0 ? 0 : 1;
	if (!strcmp(mode, "kill-parent-later")) {
		usleep(100000);
		return kill(getppid(), SIGUSR1) == 0 ? 0 : 1;
	}
	if (!strcmp(mode, "handle")) {
		/* Says it is ready once its handler is there, and that it ran
		   once it has. The signal may come at once, so it stays blocked
		   until sigsuspend waits for it: handled just before a wait, it
		   would leave nothing to end that. */
		struct sigaction sa = { .sa_sigaction = on_async_signal, .sa_flags = SA_SIGINFO };
		sigemptyset(&sa.sa_mask);
		sigaction(SIGUSR1, &sa, 0);
		sigset_t usr1, before;
		sigemptyset(&usr1);
		sigaddset(&usr1, SIGUSR1);
		sigprocmask(SIG_BLOCK, &usr1, &before);
		if (write(1, "ready", 5) != 5)
			return 1;
		while (!async_signal)
			sigsuspend(&before);
		return write(1, "handled", 7) == 7 && async_pid == getppid() ? 3 : 2;
	}
	if (!strcmp(mode, "inherited")) {
		/* Started with SIGTERM blocked and SIGINT ignored, and sent both
		   at once: SIGINT did nothing, and SIGTERM waits for the handler
		   it gets once unblocked. */
		struct sigaction sa = { .sa_sigaction = on_async_signal, .sa_flags = SA_SIGINFO };
		sigemptyset(&sa.sa_mask);
		sigaction(SIGTERM, &sa, 0);
		usleep(200000);
		sigset_t pending, term;
		sigpending(&pending);
		int waited = sigismember(&pending, SIGTERM) == 1 && !async_signal;
		sigemptyset(&term);
		sigaddset(&term, SIGTERM);
		sigprocmask(SIG_UNBLOCK, &term, 0);
		return waited && async_signal == SIGTERM ? 4 : 5;
	}
	return 99;
}

int main(int argc, char **argv)
{
	/* Where this program is, for the checks that start it again (a
	   sandboxed child's too). */
	const char *self = (const char *)getauxval(AT_EXECFN);
	snprintf(program, sizeof program, "%s", self && *self == '/' ? self : "/system/tests/c/posix");
	if (argc >= 3 && !strcmp(argv[1], "child"))
		return child(argv[2], argc >= 4 ? argv[3] : 0);
	setvbuf(stdout, 0, _IOLBF, 0);
	printf("posix: %s, tty %d\n", program, isatty(1));
	check_startup();
	check_stdio_and_strings();
	check_heap();
	check_mmap();
	check_system_files();
	check_file_mappings();
	check_mapping_past_the_end();
	check_replaced_memory();
	check_growing();
	check_databases();
	check_memfd();
	check_given_memory();
	check_shared_memory();
	check_semaphores();
	check_files();
	check_directories();
	check_symbolic_links();
	check_names();
	check_permissions();
	check_running();
	check_owners();
	check_times_of_files();
	check_names_of_sockets();
	check_pipes();
	check_threads();
	check_thread_suspension();
	check_time();
	check_signals();
	check_processes();
	check_fork();
	check_children_holding_files();
	check_asynchronous_signals();
	check_signals_in_the_c_library();
	check_waits_with_masks();
	check_epoll_waiters();
	check_shut_sockets();
	check_calls_on_shut_sockets();
	check_file_locks();
	check_veda_interfaces();
	check_epoll();
	check_timerfd();
	check_unix_sockets();
	check_unix_abstract();
	check_shared_sockets();
	check_shared_connections();
	check_sandbox();
	check_loans();
	check_taking_back();
	if (argc >= 5 && !strcmp(argv[1], "host"))
		check_network(argv[2], atoi(argv[3]), atoi(argv[4]));
	else
		check_network(0, 0, 0);
	check_tcp_binding();
	check_shared_ports();
	check_scheduling();
	check_memory_classes();
	printf("%s: %d failed\n", failures ? "FAIL" : "PASS", failures);
	return failures;
}
