#!/usr/bin/env python3
"""Generate pure Redox x86_64 C headers directly from Redox/relibc sources.

Avoids host Linux /usr/include contamination (e.g. Linux O_CREAT/O_RDONLY flags
and glibc __assert_fail argument ordering) when preprocessing and transpiling
upstream relibc C tests with clang + c2rust.
"""
from __future__ import annotations

import argparse
import re
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RELIBC = ROOT / "Redox" / "relibc"

CONST_RE = re.compile(
    r"^\s*pub\s+const\s+([A-Z_][A-Z0-9_]*)\s*:\s*([A-Za-z0-9_]+)\s*=\s*([^;]+);",
    re.M,
)


def extract_int_consts(path: Path, exclude: set[str] | None = None) -> list[tuple[str, str]]:
    """Extract integer `pub const NAME: TY = EXPR;` definitions from a relibc Rust file."""
    text = path.read_text()
    # Skip cfg(target_os = "linux") blocks/items.
    out: list[tuple[str, str]] = []
    lines = text.splitlines()
    skip_next = False
    for line in lines:
        stripped = line.strip()
        if 'target_os = "linux"' in stripped or 'target_pointer_width = "32"' in stripped:
            skip_next = True
            continue
        if stripped.startswith("#[cfg(") and ("aarch64" in stripped or "riscv64" in stripped):
            if "not(" not in stripped:
                skip_next = True
                continue
        if skip_next:
            if stripped.startswith("#[") or stripped.startswith("//") or not stripped:
                continue
            skip_next = False
            continue
        m = re.match(
            r"^\s*pub\s+const\s+([A-Z_][A-Z0-9_]*)\s*:\s*([A-Za-z0-9_]+)\s*=\s*([^;]+);",
            line,
        )
        if not m:
            continue
        name, _ty, expr = m.groups()
        if exclude and name in exclude:
            continue
        # Normalize Rust integer literal syntax to C (only strip underscores inside numeric literals).
        c_expr = re.sub(
            r"\b(?:0[xX][0-9A-Fa-f_]+|[0-9][0-9_]*)\b",
            lambda m: m.group(0).replace("_", ""),
            expr.strip(),
        )
        c_expr = re.sub(r"(?<=[0-9A-Fa-f])_?(?:i64|i32|u64|u32|usize|isize)\b", "", c_expr)
        c_expr = c_expr.replace("c_int::MAX", "2147483647")
        if any(tok in c_expr for tok in ("::", "as ", "b\"", "\"")):
            continue
        out.append((name, c_expr))
    return out


def format_defines(items: list[tuple[str, str]]) -> str:
    seen: set[str] = set()
    lines: list[str] = []
    for name, expr in items:
        if name in seen:
            continue
        seen.add(name)
        lines.append(f"#define {name} ({expr})")
    return "\n".join(lines)


def write_header(out_dir: Path, rel: str, content: str) -> None:
    target = out_dir / rel
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(content.rstrip() + "\n")


