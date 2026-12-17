/* The init program of the steps of init.steps.toml, for a native run: it
 * forks, and the child replaces itself with /worker (`execve`, worker.c),
 * which exits with code 7; the parent waits for it and exits with 0 if the
 * status is that.
 *
 * Under KMiri both programs are in the initramfs, where the kernel loads them
 * from, but they do not run: the steps of init.steps.toml and
 * worker.steps.toml make the same system calls.
 *
 * gcc -static -nostdlib -O1 -fno-stack-protector -fno-pie -no-pie -o init init.c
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
    static char *argv[] = { "/worker", 0 };
    int status = -1;
    long pid = sc(57, 0, 0, 0);
    if (pid == 0) {
        sc(59, (long)"/worker", (long)argv, (long)(argv + 1));
        sc(231, 9, 0, 0);
    }
    long w = sc6(61, pid, (long)&status, 0, 0, 0, 0);
    /* WIFEXITED, WEXITSTATUS == 7 */
    int ok = pid > 0 && w == pid && status == 0x700;
    sc(1, 1, (long)(ok ? "OK\n" : "MISMATCH\n"), ok ? 3 : 9);
    sc(231, ok ? 0 : 1, 0, 0);
    for (;;) {}
}
