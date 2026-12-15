/* The init program of the kmiri.toml script, for a native run: open -> write
 * -> write to a closed fd -> lseek -> read, then pipe2 -> write -> read through
 * the pipe, then mkdir("/proc") -> mount procfs -> open and read /proc/cmdline,
 * printing each result and the command line, then exit_group(0) if the bytes
 * read back are those written and the command line ends with a newline (its
 * text is what the kernel was booted with: kmiri.toml's `cmdline` under KMiri).
 *
 * Under KMiri it is in the initramfs, which the kernel loads as its init
 * process, but it does not run: the [[user.step]] script of kmiri.toml makes
 * the same system calls. Natively, run the kernel with this initramfs and
 * compare its system call log (`[SYS_...]` lines) with KMiri's.
 *
 * gcc -static -nostdlib -O1 -fno-stack-protector -o init init.c
 * python3 mkcpio.py initrd.cpio init=init
 */
static long sc(long n, long a, long b, long c) {
    long r;
    __asm__ volatile("syscall" : "=a"(r) : "a"(n), "D"(a), "S"(b), "d"(c) : "rcx", "r11", "memory");
    return r;
}
static long sc5(long n, long a, long b, long c, long d, long e) {
    long r;
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    __asm__ volatile("syscall" : "=a"(r) : "a"(n), "D"(a), "S"(b), "d"(c), "r"(r10), "r"(r8) : "rcx", "r11", "memory");
    return r;
}
static void put(const char *s, long n) { sc(1, 1, (long)s, n); }
static void putnum(long v) {
    char b[24]; int i = 23; int neg = v < 0; unsigned long u = neg ? -v : v;
    b[i--] = '\n'; do { b[i--] = '0' + u % 10; u /= 10; } while (u);
    if (neg) b[i--] = '-';
    put(b + i + 1, 23 - i);
}
void _start(void) {
    char buf[8];
    long fd = sc(2, (long)"/hello.txt", 0102 /* O_RDWR|O_CREAT */, 0644);
    put("fd=", 3); putnum(fd);
    long w = sc(1, fd, (long)"hello\n", 6);
    put("write=", 6); putnum(w);
    long w2 = sc(1, fd + 1, (long)"hello\n", 6);
    put("write2=", 7); putnum(w2);
    long s = sc(8, fd, 0, 0 /* SEEK_SET */);
    put("lseek=", 6); putnum(s);
    long r = sc(0, fd, (long)buf, 6);
    put("read=", 5); putnum(r);
    int ok = r == 6;
    for (int i = 0; i < 6; i++) ok &= buf[i] == "hello\n"[i];
    int p[2];
    long pr = sc(293, (long)p, 0, 0);
    put("pipe2=", 6); putnum(pr);
    long pw = sc(1, p[1], (long)"hello\n", 6);
    put("pipe write=", 11); putnum(pw);
    long prd = sc(0, p[0], (long)buf, 6);
    put("pipe read=", 10); putnum(prd);
    ok &= pr == 0 && pw == 6 && prd == 6;
    for (int i = 0; i < 6; i++) ok &= buf[i] == "hello\n"[i];
    char cmd[256];
    long mk = sc(83, (long)"/proc", 0555, 0);
    put("mkdir=", 6); putnum(mk);
    long mt = sc5(165, (long)"proc", (long)"/proc", (long)"proc", 0, 0);
    put("mount=", 6); putnum(mt);
    long cfd = sc(2, (long)"/proc/cmdline", 0 /* O_RDONLY */, 0);
    put("cmdline fd=", 11); putnum(cfd);
    long cr = sc(0, cfd, (long)cmd, sizeof cmd);
    put("cmdline read=", 13); putnum(cr);
    if (cr > 0) { put("cmdline=", 8); put(cmd, cr); }
    ok &= mk == 0 && mt == 0 && cfd >= 0 && cr > 0 && cmd[cr - 1] == '\n';
    put(ok ? "OK\n" : "MISMATCH\n", ok ? 3 : 9);
    sc(231, ok ? 0 : 1, 0, 0);
    for (;;) {}
}
