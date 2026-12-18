/* The init program of the steps of init.steps.toml, for a native run (made
 * from them): a thread that writes into a pipe and exits, and a parent that
 * reads from the pipe and joins the thread on the futex of its thread id. Each
 * step prints what it got.
 *
 * Under KMiri it is in the initramfs, which the kernel loads as its init
 * process, but it does not run: the steps make the same system calls, the
 * thread's in the `[[child]]` table.
 *
 * gcc -static -nostdlib -O1 -fno-stack-protector -fno-pie -no-pie -o init init.c
 * python3 ../asterinas-user/mkcpio.py initrd.cpio init=init
 */
static long sc(long n, long a, long b, long c, long d, long e, long f) {
    long r; register long r10 __asm__("r10") = d, r8 __asm__("r8") = e, r9 __asm__("r9") = f;
    __asm__ volatile("syscall" : "=a"(r) : "a"(n), "D"(a), "S"(b), "d"(c), "r"(r10), "r"(r8), "r"(r9) : "rcx", "r11", "memory");
    return r; }
/* clone(2) for a thread: the child calls fn on its new stack, and fn never returns. */
static long clone_thread(long flags, long stack, long ptid, long ctid, long tls, void (*fn)(void)) {
    long r; register long r10 __asm__("r10") = ctid, r8 __asm__("r8") = tls; register void (*r9)(void) __asm__("r9") = fn;
    __asm__ volatile("syscall\n\ttest %%rax, %%rax\n\tjnz 1f\n\tcall *%%r9\n1:" : "=a"(r) : "a"(56L), "D"(flags), "S"(stack), "d"(ptid), "r"(r10), "r"(r8), "r"(r9) : "rcx", "r11", "memory");
    return r; }
static void step(const char *who, long n, const char *what, long v) { char line[160]; int ln = 0;
#define ADD(s) for (const char *q = (s); *q && ln < 158; q++) line[ln++] = *q;
    char b[24]; int i;
    ADD("[native] ") ADD(who) ADD("step ")
    i = 23; b[i--] = 0; { unsigned long u = n; do { b[i--] = '0' + u % 10; u /= 10; } while (u); } ADD(b + i + 1)
    ADD(": ") ADD(what)
    i = 23; b[i--] = 0; { int neg = v < 0; unsigned long u = neg ? -(unsigned long)v : v; do { b[i--] = '0' + u % 10; u /= 10; } while (u); if (neg) b[i--] = '-'; } ADD(b + i + 1)
    line[ln++] = '\n'; sc(1, 1, (long)line, ln, 0, 0, 0); }
static volatile long v_arg;
static volatile long v_arg_1;
static volatile long v_arg_2;
static volatile long v_buf;
static volatile long v_ct;
static volatile long v_me;
static volatile long v_rfd;
static volatile long v_stk;
static volatile long v_tid;
static volatile long v_wfd;
static void C_t(void);
static void C_t(void) {
    L0: ;
    { long r = sc(186, 0, 0, 0, 0, 0, 0);
      step("t ", 0, "returned ", r);
      v_me = r;
      if (!(r > (long)(0UL))) step("t ", 0, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L1: ;
    { long r = sc(1, (v_wfd), (v_buf + (long)(0x200UL)), (long)(4UL), 0, 0, 0);
      step("t ", 1, "returned ", r);
      if (r != (long)(4UL)) step("t ", 1, "EXPECT-FAIL wanted ", (long)(4UL));
    }
    L2: ;
    step("t ", 2, "exit_group ", (long)(0UL));
    { long r = sc(60, (long)(0UL), 0, 0, 0, 0, 0);
      step("t ", 2, "returned ", r);
    }
    L3: ;
    for (;;) {}
}
void _start(void) {
    L0: ;
    { long r = sc(9, (long)(0UL), (long)(0x2000UL), (long)(3UL), (long)(0x22UL), (long)(-1L), (long)(0UL));
      step("", 0, "returned ", r);
      v_buf = r;
      if (!(r > (long)(0UL))) step("", 0, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L1: ;
    { long r = sc(9, (long)(0UL), (long)(0x10000UL), (long)(3UL), (long)(0x22UL), (long)(-1L), (long)(0UL));
      step("", 1, "returned ", r);
      v_stk = r;
      if (!(r > (long)(0UL))) step("", 1, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L2: ;
    { static const unsigned char d[] = {112,105,110,103}; unsigned char *p = (unsigned char *)(v_buf + (long)(0x200UL)); for (int k = 0; k < 4; k++) p[k] = d[k]; step("", 2, "wrote ", 4); }
    L3: ;
    { long r = sc(293, (v_buf + (long)(0x300UL)), (long)(0UL), 0, 0, 0, 0);
      step("", 3, "returned ", r);
      if (r != (long)(0UL)) step("", 3, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L4: ;
    { volatile unsigned char *p = (unsigned char *)(v_buf + (long)(0x300UL)); unsigned long r = 0; for (int k = 4 - 1; k >= 0; k--) r = r << 8 | p[k]; step("", 4, "loaded ", (long)r);
      v_rfd = (long)r;
      if (!((long)r >= (long)(0UL))) step("", 4, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L5: ;
    { volatile unsigned char *p = (unsigned char *)(v_buf + (long)(0x304UL)); unsigned long r = 0; for (int k = 4 - 1; k >= 0; k--) r = r << 8 | p[k]; step("", 5, "loaded ", (long)r);
      v_wfd = (long)r;
      if (!((long)r >= (long)(0UL))) step("", 5, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L6: ;
    { long r = clone_thread((long)(0x350f00UL), (v_stk + (long)(0x10000UL)), (v_buf + (long)(0x100UL)), (v_buf + (long)(0x100UL)), (long)(0UL), C_t);
      step("", 6, "returned ", r);
      v_tid = r;
      if (!(r > (long)(0UL))) step("", 6, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L7: ;
    { long r = sc(0, (v_rfd), (v_buf + (long)(0x400UL)), (long)(4UL), 0, 0, 0);
      step("", 7, "returned ", r);
      if (r != (long)(4UL)) step("", 7, "EXPECT-FAIL wanted ", (long)(4UL));
    }
    L8: ;
    { static const unsigned char d[] = {112,105,110,103}, m[] = {255,255,255,255}; volatile unsigned char *p = (unsigned char *)(v_buf + (long)(0x400UL)); int bad = -1; for (int k = 0; k < 4; k++) if ((p[k] ^ d[k]) & m[k]) { bad = k; break; } if (bad < 0) step("", 8, "checked ", 4); else step("", 8, "CHECK-FAIL at byte ", bad); }
    L9: ;
    { volatile unsigned char *p = (unsigned char *)(v_buf + (long)(0x100UL)); unsigned long r = 0; for (int k = 4 - 1; k >= 0; k--) r = r << 8 | p[k]; step("", 9, "loaded ", (long)r);
      v_ct = (long)r;
      if ((long)r != (long)(0UL)) goto L11;
    }
    L10: ;
    step("", 10, "exit_group ", (long)(0UL));
    { long r = sc(231, (long)(0UL), 0, 0, 0, 0, 0);
      step("", 10, "returned ", r);
    }
    L11: ;
    { long r = sc(202, (v_buf + (long)(0x100UL)), (long)(0UL), (v_ct), (long)(0UL), (long)(0UL), (long)(0UL));
      step("", 11, "returned ", r);
    }
    goto L9;
    L12: ;
    for (;;) {}
}