def generate_headers(out_dir: Path, relibc_dir: Path = RELIBC) -> Path:
    if out_dir.exists():
        shutil.rmtree(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    # Copy hand-maintained static headers from relibc/include.
    shutil.copytree(relibc_dir / "include", out_dir, dirs_exist_ok=True)

    hdr = relibc_dir / "src" / "header"

    # Extract authentic Redox constants straight from relibc Rust sources.
    errno_consts = extract_int_consts(hdr / "errno/mod.rs")
    open_flag_consts = extract_int_consts(hdr / "bits_open-flags/redox.rs")
    fcntl_consts = (
        extract_int_consts(hdr / "fcntl/mod.rs")
        + extract_int_consts(hdr / "fcntl/redox.rs")
    )
    mman_consts = (
        extract_int_consts(hdr / "sys_mman/mod.rs", exclude={"MAP_FAILED"})
        + extract_int_consts(hdr / "sys_mman/redox.rs")
    )
    limits_consts = extract_int_consts(hdr / "limits/mod.rs")
    stdio_consts = extract_int_consts(hdr / "stdio/constants.rs")
    stdlib_consts = extract_int_consts(hdr / "stdlib/mod.rs")
    unistd_consts = extract_int_consts(hdr / "unistd/mod.rs")

    write_header(
        out_dir,
        "bits/uint32-t.h",
        """#ifndef _RELIBC_BITS_UINT32_T_H
#define _RELIBC_BITS_UINT32_T_H
typedef unsigned int uint32_t;
#endif
""",
    )

    write_header(
        out_dir,
        "bits/intptr-t.h",
        """#ifndef _RELIBC_BITS_INTPTR_T_H
#define _RELIBC_BITS_INTPTR_T_H
typedef long intptr_t;
#endif
""",
    )

    write_header(
        out_dir,
        "bits/types.h",
        """#ifndef _RELIBC_BITS_TYPES_H
#define _RELIBC_BITS_TYPES_H
#include <stddef.h>
#include <stdint.h>

typedef long ssize_t;
typedef long long off_t;
typedef int mode_t;
typedef int pid_t;
typedef unsigned int uid_t;
typedef unsigned int gid_t;
typedef unsigned int useconds_t;
typedef long long time_t;
typedef int suseconds_t;
typedef int clockid_t;
typedef unsigned long dev_t;
typedef unsigned long ino_t;
typedef unsigned long nlink_t;
typedef long blksize_t;
typedef long blkcnt_t;
typedef void *locale_t;
typedef __builtin_va_list va_list;
#endif
""",
    )

    write_header(
        out_dir,
        "sys/types.h",
        """#ifndef _RELIBC_SYS_TYPES_H
#define _RELIBC_SYS_TYPES_H
#include <bits/types.h>
#endif
""",
    )

    write_header(
        out_dir,
        "errno.h",
        f"""#ifndef _RELIBC_ERRNO_H
#define _RELIBC_ERRNO_H
#include <features.h>

int *__errno_location(void);
#define errno (*__errno_location())

{format_defines(errno_consts)}
#endif
""",
    )

    write_header(
        out_dir,
        "assert.h",
        """#include <features.h>
#ifndef _RELIBC_ASSERT_DECL
#define _RELIBC_ASSERT_DECL
__noreturn void __assert_fail(const char *func, const char *file, int line, const char *cond);
#endif
#ifdef assert
#undef assert
#endif
#ifdef NDEBUG
#define assert(cond) ((void)0)
#else
#define assert(cond) ((void)((cond) || (__assert_fail(__func__, __FILE__, __LINE__, #cond), 0)))
#endif
""",
    )

    write_header(
        out_dir,
        "limits.h",
        f"""#ifndef _RELIBC_LIMITS_H
#define _RELIBC_LIMITS_H
#define LONG_MAX 9223372036854775807L
#define LONG_MIN (-LONG_MAX - 1L)
#define ULONG_MAX 18446744073744073709551615UL
#define SSIZE_MAX LONG_MAX
#define PTHREAD_DESTRUCTOR_ITERATIONS 4
{format_defines(limits_consts)}
#endif
""",
    )

    write_header(
        out_dir,
        "string.h",
        """#ifndef _RELIBC_STRING_H
#define _RELIBC_STRING_H
#include <stddef.h>
#include <features.h>

void *memcpy(void *dst, const void *src, size_t n);
void *memmove(void *dst, const void *src, size_t n);
void *memset(void *s, int c, size_t n);
int memcmp(const void *s1, const void *s2, size_t n);
void *memchr(const void *s, int c, size_t n);
size_t strlen(const char *s);
size_t strnlen(const char *s, size_t maxlen);
size_t strnlen_s(const char *s, size_t maxsize);
int strcmp(const char *s1, const char *s2);
int strncmp(const char *s1, const char *s2, size_t n);
char *strcpy(char *dst, const char *src);
char *strncpy(char *dst, const char *src, size_t n);
char *strcat(char *dst, const char *src);
char *strchr(const char *s, int c);
char *strrchr(const char *s, int c);
char *strstr(const char *haystack, const char *needle);
char *strerror(int errnum);
#endif
""",
    )

    write_header(
        out_dir,
        "strings.h",
        """#ifndef _RELIBC_STRINGS_H
#define _RELIBC_STRINGS_H
#include <stddef.h>
int strcasecmp(const char *s1, const char *s2);
int strncasecmp(const char *s1, const char *s2, size_t n);
#endif
""",
    )

    write_header(
        out_dir,
        "stdio.h",
        f"""#ifndef _RELIBC_STDIO_H
#define _RELIBC_STDIO_H
#include <stddef.h>
#include <features.h>
#include <bits/types.h>

#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2
#define P_tmpdir "/tmp"

{format_defines(stdio_consts)}

typedef struct FILE FILE;
#define FILE FILE

extern FILE *stdin;
extern FILE *stdout;
extern FILE *stderr;
#define stdin stdin
#define stdout stdout
#define stderr stderr

int printf(const char *format, ...);
int fprintf(FILE *stream, const char *format, ...);
int dprintf(int fd, const char *format, ...);
int sprintf(char *str, const char *format, ...);
int snprintf(char *str, size_t size, const char *format, ...);
int puts(const char *s);
int fputs(const char *s, FILE *stream);
int putchar(int c);
int fflush(FILE *stream);
void perror(const char *s);
FILE *fopen(const char *pathname, const char *mode);
FILE *freopen(const char *pathname, const char *mode, FILE *stream);
int fclose(FILE *stream);
size_t fread(void *ptr, size_t size, size_t nmemb, FILE *stream);
size_t fwrite(const void *ptr, size_t size, size_t nmemb, FILE *stream);
char *fgets(char *s, int size, FILE *stream);
int remove(const char *pathname);
int rename(const char *oldpath, const char *newpath);
#endif
""",
    )

    write_header(
        out_dir,
        "stdlib.h",
        f"""#ifndef _RELIBC_STDLIB_H
#define _RELIBC_STDLIB_H
#include <stddef.h>
#include <stdint.h>
#include <features.h>

#define EXIT_SUCCESS 0
#define EXIT_FAILURE 1
{format_defines(stdlib_consts)}

int atoi(const char *nptr);
long atol(const char *nptr);
long long atoll(const char *nptr);
double atof(const char *nptr);
long strtol(const char *nptr, char **endptr, int base);
unsigned long strtoul(const char *nptr, char **endptr, int base);
double strtod(const char *nptr, char **endptr);
int rand(void);
void srand(unsigned int seed);
void *malloc(size_t size);
void *calloc(size_t nmemb, size_t size);
void *realloc(void *ptr, size_t size);
void free(void *ptr);
__noreturn void abort(void);
__noreturn void exit(int status);
__noreturn void _Exit(int status);
char *getenv(const char *name);
#endif
""",
    )

    write_header(
        out_dir,
        "fcntl.h",
        f"""#ifndef _RELIBC_FCNTL_H
#define _RELIBC_FCNTL_H
#include <bits/types.h>
#include <features.h>

#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2

{format_defines(open_flag_consts)}
{format_defines(fcntl_consts)}

int creat(const char *path, mode_t mode);
int open(const char *path, int oflag, ...);
int openat(int dirfd, const char *path, int oflag, ...);
int fcntl(int fildes, int cmd, ...);
#endif
""",
    )

    write_header(
        out_dir,
        "unistd.h",
        f"""#ifndef _RELIBC_UNISTD_H
#define _RELIBC_UNISTD_H
#include <stddef.h>
#include <stdint.h>
#include <fcntl.h>
#include <bits/types.h>
#include <features.h>

#define STDIN_FILENO 0
#define STDOUT_FILENO 1
#define STDERR_FILENO 2
#define F_OK 0
#define X_OK 1
#define W_OK 2
#define R_OK 4
{format_defines(unistd_consts)}

ssize_t read(int fildes, void *buf, size_t nbyte);
ssize_t write(int fildes, const void *buf, size_t nbyte);
int close(int fildes);
int dup(int fildes);
int dup2(int fildes, int fildes2);
int pipe(int fildes[2]);
int pipe2(int fildes[2], int flags);
int fsync(int fildes);
int ftruncate(int fildes, off_t length);
int truncate(const char *path, off_t length);
off_t lseek(int fildes, off_t offset, int whence);
int getpagesize(void);
int access(const char *path, int amode);
int unlink(const char *path);
int rmdir(const char *path);
int chdir(const char *path);
int fchdir(int fildes);
char *getcwd(char *buf, size_t size);
int isatty(int fildes);
int symlink(const char *path1, const char *path2);
int symlinkat(const char *path1, int fd, const char *path2);
pid_t fork(void);
pid_t getpid(void);
unsigned int sleep(unsigned int seconds);
int usleep(useconds_t usec);
__noreturn void _exit(int status);
#endif
""",
    )

    write_header(
        out_dir,
        "sys/mman.h",
        f"""#ifndef _RELIBC_SYS_MMAN_H
#define _RELIBC_SYS_MMAN_H
#include <stddef.h>
#include <fcntl.h>
#include <bits/types.h>

#define MAP_FAILED ((void *)-1)
{format_defines(mman_consts)}

void *mmap(void *addr, size_t len, int prot, int flags, int fildes, off_t off);
int munmap(void *addr, size_t len);
int mprotect(void *addr, size_t len, int prot);
int madvise(void *addr, size_t len, int flags);
int posix_madvise(void *addr, size_t len, int advice);
#endif
""",
    )

    write_header(
        out_dir,
        "sys/uio.h",
        """#ifndef _RELIBC_SYS_UIO_H
#define _RELIBC_SYS_UIO_H
#include <stddef.h>
#include <bits/types.h>

struct iovec {
    void *iov_base;
    size_t iov_len;
};

ssize_t readv(int fd, const struct iovec *iov, int iovcnt);
ssize_t writev(int fd, const struct iovec *iov, int iovcnt);
#endif
""",
    )

    write_header(
        out_dir,
        "sys/stat.h",
        """#ifndef _RELIBC_SYS_STAT_H
#define _RELIBC_SYS_STAT_H
#include <bits/types.h>

int mkdir(const char *path, mode_t mode);
mode_t umask(mode_t mask);
#endif
""",
    )

    return out_dir


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "-o",
        "--output",
        type=Path,
        default=Path("/home/zjp/tmp/agents/c2mir-headers"),
        help="output include directory",
    )
    args = parser.parse_args()
    out = generate_headers(args.output)
    print(f"Generated Redox relibc headers in {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
