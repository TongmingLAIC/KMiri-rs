/* The init program of the steps of init.steps.toml, for a native run: it makes
 * a pipe and forks. The child writes "child" to its copy of the parent's
 * memory, sends those bytes through the pipe and exits with code 3. The parent
 * reads them, sees that its own memory did not change, waits for the child,
 * and exits with 0 if all was as expected.
 *
 * Under KMiri it is in the initramfs, which the kernel loads as its init
 * process, but it does not run: the steps make the same system calls, the
 * child's in the `[[child]]` table.
 *
 * gcc -static -nostdlib -O1 -fno-stack-protector -o init init.c
 * python3 ../asterinas-user/mkcpio.py initrd.cpio init=init
 */
static long sc6(long n, long a, long b, long c, long d, long e, long f) {
    long r;
    register long r10 __asm__("r10") = d;
    register long r8 __asm__("r8") = e;
    register long r9 __asm__("r9") = f;
    __asm__ volatile("syscall" : "=a"(r) : "a"(n), "D"(a), "S"(b), "d"(c), "r"(r10), "r"(r8), "r"(r9) : "rcx", "r11", "memory");
    return r;
}
static long sc(long n, long a, long b, long c) { return sc6(n, a, b, c, 0, 0, 0); }
void _start(void) {
    /* mmap(0, 0x1000, PROT_READ|PROT_WRITE, MAP_PRIVATE|MAP_ANONYMOUS, -1, 0) */
    volatile char *buf = (volatile char *)sc6(9, 0, 0x1000, 3, 0x22, -1, 0);
    int *fds = (int *)buf;
    long pr = sc(293, (long)fds, 0, 0);
    long pid = sc(57, 0, 0, 0);
    if (pid == 0) {
        for (int i = 0; i < 5; i++) buf[0x60 + i] = "child"[i];
        long w = sc(1, fds[1], (long)buf + 0x60, 5);
        long parent = sc(110, 0, 0, 0);
        sc(231, w == 5 && parent == 1 ? 3 : 4, 0, 0);
    }
    long r = sc(0, fds[0], (long)buf + 0x100, 5);
    int ok = pr == 0 && pid > 0 && r == 5;
    for (int i = 0; i < 5; i++) ok &= buf[0x100 + i] == "child"[i] && buf[0x60 + i] == 0;
    long w = sc6(61, pid, (long)buf + 0x200, 0, 0, 0, 0);
    /* WIFEXITED, WEXITSTATUS == 3 */
    ok &= w == pid && *(volatile int *)(buf + 0x200) == 0x300;
    sc(1, 1, (long)(ok ? "OK\n" : "MISMATCH\n"), ok ? 3 : 9);
    sc(231, ok ? 0 : 1, 0, 0);
    for (;;) {}
}
